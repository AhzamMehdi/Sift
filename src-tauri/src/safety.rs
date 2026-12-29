//! Deterministic, rule-based safety guidance for files and folders.
//!
//! This is guidance, not a guarantee. Rules match known Windows locations only; names
//! containing words like "temp" or "cache" are never trusted on their own. Anything not
//! matched defaults to "review". `removal` and `clean` refuse Protected items outright and
//! remove Review items only after the user confirms; Safe never means "removed
//! automatically". Startup apps follow the same rule for disabling (`startup::set_enabled`).

use std::sync::OnceLock;

use serde::Serialize;

use crate::model::{EntryKind, attr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SafetyLevel {
    Safe,
    Review,
    Protected,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Safety {
    pub level: SafetyLevel,
    /// Stable rule identifier.
    pub rule: &'static str,
    pub reason: &'static str,
}

impl Safety {
    pub(crate) const fn new(level: SafetyLevel, rule: &'static str, reason: &'static str) -> Self {
        Safety { level, rule, reason }
    }
}

/// Normalised (lowercase, backslash, no trailing slash) well-known folders.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub windows: String,
    pub program_files: Vec<String>,
    pub program_data: String,
    pub local_app_data: String,
    pub app_data: String,
    pub temp: String,
    pub user_profile: String,
}

pub fn norm(p: &str) -> String {
    let mut s = p.replace('/', "\\").to_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn env(name: &str) -> String {
    std::env::var(name).map(|v| norm(&v)).unwrap_or_default()
}

pub fn known() -> &'static Known {
    static K: OnceLock<Known> = OnceLock::new();
    K.get_or_init(|| {
        let temp = std::env::var("TEMP")
            .ok()
            .and_then(|t| std::fs::canonicalize(&t).ok().map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()).or(Some(t)))
            .map(|t| norm(&t))
            .unwrap_or_default();
        Known {
            windows: env("SystemRoot"),
            program_files: [env("ProgramFiles"), env("ProgramFiles(x86)"), env("ProgramW6432")]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect(),
            program_data: env("ProgramData"),
            local_app_data: env("LOCALAPPDATA"),
            app_data: env("APPDATA"),
            temp,
            user_profile: env("USERPROFILE"),
        }
    })
}

pub(crate) fn under(path: &str, base: &str) -> bool {
    !base.is_empty() && (path == base || (path.starts_with(base) && path.as_bytes().get(base.len()) == Some(&b'\\')))
}

fn under_any(path: &str, bases: &[String]) -> bool {
    bases.iter().any(|b| under(path, b))
}

fn join(base: &str, rest: &str) -> String {
    if base.is_empty() { String::new() } else { format!("{base}\\{rest}") }
}

/// Path components after the drive (e.g. `c:\users\x` -> ["users", "x"]).
fn root_relative(path: &str) -> (&str, Vec<&str>) {
    let (drive, rest) = path.split_at(path.find('\\').map(|i| i + 1).unwrap_or(path.len()));
    (drive, rest.split('\\').filter(|c| !c.is_empty()).collect())
}

use SafetyLevel::*;

