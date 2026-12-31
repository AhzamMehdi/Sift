//! The drivers on this PC, and devices without a working one (PC Setup > Drivers).
//!
//! Read-only, from WMI. New drivers come from Windows Update (`wu.rs`). `backup` copies the
//! drivers added to Windows into a folder with Windows' own pnputil, and changes nothing.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::jobs::{self, JobProgress};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledDriver {
    /// The device.
    pub name: String,
    /// Windows' device class in capitals, such as `DISPLAY`.
    pub class: String,
    pub provider: String,
    pub version: String,
    /// None when the maker gave a placeholder: some set a date decades ago on purpose, so
    /// that any other driver is preferred.
    pub date_ms: Option<i64>,
    pub hardware_id: String,
    pub inf: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProblemDevice {
    /// Windows' id for the device.
    pub id: String,
    pub name: String,
    /// Device Manager's problem code.
    pub code: u32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverList {
    pub drivers: Vec<InstalledDriver>,
    pub problems: Vec<ProblemDevice>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverBackup {
    pub folder: String,
    pub drivers: usize,
}

/// Days since 1 January 1970 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A WMI date (`20261128000000.******+***`), unless it's a placeholder. Windows' own
/// drivers all say 21 June 2006, and Intel's chipset ones 18 July 1968.
fn driver_date(s: &str) -> Option<i64> {
    let part = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (part(0..4)?, part(4..6)?, part(6..8)?);
    (y >= 2007 && (1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d) * 86_400_000)
}

/// Rows of DeviceName, DeviceClass, DriverProviderName, DriverVersion, DriverDate,
/// HardWareID, InfName.
fn installed(rows: Vec<Vec<Option<String>>>) -> Vec<InstalledDriver> {
    let mut out: Vec<InstalledDriver> = rows
        .into_iter()
        .filter_map(|r| {
            let mut r = r.into_iter().map(|v| v.unwrap_or_default().trim().to_string());
            let mut next = || r.next().unwrap_or_default();
            let (name, class, provider, version, date, hardware_id, inf) = (next(), next(), next(), next(), next(), next(), next());
            // Windows' own drivers come and go with Windows, so they aren't listed.
            let own = provider.is_empty() || provider.eq_ignore_ascii_case("Microsoft");
            (!own && !name.is_empty() && !version.is_empty()).then(|| InstalledDriver { name, class, provider, version, date_ms: driver_date(&date), hardware_id, inf })
        })
        .collect();
    out.sort_by(|a, b| a.class.cmp(&b.class).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.version.cmp(&b.version)));
    // A PC can have the same part several times.
    out.dedup_by(|a, b| a.name == b.name && a.version == b.version && a.inf == b.inf);
    out
}

fn problem(code: u32) -> Option<&'static str> {
    Some(match code {
        // Working, turned off by the user, or unplugged: nothing to fix.
        0 | 22 | 24 | 45 => return None,
        1 | 18 => "Its driver isn't set up properly and has to be installed again.",
        3 | 39 => "Its driver is damaged or missing.",
        10 => "The device can't start.",
        12 => "It can't get the resources it needs, because another device uses them.",
        14 => "It works again after the PC restarts.",
        28 => "It has no driver installed.",
        31 | 32 | 37 => "Windows can't load its driver.",
        43 => "The device reported a problem, and Windows stopped it.",
        48 => "Its driver is blocked because it's known to cause problems.",
        52 => "Windows can't check the signature of its driver.",
        _ => "Windows reports a problem with it. Device Manager has the details.",
    })
}

/// Rows of Name, DeviceID, ConfigManagerErrorCode.
fn problems(rows: Vec<Vec<Option<String>>>) -> Vec<ProblemDevice> {
    rows.into_iter()
        .filter_map(|r| {
            let [name, id, code] = <[Option<String>; 3]>::try_from(r).ok()?;
            let code = code?.parse().ok()?;
            let id = id?;
            let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Unknown device".into());
            Some(ProblemDevice { reason: problem(code)?.into(), id, name, code })
        })
        .collect()
}

#[cfg(windows)]
pub fn list() -> AppResult<DriverList> {
    use crate::wmi::{self, Failure};
    let ask = |wql, properties: &[&str]| {
        wmi::query(wql, properties).map_err(|e| match e {
            Failure::TimedOut => AppError::Internal("Windows took too long to list its drivers. Try Refresh.".into()),
            Failure::Windows(why) => AppError::Internal(format!("Windows couldn't list its drivers ({why}).")),
        })
    };
    let drivers = ask(
        "SELECT DeviceName, DeviceClass, DriverProviderName, DriverVersion, DriverDate, HardWareID, InfName FROM Win32_PnPSignedDriver",
        &["DeviceName", "DeviceClass", "DriverProviderName", "DriverVersion", "DriverDate", "HardWareID", "InfName"],
    )?;
    let devices = ask(
        "SELECT Name, DeviceID, ConfigManagerErrorCode FROM Win32_PnPEntity WHERE ConfigManagerErrorCode <> 0",
        &["Name", "DeviceID", "ConfigManagerErrorCode"],
    )?;
    Ok(DriverList { drivers: installed(drivers), problems: problems(devices) })
}

