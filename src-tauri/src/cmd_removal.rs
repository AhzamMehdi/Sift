//! The only commands that change anything on the PC, besides PC Setup's (`cmd_setup`):
//! - safe removal of items from a saved scan (`removal` re-plans and re-checks everything
//!   from entry ids);
//! - junk cleaning of the categories the Junk Cleaner measures (`clean` derives the
//!   locations itself from category ids);
//! - turning a startup app on or off (`startup::set_enabled`, one `StartupApproved` value);
//! - turning a scheduled task on or off (`tasks::set_enabled`, the task's Enabled flag);
//! - making a service start automatically or manually (`services::set_automatic`);
//! - turning tweaks on or off (`tweaks::apply`, registry values from its catalog);
//! - switching or adding a power plan (`power`) and setting an adapter's DNS servers (`dns`);
//! - choosing when Windows installs updates (`updates`, four policy values);
//! - turning a Windows feature on or off (`features`) and running one of Windows' own repairs
//!   (`repair`), each from a fixed list, through Windows' own tools (`jobs`);
//! - starting an app's own uninstaller (`uninstall`, from an app id);
//! - undoing a recorded change (`changes::undo`) and making a restore point (`restore`);
//! - removing what an uninstalled app left behind (`leftovers`, from item ids of the last
//!   search, which the app keeps).
//!
//! Startup, task, service, tweak, power plan and DNS changes are recorded in the change history
//! (`changes.rs`) with what they replaced, so each can be undone.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, State, WebviewWindow};

use crate::changes::{self, Area, Change, ChangeSetInfo, UndoOutcome};
use crate::clean::{self, CleanProgress, CleanReport};
use crate::commands::{AppState, blocking};
use crate::db;
use crate::dns::{self, Adapter, DnsChoice, PresetInfo};
use crate::error::{AppError, AppResult};
use crate::features::{self, FeatureItem, FeatureReport};
use crate::jobs::JobProgress;
use crate::leftovers::tracking::{self, RecordedInstall, TrackResult};
use crate::leftovers::{self, LeftoverRemoval, LeftoverScan, UninstalledApp};
use crate::power::{self, PowerMode, PowerPlan};
use crate::removal::{self, LogEntry, RemovalMode, RemovalPlan, RemovalReport};
use crate::phone;
use crate::repair::{self, RepairItem, RepairReport};
use crate::restore::{self, RestorePoint};
use crate::safety;
use crate::services::{self, ServiceItem};
use crate::startup::{self, StartupItem};
use crate::tasks::{self, ScheduledTask};
use crate::tweaks::{self, ApplyReport, Choice, TweakItem};
use crate::uninstall::{self, UninstallStarted};
use crate::updates::{self, Mode, UpdateSettings};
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
    blocking(move || {
        let conn = db::open(&db_path)?;
        let root = removal::scan_root(&conn, &entry_ids)?;
        if phone::is_phone_path(&root) {
            let phone = phone::connect(&root, phone::Access::Read, Arc::default())?;
            return removal::plan(&conn, &entry_ids, &safety::classify, &phone);
        }
        removal::plan(&conn, &entry_ids, &safety::classify, &removal::Disk)
    })
    .await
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
            let root = removal::scan_root(&conn, &entry_ids)?;
            if phone::is_phone_path(&root) {
                if mode != RemovalMode::Permanent {
                    return Err(AppError::InvalidInput("A phone has no Recycle Bin. Items on it can only be deleted permanently.".into()));
                }
                let phone = phone::connect(&root, phone::Access::Delete, Arc::default())?;
                return removal::execute(&mut conn, &entry_ids, acknowledge_review, &safety::classify, &phone, &phone);
            }
            #[cfg(windows)]
            let recycle = removal::RecycleBin { owner };
            let remover: &dyn removal::Remover = match mode {
                RemovalMode::Permanent => &removal::Permanent,
                #[cfg(windows)]
                RemovalMode::Recycle => &recycle,
                #[cfg(not(windows))]
                RemovalMode::Recycle => return Err(AppError::InvalidInput("The Recycle Bin is only available on Windows.".into())),
            };
            let report = removal::execute(&mut conn, &entry_ids, acknowledge_review, &safety::classify, &removal::Disk, remover)?;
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

