//! Microsoft Store and other packaged (MSIX/AppX) apps registered for the current user,
//! read from Windows' package manager, the source Settings > Apps uses for them. They have
//! no entry in the Uninstall registry keys that `apps` reads.
//!
//! Read-only, except `remove`, which asks the package manager to remove one package for the
//! current user, as Settings does (see `uninstall`).

use std::path::{Path, PathBuf};

use crate::apps::{AppSafety, AppSource, InstalledApp};
use crate::safety::SafetyLevel;

/// Package app ids are `MSIX|{package full name}`.
pub const ID_PREFIX: &str = "MSIX|";

pub fn id_for(full_name: &str) -> String {
    format!("{ID_PREFIX}{full_name}")
}

/// The package full name in a package app id, if it is one.
pub fn full_name(id: &str) -> Option<&str> {
    id.strip_prefix(ID_PREFIX).filter(|n| !n.is_empty())
}

/// How a package is signed, which says where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    /// Signed by the Microsoft Store.
    Store,
    /// Part of Windows.
    System,
    /// Signed by its developer or an organisation: installed from outside the Store.
    Other,
}

/// What the safety rules look at, as plain data so they can be tested anywhere.
pub struct Facts<'a> {
    /// Package identity name, e.g. `Microsoft.WindowsCalculator`.
    pub name: &'a str,
    pub display_name: &'a str,
    pub publisher: &'a str,
    pub signature: Signature,
    pub framework: bool,
    /// Where a desktop app lives, for packages that only give it an identity.
    pub external_location: Option<&'a str>,
}

/// Packages Sift never removes, though the Store signs them.
const PROTECTED_NAMES: [(&str, &str); 5] = [
    ("microsoft.windowsstore", "The Microsoft Store. Without it, Store apps can't be installed or updated."),
    ("microsoft.storepurchaseapp", "Part of the Microsoft Store. Store purchases and downloads need it."),
    ("microsoft.desktopappinstaller", "App Installer and winget, which install and update apps."),
    ("microsoft.winget.source", "The list of apps winget installs from. winget needs it."),
    ("microsoft.sechealthui", "Windows Security, where antivirus and firewall protection is managed."),
];
/// Shared runtimes and Windows components the Store delivers (matched in the identity name).
const RUNTIME_NAMES: [&str; 14] = [
    "winappruntime",
    "windowsappruntime",
    "vclibs",
    "microsoft.ui.xaml",
    "microsoft.net.native",
    "services.store.engagement",
    "microsoft.gamingservices",
    "microsoft.xbox.tcui",
    "microsoft.xboxidentityprovider",
    "microsoft.widgetsplatformruntime",
    "microsoft.applicationcompatibilityenhancements",
    "microsoftwindows.client.",
    "microsoft.startexperiencesapp",
    "microsoftwindows.crossdevice",
];
/// Language, speech and handwriting packs (matched in the identity name).
const LANGUAGE_NAMES: [&str; 4] = ["languageexperiencepack", ".speech.", "ink.handwriting", "voicesignaturegeneratorpack"];
const HARDWARE_PUBLISHERS: [&str; 11] =
    ["nvidia", "advanced micro devices", "amd", "intel", "realtek", "synaptics", "elan", "qualcomm", "mediatek", "broadcom", "dolby"];

