//! Programs that start with Windows (registry Run keys and Startup folders), with the
//! enabled/disabled state Task Manager stores under `StartupApproved`.
//!
//! `set_enabled` changes that state the way Task Manager does: it writes one
//! `StartupApproved` value and never touches the Run key, the shortcut or the program, so
//! a change is always reversible here or in Task Manager.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::apps::AppSafety;
use crate::changes::Change;
use crate::error::{AppError, AppResult};
use crate::safety::SafetyLevel;

#[cfg(windows)]
const APPROVED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// Where Task Manager keeps an entry's enabled state.
#[derive(Debug, Clone)]
struct Approval {
    /// HKLM (true) or HKCU.
    all_users: bool,
    /// Subkey of `StartupApproved`: Run, Run32 or StartupFolder.
    sub: &'static str,
    /// The Run value's name, or the Startup folder file's full name.
    value: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupItem {
    pub id: String,
    /// File description when available, else the entry name.
    pub name: String,
    pub entry_name: String,
    pub command: String,
    pub target_path: Option<String>,
    pub target_exists: bool,
    pub publisher: Option<String>,
    /// None for RunOnce entries, which have no enabled state.
    pub enabled: Option<bool>,
    pub scope: String,
    pub source: String,
    pub location: String,
    pub safety: AppSafety,
    /// None for RunOnce entries.
    #[serde(skip)]
    approval: Option<Approval>,
}

/// Task Manager's `StartupApproved` data: an even first byte (02, 06) means enabled, an
/// odd one (03, 07) disabled. No value at all means enabled.
fn approved_enabled(data: &[u8]) -> bool {
    data.first().is_none_or(|b| b & 1 == 0)
}

/// The 12 bytes Task Manager writes: 02 and zeros to enable; 03, three zeros and the
/// FILETIME of the change to disable.
fn approved_data(enabled: bool, filetime: u64) -> [u8; 12] {
    let mut data = [0u8; 12];
    if enabled {
        data[0] = 2;
    } else {
        data[0] = 3;
        data[4..].copy_from_slice(&filetime.to_le_bytes());
    }
    data
}

fn filetime_now() -> u64 {
    const UNIX_EPOCH_AS_FILETIME: u64 = 116_444_736_000_000_000;
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    UNIX_EPOCH_AS_FILETIME + since.as_secs() * 10_000_000 + u64::from(since.subsec_nanos() / 100)
}

/// Find the executable in a command line such as `"C:\a b\x.exe" --flag` or `C:\a b\x.exe -y`.
pub fn executable_of(command: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    split_command(command, exists).map(|(program, _)| program)
}

/// Split a command line into its program and arguments. Environment variables are
/// expanded first. An unquoted program path with spaces is found by trying longer and
/// longer prefixes; if none exists, the text up to the first space is the program.
pub fn split_command(command: &str, exists: impl Fn(&Path) -> bool) -> Option<(PathBuf, String)> {
    #[cfg(windows)]
    let cmd = crate::winreg::expand_env(command.trim());
    #[cfg(not(windows))]
    let cmd = command.trim().to_string();
    if let Some(rest) = cmd.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some((PathBuf::from(&rest[..end]), rest[end + 1..].trim().to_string()));
    }
    let mut cuts: Vec<usize> = cmd.match_indices(' ').map(|(i, _)| i).collect();
    cuts.push(cmd.len());
    for &i in &cuts {
        let (c, args) = (&cmd[..i], cmd[i..].trim().to_string());
        if exists(Path::new(c)) {
            return Some((PathBuf::from(c), args));
        }
        let with_exe = PathBuf::from(format!("{c}.exe"));
        if exists(&with_exe) {
            return Some((with_exe, args));
        }
    }
    let first = cuts[0];
    (first > 0).then(|| (PathBuf::from(&cmd[..first]), cmd[first..].trim().to_string()))
}

