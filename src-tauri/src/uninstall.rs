//! Uninstall: starts an app's own uninstaller, or for Microsoft Store and other packaged
//! apps asks Windows' package manager to remove the package, as Settings > Apps does. Sift
//! never deletes an app's files or registry entries itself.
//!
//! - The UI sends an app id only; the app is read again from Windows here (the registry,
//!   or the package manager for packages).
//! - Protected apps (system components, apps Windows marks non-removable, Edge and WebView2)
//!   are never uninstalled; Review first apps only after the user confirms. Sift doesn't
//!   uninstall itself while it runs.
//! - Windows Installer (MSI) apps run `msiexec /x {product code}` from System32; others run
//!   their registered UninstallString. A bare program name in it (`MsiExec.exe`, `winget`)
//!   is looked up only in System32 and the app alias folder (`WindowsApps`), never on the
//!   rest of the search path. The quiet uninstall command is never used: the uninstaller
//!   shows its own steps and can be cancelled there.
//! - Packages are removed for the current user only, with their data for that user, through
//!   `packages::remove`; no administrator permission is needed.
//! - Windows asks for administrator permission when the uninstaller needs it.
//! - A watcher notices when the app's registry entry goes away, records the outcome in the
//!   removal log and tells the UI. Many uninstallers hand over to a copy of themselves and
//!   exit at once, so the uninstaller's process exiting proves nothing on its own.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::apps::{self, InstalledApp};
use crate::error::{AppError, AppResult};
use crate::safety::{self, SafetyLevel};
use crate::startup::split_command;

/// Event sent to the UI while an uninstall is watched.
pub const EVENT: &str = "app-uninstall";
/// How long the watcher waits for the app to disappear.
pub const WATCH_LIMIT: Duration = Duration::from_secs(60 * 60);
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// The program and arguments that uninstall an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub program: PathBuf,
    pub arguments: String,
}

impl Plan {
    pub fn command_line(&self) -> String {
        let p = self.program.to_string_lossy();
        if self.arguments.is_empty() { format!("\"{p}\"") } else { format!("\"{p}\" {}", self.arguments) }
    }
}

/// How an app is uninstalled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uninstaller {
    /// Run the app's own uninstaller.
    Program(Plan),
    /// Ask the package manager to remove this package (full name) for the current user.
    Package(String),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallStarted {
    pub name: String,
    pub command: String,
    /// true when Windows removes a package, rather than the app's own uninstaller running.
    pub package: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// The process Sift started has exited; the app may or may not be gone.
    Exited,
    /// The app's registry entry is gone.
    Removed,
    /// The watch ended and the app is still installed.
    StillInstalled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallEvent {
    pub id: String,
    pub name: String,
    pub phase: Phase,
    /// Why the app is still installed, when Windows said.
    pub message: Option<String>,
    /// Sift can look for what the uninstaller left behind (a desktop app that is gone).
    pub leftovers: bool,
}

/// A Windows Installer product code such as `{8A69D345-D564-463C-AFF1-A69D9E530F96}`.
pub fn is_product_code(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 38
        && b[0] == b'{'
        && b[37] == b'}'
        && b[1..37].iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

pub(crate) fn is_sift(app: &InstalledApp) -> bool {
    if app.name.eq_ignore_ascii_case("Sift") {
        return true;
    }
    let own_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| safety::norm(&p.to_string_lossy())));
    matches!((own_dir, &app.install_location), (Some(own), Some(loc)) if own == safety::norm(loc))
}

/// Where bare program names in uninstall commands are looked up, in order: System32, then
/// the folder of app execution aliases such as winget.exe.
pub fn program_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("System32")];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join(r"Microsoft\WindowsApps"));
    }
    dirs
}

/// Whether a program file is there. App execution aliases are reparse points that can't be
/// opened like files, so they are checked without following them.
pub fn program_exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir())
}

/// The checks every uninstall passes: never Protected apps, Review first apps only once the
/// user confirms, and never Sift itself.
fn check(app: &InstalledApp, acknowledge_review: bool) -> AppResult<()> {
    match app.safety.level {
        SafetyLevel::Protected => return Err(AppError::InvalidInput(format!("Sift doesn't uninstall this app. {}", app.safety.reason))),
        SafetyLevel::Review if !acknowledge_review => {
            return Err(AppError::InvalidInput("Confirm that you've checked this app before uninstalling it.".into()));
        }
        _ => {}
    }
    if is_sift(app) {
        return Err(AppError::InvalidInput("Sift can't uninstall itself while it's running. Close Sift, then uninstall it from Settings > Apps.".into()));
    }
    Ok(())
}

/// Work out how to uninstall `app` (a package, or a desktop app's own uninstaller), or why
/// Sift won't. See `plan` for `exists` and `dirs`.
pub fn uninstaller(app: &InstalledApp, acknowledge_review: bool, exists: &dyn Fn(&Path) -> bool, dirs: &[PathBuf]) -> AppResult<Uninstaller> {
    if let Some(full) = &app.package_full_name {
        check(app, acknowledge_review)?;
        return Ok(Uninstaller::Package(full.clone()));
    }
    plan(app, acknowledge_review, exists, dirs).map(Uninstaller::Program)
}

