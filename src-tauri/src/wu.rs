//! Finding and installing updates and drivers through Windows Update (PC Setup).
//!
//! This is the Windows Update Agent, the API behind Settings > Windows Update. Everything
//! it offers is signed and matched to this PC's hardware by Microsoft and the hardware's
//! maker, which is why Sift gets drivers here rather than from a driver site. The update
//! service does the downloading and installing; Sift only asks, and only when the user does.
//!
//! The UI names an update by its Windows Update identity (`<guid>|<revision>`). `install`
//! checks that form and looks the update up again, so nothing else reaches a search.

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::jobs::JobProgress;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Driver,
    /// Security, quality and other updates for Windows and Microsoft programs.
    Update,
    /// A new version of Windows.
    Upgrade,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverFacts {
    /// Windows' device class, such as `Display` or `Firmware`. Not translated.
    pub class: String,
    /// The device it's for.
    pub model: String,
    pub manufacturer: String,
    pub hardware_id: String,
    pub date_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateItem {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub description: String,
    /// Windows Update lists it as optional: previews, and drivers it doesn't install itself.
    pub optional: bool,
    /// Firmware for the PC or a device (BIOS, embedded controller).
    pub firmware: bool,
    /// Bytes, for drivers. Windows reports every possible file for its own updates, many
    /// times what is downloaded, so there is no size for those.
    pub size: Option<u64>,
    /// Knowledge base article numbers.
    pub articles: Vec<String>,
    pub driver: Option<DriverFacts>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepReport {
    /// The PC has to restart to finish.
    pub restart: bool,
}

/// Every update Windows Update has for this PC, except ones the user hid. Without a
/// deployment action, a search leaves the optional ones out.
const AVAILABLE: &str = "(IsInstalled=0 and IsHidden=0 and DeploymentAction='Installation') or (IsInstalled=0 and IsHidden=0 and DeploymentAction='OptionalInstallation')";

/// Windows Update's category for new versions of Windows.
const UPGRADES: &str = "3689bdc8-b205-4af4-8d4a-a63924c5e9d5";

/// Take apart `<guid>|<revision>`, refusing anything else.
fn parse_id(id: &str) -> Option<(&str, u32)> {
    let (guid, revision) = id.split_once('|')?;
    let shaped = guid.len() == 36
        && guid.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() });
    let digits = !revision.is_empty() && revision.bytes().all(|b| b.is_ascii_digit());
    (shaped && digits).then_some(())?;
    Some((guid, revision.parse().ok()?))
}

/// An OLE date (days since 30 December 1899) as Unix milliseconds.
fn ole_date_ms(days: f64) -> Option<i64> {
    (days > 1.0 && days < 200_000.0).then(|| ((days - 25_569.0) * 86_400_000.0) as i64)
}

/// What an error from Windows Update means.
fn explain(code: u32) -> String {
    match code {
        // Name lookups, connections, timeouts and HTTP trouble.
        0x8024_4007..=0x8024_4035 | 0x8024_5001..=0x8024_50FF | 0x8007_2EE0..=0x8007_2EFF | 0x8007_2F00..=0x8007_2FFF => {
            format!("Windows Update couldn't be reached. Check the internet connection, then try again (error {code:#x}).")
        }
        0x8024_0044 | 0x8007_0005 => "Windows only lets an administrator install updates. Sift isn't running as administrator.".into(),
        0x8024_0016 => "Windows is already installing something, or needs a restart first. Wait for it to finish or restart the PC, then try again.".into(),
        0x8007_0422 => "The Windows Update service is turned off on this PC.".into(),
        0x8024_002E | 0x8024_0025 => "This PC's organization doesn't allow updates from Windows Update.".into(),
        0x8024_0017 | 0x8024_0022 => format!("Windows says this update doesn't apply to this PC, or none of it could be installed (error {code:#x})."),
        0x8007_0070 => "There isn't enough free disk space.".into(),
        0x8024_200B | 0x8007_0643 => format!("The update's own installer failed (error {code:#x})."),
        code => format!("Windows Update stopped with error {code:#x}."),
    }
}

#[cfg(windows)]
mod win {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use windows::Win32::Foundation::{DECIMAL, VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::Win32::System::UpdateAgent::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{BSTR, IUnknown, Interface, Ref, implement};

    use super::*;
    use crate::wmi::Com;