/// Something as Windows reports it after a change, and the change's id in the change
/// history (None when nothing needed changing, or it couldn't be recorded).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changed<T> {
    item: T,
    change_id: Option<i64>,
}

/// Save a change in the change history. The change itself has already happened, so a
/// failure here is logged rather than reported as the change failing.
fn remember<T>(db_path: &std::path::Path, item: T, change: Option<Change>, area: Area, title: impl FnOnce(&T) -> String) -> Changed<T> {
    let change_id = change.and_then(|c| {
        db::open(db_path)
            .and_then(|conn| changes::record(&conn, area, &title(&item), None, &[c]))
            .inspect_err(|e| tracing::warn!(error = %e, "could not record a change"))
            .ok()
    });
    Changed { item, change_id }
}

/// Turn a startup app on or off, as Task Manager does. Returns the app as Windows now reports it.
#[tauri::command]
pub async fn set_startup_enabled(state: State<'_, AppState>, id: String, enabled: bool, acknowledge_review: bool) -> AppResult<Changed<StartupItem>> {
    let db_path = state.db_path.clone();
    blocking(move || {
        let (item, change) = startup::set_enabled(&id, enabled, acknowledge_review)?;
        Ok(remember(&db_path, item, change, Area::Startup, |i| {
            format!("{} {} at startup", if enabled { "Enabled" } else { "Disabled" }, i.name)
        }))
    })
    .await
}

/// Turn a scheduled task on or off, as Task Scheduler does. Returns the task as Windows now reports it.
#[tauri::command]
pub async fn set_task_enabled(state: State<'_, AppState>, id: String, enabled: bool, acknowledge_review: bool) -> AppResult<Changed<ScheduledTask>> {
    let db_path = state.db_path.clone();
    blocking(move || {
        let (item, change) = tasks::set_enabled(&id, enabled, acknowledge_review)?;
        Ok(remember(&db_path, item, change, Area::Tasks, |t| {
            format!("{} scheduled task {}", if enabled { "Enabled" } else { "Disabled" }, t.name)
        }))
    })
    .await
}

/// Make a service start automatically (with Windows) or manually. Returns the service as
/// Windows now reports it.
#[tauri::command]
pub async fn set_service_automatic(state: State<'_, AppState>, id: String, automatic: bool, acknowledge_review: bool) -> AppResult<Changed<ServiceItem>> {
    let db_path = state.db_path.clone();
    blocking(move || {
        let (item, change) = services::set_automatic(&id, automatic, acknowledge_review)?;
        Ok(remember(&db_path, item, change, Area::Services, |s| {
            format!("Set {} to start {}", s.name, if automatic { "automatically" } else { "manually" })
        }))
    })
    .await
}

/// Every tweak, with whether it's on now.
#[tauri::command]
pub async fn list_tweaks() -> AppResult<Vec<TweakItem>> {
    blocking(|| Ok(tweaks::list())).await
}

/// Turn tweaks on or off, optionally after making a restore point. Review tweaks are turned
/// on only with `acknowledge_review`.
#[tauri::command]
pub async fn apply_tweaks(state: State<'_, AppState>, choices: Vec<Choice>, acknowledge_review: bool, restore_point: bool) -> AppResult<ApplyReport> {
    let db_path = state.db_path.clone();
    let busy = state.removal_busy.clone();
    if busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Sift is already changing something. Wait for it to finish.".into()));
    }
    let _guard = BusyGuard(busy);
    blocking(move || {
        let conn = db::open(&db_path)?;
        tweaks::apply(&conn, &choices, acknowledge_review, restore_point)
    })
    .await
}

