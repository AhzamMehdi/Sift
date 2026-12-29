//! When Windows Update installs updates (the System tab): Windows' default, or delayed.
//!
//! "Delayed" sets the policies Microsoft documents for this (Windows Update client policies):
//! feature updates 365 days after release, quality updates 4 days after. Quality updates are
//! the monthly ones and include security fixes, so those come 4 days late too; the UI says
//! so. Windows Home ignores these policies, so Sift doesn't offer them there. There is no
//! choice that turns updates off.
//!
//! Other update policies (a company's update server, automatic updates turned off by another
//! program) are shown but never changed.

use serde::{Deserialize, Serialize};

use crate::changes::{Change, RegData, value_text};
use crate::error::{AppError, AppResult};
use crate::tweaks::{Hive, Read, Val, Write, holds};

const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
const AUTO: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU";
/// Policies from a device management service (Intune and others).
const MDM: &str = r"SOFTWARE\Microsoft\PolicyManager\current\device\Update";

const FEATURE_DAYS: u32 = 365;
const QUALITY_DAYS: u32 = 4;

/// The values Sift sets for "delayed" and removes for the default.
const DELAY: [(&str, u32); 4] = [
    ("DeferFeatureUpdates", 1),
    ("DeferFeatureUpdatesPeriodInDays", FEATURE_DAYS),
    ("DeferQualityUpdates", 1),
    ("DeferQualityUpdatesPeriodInDays", QUALITY_DAYS),
];

