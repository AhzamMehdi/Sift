//! Installing common apps and updating installed ones through winget, Windows' package
//! manager (PC Setup > Apps).
//!
//! winget downloads each installer from the app's own maker and checks it against the hash
//! in Microsoft's public list before running it. Sift offers a fixed catalogue; an id from
//! the UI is accepted only if it is in the catalogue, or among the updates winget listed.
//!
//! winget.exe is started from its package's folder in Program Files, which only Windows can
//! write to, not through the alias in the user's own folder: Sift runs as administrator, so
//! a file another program could replace must not be started.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::jobs::{self, Encoding, Finished, JobProgress};
use crate::wu::StepReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Group {
    /// Parts of Windows that games and apps need to start.
    Runtime,
    Browser,
    Everyday,
    Chat,
    Media,
    Gaming,
    Developer,
}

struct App {
    /// winget's id.
    id: &'static str,
    name: &'static str,
    group: Group,
    description: &'static str,
    /// Ticked to begin with in PC Setup.
    recommended: bool,
    /// Other ids that mean it's installed already: ids that start with one of these.
    same: &'static [&'static str],
}

const fn app(id: &'static str, name: &'static str, group: Group, description: &'static str) -> App {
    App { id, name, group, description, recommended: false, same: &[] }
}

/// The DirectX runtime leaves nothing in Windows' list of installed apps, so winget can't
/// tell whether it's there. This is the last file it adds.
const DIRECTX: &str = "Microsoft.DirectX";
const DIRECTX_FILE: &str = "d3dx9_43.dll";

const CATALOG: &[App] = &[
    App { recommended: true, ..app("Microsoft.VCRedist.2015+.x64", "Visual C++ runtime (64-bit)", Group::Runtime, "Most apps and games made with Visual C++ need it to start.") },
    App { recommended: true, ..app("Microsoft.VCRedist.2015+.x86", "Visual C++ runtime (32-bit)", Group::Runtime, "The same runtime for 32-bit apps and older games.") },
    App { recommended: true, ..app(DIRECTX, "DirectX runtime", Group::Runtime, "Parts of DirectX 9 to 11 that older games need and Windows doesn't include.") },
    app("Microsoft.DotNet.DesktopRuntime.10", ".NET Desktop Runtime 10", Group::Runtime, "Runs desktop apps made for .NET 10."),
    app("Microsoft.DotNet.DesktopRuntime.8", ".NET Desktop Runtime 8", Group::Runtime, "Runs desktop apps made for .NET 8."),
    app("Google.Chrome", "Google Chrome", Group::Browser, "Google's web browser."),
    App { same: &["Mozilla.Firefox."], ..app("Mozilla.Firefox", "Mozilla Firefox", Group::Browser, "Mozilla's web browser.") },
    app("Brave.Brave", "Brave", Group::Browser, "A web browser that blocks ads and trackers."),
    App { recommended: true, ..app("7zip.7zip", "7-Zip", Group::Everyday, "Opens and makes ZIP, 7z, RAR and other archives.") },
    App { same: &["Adobe.Acrobat."], ..app("Adobe.Acrobat.Reader.64-bit", "Adobe Acrobat Reader", Group::Everyday, "Reads, prints and signs PDF files.") },
    app("SumatraPDF.SumatraPDF", "Sumatra PDF", Group::Everyday, "A small, fast reader for PDFs and e-books."),
    App { same: &["TheDocumentFoundation.LibreOffice."], ..app("TheDocumentFoundation.LibreOffice", "LibreOffice", Group::Everyday, "Free documents, spreadsheets and presentations. Opens Microsoft Office files.") },
    app("Notepad++.Notepad++", "Notepad++", Group::Everyday, "A text editor with tabs and colours for code."),
    app("voidtools.Everything", "Everything", Group::Everyday, "Finds files by name as you type."),
    app("Microsoft.PowerToys", "PowerToys", Group::Everyday, "Microsoft's extra tools: window layouts, bulk renaming, colour picker and more."),
    app("Bitwarden.Bitwarden", "Bitwarden", Group::Everyday, "A password manager."),
    app("Zoom.Zoom", "Zoom", Group::Chat, "Video meetings."),
    app("Discord.Discord", "Discord", Group::Chat, "Voice, video and text chat."),
    app("Telegram.TelegramDesktop", "Telegram", Group::Chat, "Messages, synced with your phone."),
    App { recommended: true, ..app("VideoLAN.VLC", "VLC media player", Group::Media, "Plays almost any video or music file.") },
    app("OBSProject.OBSStudio", "OBS Studio", Group::Media, "Records and streams the screen."),
    app("ArtCraft.CraftLauncher", "ArtCraft Launcher", Group::Media, "Installs and updates the Craft apps, such as PhotoCraft and FilmCraft."),
    app("ShareX.ShareX", "ShareX", Group::Media, "Takes screenshots and short screen recordings."),
    App { same: &["GIMP.GIMP"], ..app("GIMP.GIMP.3", "GIMP", Group::Media, "Edits photos and pictures.") },
    app("Valve.Steam", "Steam", Group::Gaming, "Valve's game store and library."),
    app("EpicGames.EpicGamesLauncher", "Epic Games Launcher", Group::Gaming, "Epic's game store and library."),
    app("Git.Git", "Git", Group::Developer, "Version control for code."),
    app("Microsoft.VisualStudioCode", "Visual Studio Code", Group::Developer, "Microsoft's code editor."),
    App { same: &["Python.Python.3."], ..app("Python.Python.3.13", "Python 3.13", Group::Developer, "The Python language.") },
    App { same: &["OpenJS.NodeJS"], ..app("OpenJS.NodeJS.LTS", "Node.js (LTS)", Group::Developer, "Runs JavaScript outside the browser. The long-term support version.") },
];