/// Record changes made on the System tab. They are already made, so a failure to record them
/// is logged rather than reported as a failed change.
fn record_system(db_path: &std::path::Path, title: &str, changes: &[Change]) -> Option<i64> {
    if changes.is_empty() {
        return None;
    }
    db::open(db_path)
        .and_then(|conn| changes::record(&conn, Area::System, title, None, changes))
        .inspect_err(|e| tracing::warn!(error = %e, "could not record the change"))
        .ok()
}

pub(crate) fn busy_guard(state: &AppState) -> AppResult<BusyGuard> {
    let busy = state.removal_busy.clone();
    if busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Sift is already changing something. Wait for it to finish.".into()));
    }
    Ok(BusyGuard(busy))
}

#[tauri::command]
pub async fn list_power_plans() -> AppResult<Vec<PowerPlan>> {
    blocking(power::list).await
}

/// Switch to a power plan. Returns the change history entry (None if it was in use already).
#[tauri::command]
pub async fn set_power_plan(state: State<'_, AppState>, id: String) -> AppResult<Option<i64>> {
    let db_path = state.db_path.clone();
    let _guard = busy_guard(&state)?;
    blocking(move || {
        let change = power::activate(&id)?;
        let title = match &change {
            Some(Change::PowerPlan { after, .. }) => format!("Power plan: {}", after.name),
            _ => String::new(),
        };
        Ok(record_system(&db_path, &title, change.as_slice()))
    })
    .await
}

/// The power modes, or None on a PC that uses power plans instead.
#[tauri::command]
pub async fn list_power_modes() -> AppResult<Option<Vec<PowerMode>>> {
    blocking(power::modes).await
}

/// Use a power mode when plugged in, on battery, or both.
#[tauri::command]
pub async fn set_power_mode(state: State<'_, AppState>, id: String, plugged_in: bool, on_battery: bool) -> AppResult<Option<i64>> {
    let db_path = state.db_path.clone();
    let _guard = busy_guard(&state)?;
    blocking(move || {
        let changes = power::set_mode(&id, plugged_in, on_battery)?;
        Ok(record_system(&db_path, &format!("Power mode: {}", power::mode_name(&id)), &changes))
    })
    .await
}

/// Add a plan Windows ships that this PC doesn't list.
#[tauri::command]
pub async fn add_power_plan(state: State<'_, AppState>, id: String) -> AppResult<Option<i64>> {
    let db_path = state.db_path.clone();
    let _guard = busy_guard(&state)?;
    blocking(move || {
        let change = power::add(&id)?;
        let title = match &change {
            Change::PowerPlanAdded { plan, .. } => format!("Added power plan {}", plan.name),
            _ => String::new(),
        };
        Ok(record_system(&db_path, &title, &[change]))
    })
    .await
}

#[derive(serde::Serialize)]
pub struct DnsInfo {
    adapters: Vec<Adapter>,
    presets: Vec<PresetInfo>,
}

#[tauri::command]
pub async fn list_dns() -> AppResult<DnsInfo> {
    blocking(|| Ok(DnsInfo { adapters: dns::list()?, presets: dns::presets() })).await
}

/// Set a network adapter's DNS servers, or go back to the network's. Returns the change
/// history entry (None if they were like that already).
#[tauri::command]
pub async fn set_dns(state: State<'_, AppState>, id: String, choice: DnsChoice) -> AppResult<Option<i64>> {
    let db_path = state.db_path.clone();
    let _guard = busy_guard(&state)?;
    blocking(move || {
        let (name, changes) = dns::set(&id, &choice)?;
        Ok(record_system(&db_path, &format!("DNS servers for {name}"), &changes))
    })
    .await
}

#[tauri::command]
pub async fn get_update_settings() -> AppResult<UpdateSettings> {
    blocking(|| Ok(updates::get())).await
}

/// Choose when Windows installs updates. Delaying them needs `acknowledge`. Returns the
/// change history entry (None if it was set like that already).
#[tauri::command]
pub async fn set_update_mode(state: State<'_, AppState>, mode: Mode, acknowledge: bool) -> AppResult<Option<i64>> {
    let db_path = state.db_path.clone();
    let _guard = busy_guard(&state)?;
    blocking(move || {
        let changes = updates::set(mode, acknowledge)?;
        let title = if mode == Mode::Delayed { "Windows updates: delayed" } else { "Windows updates: Windows' default" };
        Ok(record_system(&db_path, title, &changes))
    })
    .await
}

