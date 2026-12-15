//! The only commands that change anything on the PC:
//! - safe removal of items from a saved scan (`removal` re-plans and re-checks everything
//!   from entry ids);
//! - junk cleaning of the categories the Junk Cleaner measures (`clean` derives the
//!   locations itself from category ids);
//! - turning a startup app on or off (`startup::set_enabled`, one `StartupApproved` value);
//! - turning a scheduled task on or off (`tasks::set_enabled`, the task's Enabled flag);
//! - making a service start automatically or manually (`services::set_automatic`);
//! - starting an app's own uninstaller (`uninstall`, from an app id).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, State, WebviewWindow};

use crate::clean::{self, CleanProgress, CleanReport};
use crate::commands::{AppState, blocking};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::removal::{self, LogEntry, RemovalMode, RemovalPlan, RemovalReport};
use crate::safety;
use crate::services::{self, ServiceItem};
use crate::startup::{self, StartupItem};
use crate::tasks::{self, ScheduledTask};
use crate::uninstall::{self, UninstallStarted};
use crate::apps;

fn ensure_idle(state: &AppState) -> AppResult<()> {
    if state.scan_running() {
        return Err(AppError::ScanInProgress);
    }
    if state.removal_busy.load(Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Another removal is still running.".into()));
    }
    Ok(())
}

/// What removing these entries would do, item by item. Changes nothing.
#[tauri::command]
pub async fn plan_removal(state: State<'_, AppState>, entry_ids: Vec<i64>) -> AppResult<RemovalPlan> {
    ensure_idle(&state)?;
    let db_path = state.db_path.clone();
    blocking(move || removal::plan(&db::open(&db_path)?, &entry_ids, &safety::classify)).await
}

/// Check the entries again and remove those that pass: to the Recycle Bin, or permanently.
#[tauri::command]
pub async fn remove_entries(
    state: State<'_, AppState>,
    window: WebviewWindow,
    entry_ids: Vec<i64>,
    mode: RemovalMode,
    acknowledge_review: bool,
) -> AppResult<RemovalReport> {
    if state.scan_running() {
        return Err(AppError::ScanInProgress);
    }
    if state.removal_busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Another removal is still running.".into()));
    }
    // Cleared on every exit, including if this command's future is dropped.
    let _busy = BusyGuard(state.removal_busy.clone());
    let db_path = state.db_path.clone();
    #[cfg(windows)]
    let owner = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    #[cfg(not(windows))]
    let _ = &window;

    blocking(move || {
        let run = move || -> AppResult<RemovalReport> {
            let mut conn = db::open(&db_path)?;
            #[cfg(windows)]
            let recycle = removal::RecycleBin { owner };
            let remover: &dyn removal::Remover = match mode {
                RemovalMode::Permanent => &removal::Permanent,
                #[cfg(windows)]
                RemovalMode::Recycle => &recycle,
                #[cfg(not(windows))]
                RemovalMode::Recycle => return Err(AppError::InvalidInput("The Recycle Bin is only available on Windows.".into())),
            };
            let report = removal::execute(&mut conn, &entry_ids, acknowledge_review, &safety::classify, remover)?;
            tracing::info!(
                mode = ?report.mode,
                items = report.results.len(),
                bytes_freed = report.bytes_freed,
                "removal finished"
            );
            Ok(report)
        };
        #[cfg(windows)]
        return removal::with_sta(run)?;
        #[cfg(not(windows))]
        run()
    })
    .await
}

/// Permanently delete junk in the chosen categories. Sends the location being cleaned and
/// running totals on `on_progress`; `cancel_junk_clean` stops it between files.
#[tauri::command]
pub async fn clean_junk(
    state: State<'_, AppState>,
    window: WebviewWindow,
    category_ids: Vec<String>,
    acknowledge_review: bool,
    on_progress: Channel<CleanProgress>,
) -> AppResult<CleanReport> {
    if state.scan_running() {
        return Err(AppError::ScanInProgress);
    }
    if state.junk_busy.load(Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Wait for the junk measurement to finish.".into()));
    }
    if state.removal_busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Another removal is still running.".into()));
    }
    let _busy = BusyGuard(state.removal_busy.clone());
    state.clean_cancel.store(false, Ordering::SeqCst);
    let cancel = state.clean_cancel.clone();
    let db_path = state.db_path.clone();
    let elevated = state.elevated;
    #[cfg(windows)]
    let owner = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    #[cfg(not(windows))]
    let owner = {
        let _ = &window;
        0
    };

    blocking(move || {
        let run = move || -> AppResult<CleanReport> {
            let conn = db::open(&db_path)?;
            let req = clean::Request { category_ids: &category_ids, acknowledge_review, elevated, cancel: &cancel, owner };
            let report = clean::clean(
                &req,
                &mut |p| {
                    let _ = on_progress.send(p);
                },
                &mut |r| {
                    if let Err(e) = clean::log(&conn, r) {
                        tracing::warn!(error = %e, path = %r.path, "could not write the removal log");
                    }
                },
            )?;
            tracing::info!(
                locations = report.locations.len(),
                files = report.files_removed,
                bytes_freed = report.bytes_freed,
                cancelled = report.cancelled,
                "junk cleaned"
            );
            Ok(report)
        };
        #[cfg(windows)]
        return removal::with_sta(run)?;
        #[cfg(not(windows))]
        run()
    })
    .await
}

