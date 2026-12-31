//! Planning and watching only. These never start a real uninstaller.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use crate::apps::{AppSafety, AppSource};

fn app(id: &str, level: SafetyLevel, uninstall: Option<&str>, msi: bool) -> InstalledApp {
    InstalledApp {
        id: id.into(),
        name: "Example App".into(),
        publisher: Some("Example".into()),
        version: Some("1.0".into()),
        installed_ms: None,
        installed_from_key_time: false,
        estimated_size: Some(5_000),
        measured_size: None,
        measured_entry_id: None,
        measured_scan_id: None,
        install_location: Some(r"C:\Program Files\Example".into()),
        uninstall_command: uninstall.map(String::from),
        uninstaller_missing: false,
        modify_available: false,
        windows_installer: msi,
        scope: "allUsers".into(),
        architecture: "x64".into(),
        registry_key: None,
        display_icon: None,
        found_icon: None,
        help_link: None,
        about_url: None,
        comments: None,
        hidden_reason: None,
        safety: AppSafety { level, reason: "Because.".into() },
        source: AppSource::Desktop,
        package_full_name: None,
        package_family_name: None,
        data_location: None,
        data_size: None,
    }
}

const PACKAGE: &str = "Contoso.Notes_2.1.0.0_x64__8wekyb3d8bbwe";

fn package(level: SafetyLevel) -> InstalledApp {
    InstalledApp {
        source: AppSource::Store,
        package_full_name: Some(PACKAGE.into()),
        package_family_name: Some("Contoso.Notes_8wekyb3d8bbwe".into()),
        measured_size: Some(4_000),
        data_size: Some(1_000),
        estimated_size: None,
        scope: "currentUser".into(),
        install_location: Some(format!(r"C:\Program Files\WindowsApps\{PACKAGE}")),
        ..app(&crate::packages::id_for(PACKAGE), level, None, false)
    }
}

const SYS: &str = r"C:\Windows\System32";
const ALIASES: &str = r"C:\Users\a\AppData\Local\Microsoft\WindowsApps";
const CODE: &str = "{8A69D345-D564-463C-AFF1-A69D9E530F96}";

fn on_disk(p: &Path) -> bool {
    [
        r"C:\Program Files\Example\uninst.exe",
        r"C:\Windows\System32\msiexec.exe",
        r"C:\Windows\System32\MsiExec.exe",
        r"C:\Users\a\AppData\Local\Microsoft\WindowsApps\winget.exe",
    ]
        .iter()
        .any(|f| p.to_string_lossy().eq_ignore_ascii_case(f))
}

fn planned(a: &InstalledApp, ack: bool) -> AppResult<Plan> {
    plan(a, ack, &on_disk, &[PathBuf::from(SYS), PathBuf::from(ALIASES)])
}

#[test]
fn product_codes() {
    assert!(is_product_code(CODE));
    assert!(!is_product_code("{8A69D345-D564-463C-AFF1-A69D9E530F9}"));
    assert!(!is_product_code("8A69D345-D564-463C-AFF1-A69D9E530F96XX"));
    assert!(!is_product_code("{8A69D345xD564-463C-AFF1-A69D9E530F96}"));
    assert!(!is_product_code("Example App"));
}