/// Safety guidance for a package, and why Settings hides it (if it does).
pub fn classify(f: &Facts) -> (AppSafety, Option<&'static str>) {
    let s = |level, reason: &str| AppSafety { level, reason: reason.to_string() };
    let n = f.name.to_lowercase();
    let d = f.display_name.to_lowercase();
    let p = f.publisher.to_lowercase();
    if f.signature == Signature::System {
        return (s(SafetyLevel::Protected, "Part of Windows. Windows installs and updates it."), Some("Part of Windows"));
    }
    if f.framework {
        return (
            s(SafetyLevel::Protected, "A framework other apps run on. Windows removes it once no installed app needs it."),
            Some("Framework other apps use"),
        );
    }
    if let Some(loc) = f.external_location {
        let reason = format!("Gives the desktop app in {loc} its newer Windows features, such as its File Explorer menu. Uninstall that app instead.");
        return (s(SafetyLevel::Protected, &reason), Some("Part of a desktop app"));
    }
    if let Some((_, why)) = PROTECTED_NAMES.iter().find(|(name, _)| n == *name) {
        return (s(SafetyLevel::Protected, why), None);
    }
    if crate::apps::is_security_software(&d, &p) {
        return (s(SafetyLevel::Review, "Security software. Make sure other protection is active before removing it."), None);
    }
    if RUNTIME_NAMES.iter().any(|w| n.contains(w)) {
        return (s(SafetyLevel::Review, "Shared runtime or Windows component. Other apps or Windows features may need it, even if you never open it."), None);
    }
    if n.contains("extension") && (d.contains("video") || d.contains("image") || d.contains("media")) || n.contains("decoder") {
        return (s(SafetyLevel::Review, "Adds support for a media format. Apps such as Photos and Media Player use it to open those files."), None);
    }
    if LANGUAGE_NAMES.iter().any(|w| n.contains(w)) {
        return (s(SafetyLevel::Review, "A language, speech or handwriting feature. Manage it in Settings > Time & language instead."), None);
    }
    if HARDWARE_PUBLISHERS.iter().any(|w| p.starts_with(w)) {
        return (s(SafetyLevel::Review, "A hardware utility from your PC's or device's maker. Removing it can disable device features."), None);
    }
    if f.signature == Signature::Store {
        return (
            s(SafetyLevel::Safe, "A Microsoft Store app. Uninstalling it removes it and its data for your account; you can get it again from the Store."),
            None,
        );
    }
    (s(SafetyLevel::Review, "Installed from outside the Microsoft Store. Make sure you can get it again before removing it."), None)
}

/// `file:///C:/Program%20Files/x.png` -> `C:\Program Files\x.png`. Only local drive paths.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.get(..8).filter(|s| s.eq_ignore_ascii_case("file:///")).map(|_| &uri[8..])?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = rest.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'/' => {
                out.push(b'\\');
                i += 1;
            }
            b'?' | b'#' => break,
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    let s = String::from_utf8(out).ok()?;
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\').then(|| PathBuf::from(s))
}

/// The folder Windows keeps an app's data in for the current user.
fn data_folder(family_name: &str) -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let p = PathBuf::from(local).join("Packages").join(family_name);
    p.is_dir().then_some(p)
}

#[cfg(windows)]
mod win {
    use windows::ApplicationModel::{Package, PackageSignatureKind};
    use windows::Management::Deployment::{PackageManager, PackageTypes};
    use windows::System::ProcessorArchitecture;
    use windows::core::HSTRING;

    use super::*;

    fn manager() -> Option<PackageManager> {
        PackageManager::new().map_err(|e| tracing::warn!(error = %e, "package manager unavailable")).ok()
    }

    /// The package with this full name, if it's registered for the current user.
    pub fn find_package(full_name: &str) -> Option<Package> {
        manager()?.FindPackageByUserSecurityIdPackageFullName(&HSTRING::new(), &HSTRING::from(full_name)).ok()
    }

    fn text(r: windows::core::Result<HSTRING>) -> String {
        r.map(|h| h.to_string_lossy().trim().to_string()).unwrap_or_default()
    }

    fn some(s: String) -> Option<String> {
        (!s.is_empty()).then_some(s)
    }