const TEMP: Safety = Safety::new(Safe, "temp", "Temporary files. Apps create them for short-term use, and Windows Storage Sense clears them automatically.");
const THUMBS: Safety = Safety::new(Safe, "thumbnail-cache", "Thumbnail and icon cache. Windows rebuilds it when you browse folders.");
const BROWSER: Safety = Safety::new(Safe, "browser-cache", "Web browser cache. The browser downloads pages again as needed; history, passwords and cookies are stored elsewhere.");
const SHADER: Safety = Safety::new(Safe, "shader-cache", "Graphics shader cache. The graphics driver rebuilds it automatically.");
const DUMPS: Safety = Safety::new(Safe, "crash-reports", "Crash reports and memory dumps. Only needed when troubleshooting a crash.");
const DELIVERY: Safety = Safety::new(Safe, "delivery-optimization", "Delivery Optimization cache. Windows downloads update data again if it needs it.");
const UPDATE_DL: Safety = Safety::new(Review, "windows-update-downloads", "Windows Update downloads. Usually removable once updates finish installing; removing them during an update forces a new download.");
const WINDOWS_LOGS: Safety = Safety::new(Review, "windows-logs", "Windows logs. Useful for troubleshooting, and some are in use while Windows runs.");
const RECYCLE: Safety = Safety::new(Review, "recycle-bin", "Recycle Bin. Items here can still be restored until it is emptied; emptying it deletes them permanently.");
const WINDOWS_OLD: Safety = Safety::new(Review, "previous-windows", "Previous Windows installation. Remove it from Settings > System > Storage > Temporary files, not by deleting the folder.");
const PACKAGES: Safety = Safety::new(Review, "package-cache", "Developer package cache. Its tool can rebuild it, but large downloads may be needed again; prefer the tool's own clean command.");
const MEMORY_FILES: Safety = Safety::new(Protected, "memory-files", "Used by Windows memory management. Change it in System settings; never delete it directly.");
const BOOT: Safety = Safety::new(Protected, "boot-recovery", "Boot, recovery or volume data that Windows needs to start or recover.");
const SECURITY: Safety = Safety::new(Protected, "security-software", "Security software. Removing its files can switch off protection.");
const WINDOWS: Safety = Safety::new(Protected, "windows", "Windows system files. Removing them can stop Windows from starting or updating.");
const WINDOWS_DATA: Safety = Safety::new(Protected, "windows-shared-data", "Shared data for Windows components.");
const DRIVER: Safety = Safety::new(Protected, "driver", "Driver or system file.");
const HIVE: Safety = Safety::new(Protected, "registry-hive", "User registry hive. Windows loads it when you sign in.");
const DRIVE_ROOT: Safety = Safety::new(Protected, "drive-root", "The root of a drive.");
const SELF: Safety = Safety::new(Protected, "sift", "Sift's own data.");
const PROGRAMS: Safety = Safety::new(Review, "program-files", "Installed program files. Remove programs with their uninstaller instead of deleting files.");
const DOWNLOADS: Safety = Safety::new(Review, "downloads", "Your downloads. Often holds installers you no longer need, but check each item first.");
const PERSONAL: Safety = Safety::new(Review, "personal-files", "Your personal files. Sift never treats them as junk.");
const APP_DATA: Safety = Safety::new(Review, "app-data", "App data: settings, caches and saved state. Some of it can be rebuilt, some cannot.");
const SHARED_DATA: Safety = Safety::new(Review, "program-data", "App data shared by all users.");
const PHONE_SYSTEM: Safety = Safety::new(Protected, "phone-system", "Folders Android and its apps rely on. Remove an app on the phone itself instead.");
const PHONE_APP: Safety = Safety::new(Review, "phone-app-files", "Files an app on the phone keeps, such as its downloads or media from chats. Deleting them can't be undone.");
const PHONE_FILES: Safety = Safety::new(Review, "phone-files", "Files on your phone. It has no Recycle Bin, so make sure you have a copy of anything you want to keep.");
const UNKNOWN: Safety = Safety::new(Review, "not-classified", "Not classified. Check what it is before removing it.");

const BROWSER_ROOTS: [&str; 4] = [r"google\chrome\user data", r"microsoft\edge\user data", r"bravesoftware\brave-browser\user data", r"vivaldi\user data"];
const BROWSER_CACHE_DIRS: [&str; 5] = ["cache", "code cache", "gpucache", "shadercache", "grshadercache"];
const SECURITY_VENDORS: [&str; 10] = [
    "windows defender",
    "windows defender advanced threat protection",
    "avast software",
    "avg",
    "bitdefender",
    "eset",
    "kaspersky lab",
    "mcafee",
    "norton",
    "malwarebytes",
];

/// Classify an absolute path. `kind` and `attributes` refine the result for files.
pub fn classify(path: &str, kind: EntryKind, attributes: u32) -> Safety {
    classify_with(known(), path, kind, attributes)
}

