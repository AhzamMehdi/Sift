//! Installed apps, as Windows' own "Installed apps" list shows them: desktop apps from the
//! Uninstall registry keys, and Microsoft Store and other packaged apps from the package
//! manager (`packages`). Read-only; `uninstall` removes an app when asked.

use serde::Serialize;

use crate::safety::SafetyLevel;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSafety {
    pub level: SafetyLevel,
    pub reason: String,
}

/// Where an app came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AppSource {
    /// A desktop app with its own installer (Uninstall registry keys).
    Desktop,
    /// A package from the Microsoft Store.
    Store,
    /// A package that is part of Windows.
    Windows,
    /// A package installed from outside the Store.
    Package,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub publisher: Option<String>,
    pub version: Option<String>,
    /// Unix ms of the install date (registry InstallDate, else the key's last-write time).
    pub installed_ms: Option<i64>,
    pub installed_from_key_time: bool,
    /// Registry EstimatedSize, in bytes.
    pub estimated_size: Option<u64>,
    /// Size of the install folder in bytes: for desktop apps, from the latest scan that
    /// covers it; for packages, measured when the list is read (`packages::measure`).
    pub measured_size: Option<u64>,
    pub measured_entry_id: Option<i64>,
    pub measured_scan_id: Option<i64>,
    pub install_location: Option<String>,
    pub uninstall_command: Option<String>,
    /// Its uninstaller is missing, so Sift offers to remove what's left of it instead.
    pub uninstaller_missing: bool,
    pub modify_available: bool,
    pub windows_installer: bool,
    pub scope: String,
    pub architecture: String,
    pub registry_key: Option<String>,
    pub display_icon: Option<String>,
    /// An icon found elsewhere for an app that registers none. Only for showing: it says
    /// nothing certain about where the app is installed.
    pub found_icon: Option<String>,
    pub help_link: Option<String>,
    pub about_url: Option<String>,
    pub comments: Option<String>,
    /// Why Windows hides it from "Installed apps" (system component, update), if it does.
    pub hidden_reason: Option<String>,
    pub safety: AppSafety,
    pub source: AppSource,
    /// Packages only: the package's full and family names.
    pub package_full_name: Option<String>,
    pub package_family_name: Option<String>,
    /// Packages only: the folder holding the current user's data for it, and its size.
    pub data_location: Option<String>,
    pub data_size: Option<u64>,
}

const RUNTIME_PATTERNS: [&str; 14] = [
    "visual c++",
    "redistributable",
    ".net runtime",
    ".net desktop runtime",
    "windows desktop runtime",
    "asp.net core",
    "microsoft .net",
    "directx",
    "java(tm)",
    "java se",
    "windows software development kit",
    "windows sdk",
    "webview2",
    "vcredist",
];
const HARDWARE_PUBLISHERS: [&str; 11] = [
    "nvidia",
    "advanced micro devices",
    "amd",
    "intel",
    "realtek",
    "synaptics",
    "elan",
    "qualcomm",
    "mediatek",
    "broadcom",
    "dolby",
];
const HARDWARE_WORDS: [&str; 7] = ["driver", "chipset", "graphics", "audio", "bluetooth", "wireless", "management engine"];
const SECURITY_WORDS: [&str; 16] = [
    "avast",
    "avg ",
    "avira",
    "bitdefender",
    "eset",
    "kaspersky",
    "mcafee",
    "norton",
    "malwarebytes",
    "sophos",
    "trend micro",
    "webroot",
    "f-secure",
    "antivirus",
    "internet security",
    "endpoint protection",
];

/// Antivirus and other security software, by lowercase name and publisher.
pub fn is_security_software(name: &str, publisher: &str) -> bool {
    SECURITY_WORDS.iter().any(|w| name.contains(w) || publisher.contains(w.trim()))
}

