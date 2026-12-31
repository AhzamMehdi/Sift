//! Commands for the PC Setup tab: updates and drivers from Windows Update (`wu`), the
//! drivers on this PC (`drivers`), apps through winget (`winget`) and apps that came with
//! the PC (`bloat`).
//!
//! Each command changes one thing, named by an id its module checks again. The UI runs them
//! one after another, so every item gets a result of its own and the user can stop between
//! two. Tweaks, junk cleaning and the restore point in PC Setup use the same commands as
//! their own tabs.
//!
//! Checking and installing go online, through Windows Update and winget. Nothing here runs
//! unless the user asks, or has turned on checking when Sift opens.

use std::sync::atomic::Ordering;

use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use crate::bloat::{self, BloatItem};
use crate::cmd_removal::{busy_guard, tool_guard};
use crate::commands::{AppState, blocking};
use crate::db;
use crate::drivers::{self, DriverBackup, DriverList};
use crate::error::{AppError, AppResult};
use crate::jobs::JobProgress;
use crate::uninstall;
use crate::winget::{self, AppsReport};
use crate::wu::{self, StepReport, UpdateItem};

/// What Windows Update has for this PC, drivers included.
#[tauri::command]
pub async fn check_updates() -> AppResult<Vec<UpdateItem>> {
    blocking(wu::available).await
}

/// Download and install one update or driver.
#[tauri::command]
pub async fn install_windows_update(state: State<'_, AppState>, id: String, on_progress: Channel<JobProgress>) -> AppResult<StepReport> {
    let _guard = tool_guard(&state)?;
    let cancel = state.update_cancel.clone();
    cancel.store(false, Ordering::SeqCst);
    blocking(move || {
        wu::install(&id, &cancel, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

/// Stop an update that is still downloading. One that is installing is left to finish.
#[tauri::command]
pub fn cancel_windows_update(state: State<'_, AppState>) {
    state.update_cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub async fn list_drivers() -> AppResult<DriverList> {
    blocking(drivers::list).await
}

/// Copy the drivers added to Windows into a new folder in Documents.
#[tauri::command]
pub async fn backup_drivers(app: AppHandle, state: State<'_, AppState>, on_progress: Channel<JobProgress>) -> AppResult<DriverBackup> {
    let _guard = tool_guard(&state)?;
    let documents = app.path().document_dir().map_err(|e| AppError::Internal(format!("Windows didn't say where Documents is ({e}).")))?;
    blocking(move || {
        drivers::backup(&documents, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

/// The apps PC Setup offers, which are installed, and which installed apps have an update.
#[tauri::command]
pub async fn check_apps() -> AppResult<AppsReport> {
    blocking(winget::check).await
}

#[tauri::command]
pub async fn install_app(state: State<'_, AppState>, id: String, on_progress: Channel<JobProgress>) -> AppResult<StepReport> {
    let _guard = tool_guard(&state)?;
    blocking(move || {
        winget::install(&id, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

#[tauri::command]
pub async fn update_app(state: State<'_, AppState>, id: String, on_progress: Channel<JobProgress>) -> AppResult<StepReport> {
    let _guard = tool_guard(&state)?;
    blocking(move || {
        winget::update(&id, &mut |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
}

/// Apps that came with Windows or the PC and are on the list of ones many people don't use.
#[tauri::command]
pub async fn list_bloat(state: State<'_, AppState>) -> AppResult<Vec<BloatItem>> {
    let sizes = state.package_sizes.clone();
    blocking(move || Ok(bloat::list(&sizes))).await
}

/// Remove one of them for the current account. Written to the removal history either way.
#[tauri::command]
pub async fn remove_bloat(state: State<'_, AppState>, id: String) -> AppResult<()> {
    let _guard = busy_guard(&state)?;
    let sizes = state.package_sizes.clone();
    let db_path = state.db_path.clone();
    blocking(move || {
        let (app, said) = bloat::remove(&id, &sizes)?;
        let detail = said.as_ref().err().map(String::as_str);
        if let Err(e) = db::open(&db_path).and_then(|conn| uninstall::log(&conn, &app, said.is_ok(), detail)) {
            tracing::warn!(error = %e, "could not write the removal log");
        }
        said.map_err(AppError::InvalidInput)
    })
    .await
}