pub fn classify_with(k: &Known, path: &str, kind: EntryKind, attributes: u32) -> Safety {
    let p = norm(path);
    let (_, parts) = root_relative(&p);
    let file_name = parts.last().copied().unwrap_or("");
    let is_file = kind == EntryKind::File;

    if parts.is_empty() {
        return DRIVE_ROOT;
    }
    if crate::phone::is_phone_path(&p) {
        // parts: phone, storage, then the folders on it
        return match parts.get(2..).unwrap_or_default() {
            [] => DRIVE_ROOT,
            ["android"] | ["android", "data" | "obb" | "media"] => PHONE_SYSTEM,
            ["android", ..] => PHONE_APP,
            _ => PHONE_FILES,
        };
    }
    if parts.iter().any(|c| *c == "com.projectvorp.sift") {
        return SELF;
    }

    // Known cleanup locations (checked before the broad protected rules they sit inside).
    if under(&p, &k.temp) || under(&p, &join(&k.windows, "temp")) {
        return TEMP;
    }
    let explorer = join(&k.local_app_data, r"microsoft\windows\explorer");
    if is_file && under(&p, &explorer) && (file_name.starts_with("thumbcache_") || file_name.starts_with("iconcache_")) {
        return THUMBS;
    }
    if !k.local_app_data.is_empty() && under(&p, &k.local_app_data) {
        let rel = &p[k.local_app_data.len()..].trim_start_matches('\\');
        for root in BROWSER_ROOTS {
            if let Some(after) = rel.strip_prefix(root) {
                let comps: Vec<&str> = after.split('\\').filter(|c| !c.is_empty()).collect();
                // <profile>\Cache... or root-level ShaderCache / GrShaderCache
                let hit = comps.first().is_some_and(|c| BROWSER_CACHE_DIRS.contains(c))
                    || comps.get(1).is_some_and(|c| BROWSER_CACHE_DIRS.contains(c));
                if hit {
                    return BROWSER;
                }
            }
        }
        if let Some(after) = rel.strip_prefix(r"mozilla\firefox\profiles\") {
            if after.split('\\').nth(1) == Some("cache2") {
                return BROWSER;
            }
        }
    }
    for shader in [r"d3dscache", r"nvidia\dxcache", r"nvidia\glcache", r"amd\dxcache", r"amd\glcache"] {
        if under(&p, &join(&k.local_app_data, shader)) {
            return SHADER;
        }
    }
    if under(&p, &join(&k.local_app_data, "crashdumps"))
        || under(&p, &join(&k.windows, "minidump"))
        || p == join(&k.windows, "memory.dmp")
        || under(&p, &join(&k.program_data, r"microsoft\windows\wer"))
        || under(&p, &join(&k.local_app_data, r"microsoft\windows\wer"))
    {
        return DUMPS;
    }
    if under(&p, &join(&k.windows, r"serviceprofiles\networkservice\appdata\local\microsoft\windows\deliveryoptimization\cache"))
        || under(&p, &join(&k.windows, r"softwaredistribution\deliveryoptimization"))
    {
        return DELIVERY;
    }
    if under(&p, &join(&k.windows, r"softwaredistribution\download")) {
        return UPDATE_DL;
    }
    if under(&p, &join(&k.windows, "logs")) {
        return WINDOWS_LOGS;
    }
    match parts[0] {
        "$recycle.bin" => return RECYCLE,
        "windows.old" | "$windows.~bt" | "$windows.~ws" => return WINDOWS_OLD,
        _ => {}
    }
    for pkg in [r"npm-cache", r"pip\cache", r"nuget\v3-cache", r"yarn\cache", r"pnpm\store", r"pnpm-store"] {
        if under(&p, &join(&k.local_app_data, pkg)) {
            return PACKAGES;
        }
    }
    for pkg in [r".cargo\registry\cache", r".gradle\caches", r".nuget\packages"] {
        if under(&p, &join(&k.user_profile, pkg)) {
            return PACKAGES;
        }
    }

    // Protected.
    if parts.len() == 1 && is_file && matches!(file_name, "pagefile.sys" | "swapfile.sys" | "hiberfil.sys") {
        return MEMORY_FILES;
    }
    if matches!(
        parts[0],
        "bootmgr" | "bootnxt" | "boot" | "efi" | "recovery" | "system volume information" | "$winreagent" | "$sysreset" | "config.msi" | "bootsect.bak"
    ) {
        return BOOT;
    }
    for pf in &k.program_files {
        for vendor in SECURITY_VENDORS {
            if under(&p, &join(pf, vendor)) {
                return SECURITY;
            }
        }
    }
    if under(&p, &join(&k.program_data, r"microsoft\windows defender")) {
        return SECURITY;
    }
    if under(&p, &k.windows) {
        return WINDOWS;
    }
    if under(&p, &join(&k.program_data, "microsoft")) {
        return WINDOWS_DATA;
    }
    if is_file && file_name.ends_with(".sys") {
        return DRIVER;
    }
    if is_file && (file_name.starts_with("ntuser.dat") || file_name.starts_with("usrclass.dat")) {
        return HIVE;
    }
    if parts.len() == 1 && attributes & attr::SYSTEM != 0 && attributes & attr::HIDDEN != 0 {
        return BOOT;
    }

    // Broad review areas.
    if under_any(&p, &k.program_files) {
        return PROGRAMS;
    }
    if under(&p, &join(&k.user_profile, "downloads")) {
        return DOWNLOADS;
    }
    for personal in ["documents", "pictures", "videos", "music", "desktop", "onedrive"] {
        if under(&p, &join(&k.user_profile, personal)) {
            return PERSONAL;
        }
    }
    if under(&p, &k.local_app_data) || under(&p, &k.app_data) {
        return APP_DATA;
    }
    if under(&p, &k.program_data) {
        return SHARED_DATA;
    }
    UNKNOWN
}