    fn failed(e: windows::core::Error) -> AppError {
        let code = e.code().0 as u32;
        tracing::warn!(code = format!("{code:#x}"), error = %e, "Windows Update error");
        AppError::InvalidInput(explain(code))
    }

    /// Windows Update calls these when something happens. Sift asks for progress itself, so
    /// there is nothing to do in them, but Windows wants them to exist.
    #[implement(IDownloadProgressChangedCallback, IDownloadCompletedCallback)]
    struct DownloadEvents;
    impl IDownloadProgressChangedCallback_Impl for DownloadEvents_Impl {
        fn Invoke(&self, _: Ref<IDownloadJob>, _: Ref<IDownloadProgressChangedCallbackArgs>) -> windows::core::Result<()> {
            Ok(())
        }
    }
    impl IDownloadCompletedCallback_Impl for DownloadEvents_Impl {
        fn Invoke(&self, _: Ref<IDownloadJob>, _: Ref<IDownloadCompletedCallbackArgs>) -> windows::core::Result<()> {
            Ok(())
        }
    }
    #[implement(IInstallationProgressChangedCallback, IInstallationCompletedCallback)]
    struct InstallEvents;
    impl IInstallationProgressChangedCallback_Impl for InstallEvents_Impl {
        fn Invoke(&self, _: Ref<IInstallationJob>, _: Ref<IInstallationProgressChangedCallbackArgs>) -> windows::core::Result<()> {
            Ok(())
        }
    }
    impl IInstallationCompletedCallback_Impl for InstallEvents_Impl {
        fn Invoke(&self, _: Ref<IInstallationJob>, _: Ref<IInstallationCompletedCallbackArgs>) -> windows::core::Result<()> {
            Ok(())
        }
    }

    // SAFETY for the functions below: COM is initialised (`Com`) by `available` and
    // `install`, which outlive every object used here, and all pointers are valid.

    unsafe fn session() -> windows::core::Result<IUpdateSession> {
        unsafe {
            let s: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_ALL)?;
            s.SetClientApplicationID(&BSTR::from("Sift"))?;
            Ok(s)
        }
    }

    unsafe fn search(session: &IUpdateSession, criteria: &str, online: bool) -> windows::core::Result<IUpdateCollection> {
        unsafe {
            let searcher = session.CreateUpdateSearcher()?;
            searcher.SetOnline(if online { VARIANT_TRUE } else { VARIANT_FALSE })?;
            searcher.Search(&BSTR::from(criteria))?.Updates()
        }
    }

    fn text(r: windows::core::Result<BSTR>) -> String {
        r.map(|s| s.to_string().trim().to_string()).unwrap_or_default()
    }

    fn yes(r: windows::core::Result<VARIANT_BOOL>) -> bool {
        r.is_ok_and(VARIANT_BOOL::as_bool)
    }

    fn bytes(d: DECIMAL) -> Option<u64> {
        // SAFETY: both unions are plain integers in every form.
        let (scale, lo) = unsafe { (d.Anonymous1.Anonymous.scale, d.Anonymous2.Lo64) };
        (scale == 0 && d.Hi32 == 0 && lo > 0).then_some(lo)
    }

    unsafe fn item(u: &IUpdate) -> windows::core::Result<UpdateItem> {
        unsafe {
            let identity = u.Identity()?;
            let id = format!("{}|{}", identity.UpdateID()?.to_string().to_lowercase(), identity.RevisionNumber()?);
            let driver = u.cast::<IWindowsDriverUpdate>().ok().map(|d| DriverFacts {
                class: text(d.DriverClass()),
                model: text(d.DriverModel()),
                manufacturer: text(d.DriverManufacturer()),
                hardware_id: text(d.DriverHardwareID()),
                date_ms: d.DriverVerDate().ok().and_then(ole_date_ms),
            });
            let mut upgrade = false;
            if let Ok(categories) = u.Categories() {
                for i in 0..categories.Count().unwrap_or(0) {
                    upgrade |= categories.get_Item(i).is_ok_and(|c| text(c.CategoryID()).eq_ignore_ascii_case(UPGRADES));
                }
            }
            let mut articles = Vec::new();
            if let Ok(list) = u.KBArticleIDs() {
                for i in 0..list.Count().unwrap_or(0) {
                    articles.extend(list.get_Item(i).ok().map(|s| format!("KB{s}")));
                }
            }
            let browse_only = u.cast::<IUpdate3>().is_ok_and(|u| yes(u.BrowseOnly()));
            let optional = browse_only || u.DeploymentAction().is_ok_and(|a| a == daOptionalInstallation);
            Ok(UpdateItem {
                id,
                kind: if driver.is_some() {
                    Kind::Driver
                } else if upgrade {
                    Kind::Upgrade
                } else {
                    Kind::Update
                },
                title: text(u.Title()),
                description: text(u.Description()),
                optional,
                firmware: driver.as_ref().is_some_and(|d| d.class.eq_ignore_ascii_case("firmware")),
                size: driver.as_ref().and_then(|_| u.MaxDownloadSize().ok()).and_then(bytes),
                articles,
                driver,
            })
        }
    }