/// Target path and arguments from a .lnk file (MS-SHLLINK), without COM.
pub fn parse_lnk(data: &[u8]) -> Option<(String, Option<String>)> {
    let u16_at = |o: usize| data.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |o: usize| data.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    if u32_at(0)? != 0x4C {
        return None;
    }
    let flags = u32_at(0x14)?;
    let unicode = flags & 0x80 != 0;
    let mut pos = 0x4C;
    if flags & 0x1 != 0 {
        pos += 2 + u16_at(pos)?;
    }
    let mut target = None;
    if flags & 0x2 != 0 {
        let start = pos;
        let size = u32_at(start)?;
        let header_size = u32_at(start + 4)?;
        let info_flags = u32_at(start + 8)?;
        if info_flags & 1 != 0 {
            let cstr = |o: usize| -> Option<String> {
                let bytes = data.get(o..)?;
                let end = bytes.iter().position(|&b| b == 0)?;
                Some(bytes[..end].iter().map(|&b| b as char).collect())
            };
            let wstr = |o: usize| -> Option<String> {
                let units: Vec<u16> = data.get(o..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                Some(String::from_utf16_lossy(&units))
            };
            let base = if header_size >= 0x24 {
                wstr(start + u32_at(start + 0x1C)?)
            } else {
                cstr(start + u32_at(start + 0x10)?)
            };
            let suffix = if header_size >= 0x24 { wstr(start + u32_at(start + 0x20)?) } else { cstr(start + u32_at(start + 0x18)?) };
            target = base.map(|b| format!("{b}{}", suffix.unwrap_or_default()));
        }
        pos = start + size;
    }
    // StringData: name, relative path, working dir, arguments, icon location.
    let mut args = None;
    for (bit, is_args) in [(0x4, false), (0x8, false), (0x10, false), (0x20, true), (0x40, false)] {
        if flags & bit == 0 {
            continue;
        }
        let count = u16_at(pos)?;
        pos += 2;
        let bytes = if unicode { count * 2 } else { count };
        let raw = data.get(pos..pos + bytes)?;
        if is_args {
            let s = if unicode {
                String::from_utf16_lossy(&raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
            } else {
                raw.iter().map(|&b| b as char).collect()
            };
            args = Some(s).filter(|s| !s.is_empty());
        }
        pos += bytes;
    }
    target.filter(|t| !t.is_empty()).map(|t| (t, args))
}

// Rules shared by startup apps, scheduled tasks and services. All take lowercase text.

/// A path inside the Windows folder (`C:\Windows\...`).
pub(crate) fn in_windows_folder(path_lower: &str) -> bool {
    let windows = &crate::safety::known().windows;
    !windows.is_empty() && path_lower.starts_with(&format!("{windows}\\"))
}

/// Security software: antivirus, Windows Security and the like.
pub(crate) fn is_security(texts: &[&str]) -> bool {
    const WORDS: [&str; 11] = ["defender", "security", "antivirus", "avast", "avg", "bitdefender", "eset", "kaspersky", "mcafee", "norton", "malwarebytes"];
    WORDS.iter().any(|w| texts.iter().any(|t| t.contains(w)))
}

/// A hardware maker's utility (audio, graphics, touchpad...), judged by its publisher.
pub(crate) fn is_hardware(publisher_lower: &str) -> bool {
    const MAKERS: [&str; 10] = ["nvidia", "realtek", "intel", "advanced micro devices", "amd", "synaptics", "elan", "logitech", "dolby", "qualcomm"];
    MAKERS.iter().any(|w| publisher_lower.starts_with(w))
}

/// Something that keeps an app up to date.
pub(crate) fn is_updater(texts: &[&str]) -> bool {
    texts.iter().any(|t| t.contains("update"))
}

fn classify(name: &str, publisher: Option<&str>, target: Option<&Path>, exists: bool) -> AppSafety {
    let s = |level, reason: &str| AppSafety { level, reason: reason.to_string() };
    let n = name.to_lowercase();
    let p = publisher.unwrap_or("").to_lowercase();
    let t = target.map(|t| t.to_string_lossy().to_lowercase()).unwrap_or_default();
    if in_windows_folder(&t) {
        return s(SafetyLevel::Protected, "A Windows component. It should keep starting with Windows.");
    }
    if is_security(&[&n, &p, &t]) {
        return s(SafetyLevel::Protected, "Security software. Keep it starting with Windows so protection stays on.");
    }
    if is_hardware(&p) {
        return s(SafetyLevel::Review, "A hardware utility. Disabling it can turn off device features such as audio controls or touchpad gestures.");
    }
    if target.is_some() && !exists {
        return s(SafetyLevel::Review, "The program it starts was not found. It may be left over from an app that was uninstalled.");
    }
    s(SafetyLevel::Safe, "Disabling a startup app is reversible. The app still works; it just won't start automatically.")
}

/// A program's CompanyName and FileDescription from its version resource.
#[cfg(windows)]
pub(crate) fn version_strings(path: &Path) -> (Option<String>, Option<String>) {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

    use crate::winreg::wide;
    let w = wide(&path.to_string_lossy());
    let mut handle = 0u32;
    // SAFETY: valid path string.
    let size = unsafe { GetFileVersionInfoSizeW(w.as_ptr(), &mut handle) };
    if size == 0 {
        return (None, None);
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: buffer of `size` bytes.
    if unsafe { GetFileVersionInfoW(w.as_ptr(), 0, size, buf.as_mut_ptr().cast()) } == 0 {
        return (None, None);
    }
    let query = |sub: &str| -> Option<(*const u8, u32)> {
        let sw = wide(sub);
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: buf holds the version block for the lifetime of this closure.
        let ok = unsafe { VerQueryValueW(buf.as_ptr().cast(), sw.as_ptr(), &mut ptr, &mut len) } != 0;
        (ok && !ptr.is_null() && len > 0).then_some((ptr as *const u8, len))
    };
    let mut langs = vec!["040904b0".to_string(), "040904e4".to_string()];
    if let Some((ptr, len)) = query(r"\VarFileInfo\Translation") {
        // SAFETY: the block contains `len` bytes of (lang, codepage) u16 pairs.
        let slice = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
        for pair in slice.chunks_exact(4) {
            let lang = u16::from_le_bytes([pair[0], pair[1]]);
            let cp = u16::from_le_bytes([pair[2], pair[3]]);
            langs.insert(0, format!("{lang:04x}{cp:04x}"));
        }
    }
    let string = |field: &str| -> Option<String> {
        for l in &langs {
            if let Some((ptr, len)) = query(&format!(r"\StringFileInfo\{l}\{field}")) {
                // SAFETY: `len` UTF-16 units including the terminator.
                let units = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
                // Some files report a length past the terminator; stop at the first NUL.
                let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
                let s = String::from_utf16_lossy(&units[..end]).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        None
    };
    (string("CompanyName"), string("FileDescription"))
}

#[cfg(windows)]
pub fn list() -> Vec<StartupItem> {
    use crate::winreg::{Hive, Key, Value, View};

    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const RUN_ONCE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce";

    let approved = |hive: Hive, sub: &str, name: &str| -> Option<bool> {
        let key = Key::open(hive, &format!(r"{APPROVED}\{sub}"), View::Native)?;
        Some(approved_enabled(&key.binary(name)?))
    };
    let approval = |hive: Hive, sub: &'static str, value: &str| Approval { all_users: hive == Hive::LocalMachine, sub, value: value.to_string() };
    let mut items = Vec::new();
    let mut push = |entry_name: String,
                    command: String,
                    target: Option<PathBuf>,
                    approval: Option<Approval>,
                    enabled: Option<bool>,
                    scope: &str,
                    source: &str,
                    location: String| {
        let exists = target.as_ref().is_some_and(|t| t.is_file());
        let (publisher, description) = target.as_ref().filter(|_| exists).map(|t| version_strings(t)).unwrap_or((None, None));
        let safety = classify(&entry_name, publisher.as_deref(), target.as_deref(), exists);
        items.push(StartupItem {
            id: format!("{location}|{entry_name}"),
            name: description.unwrap_or_else(|| entry_name.clone()),
            entry_name,
            command,
            target_path: target.map(|t| t.to_string_lossy().into_owned()),
            target_exists: exists,
            publisher,
            enabled,
            scope: scope.to_string(),
            source: source.to_string(),
            location,
            safety,
            approval,
        });
    };

    let run_sources = [
        (Hive::CurrentUser, RUN, View::Native, Some("Run"), "currentUser", "Registry"),
        (Hive::LocalMachine, RUN, View::Native, Some("Run"), "allUsers", "Registry"),
        (Hive::LocalMachine, RUN, View::Wow64_32, Some("Run32"), "allUsers", "Registry (32-bit)"),
        (Hive::CurrentUser, RUN_ONCE, View::Native, None, "currentUser", "Registry (run once)"),
        (Hive::LocalMachine, RUN_ONCE, View::Native, None, "allUsers", "Registry (run once)"),
    ];
    for (hive, path, view, approved_sub, scope, source) in run_sources {
        let Some(key) = Key::open(hive, path, view) else { continue };
        let location = format!(
            r"{}\{}",
            hive.short_name(),
            if view == View::Wow64_32 { path.replacen("SOFTWARE", r"SOFTWARE\WOW6432Node", 1) } else { path.to_string() }
        );
        for (name, value) in key.values() {
            let Value::Str(command) = value else { continue };
            if name.is_empty() || command.trim().is_empty() {
                continue;
            }
            let target = executable_of(&command, |p| p.is_file());
            let enabled = approved_sub.map(|sub| approved(hive, sub, &name).unwrap_or(true));
            let appr = approved_sub.map(|sub| approval(hive, sub, &name));
            push(name, command, target, appr, enabled, scope, source, location.clone());
        }
    }

    let folders = [
        (std::env::var("APPDATA").ok().map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup")), Hive::CurrentUser, "currentUser"),
        (std::env::var("ProgramData").ok().map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\StartUp")), Hive::LocalMachine, "allUsers"),
    ];
    for (dir, hive, scope) in folders {
        let Some(dir) = dir else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if file_name.eq_ignore_ascii_case("desktop.ini") || !entry.path().is_file() {
                continue;
            }
            let (target, command) = if file_name.to_lowercase().ends_with(".lnk") {
                match std::fs::read(entry.path()).ok().as_deref().and_then(parse_lnk) {
                    Some((t, args)) => (Some(PathBuf::from(&t)), format!("\"{t}\"{}", args.map(|a| format!(" {a}")).unwrap_or_default())),
                    None => (None, entry.path().to_string_lossy().into_owned()),
                }
            } else {
                (Some(entry.path()), entry.path().to_string_lossy().into_owned())
            };
            let enabled = Some(approved(hive, "StartupFolder", &file_name).unwrap_or(true));
            let appr = Some(approval(hive, "StartupFolder", &file_name));
            let display = file_name.rsplit_once('.').map(|(n, _)| n.to_string()).unwrap_or(file_name.clone());
            push(display, command, target, appr, enabled, scope, "Startup folder", dir.to_string_lossy().into_owned());
        }
    }
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

#[cfg(not(windows))]
pub fn list() -> Vec<StartupItem> {
    Vec::new()
}

fn find(id: &str) -> AppResult<StartupItem> {
    list()
        .into_iter()
        .find(|i| i.id == id)
        .ok_or_else(|| AppError::InvalidInput("This startup app is no longer registered. Refresh the list, then try again.".into()))
}

/// Enable or disable a startup app as Task Manager does. Protected apps are never
/// disabled, and Review apps only when `acknowledge_review` is set; enabling is always
/// allowed. Returns the app as Windows now reports it, and the change for the change
/// history (None if nothing changed).
pub fn set_enabled(id: &str, enabled: bool, acknowledge_review: bool) -> AppResult<(StartupItem, Option<Change>)> {
    let item = find(id)?;
    let Some(approval) = item.approval.clone() else {
        return Err(AppError::InvalidInput("Run-once entries start only once, at the next sign-in, and can't be enabled or disabled.".into()));
    };
    if item.enabled == Some(enabled) {
        return Ok((item, None));
    }
    if !enabled {
        match item.safety.level {
            SafetyLevel::Protected => {
                return Err(AppError::InvalidInput(format!("Sift doesn't disable this app. {}", item.safety.reason)));
            }
            SafetyLevel::Review if !acknowledge_review => {
                return Err(AppError::InvalidInput("Confirm that you've checked this app before disabling it.".into()));
            }
            _ => {}
        }
    }
    let change = write_approval(&approval, enabled)?;
    let updated = find(id)?;
    if updated.enabled != Some(enabled) {
        return Err(AppError::Internal("Windows accepted the change, but the app still shows its old state.".into()));
    }
    tracing::info!(id, enabled, "startup app changed");
    Ok((updated, Some(change)))
}

/// Write the StartupApproved value. Returns the change, with the value as it was before
/// (None when the app had never been switched off), so Undo can put it back exactly.
#[cfg(windows)]
fn write_approval(a: &Approval, enabled: bool) -> AppResult<Change> {
    use crate::changes::{RegHive, RegLocation, RegView};
    use crate::winreg::{self, Hive, View};
    let hive = if a.all_users { Hive::LocalMachine } else { Hive::CurrentUser };
    let path = format!(r"{APPROVED}\{}", a.sub);
    let before = winreg::read_raw(hive, &path, View::Native, &a.value);
    let data = approved_data(enabled, filetime_now());
    match winreg::set_binary(hive, &path, View::Native, &a.value, &data) {
        Ok(()) => Ok(Change::RegistryValue {
            at: RegLocation { hive: if a.all_users { RegHive::LocalMachine } else { RegHive::CurrentUser }, view: RegView::Native, key: path.clone() },
            name: a.value.clone(),
            before,
            after: winreg::read_raw(hive, &path, View::Native, &a.value),
        }),
        Err(5) => Err(AppError::InvalidInput(
            "Apps that start for all users can only be changed with administrator rights. Choose File > Restart as administrator, then try again.".into(),
        )),
        Err(code) => Err(AppError::Internal(format!("Windows did not accept the change (error {code})."))),
    }
}

#[cfg(not(windows))]
fn write_approval(_: &Approval, _: bool) -> AppResult<Change> {
    Err(AppError::InvalidInput("Startup apps can only be changed on Windows.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_extraction() {
        let none = |_: &Path| false;
        assert_eq!(executable_of(r#""C:\Program Files\App\app.exe" --min"#, none), Some(PathBuf::from(r"C:\Program Files\App\app.exe")));
        let exists = |p: &Path| p == Path::new(r"C:\Program Files\App\app.exe");
        assert_eq!(executable_of(r"C:\Program Files\App\app.exe -silent", exists), Some(PathBuf::from(r"C:\Program Files\App\app.exe")));
        assert_eq!(executable_of(r"C:\Program Files\App\app -silent", exists), Some(PathBuf::from(r"C:\Program Files\App\app.exe")));
        assert_eq!(executable_of("", none), None);
    }

    #[test]
    fn command_splitting() {
        let none = |_: &Path| false;
        let exists = |p: &Path| p == Path::new(r"C:\Program Files\App\uninst.exe");
        let split = |c: &str, e: &dyn Fn(&Path) -> bool| split_command(c, e).map(|(p, a)| (p.to_string_lossy().into_owned(), a));
        assert_eq!(split(r#""C:\Program Files\App\uninst.exe" /S"#, &none), Some((r"C:\Program Files\App\uninst.exe".into(), "/S".into())));
        assert_eq!(split(r#""C:\x\unins000.exe""#, &none), Some((r"C:\x\unins000.exe".into(), String::new())));
        assert_eq!(split(r"C:\Program Files\App\uninst.exe /S /x", &exists), Some((r"C:\Program Files\App\uninst.exe".into(), "/S /x".into())));
        assert_eq!(split(r"MsiExec.exe /I{1234}", &none), Some(("MsiExec.exe".into(), "/I{1234}".into())));
        assert_eq!(split(r#""unterminated"#, &none), None);
    }

    #[test]
    fn startup_approved_data_matches_task_manager() {
        let on = approved_data(true, 0x0102_0304_0506_0708);
        assert_eq!(on, [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let off = approved_data(false, 0x0102_0304_0506_0708);
        assert_eq!(off, [3, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert!(approved_enabled(&on));
        assert!(!approved_enabled(&off));
        // Values Windows itself writes, and a missing value.
        assert!(approved_enabled(&[6, 0, 0, 0]));
        assert!(!approved_enabled(&[7, 0, 0, 0]));
        assert!(approved_enabled(&[]));
        // A recent FILETIME (after 2020) for the disable stamp.
        assert!(filetime_now() > 132_223_104_000_000_000);
    }

    #[cfg(windows)]
    #[test]
    fn parses_a_real_shortcut() {
        let dir = tempfile::tempdir().unwrap();
        let lnk = dir.path().join("test.lnk");
        let target = std::env::var("SystemRoot").unwrap() + r"\notepad.exe";
        let script = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath='{}'; $s.Arguments='--hello'; $s.Save()",
            lnk.display(),
            target
        );
        let ok = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).status().unwrap().success();
        assert!(ok);
        let (t, args) = parse_lnk(&std::fs::read(&lnk).unwrap()).unwrap();
        assert!(t.eq_ignore_ascii_case(&target), "{t}");
        assert_eq!(args.as_deref(), Some("--hello"));
    }

    #[cfg(windows)]
    #[test]
    fn lists_without_panicking() {
        let items = list();
        assert!(items.iter().all(|i| !i.entry_name.is_empty()));
    }
}
