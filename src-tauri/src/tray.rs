//! Sift in the notification area: the tray icon, its right-click menu, the quick panel a
//! left-click opens, and keeping Sift running there when its window is closed.
//!
//! Actions that need the app's state (starting a scan, switching tabs) go to the main window
//! as a `tray-action` event and run there, exactly as the same commands in the window do.
//! The window stays loaded while hidden, so a scan started from the tray runs without
//! opening it.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Rect, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent};

use crate::commands::AppState;
use crate::error::{AppError, AppResult};
use crate::model::{DriveInfo, DriveType};

const TRAY_ID: &str = "sift";
/// Label of the quick panel's window (src/tray/TrayPanel.tsx).
pub const PANEL: &str = "tray";
const MAIN: &str = "main";
const ACTION_EVENT: &str = "tray-action";
const CLOSE_EVENT: &str = "close-requested";
const SETTINGS_EVENT: &str = "tray-settings";
const PANEL_SHOWN: &str = "tray-panel-shown";
const PANEL_HIDDEN: &str = "tray-panel-hidden";
/// Quick panel size in logical pixels. The height follows its content once it has loaded.
const PANEL_WIDTH: f64 = 360.0;
const PANEL_HEIGHT: f64 = 440.0;
const PANEL_MARGIN: f64 = 12.0;

/// The window's pages, in its order (src/lib/store.ts TABS), with menu mnemonics.
const TABS: [(&str, &str); 12] = [
    ("drives", "&Drives"),
    ("analyzer", "Disk &Analyzer"),
    ("large", "&Large Files"),
    ("duplicates", "D&uplicates"),
    ("empty", "&Empty Folders"),
    ("insights", "I&nsights"),
    ("junk", "&Junk Cleaner"),
    ("apps", "&Installed Apps"),
    ("startup", "&Startup"),
    ("tweaks", "&Tweaks"),
    ("system", "S&ystem"),
    ("setup", "PC Set&up"),
];

/// What the window's close button does (Tools > Options).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseAction {
    /// Ask, until the user picks one of the others (the default).
    Ask,
    /// Hide the window; Sift keeps running in the notification area.
    Tray,
    /// Quit Sift.
    Exit,
}

impl CloseAction {
    fn to_u8(self) -> u8 {
        match self {
            CloseAction::Ask => 0,
            CloseAction::Tray => 1,
            CloseAction::Exit => 2,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => CloseAction::Tray,
            2 => CloseAction::Exit,
            _ => CloseAction::Ask,
        }
    }
}

/// Something to do in the main window, from the tray menu or the quick panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TrayAction {
    Open,
    Tab { tab: String },
    Scan { root: String },
    ScanAll,
    ScanFolder,
    StopScan,
}

impl TrayAction {
    /// Scans run in the background; everything else needs the window.
    fn shows_window(&self) -> bool {
        !matches!(self, TrayAction::Scan { .. } | TrayAction::ScanAll | TrayAction::StopScan)
    }
}

/// Managed from the start (before the setup hook), because window events can arrive first.
#[derive(Default)]
pub struct TrayState {
    close: AtomicU8,
    decimal: AtomicBool,
    /// The main window's UI has loaded, so it can ask what closing should do.
    ui_ready: AtomicBool,
    drives: Mutex<Vec<DriveInfo>>,
    drives_read: Mutex<Option<Instant>>,
    panel: Mutex<Panel>,
}

#[derive(Default)]
struct Panel {
    /// The tray icon's rectangle at the last click: the panel opens next to it.
    anchor: Option<Rect>,
    /// Content height in logical pixels, reported by the panel.
    height: Option<f64>,
    creating: bool,
    loaded: bool,
    open_when_loaded: bool,
    hidden_at: Option<Instant>,
    double_click_at: Option<Instant>,
}

fn tray_state(app: &AppHandle) -> &TrayState {
    app.state::<TrayState>().inner()
}

fn panel_lock(app: &AppHandle) -> std::sync::MutexGuard<'_, Panel> {
    tray_state(app).panel.lock().unwrap_or_else(|p| p.into_inner())
}