/// Updating winget's own package would replace the program that is doing the updating. The
/// Microsoft Store keeps it up to date.
const NEVER: [&str; 2] = ["Microsoft.AppInstaller", "Microsoft.DesktopAppInstaller"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppItem {
    pub id: &'static str,
    pub name: &'static str,
    pub group: Group,
    pub description: &'static str,
    pub recommended: bool,
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdate {
    pub id: String,
    pub name: String,
    pub installed: String,
    pub available: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppsReport {
    pub apps: Vec<AppItem>,
    pub updates: Vec<AppUpdate>,
}

/// The updates winget listed last, which `update` accepts ids from.
static LISTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Does this look like a winget id (`Publisher.App`)?
fn is_id(s: &str) -> bool {
    s.contains('.')
        && !s.starts_with(['.', '-'])
        && s.len() <= 128
        && s.chars().any(|c| c.is_alphabetic())
        && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// The ids in the file `winget export` writes.
fn exported(json: &str) -> Option<Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let sources = v.get("Sources")?.as_array()?;
    let packages = sources.iter().filter_map(|s| s.get("Packages")?.as_array()).flatten();
    Some(packages.filter_map(|p| Some(p.get("PackageIdentifier")?.as_str()?.to_string())).collect())
}

/// Read the table `winget upgrade` prints. Its headings are in Windows' language and its
/// columns move with the longest name, so rows are read from the right: the available
/// version, the installed one, then the id. Lines that don't fit that aren't rows.
fn upgrades(lines: &[String]) -> Vec<AppUpdate> {
    let mut out: Vec<AppUpdate> = Vec::new();
    let mut table = false;
    for line in lines {
        if line.len() > 10 && line.bytes().all(|b| b == b'-') {
            table = true;
            continue;
        }
        if !table {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let [before @ .., installed, available] = words.as_slice() else { continue };
        // An installed version winget isn't sure of is shown as "< 1.2".
        let (before, about) = match before {
            [rest @ .., sign @ ("<" | ">")] => (rest, Some(*sign)),
            _ => (before, None),
        };
        let [name @ .., id] = before else { continue };
        let versions = [installed, available].iter().all(|v| v.chars().any(|c| c.is_ascii_digit()));
        if name.is_empty() || !versions || !is_id(id) || NEVER.iter().any(|n| n.eq_ignore_ascii_case(id)) || out.iter().any(|u| u.id == *id) {
            continue;
        }
        out.push(AppUpdate {
            id: id.to_string(),
            name: name.join(" "),
            installed: about.map_or(installed.to_string(), |s| format!("{s} {installed}")),
            available: available.to_string(),
        });
    }
    out
}

fn has(a: &App, installed: &[String], directx: bool) -> bool {
    let starts = |id: &str, prefix: &str| id.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix));
    (a.id == DIRECTX && directx) || installed.iter().any(|i| i.eq_ignore_ascii_case(a.id) || a.same.iter().any(|p| starts(i, p)))
}

fn catalog(installed: &[String], directx: bool) -> Vec<AppItem> {
    CATALOG
        .iter()
        .map(|a| AppItem { id: a.id, name: a.name, group: a.group, description: a.description, recommended: a.recommended, installed: has(a, installed, directx) })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Install,
    Update,
}

/// winget's exit code (returnCodes.md in winget's repository): what happened to one app.
fn outcome(action: Action, name: &str, done: &Finished) -> AppResult<StepReport> {
    let code = done.code as u32;
    let why = match code {
        0 => return Ok(StepReport { restart: false }),
        // Asked to install something that is there already, in this version or a newer one.
        0x8A15_002B | 0x8A15_0061 | 0x8A15_010D | 0x8A15_010E if action == Action::Install => return Ok(StepReport { restart: false }),
        0x8A15_002B | 0x8A15_0114 => "winget's update doesn't fit the way it was installed. Update it from the app itself.".to_string(),
        // Done once the PC restarts.
        0x8A15_0109 | 0x8A15_010B => return Ok(StepReport { restart: true }),
        0x8A15_010A => "It needs a restart first. Restart the PC, then try again.".to_string(),
        0x8A15_010F => "This PC's organization doesn't allow it.".to_string(),
        0x8A15_0110 => "Something it needs couldn't be installed.".to_string(),
        0x8A15_0101 | 0x8A15_0103 | 0x8A15_0111 => "It's open. Close it, then try again.".to_string(),
        0x8A15_0102 => "Another app is being installed. Wait for it to finish, then try again.".to_string(),
        0x8A15_0105 => "There isn't enough free disk space.".to_string(),
        0x8A15_0107 | 0x8A15_0008 | 0x8007_2EE7 | 0x8007_2EFD | 0x8007_2EE2 => "It couldn't be downloaded. Check the internet connection, then try again.".to_string(),
        0x8A15_0011 => "The download didn't match what its maker published, so it wasn't installed. Try again later.".to_string(),
        0x8A15_0056 => "Its installer refuses to run as administrator, and Sift always does. Install it from its own website.".to_string(),
        0x8A15_010C => "Its installer was cancelled.".to_string(),
        0x8A15_0014 => "winget no longer has it.".to_string(),
        code => match done.summary.last() {
            Some(last) => format!("winget said: {last} (code {code:#x})"),
            None => format!("winget stopped with code {code:#x}."),
        },
    };
    Err(AppError::InvalidInput(format!("{name}: {why}")))
}

/// winget.exe in the folder Windows installed its package to.
fn program() -> AppResult<PathBuf> {
    crate::packages::folder_of("Microsoft.DesktopAppInstaller")
        .map(|folder| folder.join("winget.exe"))
        .filter(|p| p.is_file())
        .ok_or_else(|| AppError::InvalidInput("This PC doesn't have winget. Install App Installer from the Microsoft Store, then try again.".into()))
}

fn winget(args: &[&str], on_progress: &mut dyn FnMut(JobProgress)) -> AppResult<Finished> {
    jobs::run_program(&program()?, Encoding::Utf8, args, on_progress)
}

fn directx_installed() -> bool {
    let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    system.join("System32").join(DIRECTX_FILE).is_file()
}

/// Which apps are installed, and which have an update. winget goes online for its list.
pub fn check() -> AppResult<AppsReport> {
    // winget writes this list only to a file.
    let file = std::env::temp_dir().join(format!("sift-winget-{}.json", std::process::id()));
    let export = winget(
        &["export", "--output", &file.to_string_lossy(), "--source", "winget", "--accept-source-agreements", "--disable-interactivity"],
        &mut |_| {},
    );
    let json = read_and_remove(&file);
    let export = export?;
    let installed = json.as_deref().and_then(exported).ok_or_else(|| {
        let said = export.summary.last().cloned().unwrap_or_default();
        AppError::InvalidInput(format!("winget couldn't list this PC's apps. Check the internet connection, then try again. {said}"))
    })?;
    let table = winget(&["upgrade", "--source", "winget", "--accept-source-agreements", "--disable-interactivity"], &mut |_| {})?;
    let updates = upgrades(&table.summary);
    if let Ok(mut listed) = LISTED.lock() {
        *listed = updates.iter().map(|u| u.id.clone()).collect();
    }
    Ok(AppsReport { apps: catalog(&installed, directx_installed()), updates })
}

fn read_and_remove(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok();
    let _ = std::fs::remove_file(file);
    text
}

const QUIET: [&str; 7] =
    ["--exact", "--source", "winget", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"];

/// Install an app from the catalogue.
pub fn install(id: &str, on_progress: &mut dyn FnMut(JobProgress)) -> AppResult<StepReport> {
    let a = CATALOG.iter().find(|a| a.id == id).ok_or_else(|| AppError::InvalidInput(format!("Sift doesn't offer an app called {id}.")))?;
    jobs::ensure_admin("install apps for everyone")?;
    let args: Vec<&str> = ["install", "--id", a.id].into_iter().chain(QUIET).collect();
    outcome(Action::Install, a.name, &winget(&args, on_progress)?)
}

/// Update an app from the last list of updates.
pub fn update(id: &str, on_progress: &mut dyn FnMut(JobProgress)) -> AppResult<StepReport> {
    let listed = LISTED.lock().is_ok_and(|l| l.iter().any(|x| x == id));
    if !listed || !is_id(id) {
        return Err(AppError::InvalidInput("Check for app updates again, then try again.".into()));
    }
    jobs::ensure_admin("update apps for everyone")?;
    let args: Vec<&str> = ["upgrade", "--id", id].into_iter().chain(QUIET).collect();
    outcome(Action::Update, id, &winget(&args, on_progress)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    }

    #[test]
    fn reads_the_update_table() {
        // As winget 1.30 prints it.
        let table = lines(
            "Name                                                         Id                             Version        Available
             -----------------------------------------------------------------------------------------------------------------
             App Installer                                                Microsoft.AppInstaller         1.30.319.0     1.30.320
             Microsoft Visual C++ v14 Redistributable (x64) - 14.52.37025 Microsoft.VCRedist.2015+.x64   14.52.37025.0  14.52.37029.0
             Notepad++ (64-bit x64)                                       Notepad++.Notepad++            8.8.8          8.9.9.1
             Some App                                                     Some.App                       < 2.1          2.3
             7-Zip                                                        7zip.7zip                      25.00          26.01
             5 upgrades available.
             2 package(s) have version numbers that cannot be determined. Use --include-unknown to see all results.",
        );
        let found = upgrades(&table);
        assert_eq!(found.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), ["Microsoft.VCRedist.2015+.x64", "Notepad++.Notepad++", "Some.App", "7zip.7zip"]);
        assert_eq!(found[0].name, "Microsoft Visual C++ v14 Redistributable (x64) - 14.52.37025");
        assert_eq!((found[2].name.as_str(), found[2].installed.as_str(), found[2].available.as_str()), ("Some App", "< 2.1", "2.3"));
    }

    #[test]
    fn reads_translated_and_wide_tables() {
        // Headings and names in other scripts, where columns don't line up by characters.
        let found = upgrades(&lines(
            "名称          ID                  バージョン  利用可能
             ------------------------------------------------
             微信 桌面版   Tencent.WeChat      3.9.1      4.0.2
             2 個のアップグレードを利用できます。",
        ));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].name.as_str(), found[0].id.as_str()), ("微信 桌面版", "Tencent.WeChat"));
        assert!(upgrades(&lines("No installed package found matching input criteria.")).is_empty());
    }

    #[test]
    fn ids() {
        for ok in ["7zip.7zip", "Notepad++.Notepad++", "Microsoft.VCRedist.2015+.x64", "GIMP.GIMP.3"] {
            assert!(is_id(ok), "{ok}");
        }
        for bad in ["", "winget", "--all.x", "a.b --override", "a.b\"", "..", "1.2.3", "Truncated.Na…"] {
            assert!(!is_id(bad), "{bad}");
        }
    }

    #[test]
    fn reads_the_export() {
        let json = r#"{"Sources":[{"Packages":[{"PackageIdentifier":"Git.Git","Version":"2.52.0"},{"PackageIdentifier":"OpenJS.NodeJS"}]}]}"#;
        let ids = exported(json).unwrap();
        assert_eq!(ids, ["Git.Git", "OpenJS.NodeJS"]);
        assert_eq!(exported("not json"), None);
        let on = |id: &str| catalog(&ids, false).into_iter().find(|a| a.id == id).unwrap().installed;
        // Another edition of the same app counts: installing both would clash.
        assert!(on("Git.Git") && on("OpenJS.NodeJS.LTS") && !on("Google.Chrome") && !on(DIRECTX));
        assert!(catalog(&[], true).iter().find(|a| a.id == DIRECTX).unwrap().installed);
    }

    #[test]
    fn catalogue_is_sound() {
        for (i, a) in CATALOG.iter().enumerate() {
            assert!(is_id(a.id), "{}", a.id);
            assert!(!a.name.is_empty() && a.description.ends_with('.'), "{}", a.id);
            assert!(CATALOG[..i].iter().all(|b| b.id != a.id), "{} is listed twice", a.id);
        }
    }

    #[test]
    fn results() {
        let done = |code: u32, said: &[&str]| Finished { code: code as i32, summary: said.iter().map(|s| s.to_string()).collect() };
        use Action::*;
        assert!(!outcome(Install, "X", &done(0, &[])).unwrap().restart);
        // Nothing to do is fine for an install, but an update that didn't happen must say so.
        assert!(!outcome(Install, "X", &done(0x8A15_002B, &["No newer version"])).unwrap().restart);
        assert!(outcome(Update, "X", &done(0x8A15_002B, &["No newer version"])).is_err());
        assert!(outcome(Update, "X", &done(0x8A15_0109, &[])).unwrap().restart);
        assert!(outcome(Install, "X", &done(0x8A15_0011, &[])).unwrap_err().to_string().contains("didn't match"));
        assert_eq!(outcome(Install, "X", &done(0x8A15_0999, &["a", "It broke."])).unwrap_err().to_string(), "X: winget said: It broke. (code 0x8a150999)");
    }

    #[test]
    fn only_offered_apps() {
        assert!(matches!(install("Evil.App", &mut |_| {}), Err(AppError::InvalidInput(_))));
        assert!(matches!(update("Evil.App", &mut |_| {}), Err(AppError::InvalidInput(_))));
        if !crate::platform::is_elevated() {
            assert!(matches!(install("7zip.7zip", &mut |_| {}), Err(AppError::NeedsAdmin(_))));
        }
    }

    /// Opt-in, read-only, goes online: this PC's apps and their updates.
    /// `cargo test winget::tests::this_pc -- --ignored --nocapture`
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn this_pc() {
        let started = std::time::Instant::now();
        let r = check().unwrap();
        for a in &r.apps {
            println!("{} {}", if a.installed { "has" } else { "   " }, a.name);
        }
        for u in &r.updates {
            println!("{:<40} {} -> {}  ({})", u.id, u.installed, u.available, u.name);
        }
        println!("{:?}", started.elapsed());
    }
}