/// Work out how to run a desktop app's own uninstaller, or why Sift won't. `exists` checks
/// a file on disk; `dirs` is where msiexec.exe and other bare program names are looked up
/// (the first is System32).
pub fn plan(app: &InstalledApp, acknowledge_review: bool, exists: &dyn Fn(&Path) -> bool, dirs: &[PathBuf]) -> AppResult<Plan> {
    let system32 = dirs.first().map(PathBuf::as_path).unwrap_or(Path::new(r"C:\Windows\System32"));
    check(app, acknowledge_review)?;
    if app.package_full_name.is_some() {
        return Err(AppError::InvalidInput("Packaged apps are removed by Windows, not by an uninstaller.".into()));
    }
    let key = apps::key_name(&app.id);
    if app.windows_installer && is_product_code(key) {
        return Ok(Plan { program: system32.join("msiexec.exe"), arguments: format!("/x {key}") });
    }
    let command = app
        .uninstall_command
        .as_deref()
        .ok_or_else(|| AppError::InvalidInput("No uninstaller is registered for this app, so it can't be uninstalled cleanly.".into()))?;
    let (mut program, mut arguments) =
        split_command(command, exists).ok_or_else(|| AppError::InvalidInput("The app's uninstall command couldn't be read.".into()))?;
    // A bare name such as MsiExec.exe or winget: only the known program folders.
    if program.parent().is_none_or(|p| p.as_os_str().is_empty()) {
        let name = program.to_string_lossy().into_owned();
        let candidates: Vec<PathBuf> = dirs.iter().flat_map(|d| [d.join(&name), d.join(format!("{name}.exe"))]).collect();
        program = candidates.iter().find(|c| exists(c)).cloned().unwrap_or_else(|| system32.join(&name));
    }
    if !exists(&program) {
        return Err(AppError::InvalidInput(format!(
            "The uninstaller registered for this app wasn't found ({}). The app may already be partly removed.",
            program.display()
        )));
    }
    // `MsiExec /I{code}` opens the change/repair wizard; ask for removal, as Settings does.
    let is_msiexec = program.file_name().is_some_and(|n| n.eq_ignore_ascii_case("msiexec.exe"));
    if is_msiexec && arguments.get(..2).is_some_and(|a| a.eq_ignore_ascii_case("/i")) {
        arguments = format!("/x{}", &arguments[2..]);
    }
    Ok(Plan { program, arguments })
}

/// A desktop app Sift would uninstall but can't, because its uninstaller is missing or
/// unreadable: Sift can remove what's left of it instead (`leftovers`).
pub fn uninstaller_missing(app: &InstalledApp, exists: &dyn Fn(&Path) -> bool, dirs: &[PathBuf]) -> bool {
    app.package_full_name.is_none() && app.safety.level != SafetyLevel::Protected && !is_sift(app) && plan(app, true, exists, dirs).is_err()
}

/// Start the uninstaller. Returns its process handle (0 if Windows didn't give one).
/// Call on a thread with COM initialised (see `removal::with_sta`).
#[cfg(windows)]
pub fn launch(plan: &Plan, owner: isize) -> AppResult<isize> {
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use crate::winreg::wide;
    let file = wide(&plan.program.to_string_lossy());
    let params = wide(&plan.arguments);
    let dir = plan.program.parent().map(|d| wide(&d.to_string_lossy()));
    // SAFETY: SHELLEXECUTEINFOW is plain data; every pointer is null or points into a
    // buffer above that outlives the call.
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    sei.hwnd = owner as _;
    sei.lpFile = file.as_ptr();
    sei.lpParameters = params.as_ptr();
    sei.lpDirectory = dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
    sei.nShow = SW_SHOWNORMAL;
    // SAFETY: `sei` is initialised above.
    if unsafe { ShellExecuteExW(&mut sei) } == 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(1223) {
            return Err(AppError::InvalidInput("The uninstaller didn't start because the request for administrator permission was declined.".into()));
        }
        return Err(AppError::InvalidInput(format!("Windows couldn't start the uninstaller: {err}")));
    }
    Ok(sei.hProcess as isize)
}

#[cfg(not(windows))]
pub fn launch(_: &Plan, _: isize) -> AppResult<isize> {
    Err(AppError::InvalidInput("Uninstalling is only available on Windows.".into()))
}

/// Has the process exited? Closes the handle once it has.
#[cfg(windows)]
fn process_exited(handle: &mut isize) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    if *handle == 0 {
        return false;
    }
    // SAFETY: the handle came from ShellExecuteExW and is closed exactly once, here.
    unsafe {
        if WaitForSingleObject(*handle as _, 0) == WAIT_TIMEOUT {
            return false;
        }
        CloseHandle(*handle as _);
    }
    *handle = 0;
    true
}