/// A description of every rule, for the Options dialog.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInfo {
    pub rule: &'static str,
    pub level: SafetyLevel,
    pub reason: &'static str,
}

pub fn rules() -> Vec<RuleInfo> {
    [
        MEMORY_FILES, BOOT, SECURITY, WINDOWS, WINDOWS_DATA, DRIVER, HIVE, DRIVE_ROOT, SELF, TEMP, THUMBS, BROWSER, SHADER, DUMPS,
        DELIVERY, UPDATE_DL, WINDOWS_LOGS, RECYCLE, WINDOWS_OLD, PACKAGES, PROGRAMS, DOWNLOADS, PERSONAL, APP_DATA, SHARED_DATA, PHONE_SYSTEM,
        PHONE_APP, PHONE_FILES, UNKNOWN,
    ]
    .into_iter()
    .map(|s| RuleInfo { rule: s.rule, level: s.level, reason: s.reason })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k() -> Known {
        Known {
            windows: r"c:\windows".into(),
            program_files: vec![r"c:\program files".into(), r"c:\program files (x86)".into()],
            program_data: r"c:\programdata".into(),
            local_app_data: r"c:\users\a\appdata\local".into(),
            app_data: r"c:\users\a\appdata\roaming".into(),
            temp: r"c:\users\a\appdata\local\temp".into(),
            user_profile: r"c:\users\a".into(),
        }
    }

    fn rule(path: &str, kind: EntryKind) -> &'static str {
        classify_with(&k(), path, kind, 0).rule
    }

    #[test]
    fn protected_locations() {
        assert_eq!(rule(r"C:\Windows\System32\kernel32.dll", EntryKind::File), "windows");
        assert_eq!(rule(r"C:\pagefile.sys", EntryKind::File), "memory-files");
        assert_eq!(rule(r"C:\hiberfil.sys", EntryKind::File), "memory-files");
        assert_eq!(rule(r"C:\", EntryKind::Directory), "drive-root");
        assert_eq!(rule(r"C:\EFI", EntryKind::Directory), "boot-recovery");
        assert_eq!(rule(r"C:\Program Files\Windows Defender\MsMpEng.exe", EntryKind::File), "security-software");
        assert_eq!(rule(r"D:\drivers\x.sys", EntryKind::File), "driver");
        assert_eq!(rule(r"C:\Users\a\NTUSER.DAT", EntryKind::File), "registry-hive");
    }

    #[test]
    fn known_cleanup_locations_win_over_parents() {
        assert_eq!(rule(r"C:\Windows\Temp\x.tmp", EntryKind::File), "temp");
        assert_eq!(rule(r"C:\Users\a\AppData\Local\Temp\abc\x.log", EntryKind::File), "temp");
        assert_eq!(rule(r"C:\Windows\SoftwareDistribution\Download\x", EntryKind::File), "windows-update-downloads");
        assert_eq!(rule(r"C:\Users\a\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data\f_1", EntryKind::File), "browser-cache");
        assert_eq!(rule(r"C:\Users\a\AppData\Local\Microsoft\Edge\User Data\Profile 1\Code Cache", EntryKind::Directory), "browser-cache");
        assert_eq!(rule(r"C:\Users\a\AppData\Local\Mozilla\Firefox\Profiles\x.default\cache2\entries\1", EntryKind::File), "browser-cache");
        assert_eq!(rule(r"C:\Users\a\AppData\Local\Microsoft\Windows\Explorer\thumbcache_256.db", EntryKind::File), "thumbnail-cache");
        assert_eq!(rule(r"C:\$Recycle.Bin\S-1-5\x", EntryKind::File), "recycle-bin");
    }

    #[test]
    fn names_alone_are_not_trusted() {
        // A folder merely *named* temp or cache is not a known cleanup location.
        assert_eq!(rule(r"D:\Projects\temp\notes.txt", EntryKind::File), "not-classified");
        assert_eq!(rule(r"C:\Users\a\Documents\cache\thesis.docx", EntryKind::File), "personal-files");
        assert_eq!(rule(r"C:\Users\a\AppData\Local\Google\Chrome\User Data\Default\Bookmarks", EntryKind::File), "app-data");
    }

    #[test]
    fn prefix_matching_respects_component_boundaries() {
        // "C:\Windows2" is not inside "C:\Windows".
        assert_eq!(rule(r"C:\Windows2\x.txt", EntryKind::File), "not-classified");
        assert_eq!(rule(r"C:\Program Files Extra\x.txt", EntryKind::File), "not-classified");
    }
}