    pub fn to_app(p: &Package) -> Option<InstalledApp> {
        let id = p.Id().ok()?;
        let full = text(id.FullName());
        let family = text(id.FamilyName());
        let name = text(id.Name());
        if full.is_empty() {
            return None;
        }
        let display = some(text(p.DisplayName())).unwrap_or_else(|| name.clone());
        let publisher = some(text(p.PublisherDisplayName()));
        let signature = match p.SignatureKind() {
            Ok(PackageSignatureKind::Store) => Signature::Store,
            Ok(PackageSignatureKind::System) => Signature::System,
            _ => Signature::Other,
        };
        let framework = p.IsFramework().unwrap_or(false);
        // Windows 10 2004 and later: a package that only gives a desktop app an identity.
        let external = some(text(p.EffectiveExternalPath())).map(|s| s.trim_end_matches('\\').to_string());
        let (safety, hidden) = classify(&Facts {
            name: &name,
            display_name: &display,
            publisher: publisher.as_deref().unwrap_or(""),
            signature,
            framework,
            external_location: external.as_deref(),
        });
        let version = id.Version().ok().map(|v| format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision));
        let architecture = match id.Architecture() {
            Ok(ProcessorArchitecture::X86) => "x86",
            Ok(ProcessorArchitecture::X64) => "x64",
            Ok(ProcessorArchitecture::Arm) => "arm",
            Ok(ProcessorArchitecture::Arm64) => "arm64",
            Ok(ProcessorArchitecture::Neutral) => "neutral",
            _ => "unknown",
        };
        let installed_ms = p.InstalledDate().ok().and_then(|d| u64::try_from(d.UniversalTime).ok()).and_then(crate::model::filetime_to_unix_ms);
        let install_location = some(text(p.InstalledPath())).or_else(|| external.clone());
        let source = match signature {
            Signature::Store => AppSource::Store,
            Signature::System => AppSource::Windows,
            Signature::Other => AppSource::Package,
        };
        Some(InstalledApp {
            id: id_for(&full),
            name: display,
            publisher,
            version,
            installed_ms,
            installed_from_key_time: false,
            estimated_size: None,
            measured_size: None,
            measured_entry_id: None,
            measured_scan_id: None,
            install_location,
            uninstall_command: None,
            uninstaller_missing: false,
            modify_available: false,
            windows_installer: false,
            scope: "currentUser".into(),
            architecture: architecture.into(),
            registry_key: None,
            display_icon: None,
            found_icon: None,
            help_link: None,
            about_url: None,
            comments: some(text(p.Description())),
            hidden_reason: hidden.map(String::from),
            safety,
            source,
            package_full_name: Some(full),
            data_location: data_folder(&family).map(|d| d.to_string_lossy().into_owned()),
            package_family_name: Some(family),
            data_size: None,
        })
    }

    pub fn list() -> Vec<InstalledApp> {
        let Some(pm) = manager() else { return Vec::new() };
        let types = PackageTypes::Main | PackageTypes::Framework;
        match pm.FindPackagesByUserSecurityIdWithPackageTypes(&HSTRING::new(), types) {
            Ok(found) => found.into_iter().filter_map(|p| to_app(&p)).collect(),
            Err(e) => {
                tracing::warn!(error = %e, "could not list packages");
                Vec::new()
            }
        }
    }

    pub fn logo(full_name: &str) -> Option<PathBuf> {
        let uri = find_package(full_name)?.Logo().ok()?;
        file_uri_to_path(&uri.AbsoluteUri().ok()?.to_string_lossy())
    }

    pub fn remove(full_name: &str) -> Result<(), String> {
        let pm = manager().ok_or("Windows' package manager isn't available.")?;
        let op = pm.RemovePackageAsync(&HSTRING::from(full_name)).map_err(|e| e.message())?;
        match op.join() {
            Ok(_) => Ok(()),
            Err(e) => {
                // A failed deployment still reports Windows' explanation in its result.
                let detail = op.GetResults().ok().and_then(|r| r.ErrorText().ok()).map(|t| t.to_string_lossy().trim().to_string());
                Err(detail.filter(|t| !t.is_empty()).unwrap_or_else(|| e.message()))
            }
        }
    }
}

/// Packaged apps and frameworks registered for the current user. Sizes are left empty;
/// `measure` fills them in.
pub fn list() -> Vec<InstalledApp> {
    #[cfg(windows)]
    return win::list();
    #[cfg(not(windows))]
    Vec::new()
}

/// The package app with this id, read again from the package manager.
pub fn find(id: &str) -> Option<InstalledApp> {
    #[cfg(windows)]
    return win::find_package(full_name(id)?).as_ref().and_then(win::to_app);
    #[cfg(not(windows))]
    {
        let _ = id;
        None
    }
}

/// The folder of the package with this identity name, if the current user has it. Windows
/// keeps these in Program Files\WindowsApps, which only Windows can write to.
pub fn folder_of(name: &str) -> Option<PathBuf> {
    list()
        .into_iter()
        .find(|a| a.package_full_name.as_deref().and_then(|f| f.split('_').next()).is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .and_then(|a| a.install_location)
        .map(PathBuf::from)
}

/// Whether the package with this id is still registered for the current user.
pub fn still_installed(id: &str) -> bool {
    #[cfg(windows)]
    return full_name(id).is_some_and(|n| win::find_package(n).is_some());
    #[cfg(not(windows))]
    {
        let _ = id;
        false
    }
}

/// Remove a package for the current user (its data too), as Settings > Apps does. Blocks
/// until Windows has finished; the error is Windows' own explanation.
pub fn remove(full_name: &str) -> Result<(), String> {
    #[cfg(windows)]
    return win::remove(full_name);
    #[cfg(not(windows))]
    {
        let _ = full_name;
        Err("Removing packages is only available on Windows.".into())
    }
}

/// A package's logo as a data URL, for its icon. The file comes from the package manager,
/// never from the UI, and only small images are read.
pub fn logo_data_url(full_name: &str) -> Option<String> {
    #[cfg(not(windows))]
    return {
        let _ = full_name;
        None
    };
    #[cfg(windows)]
    let path = win::logo(full_name)?;
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => return None,
    };
    if std::fs::metadata(&path).ok()?.len() > 512 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    Some(format!("data:{mime};base64,{}", crate::shell::base64(&bytes)))
}

