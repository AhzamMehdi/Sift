//! Measures well-known junk locations (temporary files, caches, logs, Recycle Bin).
//! Read-only: it counts files and bytes. `clean` removes junk from the same locations.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::model::EntryKind;
use crate::safety::{self, Safety, SafetyLevel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LocationStatus {
    Ok,
    /// Some items could not be read; totals are a lower bound.
    Partial,
    Denied,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JunkLocation {
    pub label: String,
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    pub status: LocationStatus,
    pub level: SafetyLevel,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JunkCategory {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// "files" or "items" (the Recycle Bin counts deleted items, not files).
    pub unit: &'static str,
    pub files: u64,
    pub bytes: u64,
    /// The most cautious level among its locations that hold data.
    pub level: SafetyLevel,
    pub locations: Vec<JunkLocation>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JunkReport {
    pub categories: Vec<JunkCategory>,
    pub measured_at_ms: i64,
    pub elapsed_ms: u64,
}

#[derive(Default)]
struct Tally {
    files: u64,
    bytes: u64,
    errors: u64,
}

/// Recursively count files under `dir` without following links.
fn measure_dir(dir: &Path, filter: Option<&dyn Fn(&str) -> bool>, recursive: bool) -> (Tally, bool) {
    let mut t = Tally::default();
    let mut stack = vec![dir.to_path_buf()];
    let mut root_ok = true;
    while let Some(d) = stack.pop() {
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(_) => {
                if d == dir {
                    root_ok = false;
                }
                t.errors += 1;
                continue;
            }
        };
        for e in rd {
            let Ok(e) = e else {
                t.errors += 1;
                continue;
            };
            let Ok(md) = e.metadata() else {
                t.errors += 1;
                continue;
            };
            let ft = md.file_type();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if recursive {
                    stack.push(e.path());
                }
            } else {
                if let Some(f) = filter {
                    if !f(&e.file_name().to_string_lossy().to_lowercase()) {
                        continue;
                    }
                }
                t.files += 1;
                t.bytes += md.len();
            }
        }
    }
    (t, root_ok)
}

/// Bytes of every file under `dir`, without following links; None if `dir` can't be read.
pub(crate) fn folder_size(dir: &Path) -> Option<u64> {
    let (t, root_ok) = measure_dir(dir, None, true);
    root_ok.then_some(t.bytes)
}

/// One junk location: a folder, optionally limited to top-level files whose lowercase
/// name passes `filter`.
pub(crate) struct Spec {
    pub label: String,
    pub path: PathBuf,
    pub filter: Option<fn(&str) -> bool>,
    pub recursive: bool,
}

fn spec(label: impl Into<String>, path: PathBuf) -> Spec {
    Spec { label: label.into(), path, filter: None, recursive: true }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var(name).ok().map(PathBuf::from)
}

fn browser_specs() -> Vec<Spec> {
    let mut out = Vec::new();
    let Some(local) = env_path("LOCALAPPDATA") else { return out };
    let chromium = [
        ("Google Chrome", r"Google\Chrome\User Data"),
        ("Microsoft Edge", r"Microsoft\Edge\User Data"),
        ("Brave", r"BraveSoftware\Brave-Browser\User Data"),
        ("Vivaldi", r"Vivaldi\User Data"),
    ];
    for (browser, rel) in chromium {
        let root = local.join(rel);
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let profile = e.file_name().to_string_lossy().into_owned();
            let dir = e.path();
            if !dir.join("Cache").is_dir() {
                continue;
            }
            for sub in ["Cache", "Code Cache", "GPUCache"] {
                let p = dir.join(sub);
                if p.is_dir() {
                    out.push(spec(format!("{browser} ({profile}): {sub}"), p));
                }
            }
        }
        for sub in ["ShaderCache", "GrShaderCache"] {
            let p = root.join(sub);
            if p.is_dir() {
                out.push(spec(format!("{browser}: {sub}"), p));
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(local.join(r"Mozilla\Firefox\Profiles")) {
        for e in rd.flatten() {
            let p = e.path().join("cache2");
            if p.is_dir() {
                out.push(spec(format!("Firefox ({})", e.file_name().to_string_lossy()), p));
            }
        }
    }
    out
}

fn category_specs(id: &str) -> Vec<Spec> {
    let local = env_path("LOCALAPPDATA");
    let windows = env_path("SystemRoot");
    let program_data = env_path("ProgramData");
    let profile = env_path("USERPROFILE");
    let mut v = Vec::new();
    match id {
        "temp" => {
            if let Some(t) = env_path("TEMP") {
                v.push(spec("Your temporary files", t));
            }
            if let Some(w) = &windows {
                v.push(spec("Windows temporary files", w.join("Temp")));
            }
        }
        "windowsCache" => {
            if let Some(w) = &windows {
                v.push(spec("Windows Update downloads", w.join(r"SoftwareDistribution\Download")));
                v.push(spec(
                    "Delivery Optimization cache",
                    w.join(r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache"),
                ));
            }
        }
        "browserCache" => v = browser_specs(),
        "thumbnails" => {
            if let Some(l) = &local {
                v.push(Spec {
                    label: "Explorer thumbnail and icon cache".into(),
                    path: l.join(r"Microsoft\Windows\Explorer"),
                    filter: Some(|n| (n.starts_with("thumbcache_") || n.starts_with("iconcache_")) && n.ends_with(".db")),
                    recursive: false,
                });
            }
        }
        "appCache" => {
            if let Some(l) = &local {
                for (label, rel) in [
                    ("DirectX shader cache", "D3DSCache"),
                    ("NVIDIA shader cache", r"NVIDIA\DXCache"),
                    ("NVIDIA OpenGL cache", r"NVIDIA\GLCache"),
                    ("AMD shader cache", r"AMD\DxCache"),
                    ("npm cache", "npm-cache"),
                    ("pip cache", r"pip\cache"),
                    ("NuGet HTTP cache", r"NuGet\v3-cache"),
                    ("Yarn cache", r"Yarn\Cache"),
                ] {
                    v.push(spec(label, l.join(rel)));
                }
            }
            if let Some(p) = &profile {
                v.push(spec("Cargo download cache", p.join(r".cargo\registry\cache")));
                v.push(spec("Gradle cache", p.join(r".gradle\caches")));
            }
        }
        "logs" => {
            if let Some(l) = &local {
                v.push(spec("App crash dumps", l.join("CrashDumps")));
                v.push(spec("Your error reports", l.join(r"Microsoft\Windows\WER")));
            }
            if let Some(pd) = &program_data {
                v.push(spec("Windows error reports", pd.join(r"Microsoft\Windows\WER")));
            }
            if let Some(w) = &windows {
                v.push(spec("Windows memory dumps", w.join("Minidump")));
                v.push(spec("Windows logs", w.join("Logs")));
            }
        }
        _ => {}
    }
    v
}

pub(crate) const CATEGORIES: [(&str, &str, &str); 7] = [
    ("temp", "Temporary files", "Files apps create for short-term use and normally leave behind."),
    ("windowsCache", "Windows cache", "Windows Update downloads and the Delivery Optimization cache."),
    ("browserCache", "Browser cache", "Copies of web pages and scripts kept by Chrome, Edge, Brave, Vivaldi and Firefox."),
    ("recycleBin", "Recycle Bin", "Items you deleted that can still be restored."),
    ("thumbnails", "Thumbnail cache", "Preview images File Explorer keeps for pictures, videos and documents."),
    ("appCache", "Application cache", "Shader caches and developer package caches that their tools can rebuild."),
    ("logs", "Log files and crash reports", "Logs, error reports and memory dumps that are only needed for troubleshooting."),
];

fn level_rank(l: SafetyLevel) -> u8 {
    match l {
        SafetyLevel::Safe => 0,
        SafetyLevel::Review => 1,
        SafetyLevel::Protected => 2,
    }
}

/// The folder locations of a category that exist on this PC, each rated by the safety
/// rules. Measuring and cleaning both use this list. Empty for the Recycle Bin.
pub(crate) fn locations(id: &str) -> Vec<(Spec, Safety)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for s in category_specs(id) {
        if !seen.insert(safety::norm(&s.path.to_string_lossy())) {
            continue;
        }
        if !s.path.exists() {
            continue; // not present on this PC: don't list it
        }
        // A filtered location is judged by the files it measures, not the folder holding them.
        let sf = if s.filter.is_some() {
            safety::classify(&s.path.join("thumbcache_0.db").to_string_lossy(), EntryKind::File, 0)
        } else {
            safety::classify(&s.path.to_string_lossy(), EntryKind::Directory, 0)
        };
        out.push((s, sf));
    }
    out
}

/// How the Recycle Bin is rated.
pub(crate) fn recycle_bin_safety() -> Safety {
    safety::classify(r"C:\$Recycle.Bin", EntryKind::Directory, 0)
}

fn measure_category(id: &'static str, name: &'static str, description: &'static str) -> JunkCategory {
    if id == "recycleBin" {
        return recycle_bin(name, description);
    }
    let mut locations: Vec<JunkLocation> = Vec::new();
    for (s, sf) in self::locations(id) {
        let path = s.path.to_string_lossy().into_owned();
        let filter = s.filter.map(|f| f as fn(&str) -> bool);
        let (t, root_ok) = measure_dir(&s.path, filter.as_ref().map(|f| f as &dyn Fn(&str) -> bool), s.recursive);
        let status = if !root_ok {
            LocationStatus::Denied
        } else if t.errors > 0 {
            LocationStatus::Partial
        } else {
            LocationStatus::Ok
        };
        locations.push(JunkLocation {
            label: s.label,
            path,
            files: t.files,
            bytes: t.bytes,
            status,
            level: sf.level,
            reason: sf.reason,
        });
    }
    locations.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let level = locations
        .iter()
        .filter(|l| l.bytes > 0)
        .map(|l| l.level)
        .max_by_key(|l| level_rank(*l))
        .unwrap_or(SafetyLevel::Safe);
    JunkCategory {
        id,
        name,
        description,
        unit: "files",
        files: locations.iter().map(|l| l.files).sum(),
        bytes: locations.iter().map(|l| l.bytes).sum(),
        level,
        locations,
    }
}

fn recycle_bin(name: &'static str, description: &'static str) -> JunkCategory {
    let (items, bytes, ok) = query_recycle_bin();
    let sf = recycle_bin_safety();
    JunkCategory {
        id: "recycleBin",
        name,
        description,
        unit: "items",
        files: items,
        bytes,
        level: sf.level,
        locations: vec![JunkLocation {
            label: "Recycle Bin (all drives)".into(),
            path: String::new(),
            files: items,
            bytes,
            status: if ok { LocationStatus::Ok } else { LocationStatus::Denied },
            level: sf.level,
            reason: sf.reason,
        }],
    }
}

/// Items and bytes in the Recycle Bin on every drive, and whether Windows answered.
#[cfg(windows)]
pub(crate) fn query_recycle_bin() -> (u64, u64, bool) {
    use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
    let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
    // SAFETY: null root queries every drive's Recycle Bin.
    let hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
    if hr < 0 {
        return (0, 0, false);
    }
    (info.i64NumItems.max(0) as u64, info.i64Size.max(0) as u64, true)
}

#[cfg(not(windows))]
pub(crate) fn query_recycle_bin() -> (u64, u64, bool) {
    (0, 0, false)
}

/// Measure every category in parallel.
pub fn measure() -> JunkReport {
    let started = std::time::Instant::now();
    let categories = std::thread::scope(|s| {
        let handles: Vec<_> = CATEGORIES.iter().map(|&(id, name, desc)| s.spawn(move || measure_category(id, name, desc))).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect::<Vec<_>>()
    });
    JunkReport { categories, measured_at_ms: crate::db::now_ms(), elapsed_ms: started.elapsed().as_millis() as u64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_without_following_links_or_filtering_wrongly() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("thumbcache_32.db"), vec![0u8; 100]).unwrap();
        std::fs::write(dir.path().join("other.db"), vec![0u8; 50]).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("thumbcache_96.db"), vec![0u8; 7]).unwrap();

        let (all, ok) = measure_dir(dir.path(), None, true);
        assert!(ok);
        assert_eq!((all.files, all.bytes), (3, 157));
        let f = |n: &str| n.starts_with("thumbcache_");
        let (thumbs, _) = measure_dir(dir.path(), Some(&f), false);
        assert_eq!((thumbs.files, thumbs.bytes), (1, 100));
    }

    #[test]
    fn full_measurement_runs() {
        let report = measure();
        assert_eq!(report.categories.len(), 7);
        assert!(report.categories.iter().all(|c| c.locations.iter().all(|l| l.level != SafetyLevel::Protected)));
    }
}