#[cfg(not(windows))]
fn process_exited(handle: &mut isize) -> bool {
    std::mem::replace(handle, 0) != 0
}

/// Close a process handle from `launch` that won't be watched.
pub fn close_process(handle: isize) {
    #[cfg(windows)]
    if handle != 0 {
        // SAFETY: a handle from ShellExecuteExW that nothing else uses.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(handle as _) };
    }
    #[cfg(not(windows))]
    let _ = handle;
}

/// Poll until the app is gone or `limit` passes. `on_exit` is called once when the
/// uninstaller's process ends. Returns whether the app was removed.
pub fn watch_loop(
    mut installed: impl FnMut() -> bool,
    mut exited: impl FnMut() -> bool,
    mut on_exit: impl FnMut(),
    interval: Duration,
    limit: Duration,
) -> bool {
    let started = Instant::now();
    let mut exit_seen = false;
    loop {
        if !installed() {
            return true;
        }
        if !exit_seen && exited() {
            exit_seen = true;
            on_exit();
        }
        if started.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(interval);
    }
}

/// Watch an uninstall in the background; see the module notes. `notify` sends each event
/// to the UI and `log` records the outcome.
pub fn watch(
    app: InstalledApp,
    mut process: isize,
    notify: impl Fn(UninstallEvent) + Send + 'static,
    log: impl FnOnce(&InstalledApp, bool, Option<&str>) + Send + 'static,
    done: impl FnOnce() + Send + 'static,
) {
    let spawned = std::thread::Builder::new().name("sift-uninstall-watch".into()).spawn(move || {
        let event = |phase| UninstallEvent { id: app.id.clone(), name: app.name.clone(), phase, message: None, leftovers: phase == Phase::Removed };
        let removed = watch_loop(|| apps::still_installed(&app.id), || process_exited(&mut process), || notify(event(Phase::Exited)), WATCH_INTERVAL, WATCH_LIMIT);
        tracing::info!(app = %app.name, removed, "uninstall watch finished");
        log(&app, removed, None);
        notify(event(if removed { Phase::Removed } else { Phase::StillInstalled }));
        process_exited(&mut process);
        done();
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "could not watch the uninstall");
    }
}

/// Remove a package in the background and report the outcome like `watch` does. Windows
/// works in its own time; this returns at once.
pub fn remove_package(
    mut app: InstalledApp,
    full_name: String,
    notify: impl Fn(UninstallEvent) + Send + 'static,
    log: impl FnOnce(&InstalledApp, bool, Option<&str>) + Send + 'static,
    done: impl FnOnce() + Send + 'static,
) {
    let spawned = std::thread::Builder::new().name("sift-package-remove".into()).spawn(move || {
        // Measured first, so the removal history shows the space it freed.
        crate::packages::measure(std::slice::from_mut(&mut app), &Default::default());
        let result = crate::packages::remove(&full_name);
        let removed = !apps::still_installed(&app.id);
        let message = match (&result, removed) {
            (_, true) => None,
            (Err(e), false) => Some(e.clone()),
            (Ok(()), false) => Some("Windows finished, but the app is still registered. Restart the PC and check again.".to_string()),
        };
        tracing::info!(app = %app.name, removed, error = ?message, "package removal finished");
        log(&app, removed, message.as_deref());
        let phase = if removed { Phase::Removed } else { Phase::StillInstalled };
        notify(UninstallEvent { id: app.id.clone(), name: app.name.clone(), phase, message, leftovers: false });
        done();
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "could not remove the package");
    }
}

/// Record an uninstall in the removal log (File > Removal history). `detail` is Windows'
/// explanation when a package couldn't be removed.
pub fn log(conn: &rusqlite::Connection, app: &InstalledApp, removed: bool, detail: Option<&str>) -> AppResult<()> {
    let path = app.install_location.clone().unwrap_or_else(|| app.name.clone());
    let package = app.package_full_name.is_some();
    let (outcome, bytes, message) = if removed {
        let bytes = if package {
            app.measured_size.unwrap_or(0) + app.data_size.unwrap_or(0)
        } else {
            app.measured_size.or(app.estimated_size).unwrap_or(0)
        };
        let how = if package { "Windows removed the package and its data for your account" } else { "with its own uninstaller" };
        ("removed", bytes, if package { format!("Uninstalled {}: {how}.", app.name) } else { format!("Uninstalled {} {how}.", app.name) })
    } else if let Some(detail) = detail {
        ("skipped", 0, format!("{} is still installed: {detail}", app.name))
    } else {
        ("skipped", 0, format!("{} is still installed: its uninstaller was cancelled, didn't finish, or needs a restart.", app.name))
    };
    conn.execute(
        "INSERT INTO removal_log (at_ms, scan_id, path, kind, bytes, mode, outcome, message)
         VALUES (?1, NULL, ?2, ?3, ?4, 'uninstall', ?5, ?6)",
        rusqlite::params![crate::db::now_ms(), path, crate::model::EntryKind::Directory.to_db(), bytes as i64, outcome, message],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