/// Fill in package sizes: the package's files (`measured_size`) and the user's data for it
/// (`data_size`). A package's files never change under the same full name, so their size
/// is cached by full name; data is measured every time.
pub fn measure(apps: &mut [InstalledApp], cache: &std::sync::Mutex<std::collections::HashMap<String, u64>>) {
    let mut todo: Vec<&mut InstalledApp> = apps.iter_mut().filter(|a| a.package_full_name.is_some()).collect();
    if todo.is_empty() {
        return;
    }
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4));
    let per = todo.len().div_ceil(threads);
    std::thread::scope(|s| {
        for chunk in todo.chunks_mut(per) {
            s.spawn(move || {
                for app in chunk {
                    let full = app.package_full_name.clone().unwrap_or_default();
                    let cached = cache.lock().ok().and_then(|c| c.get(&full).copied());
                    let files = cached.or_else(|| {
                        let size = folder_size(Path::new(app.install_location.as_deref()?))?;
                        if let Ok(mut c) = cache.lock() {
                            c.insert(full.clone(), size);
                        }
                        Some(size)
                    });
                    // Identity-only packages point at a desktop app's folder; that size isn't theirs.
                    if app.hidden_reason.as_deref() != Some("Part of a desktop app") {
                        app.measured_size = files;
                    }
                    app.data_size = app.data_location.as_deref().and_then(|d| folder_size(Path::new(d)));
                }
            });
        }
    });
}

