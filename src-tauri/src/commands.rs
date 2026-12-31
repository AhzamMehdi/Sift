//! Tauri command layer. Commands are thin: validate input, delegate to `db` / `scan` /
//! `platform`, and move blocking work off the async runtime. No command executes shell
//! commands. The only commands that change anything (files, a startup app's enabled
//! state, or starting an app's uninstaller) are in `cmd_removal` and `cmd_setup`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::State;
use tauri::ipc::Channel;

use crate::categories::Category;
use crate::db::{self, KindFilter, SortKey};
use crate::error::{AppError, AppResult};
use crate::model::*;
use crate::{platform, scan};

pub struct ActiveScan {
    pub scan_id: i64,
    pub cancel: Arc<AtomicBool>,
    pub latest: Arc<Mutex<Option<ScanProgress>>>,
}

pub struct AppState {
    pub db_path: PathBuf,
    pub log_dir: Option<PathBuf>,
    pub elevated: bool,
    pub active: Arc<Mutex<Option<ActiveScan>>>,
    /// Last junk measurement, shared by the Drives and Junk Cleaner tabs.
    pub junk: Mutex<Option<crate::junk::JunkReport>>,
    pub junk_busy: AtomicBool,
    pub verify_busy: AtomicBool,
    pub verify_cancel: Arc<AtomicBool>,
    /// Set while `cmd_removal::remove_entries` or `clean_junk` runs; scans wait for it.
    pub removal_busy: Arc<AtomicBool>,
    pub clean_cancel: Arc<AtomicBool>,
    /// Set while a Windows tool runs (`jobs`). Separate from `removal_busy`: these can take
    /// half an hour, and scans and cleaning don't have to wait for them.
    pub tool_busy: Arc<AtomicBool>,
    /// Set to stop a Windows Update download (`wu::install`).
    pub update_cancel: Arc<AtomicBool>,
    /// Ids of apps whose uninstall is being watched (`uninstall::watch`).
    pub uninstall_watch: Arc<Mutex<std::collections::HashSet<String>>>,
    /// Size of each package's files, by package full name (`packages::measure`).
    pub package_sizes: Arc<Mutex<std::collections::HashMap<String, u64>>>,
    /// The last leftover search, which `remove_leftovers` acts on by item id.
    pub leftovers: Arc<Mutex<Option<crate::leftovers::Session>>>,
    /// What was on the PC when install tracking started.
    pub tracking: Arc<Mutex<Option<crate::leftovers::tracking::Snapshot>>>,
}

impl AppState {
    pub fn new(db_path: PathBuf, log_dir: Option<PathBuf>, elevated: bool) -> Self {
        AppState {
            db_path,
            log_dir,
            elevated,
            active: Arc::new(Mutex::new(None)),
            junk: Mutex::new(None),
            junk_busy: AtomicBool::new(false),
            verify_busy: AtomicBool::new(false),
            verify_cancel: Arc::new(AtomicBool::new(false)),
            removal_busy: Arc::new(AtomicBool::new(false)),
            clean_cancel: Arc::new(AtomicBool::new(false)),
            tool_busy: Arc::new(AtomicBool::new(false)),
            update_cancel: Arc::new(AtomicBool::new(false)),
            uninstall_watch: Arc::new(Mutex::new(std::collections::HashSet::new())),
            package_sizes: Arc::new(Mutex::new(std::collections::HashMap::new())),
            leftovers: Arc::new(Mutex::new(None)),
            tracking: Arc::new(Mutex::new(None)),
        }
    }

    pub fn scan_running(&self) -> bool {
        self.active.lock().map(|a| a.is_some()).unwrap_or(true)
    }
}

pub(crate) async fn blocking<T, F>(f: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Internal(format!("background task failed: {e}")))?
}