/// Create the tray icon. Called from the setup hook.
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let icon = TrayIconBuilder::with_id(TRAY_ID)
        .icon(tauri::include_image!("icons/32x32.png"))
        .tooltip("Sift")
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(on_tray_event)
        .build(app)?;
    // Sift opens the menu itself (`open_menu`).
    icon.with_inner_tray_icon(|i| i.set_show_menu_on_right_click(false))?;
    spawn_watcher(app.clone());
    Ok(())
}

// ---------------------------------------------------------------- the close button

/// The main window's close button and the quick panel's focus.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let app = window.app_handle();
    match (window.label(), event) {
        (MAIN, WindowEvent::CloseRequested { api, .. }) => {
            let state = tray_state(app);
            match CloseAction::from_u8(state.close.load(Ordering::Relaxed)) {
                CloseAction::Tray => {
                    api.prevent_close();
                    hide_main(app);
                }
                CloseAction::Ask if state.ui_ready.load(Ordering::Relaxed) => {
                    api.prevent_close();
                    let _ = app.emit_to(MAIN, CLOSE_EVENT, ());
                }
                // Exit, or the UI never loaded and cannot ask.
                _ => {
                    api.prevent_close();
                    crate::closing::quit(app);
                }
            }
        }
        (PANEL, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            hide_panel(app);
        }
        (PANEL, WindowEvent::Focused(false)) => hide_panel(app),
        (PANEL, WindowEvent::Destroyed) => {
            let mut p = panel_lock(app);
            p.loaded = false;
            p.creating = false;
        }
        _ => {}
    }
}

/// The main window's UI has loaded (from `app_ready`).
pub fn ui_ready(app: &AppHandle) {
    tray_state(app).ui_ready.store(true, Ordering::Relaxed);
}

fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.hide();
    }
    tracing::info!("window hidden; Sift keeps running in the notification area");
    create_panel(app);
}

// ---------------------------------------------------------------- the right-click menu

/// Drives worth listing: local ones with a size.
fn listed(d: &DriveInfo) -> bool {
    d.available && d.total_bytes.is_some() && matches!(d.drive_type, DriveType::Fixed | DriveType::Removable)
}

/// Built just before the menu opens, so it is always current.
fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let tray = tray_state(app);
    let decimal = tray.decimal.load(Ordering::Relaxed);
    let close_to_tray = CloseAction::from_u8(tray.close.load(Ordering::Relaxed)) == CloseAction::Tray;
    let drives: Vec<DriveInfo> = tray.drives.lock().map(|d| d.iter().filter(|d| listed(d)).cloned().collect()).unwrap_or_default();
    let shared = app.state::<AppState>();
    let scanning = shared.scan_running();
    let scan = scan_text(&shared, decimal);
    let junk = junk_bytes(&shared);

    let item = |id: &str, text: &str, enabled: bool| MenuItem::with_id(app, id, text, enabled, None::<&str>);
    let menu = Menu::new(app)?;
    menu.append(&item("open", "&Open Sift", true)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    for d in &drives {
        let text = format!("{}: {} free of {}", drive_label(d), bytes(d.free_bytes.unwrap_or(0), decimal), bytes(d.total_bytes.unwrap_or(0), decimal));
        menu.append(&item(&format!("info:{}", d.letter), &escape(&text), false)?)?;
    }
    if let Some(text) = &scan {
        menu.append(&item("info:scan", &escape(text), false)?)?;
        menu.append(&item("stop", "S&top scan", true)?)?;
    }
    if !drives.is_empty() || scan.is_some() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }

    let scan_menu = Submenu::with_id(app, "scan", "&Scan", !scanning)?;
    for d in &drives {
        scan_menu.append(&item(&format!("scan:{}", d.root), &escape(&drive_label(d)), true)?)?;
    }
    if !drives.is_empty() {
        scan_menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    scan_menu.append(&item("scanFolder", "A &folder…", true)?)?;
    scan_menu.append(&item("scanAll", "&All local drives", true)?)?;
    menu.append(&scan_menu)?;
    let junk_text = match junk {
        Some(b) if b > 0 => format!("Clean &junk files ({})…", bytes(b, decimal)),
        _ => "Clean &junk files…".to_string(),
    };
    menu.append(&item("tab:junk", &junk_text, true)?)?;
    menu.append(&item("tab:startup", "Startup &apps…", true)?)?;
    menu.append(&item("tab:apps", "&Uninstall apps…", true)?)?;
    let go = Submenu::with_id(app, "go", "&Go to", true)?;
    for (id, label) in TABS {
        go.append(&item(&format!("tab:{id}"), label, true)?)?;
    }
    menu.append(&go)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&CheckMenuItem::with_id(app, "closeToTray", "&Keep running here when closed", true, close_to_tray, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&item("quit", "E&xit Sift", true)?)?;
    Ok(menu)
}

