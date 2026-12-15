//! Command-line requests.
//!
//! File Explorer's "Scan with Sift" menu (added by the installer, `windows/hooks.nsh`)
//! starts Sift with `--scan <folder>`. When Sift is already open, the single-instance
//! plugin hands the new launch's arguments to the open window instead (`lib.rs`).

use std::sync::Mutex;

/// Event sent to the UI when an open Sift receives `--scan` from a new launch.
pub const SCAN_EVENT: &str = "scan-request";
pub const SCAN_FLAG: &str = "--scan";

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
        assert_eq!(scan_request(&["--after", "1234"]), None);
    }

    #[test]
    fn repairs_a_quoted_drive_root() {
        // What Windows hands over for `--scan "C:\"`.
        assert_eq!(scan_request(&["--scan", "C:\""]).as_deref(), Some(r"C:\"));
        assert_eq!(scan_request(&["--scan", "d:"]).as_deref(), Some(r"d:\"));
        assert_eq!(scan_request(&["--scan", r"C:\"]).as_deref(), Some(r"C:\"));
    }
}
