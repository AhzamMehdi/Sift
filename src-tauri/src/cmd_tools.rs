//! Commands for the read-only tools: installed apps, startup items, scheduled tasks,
//! services, junk measurement, and analyses over saved scans. Cleaning junk, turning
//! startup apps and tasks on or off, changing how services start and uninstalling apps
//! are in `cmd_removal`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::State;
use tauri::ipc::Channel;

use crate::apps::{self, InstalledApp};
use crate::packages;
use crate::categories::Category;
use crate::commands::{AppState, blocking};
use crate::dupes::{self, Candidate, Verification};
use crate::error::{AppError, AppResult};
use crate::junk::{self, JunkReport};
use crate::model::EntryKind;
use crate::safety::{self, RuleInfo};
use crate::services::{self, ServiceItem};
use crate::startup::{self, StartupItem};
use crate::tasks::{self, ScheduledTask};
use crate::tools::{self, DuplicateCandidates, HitList, Insights, PathResolver};
use crate::db;

#[tauri::command]
pub async fn list_installed_apps(state: State<'_, AppState>) -> AppResult<Vec<InstalledApp>> {
    let db_path = state.db_path.clone();
    let sizes = state.package_sizes.clone();
    blocking(move || {
        let mut list = apps::list();
        // Where a saved scan covers a desktop app's install folder, report its measured size too.
        let conn = db::open(&db_path)?;
        for app in &mut list {
            if app.package_full_name.is_some() {
                continue;
            }
            let Some(loc) = app.install_location.clone() else { continue };
            let p = PathBuf::from(&loc);
            if let Some(scan_id) = tools::scan_covering(&conn, &p)? {
                if let Some(entry) = tools::find_by_path(&conn, scan_id, &p)? {
                    if entry.kind == EntryKind::Directory {
                        app.measured_size = Some(entry.size);
                        app.measured_entry_id = Some(entry.id);
                        app.measured_scan_id = Some(scan_id);
                    }
                }
            }
        }
        // Package folders are rarely in a scan (WindowsApps can't be listed without
        // administrator rights), so packages are measured directly.
        packages::measure(&mut list, &sizes);
        Ok(list)
    })
    .await
}

#[tauri::command]
pub async fn list_startup_items() -> AppResult<Vec<StartupItem>> {
    blocking(|| Ok(startup::list())).await
}

#[tauri::command]
pub async fn list_scheduled_tasks() -> AppResult<Vec<ScheduledTask>> {
    blocking(tasks::list).await
}

#[tauri::command]
pub async fn list_services() -> AppResult<Vec<ServiceItem>> {
    blocking(services::list).await
}

#[tauri::command]
pub fn get_junk_report(state: State<'_, AppState>) -> AppResult<Option<JunkReport>> {
    Ok(state.junk.lock().map_err(|_| AppError::Internal("lock poisoned".into()))?.clone())
}

#[tauri::command]
pub async fn measure_junk(state: State<'_, AppState>) -> AppResult<JunkReport> {
    if state.junk_busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Junk is already being measured.".into()));
    }
    let result = blocking(|| Ok(junk::measure())).await;
    state.junk_busy.store(false, Ordering::SeqCst);
    let report = result?;
    if let Ok(mut j) = state.junk.lock() {
        *j = Some(report.clone());
    }
    Ok(report)
}

#[tauri::command]
pub async fn find_large_files(
    state: State<'_, AppState>,
    scan_id: i64,
    min_size: u64,
    category: Option<Category>,
    limit: u64,
    include_protected: bool,
) -> AppResult<HitList> {
    let db_path = state.db_path.clone();
    let limit = limit.clamp(1, 1_000);
    blocking(move || tools::large_files(&db::open(&db_path)?, scan_id, min_size, category, limit, include_protected)).await
}