/// One Windows tool at a time: DISM and sfc refuse to run side by side.
pub(crate) fn tool_guard(state: &AppState) -> AppResult<BusyGuard> {
    let busy = state.tool_busy.clone();
    if busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Sift is already running a Windows tool. Wait for it to finish.".into()));
    }
    Ok(BusyGuard(busy))
}

#[tauri::command]
pub async fn list_features() -> AppResult<Vec<FeatureItem>> {
    blocking(features::list).await
}

/// Turn a Windows feature on or off. One with a warning needs `acknowledge`.
#[tauri::command]
pub async fn set_feature(state: State<'_, AppState>, id: String, on: bool, acknowledge: bool, on_progress: Channel<JobProgress>) -> AppResult<FeatureReport> {
    let _guard = tool_guard(&state)?;
    blocking(move || {
        features::set(&id, on, acknowledge, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

#[tauri::command]
pub fn list_repairs() -> Vec<RepairItem> {
    repair::list()
}

/// Run one of Windows' own checks or repairs. One with a warning needs `acknowledge`.
#[tauri::command]
pub async fn run_repair(state: State<'_, AppState>, id: String, acknowledge: bool, on_progress: Channel<JobProgress>) -> AppResult<RepairReport> {
    let _guard = tool_guard(&state)?;
    blocking(move || {
        repair::run(&id, acknowledge, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

/// The change history, newest first.
#[tauri::command]
pub async fn list_changes(state: State<'_, AppState>, limit: u64) -> AppResult<Vec<ChangeSetInfo>> {
    let db_path = state.db_path.clone();
    blocking(move || changes::list(&db::open(&db_path)?, limit)).await
}

/// Undo a recorded change. Without `force`, nothing changes if something else has changed
/// the setting since; the answer lists what.
#[tauri::command]
pub async fn undo_change(state: State<'_, AppState>, id: i64, force: bool) -> AppResult<UndoOutcome> {
    let db_path = state.db_path.clone();
    blocking(move || changes::undo(&db::open(&db_path)?, id, force)).await
}

/// Make a Windows restore point now.
#[tauri::command]
pub async fn create_restore_point() -> AppResult<RestorePoint> {
    blocking(|| restore::create("Sift: restore point")).await
}

/// Open System Properties at System Protection.
#[tauri::command]
pub async fn open_system_protection() -> AppResult<()> {
    blocking(restore::open_settings).await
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
                    let saved = db::open(&db_path).and_then(|conn| {
                        uninstall::log(&conn, app, removed, None)?;
                        // What Sift knew about the app, for the leftover search.
                        if removed {
                            leftovers::remember(&conn, &leftovers::Trace::from(app))?;
                        }
                        Ok(())
                    });
                    if let Err(e) = saved {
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

/// Apps Sift uninstalled that are still gone, newest first, for the leftover search.
#[tauri::command]
pub async fn recent_uninstalls(state: State<'_, AppState>) -> AppResult<Vec<UninstalledApp>> {
    let db_path = state.db_path.clone();
    blocking(move || {
        let conn = db::open(&db_path)?;
        let mut list: Vec<UninstalledApp> = leftovers::recent(&conn, 50)?
            .into_iter()
            .filter(|(_, t)| !apps::still_installed(&t.id))
            .map(|(at_ms, t)| UninstalledApp { id: t.id, name: t.name, publisher: t.publisher, at_ms, outside: false })
            .collect();
        // Apps whose install Sift recorded and that were uninstalled some other way.
        for r in tracking::records(&conn)? {
            for t in r.apps {
                if !list.iter().any(|a| a.id == t.id) && !apps::still_installed(&t.id) {
                    list.push(UninstalledApp { id: t.id, name: t.name, publisher: t.publisher, at_ms: r.at_ms, outside: true });
                }
            }
        }
        list.truncate(50);
        Ok(list)
    })
    .await
}

/// Note what's on the PC before an install (install tracking, `leftovers/tracking.rs`).
#[tauri::command]
pub async fn start_tracking(state: State<'_, AppState>) -> AppResult<()> {
    let keep = state.tracking.clone();
    blocking(move || {
        let snapshot = tracking::take(&leftovers::Places::current());
        tracing::info!(items = snapshot.items.len(), apps = snapshot.apps.len(), "install tracking started");
        if let Ok(mut k) = keep.lock() {
            *k = Some(snapshot);
        }
        Ok(())
    })
    .await
}

/// After the install: compare, and record what it added for the apps that appeared.
#[tauri::command]
pub async fn finish_tracking(state: State<'_, AppState>) -> AppResult<TrackResult> {
    let before = state
        .tracking
        .lock()
        .ok()
        .and_then(|mut k| k.take())
        .ok_or_else(|| AppError::InvalidInput("Start tracking an install first.".into()))?;
    let db_path = state.db_path.clone();
    blocking(move || {
        let after = tracking::take(&leftovers::Places::current());
        tracking::finish(&db::open(&db_path)?, &before, &after)
    })
    .await
}

#[tauri::command]
pub fn cancel_tracking(state: State<'_, AppState>) {
    if let Ok(mut k) = state.tracking.lock() {
        *k = None;
    }
}

/// Apps whose install Sift recorded, for Installed apps.
#[tauri::command]
pub async fn recorded_installs(state: State<'_, AppState>) -> AppResult<Vec<RecordedInstall>> {
    let db_path = state.db_path.clone();
    blocking(move || tracking::recorded(&db::open(&db_path)?)).await
}

/// Look for what an app left behind: one Sift uninstalled, or a listed app whose
/// uninstaller is missing. The results are kept for `remove_leftovers`.
#[tauri::command]
pub async fn find_leftovers(state: State<'_, AppState>, id: String) -> AppResult<LeftoverScan> {
    let db_path = state.db_path.clone();
    let keep = state.leftovers.clone();
    blocking(move || {
        let session = leftovers::search(&db::open(&db_path)?, &id)?;
        let scan = LeftoverScan::from(&session);
        if let Ok(mut k) = keep.lock() {
            *k = Some(session);
        }
        Ok(scan)
    })
    .await
}

/// Remove items from the last leftover search, by id. Files go to the Recycle Bin;
/// registry entries are saved in the change history first.
#[tauri::command]
pub async fn remove_leftovers(
    state: State<'_, AppState>,
    window: WebviewWindow,
    ids: Vec<u32>,
    acknowledge_review: bool,
    restore_point: bool,
) -> AppResult<LeftoverRemoval> {
    ensure_idle(&state)?;
    let session = state
        .leftovers
        .lock()
        .ok()
        .and_then(|s| s.clone())
        .ok_or_else(|| AppError::InvalidInput("Search for leftovers again, then try again.".into()))?;
    let db_path = state.db_path.clone();
    let keep = state.leftovers.clone();
    let busy = state.removal_busy.clone();
    if busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Sift is already removing something. Wait for it to finish.".into()));
    }
    let _guard = BusyGuard(busy);
    #[cfg(windows)]
    {
        let owner = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
        let report = removal::with_sta(move || {
            let conn = db::open(&db_path)?;
            let places = leftovers::Places::current();
            let installed = apps::list();
            leftovers::remove(&conn, &session, &ids, acknowledge_review, restore_point, &removal::RecycleBin { owner }, &places, &installed)
        })??;
        // Ids belong to that search; a new search is needed for anything left.
        if let Ok(mut k) = keep.lock() {
            *k = None;
        }
        Ok(report)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, session, db_path, keep, ids, acknowledge_review, restore_point);
        Err(AppError::InvalidInput("Leftovers can only be removed on Windows.".into()))
    }
}

pub(crate) struct BusyGuard(Arc<AtomicBool>);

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