pub fn classify(name: &str, publisher: Option<&str>, system_component: bool, no_remove: bool, has_uninstaller: bool) -> AppSafety {
    let n = name.to_lowercase();
    let p = publisher.unwrap_or("").to_lowercase();
    let s = |level, reason: &str| AppSafety { level, reason: reason.to_string() };
    if system_component {
        return s(SafetyLevel::Protected, "Windows marks this as a system component. It is normally hidden from the installed apps list.");
    }
    if no_remove {
        return s(SafetyLevel::Protected, "Windows marks this app as non-removable.");
    }
    if n == "microsoft edge" || n.starts_with("microsoft edge webview2") || n == "microsoft edge update" {
        return s(SafetyLevel::Protected, "Part of Windows. Many apps, including Sift, need it to run.");
    }
    if is_security_software(&n, &p) {
        return s(SafetyLevel::Review, "Security software. Make sure other protection is active before removing it.");
    }
    if RUNTIME_PATTERNS.iter().any(|w| n.contains(w)) {
        return s(SafetyLevel::Review, "Shared runtime or component. Other programs may need it, even if you never open it.");
    }
    if HARDWARE_PUBLISHERS.iter().any(|w| p.starts_with(w)) && HARDWARE_WORDS.iter().any(|w| n.contains(w)) {
        return s(SafetyLevel::Review, "Hardware driver or utility. Removing it can disable device features.");
    }
    if !has_uninstaller {
        return s(SafetyLevel::Review, "No uninstaller is registered, so it cannot be removed cleanly.");
    }
    s(SafetyLevel::Safe, "A standard app with its own uninstaller. Sift found no sign that Windows depends on it.")
}

/// Parse a registry InstallDate (YYYYMMDD) to Unix ms at local midnight-ish (UTC).
pub fn parse_install_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[4..6].parse().ok()?;
    let d: i64 = s[6..8].parse().ok()?;
    if !(1980..=2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400_000)
}

#[cfg(windows)]
const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

/// The registry key name in an app id (`HKLM|64|{key}`).
pub fn key_name(id: &str) -> &str {
    id.splitn(3, '|').nth(2).unwrap_or("")
}

/// Whether the app with this id is still listed: its Uninstall key exists and has a name,
/// or its package is still registered for the current user.
#[cfg(windows)]
pub fn still_installed(id: &str) -> bool {
    use crate::winreg::{Hive, Key, View};
    if crate::packages::full_name(id).is_some() {
        return crate::packages::still_installed(id);
    }
    let mut parts = id.splitn(3, '|');
    let (Some(h), Some(v), Some(key)) = (parts.next(), parts.next(), parts.next()) else { return false };
    let hive = if h == "HKLM" { Hive::LocalMachine } else { Hive::CurrentUser };
    let view = if v == "32" { View::Wow64_32 } else { View::Native };
    Key::open(hive, &format!(r"{UNINSTALL}\{key}"), view).is_some_and(|k| k.string("DisplayName").is_some())
}

#[cfg(not(windows))]
pub fn still_installed(_: &str) -> bool {
    false
}

/// The app with this id, read again from Windows.
pub fn find(id: &str) -> Option<InstalledApp> {
    if crate::packages::full_name(id).is_some() {
        return crate::packages::find(id);
    }
    desktop_apps().into_iter().find(|a| a.id == id)
}