#[tauri::command]
pub async fn find_duplicates(
    state: State<'_, AppState>,
    scan_id: i64,
    min_size: u64,
    limit: u64,
    include_protected: bool,
) -> AppResult<DuplicateCandidates> {
    let db_path = state.db_path.clone();
    let limit = limit.clamp(1, 500);
    blocking(move || tools::duplicate_candidates(&db::open(&db_path)?, scan_id, min_size, limit, include_protected)).await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Compare the contents of same-size candidate files byte for byte. Reads files; changes nothing.
#[tauri::command]
pub async fn verify_duplicates(
    state: State<'_, AppState>,
    scan_id: i64,
    entry_ids: Vec<i64>,
    on_progress: Channel<VerifyProgress>,
) -> AppResult<Verification> {
    if entry_ids.len() < 2 || entry_ids.len() > 200 {
        return Err(AppError::InvalidInput("Choose between 2 and 200 files to compare.".into()));
    }
    if state.verify_busy.swap(true, Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Another comparison is still running.".into()));
    }
    state.verify_cancel.store(false, Ordering::SeqCst);
    let db_path = state.db_path.clone();
    let cancel = state.verify_cancel.clone();
    let result = blocking(move || {
        let conn = db::open(&db_path)?;
        let (first, last) = tools::scan_range(&conn, scan_id)?;
        if crate::phone::is_phone_path(&db::get_scan(&conn, scan_id)?.root_path) {
            return Err(AppError::InvalidInput("Sift can't compare the contents of files on a phone. Copy them to this PC first.".into()));
        }
        let mut resolver = PathResolver::new(&conn);
        let mut cands = Vec::new();
        for id in entry_ids {
            if id < first || id > last {
                return Err(AppError::InvalidInput(format!("Entry {id} is not part of scan {scan_id}.")));
            }
            let e = db::get_entry(&conn, id)?;
            if e.kind != EntryKind::File {
                return Err(AppError::InvalidInput(format!("{} is not a file.", e.name)));
            }
            cands.push(Candidate { entry_id: id, path: resolver.path(id)?, size: e.full_size(), attributes: e.attributes });
        }
        let mut last_sent = std::time::Instant::now();
        Ok(dupes::verify(cands, &cancel, |done, total| {
            if last_sent.elapsed().as_millis() >= 100 || done >= total {
                last_sent = std::time::Instant::now();
                let _ = on_progress.send(VerifyProgress { bytes_done: done, bytes_total: total });
            }
        }))
    })
    .await;
    state.verify_busy.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
pub fn cancel_duplicate_verification(state: State<'_, AppState>) {
    state.verify_cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub async fn find_empty_folders(state: State<'_, AppState>, scan_id: i64, limit: u64, include_protected: bool) -> AppResult<HitList> {
    let db_path = state.db_path.clone();
    let limit = limit.clamp(1, 5_000);
    blocking(move || tools::empty_folders(&db::open(&db_path)?, scan_id, limit, include_protected)).await
}

#[tauri::command]
pub async fn get_insights(state: State<'_, AppState>, scan_id: i64) -> AppResult<Insights> {
    let db_path = state.db_path.clone();
    blocking(move || tools::insights(&db::open(&db_path)?, scan_id)).await
}

#[tauri::command]
pub fn list_safety_rules() -> Vec<RuleInfo> {
    safety::rules()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Located {
    pub scan_id: i64,
    pub entry_id: i64,
}

/// Find a path in the newest saved scan that covers it (used by "Open in Disk Analyzer").
#[tauri::command]
pub async fn locate_path(state: State<'_, AppState>, path: String) -> AppResult<Option<Located>> {
    let db_path = state.db_path.clone();
    blocking(move || {
        let conn = db::open(&db_path)?;
        let p = PathBuf::from(&path);
        let Some(scan_id) = tools::scan_covering(&conn, &p)? else { return Ok(None) };
        Ok(tools::find_by_path(&conn, scan_id, &p)?.map(|e| Located { scan_id, entry_id: e.id }))
    })
    .await
}