#[cfg(not(windows))]
pub fn list() -> AppResult<DriverList> {
    Ok(DriverList { drivers: installed(Vec::new()), problems: problems(Vec::new()) })
}

/// A folder in `parent` that doesn't exist yet: "Sift driver backup", then "… (2)".
fn new_folder(parent: &Path) -> PathBuf {
    const NAME: &str = "Sift driver backup";
    std::iter::once(parent.join(NAME)).chain((2..).map(|n| parent.join(format!("{NAME} ({n})")))).find(|p| !p.exists()).unwrap_or_else(|| parent.join(NAME))
}

/// Copy every driver added to Windows into a new folder in `documents`.
pub fn backup(documents: &Path, on_progress: &mut dyn FnMut(JobProgress)) -> AppResult<DriverBackup> {
    jobs::ensure_admin("copy drivers")?;
    let folder = new_folder(documents);
    std::fs::create_dir_all(&folder)?;
    let text = folder.to_string_lossy().into_owned();
    let done = jobs::run(jobs::PNPUTIL, &["/export-driver", "*", &text], on_progress);
    // One folder per driver.
    let drivers = std::fs::read_dir(&folder).map(|d| d.flatten().filter(|e| e.path().is_dir()).count()).unwrap_or(0);
    if drivers == 0 {
        // Only removes an empty folder.
        let _ = std::fs::remove_dir(&folder);
    }
    let done = done?;
    match (done.code, drivers) {
        (0, 1..) => Ok(DriverBackup { folder: text, drivers }),
        (_, 0) => Err(AppError::InvalidInput(format!("Windows copied no drivers. {}", done.summary.last().map_or("", String::as_str)))),
        (code, _) => Err(AppError::InvalidInput(format!("Windows copied {drivers} drivers to {text}, but not all of them (code {code})."))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(values: &[&str]) -> Vec<Option<String>> {
        values.iter().map(|v| (!v.is_empty()).then(|| v.to_string())).collect()
    }

    #[test]
    fn dates() {
        assert_eq!(driver_date("20261128000000.******+***"), Some(1_795_824_000_000));
        assert_eq!(driver_date("20240229000000.******+***"), Some(1_709_164_800_000));
        for none in ["19680718000000.******+***", "20060621000000.******+***", "", "2026", "20261328000000"] {
            assert_eq!(driver_date(none), None, "{none}");
        }
    }

    #[test]
    fn lists_only_added_drivers_once() {
        let d = |name, provider, version| row(&[name, "SYSTEM", provider, version, "20260101000000.0", "PCI\\X", "oem1.inf"]);
        let listed = installed(vec![
            d("Port", "INTEL", "10.1"),
            d("Fan", "Lenovo", "2.2"),
            d("Port", "INTEL", "10.1"),
            d("Volume", "Microsoft", "10.0"),
            d("Headphones", "", ""),
            d("", "INTEL", "1"),
        ]);
        assert_eq!(listed.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Fan", "Port"]);
    }

    #[test]
    fn problems_leave_out_devices_that_are_off() {
        let found = problems(vec![row(&["", "ROOT\\HIDCLASS\\0000", "28"]), row(&["Camera", "USB\\1", "22"]), row(&["Card", "PCI\\1", "43"])]);
        assert_eq!(found.iter().map(|p| (p.name.as_str(), p.code)).collect::<Vec<_>>(), [("Unknown device", 28), ("Card", 43)]);
    }

    #[test]
    fn backups_never_share_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let first = new_folder(dir.path());
        assert!(first.ends_with("Sift driver backup"));
        std::fs::create_dir(&first).unwrap();
        assert!(new_folder(dir.path()).ends_with("Sift driver backup (2)"));
    }

    #[cfg(windows)]
    #[test]
    fn reads_this_pc() {
        let started = std::time::Instant::now();
        let l = list().unwrap();
        println!("{} drivers, {:?}, in {:?}", l.drivers.len(), l.problems, started.elapsed());
        assert!(l.drivers.iter().all(|d| !d.name.is_empty() && !d.version.is_empty()));
        if !crate::platform::is_elevated() {
            let dir = tempfile::tempdir().unwrap();
            assert!(matches!(backup(dir.path(), &mut |_| {}), Err(AppError::NeedsAdmin(_))));
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
}