/// Every installed app: desktop apps and packages, by name. Package sizes are not measured
/// here (`packages::measure`).
pub fn list() -> Vec<InstalledApp> {
    let mut apps = desktop_apps();
    apps.extend(crate::packages::list());
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

#[cfg(windows)]
pub(crate) fn desktop_apps() -> Vec<InstalledApp> {
    use crate::winreg::{Hive, Key, View};

    let sources = [
        (Hive::LocalMachine, View::Native, "allUsers", "x64"),
        (Hive::LocalMachine, View::Wow64_32, "allUsers", "x86"),
        (Hive::CurrentUser, View::Native, "currentUser", "unknown"),
    ];
    let mut apps: Vec<InstalledApp> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (hive, view, scope, arch) in sources {
        let Some(root) = Key::open(hive, UNINSTALL, view) else { continue };
        for key_name in root.subkey_names() {
            let Some(k) = root.subkey(&key_name, view) else { continue };
            let Some(name) = k.string("DisplayName") else { continue };
            let publisher = k.string("Publisher");
            let version = k.string("DisplayVersion");
            let dedupe = format!("{}|{}|{}", name.to_lowercase(), version.as_deref().unwrap_or(""), publisher.as_deref().unwrap_or(""));
            if !seen.insert(dedupe) {
                continue;
            }
            let system_component = k.dword("SystemComponent") == Some(1);
            let no_remove = k.dword("NoRemove") == Some(1);
            let uninstall = k.string("UninstallString");
            let release_type = k.string("ReleaseType").unwrap_or_default();
            let parent = k.string("ParentKeyName");
            let hidden_reason = if system_component {
                Some("System component".to_string())
            } else if parent.is_some() || matches!(release_type.as_str(), "Security Update" | "Update Rollup" | "Hotfix") {
                Some("Update for another product".to_string())
            } else {
                None
            };
            let (installed_ms, from_key) = match k.string("InstallDate").as_deref().and_then(parse_install_date) {
                Some(ms) => (Some(ms), false),
                None => (k.last_write_ms(), true),
            };
            let install_location = k.string("InstallLocation").map(|s| s.trim_matches('"').trim_end_matches('\\').to_string());
            let safety = classify(&name, publisher.as_deref(), system_component, no_remove, uninstall.is_some());
            apps.push(InstalledApp {
                id: format!("{}|{}|{}", hive.short_name(), if view == View::Native { "64" } else { "32" }, key_name),
                name,
                publisher,
                version,
                installed_ms,
                installed_from_key_time: from_key,
                estimated_size: k.dword("EstimatedSize").filter(|&kb| kb > 0).map(|kb| kb as u64 * 1024),
                measured_size: None,
                measured_entry_id: None,
                measured_scan_id: None,
                install_location: install_location.filter(|s| !s.is_empty()),
                uninstall_command: uninstall,
                uninstaller_missing: false,
                modify_available: k.dword("NoModify") != Some(1) && k.string("ModifyPath").is_some(),
                windows_installer: k.dword("WindowsInstaller") == Some(1),
                scope: scope.to_string(),
                architecture: arch.to_string(),
                registry_key: Some(format!(
                    "{}\\{}{}\\{}",
                    hive.short_name(),
                    if view == View::Wow64_32 { r"SOFTWARE\WOW6432Node" } else { "SOFTWARE" },
                    &UNINSTALL["SOFTWARE".len()..],
                    key_name
                )),
                display_icon: k.string("DisplayIcon"),
                found_icon: None,
                help_link: k.string("HelpLink"),
                about_url: k.string("URLInfoAbout"),
                comments: k.string("Comments"),
                hidden_reason,
                safety,
                source: AppSource::Desktop,
                package_full_name: None,
                package_family_name: None,
                data_location: None,
                data_size: None,
            });
        }
    }
    let dirs = crate::uninstall::program_dirs();
    crate::app_icons::find(&mut apps);
    for a in &mut apps {
        a.uninstaller_missing = crate::uninstall::uninstaller_missing(a, &crate::uninstall::program_exists, &dirs);
    }
    apps
}

#[cfg(not(windows))]
pub(crate) fn desktop_apps() -> Vec<InstalledApp> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_dates_parse() {
        assert_eq!(parse_install_date("19800101"), Some(315_532_800_000));
        assert_eq!(parse_install_date("19700101"), None); // outside the plausible range
        assert_eq!(parse_install_date("20240229"), Some(1_709_164_800_000));
        assert_eq!(parse_install_date("2024-02-29"), None);
        assert_eq!(parse_install_date("20241399"), None);
    }

    #[test]
    fn app_rules() {
        assert_eq!(classify("Microsoft Visual C++ 2015-2022 Redistributable (x64)", Some("Microsoft Corporation"), false, false, true).level, SafetyLevel::Review);
        assert_eq!(classify("NVIDIA Graphics Driver 560.94", Some("NVIDIA Corporation"), false, false, true).level, SafetyLevel::Review);
        assert_eq!(classify("Malwarebytes version 5", Some("Malwarebytes"), false, false, true).level, SafetyLevel::Review);
        assert_eq!(classify("Microsoft Edge WebView2 Runtime", Some("Microsoft Corporation"), false, false, true).level, SafetyLevel::Protected);
        assert_eq!(classify("Some Tool", None, true, false, true).level, SafetyLevel::Protected);
        assert_eq!(classify("7-Zip 24.08 (x64)", Some("Igor Pavlov"), false, false, true).level, SafetyLevel::Safe);
        assert_eq!(classify("Orphan", None, false, false, false).level, SafetyLevel::Review);
    }

    #[cfg(windows)]
    #[test]
    fn lists_apps_on_this_machine() {
        let apps = desktop_apps();
        assert!(!apps.is_empty());
        assert!(apps.iter().all(|a| !a.name.is_empty()));
        assert!(still_installed(&apps[0].id));
        assert!(!still_installed("HKCU|64|Sift-no-such-app-key"));
        assert_eq!(key_name("HKLM|32|{ABC}|x"), "{ABC}|x");
    }
}