#[tauri::command]
pub fn get_system_info(state: State<'_, AppState>) -> SystemInfo {
    SystemInfo {
        elevated: state.elevated,
        database_path: state.db_path.to_string_lossy().into_owned(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        vorp: cfg!(feature = "vorp"),
    }
}

#[tauri::command]
pub async fn list_drives() -> AppResult<Vec<DriveInfo>> {
    blocking(|| Ok(platform::list_drives())).await
}

/// Phones, tablets and cameras. Separate from `list_drives`, because a phone can take
/// seconds to answer.
#[tauri::command]
pub async fn list_phones() -> AppResult<Vec<DriveInfo>> {
    blocking(|| Ok(crate::phone::list())).await
}

#[tauri::command]
pub async fn list_scans(state: State<'_, AppState>) -> AppResult<Vec<ScanSummary>> {
    let db_path = state.db_path.clone();
    blocking(move || db::list_scans(&db::open(&db_path)?)).await
}

#[tauri::command]
pub async fn get_scan(state: State<'_, AppState>, scan_id: i64) -> AppResult<ScanSummary> {
    let db_path = state.db_path.clone();
    blocking(move || db::get_scan(&db::open(&db_path)?, scan_id)).await
}

/// Start scanning `path` (a drive root or a folder). Progress and the final summary are
/// streamed through `on_event`. Returns the new scan id immediately.
#[tauri::command]
pub async fn start_scan(
    state: State<'_, AppState>,
    path: String,
    threads: Option<u32>,
    on_event: Channel<ScanEvent>,
) -> AppResult<i64> {
    if state.removal_busy.load(Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Wait for the removal to finish, then scan.".into()));
    }
    let root = blocking(move || scan::normalize_root(&path)).await?;

    let cancel = Arc::new(AtomicBool::new(false));
    let latest: Arc<Mutex<Option<ScanProgress>>> = Arc::new(Mutex::new(None));
    let prepared = {
        let mut active = state.active.lock().map_err(|_| AppError::Internal("state lock poisoned".into()))?;
        if active.is_some() {
            return Err(AppError::ScanInProgress);
        }
        let prepared = scan::prepare(&state.db_path, root, state.elevated)?;
        *active = Some(ActiveScan { scan_id: prepared.scan_id, cancel: cancel.clone(), latest: latest.clone() });
        prepared
    };
    let scan_id = prepared.scan_id;

    let db_path = state.db_path.clone();
    let active = state.active.clone();
    std::thread::Builder::new()
        .name(format!("sift-scan-job-{scan_id}"))
        .spawn(move || {
            let progress_channel = on_event.clone();
            let latest_for_cb = latest.clone();
            let mut opts = scan::RunOptions::default();
            if let Some(t) = threads {
                opts.threads = t.clamp(1, 16) as usize;
            }
            let result = scan::run(&db_path, prepared, cancel, opts, move |p| {
                if let Ok(mut l) = latest_for_cb.lock() {
                    *l = Some(p.clone());
                }
                let _ = progress_channel.send(ScanEvent::Progress(p));
            });
            let summary = match result {
                Ok(s) => s,
                Err(e) => {
                    tracing::error!(scan_id, error = %e, "scan job failed");
                    db::open(&db_path)
                        .and_then(|c| {
                            c.execute(
                                "UPDATE scans SET status = 'failed', finished_at = ?2, message = ?3 WHERE id = ?1",
                                rusqlite::params![scan_id, db::now_ms(), e.to_string()],
                            )?;
                            db::get_scan(&c, scan_id)
                        })
                        .unwrap_or(ScanSummary {
                            id: scan_id,
                            root_path: String::new(),
                            root_entry_id: None,
                            status: ScanStatus::Failed,
                            started_at_ms: 0,
                            finished_at_ms: Some(db::now_ms()),
                            file_count: 0,
                            dir_count: 0,
                            total_size: 0,
                            error_count: 0,
                            elevated: false,
                            message: Some(e.to_string()),
                        })
                }
            };
            if let Ok(mut a) = active.lock() {
                if a.as_ref().is_some_and(|s| s.scan_id == scan_id) {
                    *a = None;
                }
            }
            let _ = on_event.send(ScanEvent::Finished(summary));
        })
        .map_err(|e| AppError::Internal(format!("cannot start scan thread: {e}")))?;

    Ok(scan_id)
}

#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>, scan_id: i64) -> AppResult<bool> {
    let active = state.active.lock().map_err(|_| AppError::Internal("state lock poisoned".into()))?;
    match active.as_ref() {
        Some(a) if a.scan_id == scan_id => {
            a.cancel.store(true, Ordering::Relaxed);
            tracing::info!(scan_id, "scan cancellation requested");
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Latest progress of the running scan, if any (lets the UI recover after a reload).
#[tauri::command]
pub fn get_active_scan(state: State<'_, AppState>) -> AppResult<Option<ScanProgress>> {
    let active = state.active.lock().map_err(|_| AppError::Internal("state lock poisoned".into()))?;
    Ok(active.as_ref().and_then(|a| a.latest.lock().ok().and_then(|l| l.clone())))
}

#[tauri::command]
pub async fn get_tree(
    state: State<'_, AppState>,
    entry_id: i64,
    depth: u32,
    top_limit: u64,
    nested_limit: u64,
) -> AppResult<TreeNode> {
    let db_path = state.db_path.clone();
    let depth = depth.clamp(1, 2);
    let top_limit = top_limit.clamp(1, 1_000);
    let nested_limit = nested_limit.clamp(1, 200);
    blocking(move || db::tree(&db::open(&db_path)?, entry_id, depth, top_limit, nested_limit)).await
}

#[tauri::command]
pub async fn get_children(
    state: State<'_, AppState>,
    parent_id: i64,
    sort: SortKey,
    descending: bool,
    offset: u64,
    limit: u64,
) -> AppResult<ChildrenPage> {
    let db_path = state.db_path.clone();
    let limit = limit.clamp(1, 1_000);
    blocking(move || db::children_page(&db::open(&db_path)?, parent_id, sort, descending, offset, limit)).await
}

#[tauri::command]
pub async fn get_entry_details(state: State<'_, AppState>, entry_id: i64) -> AppResult<EntryDetails> {
    let db_path = state.db_path.clone();
    blocking(move || {
        let conn = db::open(&db_path)?;
        let entry = db::get_entry(&conn, entry_id)?;
        let ancestors = db::ancestors(&conn, entry_id)?;
        let path = db::path_from_crumbs(&ancestors);
        let parent_path = (ancestors.len() > 1).then(|| db::path_from_crumbs(&ancestors[..ancestors.len() - 1]));
        let live = live_info(&path, &entry);
        let other_names = db::other_names(&conn, &entry, 20)?;
        let entry = entry.with_path(&path);
        Ok(EntryDetails {
            entry,
            path: path.to_string_lossy().into_owned(),
            parent_path: parent_path.map(|p| p.to_string_lossy().into_owned()),
            ancestors,
            live,
            other_names,
        })
    })
    .await
}

/// Re-read metadata for one path. Read-only; never follows the entry if it is a link.
fn live_info(path: &Path, entry: &EntryDto) -> LiveInfo {
    if crate::phone::is_phone_path(&path.to_string_lossy()) {
        // Too slow to ask the phone on every click; removal checks it properly.
        return LiveInfo { exists: true, size: None, allocated_size: None, modified_ms: entry.modified_ms, changed_since_scan: false };
    }
    match std::fs::symlink_metadata(path) {
        Err(_) => LiveInfo { exists: false, size: None, allocated_size: None, modified_ms: None, changed_since_scan: true },
        Ok(md) => {
            #[cfg(windows)]
            let modified_ms = {
                use std::os::windows::fs::MetadataExt;
                filetime_to_unix_ms(md.last_write_time())
            };
            #[cfg(not(windows))]
            let modified_ms = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64);
            let is_file = entry.kind == EntryKind::File && md.is_file();
            let size = is_file.then(|| md.len());
            let allocated_size = if is_file { platform::allocated_size(path) } else { None };
            let changed_since_scan = match entry.kind {
                EntryKind::File => size != Some(entry.full_size()) || modified_ms != entry.modified_ms,
                _ => modified_ms != entry.modified_ms,
            };
            LiveInfo { exists: true, size, allocated_size, modified_ms, changed_since_scan }
        }
    }
}

#[tauri::command]
pub async fn search_entries(
    state: State<'_, AppState>,
    scan_id: i64,
    query: String,
    kind: KindFilter,
    category: Option<Category>,
    limit: u64,
) -> AppResult<SearchResult> {
    if query.chars().count() > 256 {
        return Err(AppError::InvalidInput("Search query is too long.".into()));
    }
    if query.trim().is_empty() && category.is_none() {
        return Ok(SearchResult { hits: vec![], truncated: false });
    }
    let db_path = state.db_path.clone();
    let limit = limit.clamp(1, 500);
    blocking(move || db::search(&db::open(&db_path)?, scan_id, &query, kind, category, limit)).await
}