/// Right-click: build the menu, then open it at the pointer.
///
/// The tray library can open a menu by itself, but only one it was given beforehand. For
/// icons under "Show hidden icons", Windows sends button down and up together, so replacing
/// the menu on button down destroyed it while it was opening: it came up broken and its
/// items did nothing.
#[cfg(windows)]
fn open_menu(icon: &TrayIcon, at: PhysicalPosition<f64>) -> tauri::Result<()> {
    use tauri::menu::ContextMenu;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SetForegroundWindow, TrackPopupMenu, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_NULL};

    let menu = build_menu(icon.app_handle())?;
    let handle = menu.hpopupmenu()?;
    // The icon keeps the menu alive and receives the choice, which arrives after it closes.
    icon.set_menu(Some(menu))?;
    let owner = icon.with_inner_tray_icon(|i| i.window_handle() as isize)?;
    // SAFETY: the icon's window and the menu it now holds are both live, and this is the
    // thread that made them. In front first, or a click elsewhere wouldn't close the menu;
    // the empty message afterwards is what Microsoft documents for tray menus.
    unsafe {
        SetForegroundWindow(owner as _);
        TrackPopupMenu(handle as _, TPM_BOTTOMALIGN | TPM_LEFTALIGN, at.x as i32, at.y as i32, 0, owner as _, std::ptr::null());
        PostMessageW(owner as _, WM_NULL, 0, 0);
    }
    Ok(())
}

#[cfg(not(windows))]
fn open_menu(icon: &TrayIcon, _at: PhysicalPosition<f64>) -> tauri::Result<()> {
    icon.set_menu(Some(build_menu(icon.app_handle())?))
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();
    match id {
        "open" => dispatch(app, TrayAction::Open),
        "stop" => dispatch(app, TrayAction::StopScan),
        "scanFolder" => dispatch(app, TrayAction::ScanFolder),
        "scanAll" => dispatch(app, TrayAction::ScanAll),
        "closeToTray" => toggle_close_to_tray(app),
        "quit" => {
            tracing::info!("exit from the tray");
            crate::closing::quit(app);
        }
        _ => {
            if let Some(root) = id.strip_prefix("scan:") {
                dispatch(app, TrayAction::Scan { root: root.to_string() });
            } else if let Some(tab) = id.strip_prefix("tab:") {
                dispatch(app, TrayAction::Tab { tab: tab.to_string() });
            }
        }
    }
}

/// Run an action: show the window if it needs it, then let the window's UI do it.
fn dispatch(app: &AppHandle, action: TrayAction) {
    tracing::info!(?action, "tray action");
    if action.shows_window() {
        crate::cmd_system::bring_to_front(app);
    }
    if action != TrayAction::Open {
        if let Err(e) = app.emit_to(MAIN, ACTION_EVENT, &action) {
            tracing::warn!(error = %e, "could not send a tray action to the window");
        }
    }
}

/// The menu's "Keep running here when closed". The window saves it with its other settings.
fn toggle_close_to_tray(app: &AppHandle) {
    let state = tray_state(app);
    let next = match CloseAction::from_u8(state.close.load(Ordering::Relaxed)) {
        CloseAction::Tray => CloseAction::Exit,
        _ => CloseAction::Tray,
    };
    state.close.store(next.to_u8(), Ordering::Relaxed);
    let _ = app.emit_to(MAIN, SETTINGS_EVENT, next);
}