#[tauri::command]
pub fn cancel_junk_clean(state: State<'_, AppState>) {
    state.clean_cancel.store(true, Ordering::SeqCst);
}

/// Turn a startup app on or off, as Task Manager does. Returns the app as Windows now reports it.
#[tauri::command]
pub async fn set_startup_enabled(id: String, enabled: bool, acknowledge_review: bool) -> AppResult<StartupItem> {
    blocking(move || startup::set_enabled(&id, enabled, acknowledge_review)).await
}

/// Turn a scheduled task on or off, as Task Scheduler does. Returns the task as Windows now reports it.
#[tauri::command]
pub async fn set_task_enabled(id: String, enabled: bool, acknowledge_review: bool) -> AppResult<ScheduledTask> {
    blocking(move || tasks::set_enabled(&id, enabled, acknowledge_review)).await
}

/// Make a service start automatically (with Windows) or manually. Returns the service as
/// Windows now reports it.
#[tauri::command]
pub async fn set_service_automatic(id: String, automatic: bool, acknowledge_review: bool) -> AppResult<ServiceItem> {
    blocking(move || services::set_automatic(&id, automatic, acknowledge_review)).await
}

/// Start an app's own uninstaller and watch for the app to disappear, or for a packaged app
/// ask Windows to remove it. Returns once that has started; progress arrives as
/// `uninstall::EVENT` events.
#[tauri::command]
pub async fn uninstall_app(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    window: WebviewWindow,
    id: String,
    acknowledge_review: bool,
) -> AppResult<UninstallStarted> {
    #[cfg(windows)]
    let owner = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    #[cfg(not(windows))]
    let owner = {
        let _ = &window;
        0
    };
    let watching = state.uninstall_watch.clone();
    let db_path = state.db_path.clone();
    blocking(move || {
        let app = apps::find(&id).ok_or_else(|| AppError::InvalidInput("This app is no longer installed. Refresh the list.".into()))?;
        let plan = match uninstall::uninstaller(&app, acknowledge_review, &uninstall::program_exists, &uninstall::program_dirs())? {
            uninstall::Uninstaller::Program(plan) => plan,
            uninstall::Uninstaller::Package(full_name) => {
                let name = app.name.clone();
                let command = format!("Remove package {full_name}");
                tracing::info!(app = %name, %full_name, "removing package");
                // One removal per app at a time.
                if !watching.lock().map(|mut w| w.insert(id.clone())).unwrap_or(false) {
                    return Err(AppError::InvalidInput(format!("{name} is already being removed.")));
                }
                uninstall::remove_package(
                    app,
                    full_name,
                    move |event| {
                        let _ = app_handle.emit(uninstall::EVENT, event);
                    },
                    move |app, removed, detail| {
                        if let Err(e) = db::open(&db_path).and_then(|conn| uninstall::log(&conn, app, removed, detail)) {
                            tracing::warn!(error = %e, "could not write the removal log");
                        }
                    },
                    move || {
                        if let Ok(mut w) = watching.lock() {
                            w.remove(&id);
                        }
                    },
                );
                return Ok(UninstallStarted { name, command, package: true });
            }
        };
        let command = plan.command_line();
        tracing::info!(app = %app.name, %command, "starting uninstaller");
        let launch_plan = plan.clone();
        #[cfg(windows)]
        let process = removal::with_sta(move || uninstall::launch(&launch_plan, owner))??;
        #[cfg(not(windows))]
        let process = uninstall::launch(&launch_plan, owner)?;

        let name = app.name.clone();
        // One watcher per app: starting the uninstaller again keeps the existing one.
        let first = watching.lock().map(|mut w| w.insert(id.clone())).unwrap_or(false);
        if first {
            let done_set = watching.clone();
            let done_id = id.clone();
            uninstall::watch(
                app,
                process,
                move |event| {
                    let _ = app_handle.emit(uninstall::EVENT, event);
                },
                move |app, removed, _| {
                    if let Err(e) = db::open(&db_path).and_then(|conn| uninstall::log(&conn, app, removed, None)) {
                        tracing::warn!(error = %e, "could not write the removal log");
                    }
                },
                move || {
                    if let Ok(mut w) = done_set.lock() {
                        w.remove(&done_id);
                    }
                },
            );
        } else {
            uninstall::close_process(process);
        }
        Ok(UninstallStarted { name, command, package: false })
    })
    .await
}

struct BusyGuard(Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Recent removals, newest first.
#[tauri::command]
pub async fn get_removal_log(state: State<'_, AppState>, limit: u64) -> AppResult<Vec<LogEntry>> {
    let db_path = state.db_path.clone();
    let limit = limit.clamp(1, 5_000);
    blocking(move || removal::recent_log(&db::open(&db_path)?, limit)).await
}