/// Other policies that change when or whether updates arrive.
const OTHERS: [(&str, &str); 14] = [
    (POLICY, "BranchReadinessLevel"),
    (POLICY, "PauseFeatureUpdatesStartTime"),
    (POLICY, "PauseQualityUpdatesStartTime"),
    (POLICY, "TargetReleaseVersion"),
    (POLICY, "TargetReleaseVersionInfo"),
    (POLICY, "ProductVersion"),
    (POLICY, "WUServer"),
    (POLICY, "DisableWindowsUpdateAccess"),
    (POLICY, "DoNotConnectToWindowsUpdateInternetLocations"),
    (AUTO, "NoAutoUpdate"),
    (AUTO, "AUOptions"),
    (AUTO, "UseWUServer"),
    (MDM, "DeferFeatureUpdatesPeriodInDays"),
    (MDM, "DeferQualityUpdatesPeriodInDays"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Windows decides: no delay is set.
    Default,
    /// Sift's delays.
    Delayed,
    /// Other delays, set by another program or an organization.
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyValue {
    pub key: String,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    pub mode: Mode,
    pub feature_days: u32,
    pub quality_days: u32,
    /// The delay values set now.
    pub delays: Vec<PolicyValue>,
    /// Other update policies set on this PC, which Sift leaves alone.
    pub others: Vec<PolicyValue>,
    /// When a pause made in Windows Update ends (ISO 8601); may be in the past.
    pub paused_until: Option<String>,
    /// Why updates can't be delayed here, if they can't.
    pub unavailable: Option<String>,
}

fn read_value(r: &dyn Read, key: &str, name: &str) -> Option<PolicyValue> {
    let data: RegData = r.value(Hive::Machine, key, name)?;
    Some(PolicyValue { key: format!(r"HKLM\{key}"), name: name.into(), value: value_text(Some(&data)) })
}

pub fn mode(r: &dyn Read) -> Mode {
    let now = DELAY.map(|(name, _)| r.value(Hive::Machine, POLICY, name));
    if now.iter().all(Option::is_none) {
        Mode::Default
    } else if now.iter().zip(DELAY).all(|(v, (_, want))| holds(v.as_ref(), Val::Dword(want))) {
        Mode::Delayed
    } else {
        Mode::Custom
    }
}

/// Does this edition (`EditionID`) follow the delay policies? Microsoft lists Pro,
/// Enterprise, Education and IoT Enterprise.
fn unavailable(edition: &str) -> Option<String> {
    let known = ["Professional", "Enterprise", "Education", "IoTEnterprise"];
    if known.iter().any(|e| edition.starts_with(e)) {
        return None;
    }
    Some(if edition.starts_with("Core") {
        "Windows Home doesn't support delaying updates this way. You can pause them for a few weeks in Windows Update.".into()
    } else {
        "This edition of Windows doesn't support delaying updates this way.".into()
    })
}

pub fn read(r: &dyn Read, edition: &str, paused_until: Option<String>) -> UpdateSettings {
    UpdateSettings {
        mode: mode(r),
        feature_days: FEATURE_DAYS,
        quality_days: QUALITY_DAYS,
        delays: DELAY.iter().filter_map(|(name, _)| read_value(r, POLICY, name)).collect(),
        others: OTHERS.iter().filter_map(|(key, name)| read_value(r, key, name)).collect(),
        paused_until,
        unavailable: unavailable(edition),
    }
}

fn plan(mode: Mode) -> AppResult<Vec<Write>> {
    match mode {
        Mode::Default => Ok(DELAY.iter().map(|&(name, _)| Write::Delete { hive: Hive::Machine, key: POLICY, name }).collect()),
        Mode::Delayed => Ok(DELAY.iter().map(|&(name, n)| Write::Set { hive: Hive::Machine, key: POLICY, name, val: Val::Dword(n) }).collect()),
        Mode::Custom => Err(AppError::InvalidInput("Choose Windows' default or delayed updates.".into())),
    }
}

/// Check a choice before anything is written. Going back to the default is always allowed.
fn check(mode: Mode, acknowledge: bool, edition: &str) -> AppResult<Vec<Write>> {
    if mode == Mode::Delayed {
        if let Some(why) = unavailable(edition) {
            return Err(AppError::InvalidInput(why));
        }
        if !acknowledge {
            return Err(AppError::InvalidInput("Confirm that you've read what delaying updates means, then try again. Nothing was changed.".into()));
        }
    }
    plan(mode)
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::tweaks::{Live, execute};
    use crate::winreg::{self, Key, View};

    fn edition() -> String {
        Key::open(winreg::Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", View::Native)
            .and_then(|k| k.string("EditionID"))
            .unwrap_or_default()
    }

    pub fn get() -> UpdateSettings {
        let paused = Key::open(winreg::Hive::LocalMachine, r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", View::Native)
            .and_then(|k| k.string("PauseUpdatesExpiryTime"));
        read(&Live, &edition(), paused)
    }

    /// Returns the registry changes made. If one fails, the ones before it are put back.
    pub fn set(mode: Mode, acknowledge: bool) -> AppResult<Vec<Change>> {
        let writes = check(mode, acknowledge, &edition())?;
        crate::jobs::ensure_admin("change how Windows updates")?;
        let mut made = Vec::new();
        for w in &writes {
            match execute(w) {
                Ok(change) => made.extend(change),
                Err(e) => {
                    for change in made.iter().rev() {
                        if let Err(e) = crate::changes::revert(change) {
                            tracing::warn!(error = %e, "could not put an update setting back");
                        }
                    }
                    return Err(AppError::InvalidInput(format!("{e} Nothing was changed.")));
                }
            }
        }
        tracing::info!(?mode, changes = made.len(), "update settings changed");
        Ok(made)
    }
}

#[cfg(windows)]
pub use win::{get, set};

#[cfg(not(windows))]
pub fn get() -> UpdateSettings {
    struct Nothing;
    impl Read for Nothing {
        fn value(&self, _: Hive, _: &str, _: &str) -> Option<RegData> {
            None
        }
    }
    read(&Nothing, "", None)
}

#[cfg(not(windows))]
pub fn set(mode: Mode, acknowledge: bool) -> AppResult<Vec<Change>> {
    check(mode, acknowledge, "")?;
    Err(AppError::InvalidInput("Windows Update exists only on Windows.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake(Vec<(&'static str, &'static str, RegData)>);

    impl Read for Fake {
        fn value(&self, hive: Hive, key: &str, name: &str) -> Option<RegData> {
            assert_eq!(hive, Hive::Machine);
            self.0.iter().find(|(k, n, _)| *k == key && *n == name).map(|(_, _, d)| d.clone())
        }
    }

    fn after(mode: Mode) -> Fake {
        let set = plan(mode).unwrap().into_iter().filter_map(|w| match w {
            Write::Set { key, name, val, .. } => Some((key, name, val.data())),
            _ => None,
        });
        Fake(set.collect())
    }

    #[test]
    fn modes_read_back_as_set() {
        assert_eq!(mode(&after(Mode::Default)), Mode::Default);
        assert_eq!(mode(&after(Mode::Delayed)), Mode::Delayed);
        // Another number of days, or only some of the values.
        let mut other = after(Mode::Delayed);
        other.0[3].2 = Val::Dword(30).data();
        assert_eq!(mode(&other), Mode::Custom);
        assert_eq!(mode(&Fake(vec![(POLICY, "DeferQualityUpdates", Val::Dword(1).data())])), Mode::Custom);
        assert!(plan(Mode::Custom).is_err());
    }

    #[test]
    fn default_removes_only_the_delays() {
        let names: Vec<_> = plan(Mode::Default)
            .unwrap()
            .iter()
            .map(|w| match w {
                Write::Delete { hive: Hive::Machine, key, name } => {
                    assert_eq!(*key, POLICY);
                    *name
                }
                w => panic!("{w:?}"),
            })
            .collect();
        assert_eq!(names, DELAY.map(|(n, _)| n));
        assert!(OTHERS.iter().all(|(key, name)| *key != POLICY || !names.contains(name)));
    }

    #[test]
    fn shows_other_policies() {
        let s = read(&Fake(vec![(AUTO, "NoAutoUpdate", Val::Dword(1).data())]), "Professional", None);
        assert_eq!(s.mode, Mode::Default);
        assert_eq!((s.others[0].name.as_str(), s.others[0].value.as_str()), ("NoAutoUpdate", "1"));
    }

    #[test]
    fn editions_and_confirmation() {
        for ok in ["Professional", "ProfessionalWorkstation", "Enterprise", "EnterpriseS", "Education", "IoTEnterprise"] {
            assert_eq!(unavailable(ok), None, "{ok}");
        }
        for no in ["Core", "CoreSingleLanguage", "CoreCountrySpecific", "ServerStandard", ""] {
            assert!(unavailable(no).is_some(), "{no}");
            assert!(check(Mode::Delayed, true, no).is_err(), "{no}");
            assert!(check(Mode::Default, false, no).is_ok(), "{no}");
        }
        assert!(check(Mode::Delayed, false, "Professional").is_err());
        assert!(check(Mode::Delayed, true, "Professional").is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn reads_this_pc() {
        let s = get();
        println!("{s:#?}");
        assert_eq!(s.mode == Mode::Default, s.delays.is_empty());
        if !crate::platform::is_elevated() && s.unavailable.is_none() {
            assert!(matches!(set(Mode::Delayed, true), Err(AppError::NeedsAdmin(_))));
        }
    }
}
