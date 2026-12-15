//! Commands for window chrome, shell integration and app housekeeping.
//! None of these modify the user's files.

use serde::Serialize;
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::commands::{AppState, blocking};
use crate::error::{AppError, AppResult};
use crate::shell::{self, IconRequest, TypeName};
use crate::db;

#[tauri::command]
pub async fn get_icons(requests: Vec<IconRequest>) -> AppResult<Vec<Option<String>>> {
    if requests.len() > 512 {
        return Err(AppError::InvalidInput("Too many icons requested at once.".into()));
    }
    blocking(move || shell::icons(requests)).await
}

#[tauri::command]
pub async fn get_type_names(extensions: Vec<String>) -> AppResult<Vec<TypeName>> {
    let exts: Vec<String> = extensions
        .into_iter()
        .take(512)
        .map(|e| e.trim_start_matches('.').to_lowercase())
        .filter(|e| e.len() <= 16 && e.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-'))
        .collect();
    blocking(move || shell::type_names(exts)).await
}

fn entry_path(state: &AppState, entry_id: i64) -> AppResult<String> {
    let conn = db::open(&state.db_path)?;
    Ok(db::path_from_crumbs(&db::ancestors(&conn, entry_id)?).to_string_lossy().into_owned())
}

/// Show an item in File Explorer. `path` must be an absolute, existing path.
#[tauri::command]
pub async fn reveal_path(path: String) -> AppResult<()> {
    blocking(move || shell::reveal(&path)).await
}

/// Open a folder in File Explorer (the folder itself, not selected in its parent).
#[tauri::command]
pub async fn open_folder(path: String) -> AppResult<()> {
    blocking(move || shell::open_folder(&path)).await
}

#[tauri::command]
pub async fn reveal_entry(state: State<'_, AppState>, entry_id: i64) -> AppResult<()> {
    let path = entry_path(&state, entry_id)?;
    blocking(move || shell::reveal(&path)).await
}

/// Open the Windows Properties dialog for a path.
#[tauri::command]
pub async fn show_properties(path: String) -> AppResult<()> {
    blocking(move || shell::properties(&path)).await
}

#[tauri::command]
pub async fn show_entry_properties(state: State<'_, AppState>, entry_id: i64) -> AppResult<()> {
    let path = entry_path(&state, entry_id)?;
    blocking(move || shell::properties(&path)).await
}

/// Follow the system theme ("system") or force "light" / "dark" for the title bar and page.
#[tauri::command]
pub fn set_window_theme(window: WebviewWindow, theme: String) -> AppResult<()> {
    let t = match theme.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        "system" => None,
        other => return Err(AppError::InvalidInput(format!("Unknown theme: {other}"))),
    };
    window.set_theme(t).map_err(|e| AppError::Internal(e.to_string()))
}

/// Called by the UI after its first paint, so the window never flashes unstyled.
#[tauri::command]
pub fn app_ready(window: WebviewWindow) -> AppResult<()> {
    crate::tray::ui_ready(window.app_handle());
    window.show().map_err(|e| AppError::Internal(e.to_string()))?;
    let _ = window.set_focus();
    Ok(())
}

/// File > Exit.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Relaunch elevated. Returns false if the user declined the UAC prompt.
#[tauri::command]
pub async fn restart_as_admin(app: AppHandle, state: State<'_, AppState>) -> AppResult<bool> {
    if state.scan_running() {
        return Err(AppError::ScanInProgress);
    }
    let started = blocking(shell::restart_elevated).await?;
    if started {
        app.exit(0);
    }
    Ok(started)
}