#[test]
fn runs_the_registered_uninstaller() {
    let a = app("HKLM|64|Example", SafetyLevel::Safe, Some(r#""C:\Program Files\Example\uninst.exe" /lang=en"#), false);
    let p = planned(&a, false).unwrap();
    assert_eq!(p.program, Path::new(r"C:\Program Files\Example\uninst.exe"));
    assert_eq!(p.arguments, "/lang=en");
    assert_eq!(p.command_line(), r#""C:\Program Files\Example\uninst.exe" /lang=en"#);
    // Unquoted paths with spaces are found too.
    let a = app("HKLM|64|Example", SafetyLevel::Safe, Some(r"C:\Program Files\Example\uninst.exe /S"), false);
    assert_eq!(planned(&a, false).unwrap().arguments, "/S");
}

#[test]
fn msi_apps_use_msiexec_remove_from_system32() {
    let key = format!("HKLM|64|{CODE}");
    let a = app(&key, SafetyLevel::Safe, Some(&format!("MsiExec.exe /I{CODE}")), true);
    let p = planned(&a, false).unwrap();
    assert_eq!(p.program, Path::new(SYS).join("msiexec.exe"));
    assert_eq!(p.arguments, format!("/x {CODE}"));
    // Not flagged as MSI, but its command is msiexec /I: still removes rather than repairs.
    let a = app("HKCU|64|Example", SafetyLevel::Safe, Some(&format!("MsiExec.exe /I{CODE}")), false);
    let p = planned(&a, false).unwrap();
    assert!(p.program.starts_with(SYS), "bare names resolve to System32: {}", p.program.display());
    assert_eq!(p.arguments, format!("/x{CODE}"));
}

#[test]
fn bare_names_come_only_from_system32_and_app_aliases() {
    let a = app("HKCU|64|pnpm", SafetyLevel::Safe, Some("winget uninstall --product-code pnpm.pnpm_Microsoft.Winget.Source_8wekyb3d8bbwe"), false);
    let p = planned(&a, false).unwrap();
    assert_eq!(p.program, Path::new(ALIASES).join("winget.exe"));
    assert_eq!(p.arguments, "uninstall --product-code pnpm.pnpm_Microsoft.Winget.Source_8wekyb3d8bbwe");
    // A bare name found in neither folder is refused, even if it is somewhere on PATH.
    let a = app("HKCU|64|x", SafetyLevel::Safe, Some("python.exe -m uninstall"), false);
    assert!(planned(&a, false).unwrap_err().to_string().contains(r"C:\Windows\System32\python.exe"));
}

#[cfg(windows)]
#[test]
fn app_aliases_count_as_programs() {
    // A real app execution alias, if this PC has one; skipped otherwise.
    let Ok(local) = std::env::var("LOCALAPPDATA") else { return };
    let aliases = PathBuf::from(local).join(r"Microsoft\WindowsApps");
    let Some(alias) = std::fs::read_dir(&aliases).ok().and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "exe")))
    else {
        return;
    };
    assert!(program_exists(&alias), "{}", alias.display());
    assert!(!program_exists(&aliases), "folders are not programs");
}

