//! Command-line requests.
//!
//! File Explorer's "Scan with Sift" menu (added by the installer, `windows/hooks.nsh`)
//! starts Sift with `--scan <folder>`. When Sift is already open, the single-instance
//! plugin hands the new launch's arguments to the open window instead (`lib.rs`).
//! Restart as administrator starts the new copy with `--after <pid>` (`shell.rs`).

use std::sync::Mutex;

/// Event sent to the UI when an open Sift receives `--scan` from a new launch.
pub const SCAN_EVENT: &str = "scan-request";
pub const SCAN_FLAG: &str = "--scan";
pub const AFTER_FLAG: &str = "--after";

/// The folder Sift was started with, until the UI takes it.
pub struct LaunchScan(pub Mutex<Option<String>>);

/// The process's arguments as text, program name first.
pub fn args() -> Vec<String> {
    std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect()
}

/// The folder in `--scan <path>` or `--scan=<path>`, if any. Takes the arguments after the
/// program name.
pub fn scan_request<S: AsRef<str>>(args: &[S]) -> Option<String> {
    let flag_eq = format!("{SCAN_FLAG}=");
    let mut it = args.iter().map(AsRef::as_ref);
    while let Some(a) = it.next() {
        let value = if a == SCAN_FLAG { it.next() } else { a.strip_prefix(flag_eq.as_str()) };
        if let Some(v) = value {
            return clean_path(v);
        }
    }
    None
}

/// Explorer quotes the path, so a drive root arrives as `"C:\"`. Windows' argument rules read
/// `\"` as an escaped quote, which turns it into `C:"`. Undo that.
fn clean_path(raw: &str) -> Option<String> {
    let mut p = raw.trim().trim_matches('"').trim_end().to_owned();
    let b = p.as_bytes();
    if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        p.push('\\');
    }
    (!p.is_empty()).then_some(p)
}

/// Restart as administrator starts the new copy before the old one exits. Without waiting,
/// the new copy would find the old one still open and hand over to it, then the old one
/// would exit, leaving nothing running. Waits at most 10 seconds.
pub fn wait_for_previous<S: AsRef<str>>(args: &[S]) {
    let pid = args
        .windows(2)
        .find(|w| w[0].as_ref() == AFTER_FLAG)
        .and_then(|w| w[1].as_ref().parse::<u32>().ok());
    #[cfg(windows)]
    if let Some(pid) = pid {
        win::wait_for_exit(pid, 10_000);
    }
    #[cfg(not(windows))]
    let _ = pid;
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

    pub fn wait_for_exit(pid: u32, timeout_ms: u32) {
        // SAFETY: a null handle (process already gone) is checked; the handle is closed.
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if h.is_null() {
                return;
            }
            WaitForSingleObject(h, timeout_ms);
            CloseHandle(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_scan_folder() {
        assert_eq!(scan_request(&["--scan", r"D:\My Files"]).as_deref(), Some(r"D:\My Files"));
        assert_eq!(scan_request(&[r"--scan=D:\Games"]).as_deref(), Some(r"D:\Games"));
        assert_eq!(scan_request(&["--other", "--scan", r"\\nas\share"]).as_deref(), Some(r"\\nas\share"));
        assert_eq!(scan_request::<&str>(&[]), None);
        assert_eq!(scan_request(&["--scan"]), None);
        assert_eq!(scan_request(&["--scan", "  "]), None);
        assert_eq!(scan_request(&[AFTER_FLAG, "1234"]), None);
    }

    #[test]
    fn repairs_a_quoted_drive_root() {
        // What Windows hands over for `--scan "C:\"`.
        assert_eq!(scan_request(&["--scan", "C:\""]).as_deref(), Some(r"C:\"));
        assert_eq!(scan_request(&["--scan", "d:"]).as_deref(), Some(r"d:\"));
        assert_eq!(scan_request(&["--scan", r"C:\"]).as_deref(), Some(r"C:\"));
    }

    #[test]
    fn a_missing_previous_process_does_not_wait() {
        let start = std::time::Instant::now();
        wait_for_previous(&["--after", "4294967295"]);
        wait_for_previous(&["--after", "not-a-pid"]);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }
}