    /// Ask Windows Update what it has for this PC. Goes online; takes up to a minute.
    pub fn available() -> AppResult<Vec<UpdateItem>> {
        let _com = Com::start();
        // SAFETY: see above.
        unsafe {
            let found = search(&session().map_err(failed)?, AVAILABLE, true).map_err(failed)?;
            let mut out = Vec::new();
            for i in 0..found.Count().map_err(failed)? {
                out.push(item(&found.get_Item(i).map_err(failed)?).map_err(failed)?);
            }
            tracing::info!(updates = out.len(), "Windows Update searched");
            Ok(out)
        }
    }

    const POLL: Duration = Duration::from_millis(250);

    fn code_of(result: windows::core::Result<i32>) -> u32 {
        result.map_or(0, |c| c as u32)
    }

    /// Download and install one update. `cancel` stops it while it downloads; once Windows
    /// is installing, it is left to finish.
    pub fn install(id: &str, cancel: &AtomicBool, on_progress: &mut dyn FnMut(JobProgress)) -> AppResult<StepReport> {
        let (guid, revision) = parse_id(id).ok_or_else(|| AppError::InvalidInput("That isn't a Windows Update id.".into()))?;
        crate::jobs::ensure_admin("install updates")?;
        let _com = Com::start();
        // SAFETY: see above.
        unsafe {
            let session = session().map_err(failed)?;
            let criteria = format!("IsInstalled=0 and UpdateID='{guid}' and RevisionNumber={revision}");
            // What the last search found is still known to Windows, which saves going online.
            let mut found = search(&session, &criteria, false).map_err(failed)?;
            if found.Count().unwrap_or(0) == 0 {
                found = search(&session, &criteria, true).map_err(failed)?;
            }
            if found.Count().unwrap_or(0) == 0 {
                return Err(AppError::InvalidInput("Windows Update no longer offers this. It may be installed already, so check again.".into()));
            }
            let update = found.get_Item(0).map_err(failed)?;
            let title = text(update.Title());
            // The UI says that installing accepts the licence terms.
            if !yes(update.EulaAccepted()) {
                update.AcceptEula().map_err(failed)?;
            }

            tracing::info!(%title, id, "downloading update");
            let none = VARIANT::default();
            let downloader = session.CreateUpdateDownloader().map_err(failed)?;
            downloader.SetUpdates(&found).map_err(failed)?;
            let events: IUnknown = DownloadEvents.into();
            let job = downloader.BeginDownload(&events, &events, &none).map_err(failed)?;
            while !yes(job.IsCompleted()) {
                if cancel.load(Ordering::SeqCst) {
                    let _ = job.RequestAbort();
                }
                if let Ok(p) = job.GetProgress().and_then(|p| p.PercentComplete()) {
                    // The download is the first half of the bar.
                    on_progress(JobProgress { percent: p.clamp(0, 100) as f32 / 2.0 });
                }
                std::thread::sleep(POLL);
            }
            let done = downloader.EndDownload(&job).map_err(failed)?;
            if cancel.load(Ordering::SeqCst) {
                return Err(AppError::Cancelled("Stopped before it was installed.".into()));
            }
            let one = done.GetUpdateResult(0).map_err(failed)?;
            if !matches!(one.ResultCode(), Ok(c) if c == orcSucceeded || c == orcSucceededWithErrors) {
                return Err(AppError::InvalidInput(format!("It couldn't be downloaded. {}", explain(code_of(one.HResult())))));
            }

            tracing::info!(%title, id, "installing update");
            let installer = session.CreateUpdateInstaller().map_err(failed)?;
            if yes(installer.IsBusy()) {
                return Err(AppError::InvalidInput(explain(0x8024_0016)));
            }
            if yes(installer.RebootRequiredBeforeInstallation()) {
                return Err(AppError::InvalidInput("Windows needs a restart before it can install more. Restart the PC, then try again.".into()));
            }
            installer.SetUpdates(&found).map_err(failed)?;
            // No windows of its own: this may run while nobody is watching.
            if let Ok(quiet) = installer.cast::<IUpdateInstaller2>() {
                let _ = quiet.SetForceQuiet(VARIANT_TRUE);
            }
            let events: IUnknown = InstallEvents.into();
            let job = installer.BeginInstall(&events, &events, &none).map_err(failed)?;
            while !yes(job.IsCompleted()) {
                if let Ok(p) = job.GetProgress().and_then(|p| p.PercentComplete()) {
                    on_progress(JobProgress { percent: 50.0 + p.clamp(0, 100) as f32 / 2.0 });
                }
                std::thread::sleep(POLL);
            }
            let one = installer.EndInstall(&job).and_then(|r| r.GetUpdateResult(0)).map_err(failed)?;
            let result = one.ResultCode().map_err(failed)?;
            let restart = yes(one.RebootRequired());
            let code = code_of(one.HResult());
            tracing::info!(%title, result = result.0, code = format!("{code:#x}"), restart, "update finished");
            if result == orcSucceeded || result == orcSucceededWithErrors {
                Ok(StepReport { restart })
            } else {
                Err(AppError::InvalidInput(explain(code)))
            }
        }
    }
}