#[test]
fn protected_review_and_missing_uninstallers_are_refused() {
    let cmd = Some(r#""C:\Program Files\Example\uninst.exe""#);
    assert!(planned(&app("HKLM|64|E", SafetyLevel::Protected, cmd, false), true).is_err());
    let review = app("HKLM|64|E", SafetyLevel::Review, cmd, false);
    assert!(planned(&review, false).is_err());
    assert!(planned(&review, true).is_ok());
    assert!(planned(&app("HKLM|64|E", SafetyLevel::Safe, None, false), false).is_err());
    let gone = app("HKLM|64|E", SafetyLevel::Safe, Some(r#""C:\Program Files\Gone\uninst.exe""#), false);
    let err = planned(&gone, false).unwrap_err().to_string();
    assert!(err.contains("wasn't found"), "{err}");
}

#[test]
fn packages_are_removed_by_windows_after_the_same_checks() {
    let dirs = [PathBuf::from(SYS)];
    assert_eq!(uninstaller(&package(SafetyLevel::Safe), false, &on_disk, &dirs).unwrap(), Uninstaller::Package(PACKAGE.into()));
    assert!(uninstaller(&package(SafetyLevel::Protected), true, &on_disk, &dirs).is_err());
    assert!(uninstaller(&package(SafetyLevel::Review), false, &on_disk, &dirs).is_err());
    assert!(uninstaller(&package(SafetyLevel::Review), true, &on_disk, &dirs).is_ok());
    // Never through an uninstaller command, even if one were somehow set.
    let mut odd = package(SafetyLevel::Safe);
    odd.uninstall_command = Some(r#""C:\Program Files\Example\uninst.exe""#.into());
    assert!(plan(&odd, false, &on_disk, &dirs).is_err());
    assert!(matches!(uninstaller(&odd, false, &on_disk, &dirs), Ok(Uninstaller::Package(_))));
    // Desktop apps still get their own uninstaller.
    let desktop = app("HKLM|64|Example", SafetyLevel::Safe, Some(r#""C:\Program Files\Example\uninst.exe""#), false);
    assert!(matches!(uninstaller(&desktop, false, &on_disk, &dirs), Ok(Uninstaller::Program(_))));
}

#[test]
fn never_uninstalls_itself() {
    let mut a = app("HKCU|64|Sift", SafetyLevel::Safe, Some(r#""C:\Program Files\Example\uninst.exe""#), false);
    a.name = "Sift".into();
    assert!(planned(&a, false).unwrap_err().to_string().contains("itself"));
}

#[test]
fn watching_reports_removal_and_exit_once() {
    let polls = Cell::new(0);
    let exits = Cell::new(0);
    let removed = watch_loop(
        || {
            polls.set(polls.get() + 1);
            polls.get() < 4 // gone on the fourth check
        },
        || true,
        || exits.set(exits.get() + 1),
        Duration::ZERO,
        Duration::from_secs(5),
    );
    assert!(removed);
    assert_eq!(exits.get(), 1, "the exit is reported once");
}

#[test]
fn watching_gives_up_after_the_limit() {
    let removed = watch_loop(|| true, || false, || panic!("never exited"), Duration::from_millis(1), Duration::from_millis(20));
    assert!(!removed);
}

#[test]
fn logs_to_the_removal_history() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("t.sqlite");
    crate::db::init(&db).unwrap();
    let conn = crate::db::open(&db).unwrap();
    let a = app("HKLM|64|E", SafetyLevel::Safe, None, false);
    log(&conn, &a, true, None).unwrap();
    log(&conn, &a, false, None).unwrap();
    let entries = crate::removal::recent_log(&conn, 10).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!((entries[1].outcome.as_str(), entries[1].mode.as_str(), entries[1].bytes), ("removed", "uninstall", 5_000));
    assert_eq!(entries[1].path, r"C:\Program Files\Example");
    assert_eq!((entries[0].outcome.as_str(), entries[0].bytes), ("skipped", 0));

    // Packages: their files and data are freed; Windows' reason is kept when one stays.
    let p = package(SafetyLevel::Safe);
    log(&conn, &p, true, None).unwrap();
    log(&conn, &p, false, Some("The app is in use.")).unwrap();
    let entries = crate::removal::recent_log(&conn, 10).unwrap();
    let message = |i: usize| entries[i].message.clone().unwrap_or_default();
    assert_eq!((entries[1].outcome.as_str(), entries[1].bytes), ("removed", 5_000));
    assert!(message(1).contains("Windows removed the package"), "{}", message(1));
    assert!(message(0).ends_with("still installed: The app is in use."), "{}", message(0));
}

/// Opt-in, read-only: plan (never launch) an uninstall for every app on this PC.
/// `cargo test real_apps_plan -- --ignored --nocapture`
#[cfg(windows)]
#[test]
#[ignore]
fn real_apps_plan() {
    let dirs = program_dirs();
    let apps = crate::apps::list();
    let mut ok = 0;
    for a in &apps {
        match uninstaller(a, true, &program_exists, &dirs) {
            Ok(Uninstaller::Program(p)) => {
                ok += 1;
                println!("OK    {} -> {}", a.name, p.command_line());
            }
            Ok(Uninstaller::Package(full)) => {
                ok += 1;
                println!("OK    {} -> remove package {full}", a.name);
            }
            Err(e) => println!("NO    {} ({:?}): {e}", a.name, a.safety.level),
        }
    }
    println!("{ok} of {} apps can be uninstalled", apps.len());
}