fn on_tray_event(icon: &TrayIcon, event: TrayIconEvent) {
    let app = icon.app_handle();
    match event {
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } => toggle_panel(app, rect),
        TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Up, position, .. } => {
            hide_panel(app);
            if let Err(e) = open_menu(icon, position) {
                tracing::warn!(error = %e, "could not open the tray menu");
            }
        }
        TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => {
            panel_lock(app).double_click_at = Some(Instant::now());
            hide_panel(app);
            crate::cmd_system::bring_to_front(app);
        }
        TrayIconEvent::Enter { .. } => {
            // The pointer is on the icon: a click may follow, so get ready for it.
            let stale = tray_state(app).drives_read.lock().map(|t| t.is_none_or(|t| t.elapsed() > Duration::from_secs(10))).unwrap_or(true);
            if stale {
                let app = app.clone();
                std::thread::spawn(move || refresh_drives(&app));
            }
            create_panel(app);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- tooltip and drive list

/// Keeps the tooltip showing scan progress, and the drive list (for the menu) fresh.
fn spawn_watcher(app: AppHandle) {
    let spawned = std::thread::Builder::new().name("sift-tray".into()).spawn(move || {
        let mut shown = String::new();
        let mut tick: u64 = 0;
        loop {
            if tick % 60 == 0 {
                refresh_drives(&app);
            }
            let tip = tooltip(&app);
            if tip != shown {
                if let Some(icon) = app.tray_by_id(TRAY_ID) {
                    let _ = icon.set_tooltip(Some(&tip));
                }
                shown = tip;
            }
            tick += 1;
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "could not start the tray watcher");
    }
}

fn refresh_drives(app: &AppHandle) {
    let drives = crate::platform::list_drives();
    let state = tray_state(app);
    if let Ok(mut d) = state.drives.lock() {
        *d = drives;
    }
    if let Ok(mut t) = state.drives_read.lock() {
        *t = Some(Instant::now());
    }
}

fn tooltip(app: &AppHandle) -> String {
    let decimal = tray_state(app).decimal.load(Ordering::Relaxed);
    let text = match scan_text(&app.state::<AppState>(), decimal) {
        Some(scan) => format!("Sift\n{scan}"),
        None => "Sift".to_string(),
    };
    // Windows shows at most 127 characters.
    truncate(&text, 120)
}

/// "Scanning C:\: 1,234 files, 5.0 GB" while a scan runs.
fn scan_text(state: &AppState, decimal: bool) -> Option<String> {
    let active = state.active.lock().ok()?;
    let scan = active.as_ref()?;
    let progress = scan.latest.lock().ok().and_then(|l| l.as_ref().map(|p| (p.root_path.clone(), p.files, p.bytes)));
    Some(match progress {
        Some((root, files, size)) => format!("Scanning {root}: {} files, {}", count(files), bytes(size, decimal)),
        None => "Scanning…".to_string(),
    })
}

fn junk_bytes(state: &AppState) -> Option<u64> {
    let junk = state.junk.lock().ok()?;
    Some(junk.as_ref()?.categories.iter().map(|c| c.bytes).sum())
}

// ---------------------------------------------------------------- the quick panel

/// Create the panel's window, hidden, if there is none. It shows itself when asked to open
/// before it has loaded (`tray_panel_ready`).
fn create_panel(app: &AppHandle) {
    {
        let mut p = panel_lock(app);
        if p.creating || app.get_webview_window(PANEL).is_some() {
            return;
        }
        p.creating = true;
        p.loaded = false;
    }
    let app = app.clone();
    // Not on the event loop's thread: creating a webview there deadlocks on Windows.
    std::thread::spawn(move || {
        let built = WebviewWindowBuilder::new(&app, PANEL, WebviewUrl::App("index.html".into()))
            .title("Sift")
            .inner_size(PANEL_WIDTH, PANEL_HEIGHT)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .decorations(false)
            .shadow(true)
            .skip_taskbar(true)
            .always_on_top(true)
            .visible(false)
            // Made while the pointer is over the icon: taking the focus then would close
            // Windows' hidden-icons flyout. `show_panel` focuses it.
            .focused(false)
            .zoom_hotkeys_enabled(false)
            .build();
        match built {
            Ok(w) => round_corners(&w),
            Err(e) => tracing::warn!(error = %e, "could not create the tray panel"),
        }
        panel_lock(&app).creating = false;
    });
}

/// Left-click: open the panel, or close it if it is open.
fn toggle_panel(app: &AppHandle, icon: Rect) {
    let loaded = {
        let mut p = panel_lock(app);
        let recent = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        // The second click of a double-click, or the click that just closed the panel (it
        // lost focus to the taskbar when the button went down).
        if recent(p.double_click_at) || recent(p.hidden_at) {
            return;
        }
        p.anchor = Some(icon);
        p.loaded && app.get_webview_window(PANEL).is_some()
    };
    if app.get_webview_window(PANEL).is_some_and(|w| w.is_visible().unwrap_or(false)) {
        hide_panel(app);
    } else if loaded {
        show_panel(app);
    } else {
        panel_lock(app).open_when_loaded = true;
        create_panel(app);
    }
}

fn show_panel(app: &AppHandle) {
    let Some(w) = app.get_webview_window(PANEL) else { return };
    let (anchor, height) = {
        let p = panel_lock(app);
        (p.anchor, p.height.unwrap_or(PANEL_HEIGHT))
    };
    place(app, &w, anchor, height);
    let _ = w.show();
    let _ = w.set_focus();
    let _ = app.emit_to(PANEL, PANEL_SHOWN, ());
}

fn hide_panel(app: &AppHandle) {
    let Some(w) = app.get_webview_window(PANEL) else { return };
    if !w.is_visible().unwrap_or(false) {
        return;
    }
    let _ = w.hide();
    panel_lock(app).hidden_at = Some(Instant::now());
    let _ = app.emit_to(PANEL, PANEL_HIDDEN, ());
}

/// Put the panel next to the tray icon, inside the screen's work area (above a bottom
/// taskbar, below a top one, beside a side one), as Windows' own flyouts sit.
fn place(app: &AppHandle, w: &WebviewWindow, anchor: Option<Rect>, height: f64) {
    let icon = match anchor {
        Some(r) => {
            let p = r.position.to_physical::<f64>(1.0);
            let s = r.size.to_physical::<f64>(1.0);
            (p.x, p.y, s.width, s.height)
        }
        None => match app.cursor_position() {
            Ok(p) => (p.x, p.y, 0.0, 0.0),
            Err(_) => (0.0, 0.0, 0.0, 0.0),
        },
    };
    let center = (icon.0 + icon.2 / 2.0, icon.1 + icon.3 / 2.0);
    let monitor = app.monitor_from_point(center.0, center.1).ok().flatten().or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let scale = monitor.scale_factor();
    let wa = monitor.work_area();
    let work = (wa.position.x as f64, wa.position.y as f64, wa.size.width as f64, wa.size.height as f64);
    let margin = PANEL_MARGIN * scale;
    let size = ((PANEL_WIDTH * scale).round(), (height * scale).round().min(work.3 - 2.0 * margin).max(1.0));
    let (x, y) = panel_origin(icon, work, size, margin);
    let _ = w.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
    let _ = w.set_size(PhysicalSize::new(size.0 as u32, size.1 as u32));
}

/// Top-left corner for a panel of `size` next to `icon` (x, y, width, height), inside `work`.
fn panel_origin(icon: (f64, f64, f64, f64), work: (f64, f64, f64, f64), size: (f64, f64), margin: f64) -> (f64, f64) {
    let (ix, iy, iw, ih) = icon;
    let (left, top, right, bottom) = (work.0, work.1, work.0 + work.2, work.1 + work.3);
    let (w, h) = size;
    let mut x = ix + iw / 2.0 - w / 2.0;
    let mut y = iy + ih / 2.0 - h / 2.0;
    if iy >= bottom - 1.0 {
        y = bottom - h - margin; // taskbar at the bottom
    } else if iy + ih <= top + 1.0 {
        y = top + margin; // at the top
    } else if ix + iw <= left + 1.0 {
        x = left + margin; // on the left
    } else if ix >= right - 1.0 {
        x = right - w - margin; // on the right
    } else {
        y = iy - h - margin; // in the hidden-icons flyout, above the taskbar
    }
    let x = x.clamp(left + margin, (right - w - margin).max(left + margin));
    let y = y.clamp(top + margin, (bottom - h - margin).max(top + margin));
    (x, y)
}

#[cfg(windows)]
fn round_corners(w: &WebviewWindow) {
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
    if let Ok(hwnd) = w.hwnd() {
        let pref = DWMWCP_ROUND;
        // SAFETY: a live window handle and a 4-byte value, as this attribute takes. Before
        // Windows 11 the call fails and the corners stay square.
        unsafe {
            DwmSetWindowAttribute(hwnd.0 as _, DWMWA_WINDOW_CORNER_PREFERENCE as _, &pref as *const _ as *const _, std::mem::size_of_val(&pref) as u32);
        }
    }
}

#[cfg(not(windows))]
fn round_corners(_w: &WebviewWindow) {}

// ---------------------------------------------------------------- commands

/// What the tray needs from the UI's settings: what closing does, and size units.
#[tauri::command]
pub fn set_tray_settings(app: AppHandle, close_action: CloseAction, decimal_units: bool) {
    let state = tray_state(&app);
    state.close.store(close_action.to_u8(), Ordering::Relaxed);
    state.decimal.store(decimal_units, Ordering::Relaxed);
}

/// Hide the window; Sift keeps running in the notification area.
#[tauri::command]
pub fn hide_to_tray(app: AppHandle) {
    hide_main(&app);
}

/// A button in the quick panel.
#[tauri::command]
pub fn tray_action(app: AppHandle, action: TrayAction) -> AppResult<()> {
    if let TrayAction::Tab { tab } = &action {
        if !TABS.iter().any(|(id, _)| id == tab) {
            return Err(AppError::InvalidInput(format!("Unknown tab: {tab}")));
        }
    }
    hide_panel(&app);
    dispatch(&app, action);
    Ok(())
}

/// The panel has loaded. Opens it if a click asked for it meanwhile.
#[tauri::command]
pub fn tray_panel_ready(app: AppHandle) {
    let open = {
        let mut p = panel_lock(&app);
        p.loaded = true;
        std::mem::take(&mut p.open_when_loaded)
    };
    if open {
        show_panel(&app);
    }
}

#[tauri::command]
pub fn tray_panel_hide(app: AppHandle) {
    hide_panel(&app);
}

/// The panel's content height in logical pixels.
#[tauri::command]
pub fn tray_panel_size(app: AppHandle, height: f64) {
    let height = if height.is_finite() { height.clamp(120.0, 900.0) } else { PANEL_HEIGHT };
    let anchor = {
        let mut p = panel_lock(&app);
        p.height = Some(height);
        p.anchor
    };
    if let Some(w) = app.get_webview_window(PANEL) {
        if w.is_visible().unwrap_or(false) {
            place(&app, &w, anchor, height);
        }
    }
}

// ---------------------------------------------------------------- text

fn drive_label(d: &DriveInfo) -> String {
    let name = d.label.clone().filter(|l| !l.trim().is_empty()).unwrap_or_else(|| {
        match d.drive_type {
            DriveType::Fixed => "Local Disk",
            DriveType::Removable => "Removable Disk",
            DriveType::Network => "Network Drive",
            _ => "Drive",
        }
        .to_string()
    });
    format!("{name} ({}:)", d.letter)
}

/// Menu text treats `&` as a mnemonic marker; show it literally.
fn escape(text: &str) -> String {
    text.replace('&', "&&")
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut t: String = text.chars().take(max - 1).collect();
    t.push('…');
    t
}

/// As the UI shows sizes (src/lib/format.ts): binary like File Explorer, or decimal.
fn bytes(n: u64, decimal: bool) -> String {
    let base = if decimal { 1000.0 } else { 1024.0 };
    let units = if decimal { ["bytes", "kB", "MB", "GB", "TB", "PB"] } else { ["bytes", "KB", "MB", "GB", "TB", "PB"] };
    if (n as f64) < base {
        return format!("{n} {}", if n == 1 { "byte" } else { "bytes" });
    }
    let mut v = n as f64;
    let mut i = 0;
    while v >= base && i < units.len() - 1 {
        v /= base;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_counts() {
        assert_eq!(bytes(1, false), "1 byte");
        assert_eq!(bytes(1023, false), "1023 bytes");
        assert_eq!(bytes(1536, false), "1.5 KB");
        assert_eq!(bytes(118 * 1024 * 1024 * 1024, false), "118 GB");
        assert_eq!(bytes(1_500_000_000, true), "1.5 GB");
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn menu_text() {
        assert_eq!(escape("Tom & Jerry (D:)"), "Tom && Jerry (D:)");
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        let d = DriveInfo {
            root: "C:\\".into(),
            letter: "C".into(),
            label: Some(" ".into()),
            filesystem: None,
            drive_type: DriveType::Fixed,
            total_bytes: Some(1),
            free_bytes: Some(1),
            used_bytes: Some(0),
            available: true,
            error: None,
        };
        assert_eq!(drive_label(&d), "Local Disk (C:)");
        assert!(listed(&d));
        assert!(!listed(&DriveInfo { drive_type: DriveType::Network, ..d.clone() }));
        assert!(!listed(&DriveInfo { available: false, ..d }));
    }

    #[test]
    fn actions_match_the_ui() {
        let a: TrayAction = serde_json::from_str(r#"{"kind":"scan","root":"C:\\"}"#).unwrap();
        assert_eq!(a, TrayAction::Scan { root: "C:\\".into() });
        assert_eq!(serde_json::to_string(&TrayAction::ScanAll).unwrap(), r#"{"kind":"scanAll"}"#);
        assert_eq!(serde_json::to_string(&TrayAction::Tab { tab: "junk".into() }).unwrap(), r#"{"kind":"tab","tab":"junk"}"#);
        assert!(!TrayAction::StopScan.shows_window());
        assert!(TrayAction::ScanFolder.shows_window());
        let c: CloseAction = serde_json::from_str(r#""tray""#).unwrap();
        assert_eq!(c, CloseAction::Tray);
        for c in [CloseAction::Ask, CloseAction::Tray, CloseAction::Exit] {
            assert_eq!(CloseAction::from_u8(c.to_u8()), c);
        }
        assert_eq!(TABS.map(|(id, _)| id), ["drives", "analyzer", "large", "duplicates", "empty", "insights", "junk", "apps", "startup", "tweaks", "system", "setup"]);
    }

    #[test]
    fn panel_sits_by_the_taskbar() {
        // 1920x1080 screen; a 48 px taskbar at the bottom: work area 1920x1032.
        let work = (0.0, 0.0, 1920.0, 1032.0);
        let size = (360.0, 440.0);
        // Icon on the taskbar near the right: above it, kept on screen.
        assert_eq!(panel_origin((1800.0, 1040.0, 32.0, 32.0), work, size, 12.0), (1548.0, 580.0));
        // Icon near the middle: centred over it.
        assert_eq!(panel_origin((944.0, 1040.0, 32.0, 32.0), work, size, 12.0), (780.0, 580.0));
        // Taskbar at the top: work area starts at y = 48.
        assert_eq!(panel_origin((1800.0, 8.0, 32.0, 32.0), (0.0, 48.0, 1920.0, 1032.0), size, 12.0), (1548.0, 60.0));
        // Taskbar on the left: work area starts at x = 64.
        assert_eq!(panel_origin((16.0, 900.0, 32.0, 32.0), (64.0, 0.0, 1856.0, 1080.0), size, 12.0), (76.0, 628.0));
        // In the hidden-icons flyout, above the taskbar.
        assert_eq!(panel_origin((1700.0, 950.0, 32.0, 32.0), work, size, 12.0), (1536.0, 498.0));
    }
}