/// Delete all saved scan results (Sift's own data; the user's files are untouched).
#[tauri::command]
pub async fn clear_scan_history(state: State<'_, AppState>) -> AppResult<u64> {
    if state.scan_running() {
        return Err(AppError::ScanInProgress);
    }
    if state.removal_busy.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(AppError::InvalidInput("Wait for the removal to finish.".into()));
    }
    let db_path = state.db_path.clone();
    blocking(move || {
        let conn = db::open(&db_path)?;
        let before = db_size(&db_path);
        conn.execute("DELETE FROM entries", [])?;
        conn.execute("DELETE FROM scans WHERE status != 'running'", [])?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        tracing::info!("scan history cleared");
        Ok(before.saturating_sub(db_size(&db_path)))
    })
    .await
}

fn db_size(path: &std::path::Path) -> u64 {
    let wal = path.with_extension("sqlite-wal");
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) + std::fs::metadata(wal).map(|m| m.len()).unwrap_or(0)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemDetails {
    pub version: String,
    pub elevated: bool,
    pub os_name: String,
    pub os_build: String,
    pub computer_name: String,
    pub webview_version: String,
    pub database_path: String,
    pub database_bytes: u64,
    pub log_dir: Option<String>,
}

#[tauri::command]
pub async fn get_system_details(state: State<'_, AppState>) -> AppResult<SystemDetails> {
    let db_path = state.db_path.clone();
    let log_dir = state.log_dir.clone();
    let elevated = state.elevated;
    blocking(move || {
        let (os_name, os_build) = os_version();
        Ok(SystemDetails {
            version: env!("CARGO_PKG_VERSION").to_string(),
            elevated,
            os_name,
            os_build,
            computer_name: std::env::var("COMPUTERNAME").unwrap_or_default(),
            webview_version: tauri::webview_version().unwrap_or_default(),
            database_bytes: db_size(&db_path),
            database_path: db_path.to_string_lossy().into_owned(),
            log_dir: log_dir.map(|d| d.to_string_lossy().into_owned()),
        })
    })
    .await
}

#[cfg(windows)]
fn os_version() -> (String, String) {
    use crate::winreg::{Hive, Key, View};
    let Some(k) = Key::open(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", View::Native) else {
        return ("Windows".into(), String::new());
    };
    let build: u32 = k.string("CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
    let mut name = k.string("ProductName").unwrap_or_else(|| "Windows".into());
    // ProductName still says "Windows 10" on Windows 11.
    if build >= 22_000 {
        name = name.replace("Windows 10", "Windows 11");
    }
    if let Some(v) = k.string("DisplayVersion") {
        name = format!("{name} {v}");
    }
    let ubr = k.dword("UBR").map(|u| format!(".{u}")).unwrap_or_default();
    (name, format!("{build}{ubr}"))
}

#[cfg(not(windows))]
fn os_version() -> (String, String) {
    (std::env::consts::OS.into(), String::new())
}

/// Bring the main window to the front, restoring it if minimized.
pub fn bring_to_front(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The folder Sift was started with from File Explorer's "Scan with Sift", once.
#[tauri::command]
pub fn take_launch_scan(state: State<'_, crate::launch::LaunchScan>) -> Option<String> {
    state.0.lock().ok()?.take()
}

/// Show the window if the UI never signals readiness (e.g. a script error).
pub fn show_window_fallback(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        if let Some(w) = app.get_webview_window("main") {
            if !w.is_visible().unwrap_or(true) {
                tracing::warn!("UI did not report ready; showing the window anyway");
                let _ = w.show();
            }
        }
    });
}

/// The Windows accent palette (Light3, Light2, Light1, Base, Dark1, Dark2, Dark3) as hex
/// colours, or None when Windows does not expose one.
#[tauri::command]
pub fn get_accent_palette() -> Option<Vec<String>> {
    #[cfg(windows)]
    {
        use crate::winreg::{Hive, Key, View};
        let key = Key::open(Hive::CurrentUser, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", View::Native)?;
        let data = key.binary("AccentPalette")?;
        if data.len() < 28 {
            return None;
        }
        Some(data.chunks_exact(4).take(7).map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect())
    }
    #[cfg(not(windows))]
    {
        None
    }
}