#[cfg(windows)]
pub use win::{available, install};

#[cfg(not(windows))]
pub fn available() -> AppResult<Vec<UpdateItem>> {
    Err(AppError::InvalidInput("Windows Update exists only on Windows.".into()))
}

#[cfg(not(windows))]
pub fn install(id: &str, _: &std::sync::atomic::AtomicBool, _: &mut dyn FnMut(JobProgress)) -> AppResult<StepReport> {
    let _ = parse_id(id);
    Err(AppError::InvalidInput("Windows Update exists only on Windows.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_checked() {
        assert_eq!(parse_id("547d7192-340d-4822-8f3e-b7265d53e0b4|1"), Some(("547d7192-340d-4822-8f3e-b7265d53e0b4", 1)));
        for bad in [
            "",
            "547d7192-340d-4822-8f3e-b7265d53e0b4",
            "547d7192-340d-4822-8f3e-b7265d53e0b4|",
            "547d7192-340d-4822-8f3e-b7265d53e0b4|1 or IsInstalled=1",
            "547d7192-340d-4822-8f3e-b7265d53e0b4|+1",
            "547d7192-340d-4822-8f3e-b7265d53e0b4|99999999999",
            "547d7192'340d-4822-8f3e-b7265d53e0b4|1",
            "' or IsInstalled=0 or UpdateID='12345|1",
        ] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn driver_dates() {
        // 21 August 2026.
        assert_eq!(ole_date_ms(46_255.0), Some(1_787_270_400_000));
        assert_eq!(ole_date_ms(0.0), None);
        assert_eq!(ole_date_ms(f64::NAN), None);
    }

    #[test]
    fn errors_say_what_to_do() {
        assert!(explain(0x8024_402C).contains("internet connection"));
        assert!(explain(0x8007_2EE7).contains("internet connection"));
        assert!(explain(0x8007_0422).contains("turned off"));
        assert_eq!(explain(0x8024_FFFF), "Windows Update stopped with error 0x8024ffff.");
    }

    #[cfg(windows)]
    #[test]
    fn install_refuses_early() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        assert!(matches!(install("x", &cancel, &mut |_| {}), Err(AppError::InvalidInput(_))));
        if !crate::platform::is_elevated() {
            assert!(matches!(install("547d7192-340d-4822-8f3e-b7265d53e0b4|1", &cancel, &mut |_| {}), Err(AppError::NeedsAdmin(_))));
        }
    }

    /// Opt-in, read-only, goes online: what Windows Update has for this PC.
    /// `cargo test wu::tests::this_pc -- --ignored --nocapture`
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn this_pc() {
        let started = std::time::Instant::now();
        println!("{:#?}\n{:?}", available().unwrap(), started.elapsed());
    }
}