fn folder_size(dir: &Path) -> Option<u64> {
    crate::junk::folder_size(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(name: &'a str, display: &'a str, publisher: &'a str, signature: Signature) -> Facts<'a> {
        Facts { name, display_name: display, publisher, signature, framework: false, external_location: None }
    }

    fn level(f: &Facts) -> SafetyLevel {
        classify(f).0.level
    }

    #[test]
    fn ids() {
        let full = "Microsoft.WindowsCalculator_11.2502.2.0_x64__8wekyb3d8bbwe";
        assert_eq!(full_name(&id_for(full)), Some(full));
        assert_eq!(full_name("HKLM|64|{ABC}"), None);
        assert_eq!(full_name("MSIX|"), None);
    }

    #[test]
    fn package_rules() {
        use Signature::*;
        // Store apps are safe to uninstall; they can be installed again.
        assert_eq!(level(&facts("Microsoft.WindowsCalculator", "Windows Calculator", "Microsoft Corporation", Store)), SafetyLevel::Safe);
        assert_eq!(level(&facts("5319275A.WhatsAppDesktop", "WhatsApp", "WhatsApp Inc.", Store)), SafetyLevel::Safe);
        // Part of Windows, frameworks, the Store itself and identity packages: never.
        let (sys, hidden) = classify(&facts("windows.immersivecontrolpanel", "Settings", "Microsoft Corporation", System));
        assert_eq!((sys.level, hidden), (SafetyLevel::Protected, Some("Part of Windows")));
        let mut fw = facts("Microsoft.VCLibs.140.00", "Microsoft Visual C++ Runtime", "Microsoft Platform Extensions", Store);
        fw.framework = true;
        assert_eq!(level(&fw), SafetyLevel::Protected);
        assert_eq!(level(&facts("Microsoft.WindowsStore", "Microsoft Store", "Microsoft Corporation", Store)), SafetyLevel::Protected);
        assert_eq!(level(&facts("Microsoft.DesktopAppInstaller", "App Installer", "Microsoft Corporation", Store)), SafetyLevel::Protected);
        let mut sparse = facts("NotepadPlusPlus", "Notepad++", "Notepad++", Other);
        sparse.external_location = Some(r"C:\Program Files\Notepad++\contextMenu");
        let (s, hidden) = classify(&sparse);
        assert_eq!((s.level, hidden), (SafetyLevel::Protected, Some("Part of a desktop app")));
        assert!(s.reason.contains(r"C:\Program Files\Notepad++\contextMenu"));
        // Runtimes, codecs, language packs, hardware utilities: confirm first.
        assert_eq!(level(&facts("MicrosoftCorporationII.WinAppRuntime.Main.1.8", "WinAppRuntime.Main.1.8", "Microsoft Corp.", Store)), SafetyLevel::Review);
        assert_eq!(level(&facts("Microsoft.HEIFImageExtension", "HEIF Image Extension", "Microsoft Corporation", Store)), SafetyLevel::Review);
        assert_eq!(level(&facts("DolbyLaboratories.DolbyDigitalPlusDecoderOEM", "Dolby Digital Plus decoder for PC OEMs", "Dolby Laboratories", Store)), SafetyLevel::Review);
        assert_eq!(level(&facts("Microsoft.LanguageExperiencePacken-GB", "English (United Kingdom) Local Experience Pack", "Microsoft Corporation", Store)), SafetyLevel::Review);
        assert_eq!(level(&facts("NVIDIACorp.NVIDIAControlPanel", "NVIDIA Control Panel", "NVIDIA Corp.", Store)), SafetyLevel::Review);
        assert_eq!(level(&facts("MicrosoftWindows.Client.WebExperience", "Windows Web Experience Pack", "Microsoft Corporation", Store)), SafetyLevel::Review);
        // Not from the Store: it may not be easy to get back.
        assert_eq!(level(&facts("PythonSoftwareFoundation.PythonManager", "Python Install Manager", "Python Software Foundation", Other)), SafetyLevel::Review);
        // An app name that merely mentions an extension isn't a codec.
        assert_eq!(level(&facts("Contoso.ExtensionManager", "Extension Manager", "Contoso", Store)), SafetyLevel::Safe);
    }

    #[test]
    fn logo_uris_become_paths() {
        assert_eq!(
            file_uri_to_path("file:///C:/Program%20Files/WindowsApps/A_1.0_x64__8w/Assets/StoreLogo.scale-125.png"),
            Some(PathBuf::from(r"C:\Program Files\WindowsApps\A_1.0_x64__8w\Assets\StoreLogo.scale-125.png"))
        );
        assert_eq!(file_uri_to_path("file:///D:/Caf%C3%A9/logo.png"), Some(PathBuf::from(r"D:\Café\logo.png")));
        assert_eq!(file_uri_to_path("ms-appx:///Assets/logo.png"), None);
        assert_eq!(file_uri_to_path("file://server/share/logo.png"), None);
        assert_eq!(file_uri_to_path("file:///C:/bad%zz.png"), None);
    }

    #[cfg(windows)]
    #[test]
    fn lists_packages_on_this_machine() {
        let apps = list();
        if apps.is_empty() {
            return; // no package manager (e.g. Windows Server Core)
        }
        assert!(apps.iter().all(|a| !a.name.is_empty() && a.package_full_name.is_some()));
        // Every Windows install has System-signed packages, such as Settings.
        assert!(apps.iter().any(|a| a.source == AppSource::Windows && a.safety.level == SafetyLevel::Protected));
        let first = &apps[0];
        assert!(still_installed(&first.id));
        assert_eq!(find(&first.id).map(|a| a.id), Some(first.id.clone()));
        assert!(!still_installed(&id_for("Sift.NoSuchPackage_1.0.0.0_x64__0000000000000")));

        let cache = std::sync::Mutex::new(std::collections::HashMap::new());
        let mut some: Vec<InstalledApp> = apps.into_iter().filter(|a| a.source == AppSource::Store).take(5).collect();
        let started = std::time::Instant::now();
        measure(&mut some, &cache);
        println!("measured {} packages in {:?}", some.len(), started.elapsed());
        assert!(some.iter().any(|a| a.measured_size.is_some_and(|s| s > 0)));
        assert!(some.iter().any(|a| logo_data_url(a.package_full_name.as_deref().unwrap()).is_some()));
    }

    /// Opt-in, read-only: every package on this PC with its rating and sizes.
    /// `cargo test real_packages -- --ignored --nocapture`
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_packages() {
        let started = std::time::Instant::now();
        let mut apps = list();
        let listed = started.elapsed();
        let cache = std::sync::Mutex::new(std::collections::HashMap::new());
        measure(&mut apps, &cache);
        let measured = started.elapsed() - listed;
        measure(&mut apps, &cache);
        let again = started.elapsed() - listed - measured;
        for a in &apps {
            println!(
                "{:<9?} {:<10} {:>12} {:>12}  {} {}",
                a.safety.level,
                format!("{:?}", a.source),
                a.measured_size.map_or("-".into(), |b| b.to_string()),
                a.data_size.map_or("-".into(), |b| b.to_string()),
                a.name,
                a.hidden_reason.as_deref().map_or(String::new(), |h| format!("[hidden: {h}]")),
            );
        }
        println!("{} packages: listed in {listed:?}, measured in {measured:?}, again (files cached) in {again:?}", apps.len());
    }
}
