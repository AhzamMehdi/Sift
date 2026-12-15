//! Leftovers: what an app's uninstaller left behind, found and removed with care.
//!
//! When Sift's uninstall watcher sees a desktop app go (`uninstall::watch`), it saves what it
//! knew about the app: name, publisher, install folder, uninstaller and icon paths (a
//! `Trace`, in the `uninstalled_apps` table, so the search also works after a restart as
//! administrator). `find` then looks for:
//! - Files: the app's own folders (install folder, the uninstaller's and the icon's folder)
//!   if still there; folders named after the app in Program Files, ProgramData and AppData,
//!   alone or in the publisher's folder; Start menu and desktop shortcuts that open
//!   something in the app's folders, or are named after it and open nothing.
//! - Registry: `Software\<publisher>\<app>` and `Software\<app>` (both hives, both views),
//!   Run values, App Paths, file type and link handlers, and COM registrations that start a
//!   program from the app's folders.
//! - Scheduled tasks and stopped services that run a program from the app's folders, or are
//!   named after it and run a program that is gone.
//!
//! For an app whose uninstaller is missing, the same search runs while it is still listed
//! ("forced"), and its entry in Installed apps is a leftover too.
//!
//! Ratings: things that point into the folders Windows recorded for the app, and the
//! publisher\app settings key, are Generally safe; anything found by its name alone is
//! Review first. Nothing Protected is offered, nothing in or around another installed app's
//! folders or named after another app, and none of Windows' shared folders and keys.
//!
//! Removal checks every item again. Files go to the Recycle Bin and into the removal log.
//! Registry keys and values, tasks (as their XML) and services (settings and registry key)
//! are saved first and recorded in the change history (`changes.rs`), so Undo puts them
//! back. A restore point can be made first.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::apps::InstalledApp;
use crate::changes::{RegHive, RegLocation, RegView};
use crate::error::{AppError, AppResult};
use crate::model::EntryKind;
use crate::safety::{self, Known, SafetyLevel, norm, under};

/// What Sift knew about an app when it was uninstalled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trace {
    pub id: String,
    pub name: String,
    pub publisher: Option<String>,
    pub install_location: Option<String>,
    pub uninstall_command: Option<String>,
    pub display_icon: Option<String>,
}

impl From<&InstalledApp> for Trace {
    fn from(a: &InstalledApp) -> Self {
        Trace {
            id: a.id.clone(),
            name: a.name.clone(),
            publisher: a.publisher.clone(),
            install_location: a.install_location.clone(),
            uninstall_command: a.uninstall_command.clone(),
            display_icon: a.display_icon.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LeftoverKind {
    Folder,
    Shortcut,
    RegistryKey,
    RegistryValue,
    Task,
    Service,
}

/// What removing an item acts on. Never sent to the UI: it names items by id only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Path(PathBuf),
    Key(RegLocation),
    Value(RegLocation, String),
    /// A scheduled task, with the program it ran when found (checked again before removal).
    Task { id: String, program: Option<String> },
    /// A service, with its command line when found (checked again before removal).
    Service { id: String, command: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Leftover {
    pub id: u32,
    pub kind: LeftoverKind,
    pub location: String,
    /// Bytes, for files and folders.
    pub size: Option<u64>,
    /// Safe or Review; Protected items are never offered.
    pub level: SafetyLevel,
    /// Why it's counted as the app's, and what to check.
    pub reason: String,
    /// Removing it needs administrator rights (all-users locations).
    pub needs_admin: bool,
    #[serde(skip)]
    pub target: Target,
}

/// One search's results, kept by the app until they're removed or another search starts.
#[derive(Debug, Clone)]
pub struct Session {
    pub trace: Trace,
    pub forced: bool,
    pub items: Vec<Leftover>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftoverScan {
    pub app_id: String,
    pub name: String,
    /// The app is still listed, because its uninstaller is missing.
    pub forced: bool,
    pub items: Vec<Leftover>,
}

impl From<&Session> for LeftoverScan {
    fn from(s: &Session) -> Self {
        LeftoverScan { app_id: s.trace.id.clone(), name: s.trace.name.clone(), forced: s.forced, items: s.items.clone() }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemResult {
    pub id: u32,
    /// "removed", "skipped" or "failed".
    pub outcome: &'static str,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftoverRemoval {
    pub results: Vec<ItemResult>,
    /// The change history entry for the registry, task and service part, for Undo.
    pub change_id: Option<i64>,
    /// The restore point made first, if one was asked for.
    pub restore_point: Option<i64>,
    pub recycled_bytes: u64,
    /// Publisher folders and keys that were left empty and removed as well.
    pub also_removed: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstalledApp {
    pub id: String,
    pub name: String,
    pub publisher: Option<String>,
    /// When Sift uninstalled it, or for one uninstalled elsewhere, when its install was recorded.
    pub at_ms: i64,
    /// Uninstalled outside Sift; Sift knows it from a recorded install.
    pub outside: bool,
}

// ---------------------------------------------------------------- saved traces

/// Save what Sift knew about an app it has just uninstalled.
pub fn remember(conn: &Connection, t: &Trace) -> AppResult<()> {
    let detail = serde_json::to_string(t).map_err(|e| AppError::Internal(e.to_string()))?;
    conn.execute(
        "INSERT OR REPLACE INTO uninstalled_apps (id, at_ms, detail) VALUES (?1, ?2, ?3)",
        params![t.id, crate::db::now_ms(), detail],
    )?;
    Ok(())
}

/// Apps uninstalled with Sift, newest first.
pub fn recent(conn: &Connection, limit: u32) -> AppResult<Vec<(i64, Trace)>> {
    let mut stmt = conn.prepare("SELECT at_ms, detail FROM uninstalled_apps ORDER BY at_ms DESC LIMIT ?1")?;
    let rows = stmt.query_map(params![limit], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().filter_map(|(at, d)| serde_json::from_str(&d).ok().map(|t| (at, t))).collect())
}

pub fn saved(conn: &Connection, id: &str) -> AppResult<Option<Trace>> {
    let detail: Option<String> =
        conn.query_row("SELECT detail FROM uninstalled_apps WHERE id = ?1", params![id], |r| r.get(0)).optional()?;
    Ok(detail.and_then(|d| serde_json::from_str(&d).ok()))
}

// ---------------------------------------------------------------- names

/// Letters and digits only (and + and #), lowercase: "Notepad++" → "notepad++",
/// "VLC media player" → "vlcmediaplayer".
pub fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || *c == '+' || *c == '#').flat_map(char::to_lowercase).collect()
}

/// Names too general to mean one app.
const GENERIC: [&str; 72] = [
    "app", "apps", "application", "applications", "program", "programs", "programfiles", "programdata", "common", "commonfiles",
    "shared", "data", "cache", "caches", "temp", "tmp", "update", "updater", "updates", "tool", "tools", "system", "system32",
    "windows", "microsoft", "users", "user", "public", "default", "packages", "package", "installer", "installers", "install",
    "setup", "uninstall", "uninstaller", "bin", "lib", "x64", "x86", "runtime", "runtimes", "driver", "drivers", "plugin",
    "plugins", "config", "settings", "logs", "log", "desktop", "documents", "downloads", "games", "game", "launcher", "helper",
    "client", "service", "services", "software", "cli", "gui", "sdk", "api", "core", "pro", "free", "lite", "plus", "beta",
];

const ARCH: [&str; 11] = ["x64", "x86", "x86_64", "amd64", "arm64", "win64", "win32", "64-bit", "32-bit", "64bit", "32bit"];

fn is_version(t: &str) -> bool {
    let t = t.strip_prefix('v').unwrap_or(t);
    t.contains('.') && t.starts_with(|c: char| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
}

/// A name without anything in brackets, version numbers and 64-bit markers:
/// "7-Zip 23.01 (x64)" → "7-Zip".
pub fn stripped_name(name: &str) -> String {
    let mut plain = String::new();
    let mut depth = 0u32;
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    plain
        .split_whitespace()
        .filter(|t| {
            let t = t.trim_matches(|c: char| c == ',' || c == '-').to_lowercase();
            !(t.is_empty() || ARCH.contains(&t.as_str()) || is_version(&t))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const COMPANY: [&str; 30] = [
    "inc", "incorporated", "llc", "ltd", "limited", "gmbh", "corp", "corporation", "co", "company", "plc", "ag", "sa", "bv", "pty",
    "srl", "oy", "ab", "kk", "the", "software", "technologies", "technology", "labs", "studios", "group", "international",
    "foundation", "team", "community",
];

/// A publisher without company words: "Mozilla Corporation" → "Mozilla", "Notepad++ Team"
/// → "Notepad++".
pub fn publisher_core(p: &str) -> String {
    p.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty() && !COMPANY.contains(&key(w).as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn usable(k: &str) -> bool {
    k.chars().count() >= 3 && !GENERIC.contains(&k)
}

/// The names an app's folders and keys may have, as `key`s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub app: HashSet<String>,
    pub publisher: HashSet<String>,
}

/// Names from an app's name and publisher: "Mozilla Firefox (x64 en-US)" by "Mozilla"
/// gives "mozillafirefox" and "firefox", publisher "mozilla".
pub fn names_of(name: &str, publisher: Option<&str>) -> Names {
    let stripped = stripped_name(name);
    let mut n = Names::default();
    n.app.extend([key(name), key(&stripped)]);
    if let Some(p) = publisher {
        let core = publisher_core(p);
        n.publisher.extend([key(p), key(&core)]);
        if let Some(first) = core.split_whitespace().next() {
            n.publisher.insert(key(first));
            let lower = stripped.to_lowercase();
            // Kept only when it's still a real name ("GitHub CLI" → "cli" is not).
            if let Some(rest) = lower.strip_prefix(&format!("{} ", first.to_lowercase())).map(key).filter(|r| r.chars().count() >= 4) {
                n.app.insert(rest);
            }
        }
    }
    n.app.retain(|k| usable(k));
    // "Microsoft Corporation": a publisher this general doesn't mark one app's folders.
    if publisher.is_some_and(|p| !usable(&key(&publisher_core(p)))) {
        n.publisher.clear();
    }
    n.publisher.retain(|k| usable(k));
    n
}

// ---------------------------------------------------------------- places

/// Folders that matter for the search: where apps keep files, where shortcuts are, and the
/// shared folders that are never removed themselves.
#[derive(Debug, Clone)]
pub struct Places {
    pub known: Known,
    /// Searched for folders named after the app (as Windows spells them).
    pub data_roots: Vec<String>,
    pub start_menus: Vec<String>,
    pub desktops: Vec<String>,
    /// Normalised. Never removed, nor anything that contains one.
    pub shared: Vec<String>,
    /// Normalised. Removing something here needs administrator rights.
    pub all_users: Vec<String>,
    /// Normalised. Windows' own folders in AppData and ProgramData: nothing in them is
    /// taken for an app's folder (Start menu shortcuts are looked at separately).
    pub windows_data: Vec<String>,
}

/// Shared folders: nothing in them, at any depth, is taken for one app's folder.
const SHARED_TREES: [&str; 21] = [
    "common files",
    "microsoft shared",
    "windowsapps",
    "modifiablewindowsapps",
    "windows nt",
    "windows defender",
    "windows mail",
    "windows media player",
    "windows photo viewer",
    "windows portable devices",
    "windows security",
    "windows sidebar",
    "internet explorer",
    "package cache",
    "installer",
    "installshield installation information",
    "uninstall information",
    "dotnet",
    "reference assemblies",
    "msbuild",
    "windows kits",
];

/// Folder names that are never one app's folder themselves (what's inside may be).
const SHARED_NAMES: [&str; 1] = ["microsoft visual studio"];

/// Is any folder in this (normalised) path one of the shared trees?
fn in_shared_tree(p: &str) -> bool {
    p.split('\\').any(|c| SHARED_TREES.contains(&c))
}

impl Places {
    /// `env` reads an environment variable.
    pub fn new(known: Known, env: impl Fn(&str) -> Option<String>) -> Places {
        let get = |n: &str| env(n).filter(|v| !v.is_empty()).map(|v| v.trim_end_matches('\\').to_string());
        let join = |base: &Option<String>, rest: &str| base.as_ref().map(|b| format!(r"{b}\{rest}"));
        let profile = get("USERPROFILE");
        let local = get("LOCALAPPDATA");
        let roaming = get("APPDATA");
        let program_data = get("ProgramData");
        let public = get("PUBLIC");
        let program_files: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter().filter_map(|n| get(n)).collect();

        let mut data_roots = program_files.clone();
        data_roots.extend([program_data.clone(), roaming.clone(), local.clone(), join(&profile, r"AppData\LocalLow"), join(&local, "Programs")].into_iter().flatten());
        let mut seen = HashSet::new();
        data_roots.retain(|r| seen.insert(norm(r)));
        let start_menus: Vec<String> =
            [join(&roaming, r"Microsoft\Windows\Start Menu\Programs"), join(&program_data, r"Microsoft\Windows\Start Menu\Programs")].into_iter().flatten().collect();
        let desktops: Vec<String> = [join(&profile, "Desktop"), join(&public, "Desktop")].into_iter().flatten().collect();

        let mut shared: Vec<String> = data_roots.iter().chain(&start_menus).chain(&desktops).map(|p| norm(p)).collect();
        shared.extend([known.windows.clone(), known.user_profile.clone(), known.temp.clone()]);
        if let Some(p) = &profile {
            for sub in ["AppData", "Documents", "Pictures", "Videos", "Music", "Downloads", "OneDrive", "Favorites", "Saved Games", "Links", "Contacts", "Searches"] {
                shared.push(norm(&format!(r"{p}\{sub}")));
            }
            if let Some(users) = Path::new(p).parent() {
                shared.push(norm(&users.to_string_lossy()));
            }
        }
        for pf in &program_files {
            shared.extend([norm(&format!(r"{pf}\Common Files")), norm(&format!(r"{pf}\WindowsApps"))]);
        }
        shared.retain(|s| !s.is_empty());

        let mut all_users: Vec<String> = program_files.iter().map(|p| norm(p)).collect();
        all_users.extend([program_data.as_deref().map(norm), public.as_deref().map(norm), Some(known.windows.clone())].into_iter().flatten());
        all_users.retain(|s| !s.is_empty());
        let windows_data: Vec<String> = [join(&local, r"Microsoft\Windows"), join(&local, r"Microsoft\WindowsApps"), join(&roaming, r"Microsoft\Windows"), join(&program_data, "Microsoft")]
            .into_iter()
            .flatten()
            .map(|p| norm(&p))
            .collect();
        Places { known, data_roots, start_menus, desktops, shared, all_users, windows_data }
    }

    #[cfg(windows)]
    pub fn current() -> Places {
        Places::new(safety::known().clone(), |n| std::env::var(n).ok())
    }

    fn needs_admin(&self, p: &str) -> bool {
        self.all_users.iter().any(|a| under(p, a))
    }

    fn in_start_menu(&self, p: &str) -> bool {
        self.start_menus.iter().any(|s| {
            let s = norm(s);
            p != s && under(p, &s)
        })
    }
}

/// Can `path` be one of an app's own folders? Only a full path on a drive, not in Windows,
/// not one of the shared places nor around one, not a shared folder name, not Protected;
/// and outside the known places, two levels deep unless it's named after the app. Returns
/// the path normalised.
pub fn own_folder(path: &str, places: &Places, app_names: &HashSet<String>) -> Option<String> {
    let p = norm(path.trim().trim_matches('"'));
    let b = p.as_bytes();
    if b.len() < 4 || b[1] != b':' || b[2] != b'\\' {
        return None;
    }
    if under(&p, &places.known.windows) || places.shared.iter().any(|s| under(s, &p)) {
        return None;
    }
    let last = p.rsplit('\\').next().unwrap_or("");
    if SHARED_NAMES.contains(&last) || in_shared_tree(&p) || places.windows_data.iter().any(|w| under(&p, w)) {
        return None;
    }
    if safety::classify_with(&places.known, &p, EntryKind::Directory, 0).level == SafetyLevel::Protected {
        return None;
    }
    let in_place = places.shared.iter().any(|s| under(&p, s));
    let depth = p.split('\\').count() - 1;
    if !in_place && depth < 2 && !app_names.contains(&key(last)) {
        return None;
    }
    Some(p)
}

/// The folder of a program in a command line or icon path such as
/// `"C:\App\x.exe",0` or `C:\App\uninst.exe /S`.
fn program_folder(text: &str) -> Option<String> {
    let t = text.trim();
    let t = match t.rsplit_once(',') {
        Some((path, index)) if index.trim().trim_start_matches('-').chars().all(|c| c.is_ascii_digit()) => path,
        _ => t,
    };
    let program = crate::startup::executable_of(t, |p| p.exists())?;
    program.parent().map(|d| d.to_string_lossy().into_owned())
}

/// The folders Windows recorded for an app: its install folder, and the uninstaller's and
/// icon's folders. Normalised, outermost only.
pub fn own_folders(t: &Trace, places: &Places, names: &Names) -> Vec<String> {
    let mut found: Vec<String> = [t.install_location.clone(), t.uninstall_command.as_deref().and_then(program_folder), t.display_icon.as_deref().and_then(program_folder)]
        .into_iter()
        .flatten()
        .filter_map(|p| own_folder(&p, places, &names.app))
        .collect();
    found.sort();
    found.dedup();
    let all = found.clone();
    found.retain(|f| !all.iter().any(|o| o != f && under(f, o)));
    found
}

/// What other installed apps use: their folders and names. Nothing touching these is offered.
#[derive(Debug, Clone, Default)]
pub struct Others {
    pub folders: Vec<String>,
    pub names: HashSet<String>,
}

impl Others {
    pub fn new(apps: &[InstalledApp], except: &str, places: &Places) -> Others {
        let mut o = Others::default();
        for a in apps.iter().filter(|a| a.id != except) {
            let n = names_of(&a.name, a.publisher.as_deref());
            o.names.extend(n.app.iter().cloned());
            o.names.extend(n.publisher.iter().cloned());
            let t = Trace::from(a);
            o.folders.extend(own_folders(&t, places, &n));
            o.folders.extend(a.data_location.iter().map(|d| norm(d)));
        }
        o
    }

    /// Is `p` (normalised) another app's folder, inside one, or around one?
    pub fn clash(&self, p: &str) -> bool {
        self.folders.iter().any(|f| under(f, p) || under(p, f))
    }
}

// ---------------------------------------------------------------- registry shapes

/// Keys directly under Software that belong to Windows or are shared by many apps.
const SOFTWARE_SHARED: [&str; 12] = [
    "microsoft", "classes", "policies", "wow6432node", "wow3264node", "clients", "registeredapplications", "odbc", "windows",
    "intel", "partner", "khronos",
];

/// Keys under Software\Classes that are Windows' own and never one app's.
const CLASSES_SHARED: [&str; 24] = [
    "*", "allfilesystemobjects", "appid", "applications", "clsid", "directory", "drive", "folder", "interface", "local settings",
    "mime", "protocols", "systemfileassociations", "typelib", "wow6432node", "packagedcom", "extensions", "desktopbackground",
    "unknown", "exefile", "lnkfile", "batfile", "cmdfile", "dllfile",
];

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

/// Windows' own file types and link protocols, which apps often take over: never removed,
/// whatever they open now.
fn windows_prog_id(lower: &str) -> bool {
    const NAMES: [&str; 66] = [
        "xmlfile", "htmlfile", "mhtmlfile", "shtmlfile", "xhtmlfile", "txtfile", "inifile", "inffile", "regfile", "batfile", "cmdfile",
        "comfile", "exefile", "dllfile", "lnkfile", "piffile", "scrfile", "sysfile", "ocxfile", "cplfile", "mscfile", "vbsfile",
        "vbefile", "jsfile", "jsefile", "wsffile", "wshfile", "giffile", "jpegfile", "pjpegfile", "pngfile", "tiffile", "icofile",
        "bmpfile", "emffile", "wmffile", "fonfile", "ttffile", "otffile", "themefile", "themepackfile", "desktopthemepackfile",
        "certificate", "cerfile", "crtfile", "catfile", "compressedfolder", "cabfolder", "http", "https", "ftp", "file", "mailto",
        "news", "nntp", "telnet", "tel", "callto", "res", "about", "javascript", "vbscript", "search", "internetshortcut", "urlfile",
        "paint.picture",
    ];
    const PREFIXES: [&str; 9] = ["ms-", "microsoft.", "windows.", "appx", "wmp11.", "wmp.", "msi.", "shell.", "soundrec"];
    NAMES.contains(&lower) || PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn is_guid(s: &str) -> bool {
    s.len() == 38 && s.starts_with('{') && s.ends_with('}')
}

/// Whether Sift may delete this registry key (its path below the hive). Only the shapes
/// the search produces; a second line of defence when removing.
pub fn key_allowed(path: &str) -> bool {
    let lower = path.to_lowercase();
    let parts: Vec<&str> = lower.split('\\').collect();
    if parts.iter().any(|p| p.is_empty()) || parts.first() != Some(&"software") {
        return false;
    }
    let below = |prefix: &str| lower.strip_prefix(&format!("{}\\", prefix.to_lowercase())).filter(|rest| !rest.contains('\\'));
    if below(APP_PATHS).is_some() || below(UNINSTALL).is_some() || below(r"Software\Classes\Applications").is_some() {
        return true;
    }
    if let Some(guid) = below(r"Software\Classes\CLSID") {
        return is_guid(guid);
    }
    if let Some(prog_id) = below(r"Software\Classes") {
        return !prog_id.starts_with('.') && !CLASSES_SHARED.contains(&prog_id) && !windows_prog_id(prog_id);
    }
    matches!(parts.len(), 2 | 3) && !SOFTWARE_SHARED.contains(&parts[1])
}

/// Whether Sift may delete a value: only startup commands in a Run key.
pub fn value_allowed(path: &str) -> bool {
    path.eq_ignore_ascii_case(RUN)
}

// ---------------------------------------------------------------- finding

/// An item before it gets its id.
struct Found {
    kind: LeftoverKind,
    target: Target,
    location: String,
    size: Option<u64>,
    level: SafetyLevel,
    reason: String,
    needs_admin: bool,
}

const TASK_OWN: &str = "A scheduled task that runs a program from the app's folder.";
const TASK_NAMED: &str = "A scheduled task named after the app. The program it runs is gone.";
const SERVICE_OWN: &str = "A service that runs a program from the app's folder. It's stopped.";
const SERVICE_NAMED: &str = "A service named after the app. The program it runs is gone, and it's stopped.";

/// How a scheduled task or service relates to the app: it runs a program from the app's
/// folders (Safe), or it is named after the app and its program is gone (Review).
fn job_rating(name_keys: &[String], command: &str, program: Option<&str>, program_exists: bool, own: &[String], names: &Names) -> Option<SafetyLevel> {
    let text = norm(command);
    if own.iter().any(|f| program.is_some_and(|p| under(&norm(p), f)) || text.contains(&format!("{f}\\"))) {
        return Some(SafetyLevel::Safe);
    }
    let named = name_keys.iter().any(|k| names.app.iter().any(|a| k == a || (a.chars().count() >= 4 && k.contains(a.as_str()))));
    (named && program.is_some() && !program_exists).then_some(SafetyLevel::Review)
}

const OWN_FOLDER: &str = "The app's own folder, as Windows recorded it. Its uninstaller left it behind.";
const OWN_FOLDER_FORCED: &str = "The app's own folder, as Windows recorded it.";
const NAMED_FOLDER: &str = "Named after the app. Check that nothing else you use keeps files here; settings and saved data go with it.";
const NAMED_IN_PUBLISHER: &str = "Named after the app, in its publisher's folder. Settings and saved data go with it.";
const SHORTCUT_OWN: &str = "Opens a program in the app's folder.";
const SHORTCUT_NAMED: &str = "Named after the app, and what it opened is gone.";
const START_FOLDER: &str = "Start menu folder holding only the app's shortcuts.";
const KEY_PUBLISHER_APP: &str = "The app's settings, in its publisher's key.";
const KEY_NAMED: &str = "Settings named after the app. Check that nothing else you use is called that.";
const RUN_VALUE: &str = "Starts a program from the app's folder when you sign in.";
const RUN_NAMED: &str = "Named after the app; starts a program that is gone.";
const APP_PATH: &str = "Lets Windows start the app's program by name (App Paths).";
const HANDLER: &str = "A file type or link handler that opens the app's program.";
const HANDLER_SHARED: &str = "A file type or link handler that opens the app's program. It isn't named after the app, so check that nothing else uses it.";
const COM: &str = "A component registration (COM) for a program in the app's folder.";
const ENTRY: &str = "The app's entry in Installed apps. Its uninstaller is missing, so Windows can't remove it the usual way.";

/// Search for an app's leftovers. `installed` is every app still installed.
#[cfg(windows)]
/// `tracked`: what a recorded install of the app added (`tracking.rs`), if Sift watched it.
pub fn find(t: &Trace, forced: bool, places: &Places, installed: &[InstalledApp], tracked: &[tracking::Added]) -> Vec<Leftover> {
    let others = Others::new(installed, &t.id, places);
    let mut names = names_of(&t.name, t.publisher.as_deref());
    let own = own_folders(t, places, &names);
    for f in &own {
        let p = Path::new(f);
        if let Some(n) = p.file_name() {
            names.app.insert(key(&n.to_string_lossy()));
        }
        // "C:\Program Files\VideoLAN\VLC": VideoLAN is the publisher's folder.
        if let Some(parent) = p.parent()
            && let Some(grand) = parent.parent()
            && places.data_roots.iter().any(|r| norm(r) == norm(&grand.to_string_lossy()))
            && let Some(n) = parent.file_name()
        {
            names.publisher.insert(key(&n.to_string_lossy()));
        }
    }
    names.app.retain(|k| usable(k) && !others.names.contains(k));
    names.publisher.retain(|k| usable(k));
    let own: Vec<String> = own.into_iter().filter(|f| !others.clash(f)).collect();

    let mut found = Vec::new();
    files::folders(forced, &own, &names, &others, places, &mut found);
    files::shortcuts(&own, &names, &others, places, &mut found);
    registry::search(t, forced, &own, &names, &mut found);
    jobs::search(&own, &names, &mut found);
    tracking::offer(tracked, &own, &names, &others, places, &mut found);
    number(found)
}

/// Sort (files, shortcuts, registry), drop anything inside another item, give ids.
fn number(mut found: Vec<Found>) -> Vec<Leftover> {
    // Services and tasks first, so they're gone before their program's folder is removed.
    let rank = |k: LeftoverKind| match k {
        LeftoverKind::Service => 0,
        LeftoverKind::Task => 1,
        LeftoverKind::Folder => 2,
        LeftoverKind::Shortcut => 3,
        LeftoverKind::RegistryKey => 4,
        LeftoverKind::RegistryValue => 5,
    };
    // The same item found twice keeps its better rating (Safe sorts first).
    let level = |l: SafetyLevel| if l == SafetyLevel::Safe { 0 } else { 1 };
    found.sort_by(|a, b| {
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| a.location.to_lowercase().cmp(&b.location.to_lowercase()))
            .then_with(|| level(a.level).cmp(&level(b.level)))
    });
    // A key as hive, view and lowercase path, so nested keys compare as text.
    let key_id = |l: &RegLocation| format!("{:?}|{:?}|{}", l.hive, l.view, l.key.to_lowercase());
    let folders: Vec<String> = found
        .iter()
        .filter_map(|f| match &f.target {
            Target::Path(p) if f.kind == LeftoverKind::Folder => Some(norm(&p.to_string_lossy())),
            _ => None,
        })
        .collect();
    let keys: Vec<String> = found.iter().filter_map(|f| if let Target::Key(l) = &f.target { Some(key_id(l)) } else { None }).collect();
    let inside = |f: &Found| match &f.target {
        Target::Path(p) => {
            let p = norm(&p.to_string_lossy());
            folders.iter().any(|c| c != &p && under(&p, c))
        }
        Target::Key(l) => {
            let p = key_id(l);
            keys.iter().any(|c| c != &p && p.starts_with(&format!("{c}\\")))
        }
        Target::Value(..) | Target::Task { .. } | Target::Service { .. } => false,
    };
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|f| !inside(f))
        .filter(|f| seen.insert(f.location.to_lowercase()))
        .enumerate()
        .map(|(i, f)| Leftover {
            id: i as u32 + 1,
            kind: f.kind,
            location: f.location,
            size: f.size,
            level: f.level,
            reason: f.reason,
            needs_admin: f.needs_admin,
            target: f.target,
        })
        .collect()
}

#[cfg(windows)]
mod files {
    use super::*;

    pub fn is_link_or_junction(p: &Path) -> bool {
        use std::os::windows::fs::MetadataExt;
        std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink() || m.file_attributes() & crate::model::attr::REPARSE_POINT != 0)
    }

    /// A path as Windows spells it (`c:\program files\x` → `C:\Program Files\X`), for display.
    pub fn true_case(path: &Path) -> PathBuf {
        use std::path::Component;
        let mut out = PathBuf::new();
        for c in path.components() {
            match c {
                Component::Prefix(p) => out.push(p.as_os_str().to_ascii_uppercase()),
                Component::Normal(name) => {
                    let found = std::fs::read_dir(&out)
                        .ok()
                        .and_then(|rd| rd.flatten().map(|e| e.file_name()).find(|n| n.to_string_lossy().eq_ignore_ascii_case(&name.to_string_lossy())));
                    out.push(found.unwrap_or_else(|| name.to_os_string()));
                }
                other => out.push(other.as_os_str()),
            }
        }
        out
    }

    pub fn subdirs(dir: &str) -> Vec<(String, PathBuf)> {
        let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
        rd.flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .collect()
    }

    /// A folder that may be offered: there, not a link, not Protected, not shared, not
    /// another app's.
    pub fn offerable(path: &Path, places: &Places, others: &Others) -> bool {
        let p = norm(&path.to_string_lossy());
        path.is_dir()
            && !is_link_or_junction(path)
            && !in_shared_tree(&p)
            && !places.windows_data.iter().any(|w| under(&p, w))
            && !places.shared.iter().any(|s| under(s, &p))
            && !under(&p, &places.known.windows)
            && safety::classify_with(&places.known, &p, EntryKind::Directory, 0).level != SafetyLevel::Protected
            && !others.clash(&p)
    }

    fn folder(path: PathBuf, level: SafetyLevel, reason: &str, places: &Places) -> Found {
        let size = crate::removal::walk(&path).bytes;
        let p = norm(&path.to_string_lossy());
        Found {
            kind: LeftoverKind::Folder,
            location: path.to_string_lossy().into_owned(),
            target: Target::Path(path),
            size: Some(size),
            level,
            reason: reason.into(),
            needs_admin: places.needs_admin(&p),
        }
    }

    pub fn folders(forced: bool, own: &[String], names: &Names, others: &Others, places: &Places, out: &mut Vec<Found>) {
        // The app's own folders, spelled as Windows recorded them where possible.
        for f in own {
            let path = true_case(Path::new(f));
            if offerable(&path, places, others) {
                out.push(folder(path, SafetyLevel::Safe, if forced { OWN_FOLDER_FORCED } else { OWN_FOLDER }, places));
            }
        }
        // Folders named after the app, alone or in the publisher's folder.
        for root in &places.data_roots {
            for (name, path) in subdirs(root) {
                let k = key(&name);
                // "AppData\Roaming\Discord" for Discord (also when it's the publisher's name).
                if names.app.contains(&k) && offerable(&path, places, others) {
                    out.push(folder(path.clone(), SafetyLevel::Review, NAMED_FOLDER, places));
                }
                // "AppData\Local\Mozilla\Firefox" for Mozilla Firefox.
                if names.publisher.contains(&k) {
                    for (inner, inner_path) in subdirs(&path.to_string_lossy()) {
                        if names.app.contains(&key(&inner)) && offerable(&inner_path, places, others) {
                            out.push(folder(inner_path, SafetyLevel::Review, NAMED_IN_PUBLISHER, places));
                        }
                    }
                }
            }
        }
    }

    pub fn lnk_target(path: &Path) -> Option<String> {
        let data = std::fs::read(path).ok()?;
        let (target, _) = crate::startup::parse_lnk(&data)?;
        Some(if target.contains('%') { crate::winreg::expand_env(&target) } else { target })
    }

    pub fn files_in(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() && !t.is_symlink() {
                if depth > 0 {
                    files_in(&e.path(), depth - 1, out);
                }
            } else {
                out.push(e.path());
            }
        }
    }

    /// Does this Start menu folder still hold nothing but shortcuts (checked again before removal)?
    pub fn only_shortcuts(dir: &Path) -> bool {
        let mut inside = Vec::new();
        files_in(dir, 3, &mut inside);
        inside.iter().all(|f| {
            let name = f.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            name == "desktop.ini" || name.ends_with(".lnk") || name.ends_with(".url")
        })
    }

    pub fn shortcuts(own: &[String], names: &Names, others: &Others, places: &Places, out: &mut Vec<Found>) {
        let mut links: Vec<(PathBuf, SafetyLevel)> = Vec::new();
        let roots: Vec<(&String, u32)> = places.start_menus.iter().map(|s| (s, 4)).chain(places.desktops.iter().map(|d| (d, 0))).collect();
        for (root, depth) in roots {
            let mut all = Vec::new();
            files_in(Path::new(root), depth, &mut all);
            for path in all {
                if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
                    continue;
                }
                let Some(target) = lnk_target(&path) else { continue };
                let t = norm(&target);
                let stem = path.file_stem().map(|s| key(&s.to_string_lossy())).unwrap_or_default();
                if own.iter().any(|f| under(&t, f)) {
                    links.push((path, SafetyLevel::Safe));
                } else if names.app.contains(&stem) && !target.is_empty() && !Path::new(&target).exists() && !others.clash(&t) {
                    links.push((path, SafetyLevel::Review));
                }
            }
        }
        // A Start menu folder named after the app that holds only its shortcuts goes whole.
        let mut grouped: HashSet<PathBuf> = HashSet::new();
        for menu in &places.start_menus {
            for (name, dir) in subdirs(menu) {
                let k = key(&name);
                if !names.app.contains(&k) || is_link_or_junction(&dir) {
                    continue;
                }
                let mut inside = Vec::new();
                files_in(&dir, 3, &mut inside);
                inside.retain(|f| !f.file_name().is_some_and(|n| n.eq_ignore_ascii_case("desktop.ini")));
                let mine: Vec<&(PathBuf, SafetyLevel)> = links.iter().filter(|(l, _)| l.starts_with(&dir)).collect();
                if mine.len() != inside.len() {
                    continue;
                }
                let level = if mine.iter().all(|(_, l)| *l == SafetyLevel::Safe) { SafetyLevel::Safe } else { SafetyLevel::Review };
                grouped.extend(mine.iter().map(|(l, _)| l.clone()));
                let p = norm(&dir.to_string_lossy());
                out.push(Found {
                    kind: LeftoverKind::Folder,
                    location: dir.to_string_lossy().into_owned(),
                    target: Target::Path(dir),
                    size: None,
                    level,
                    reason: START_FOLDER.into(),
                    needs_admin: places.needs_admin(&p),
                });
            }
        }
        for (path, level) in links.into_iter().filter(|(l, _)| !grouped.contains(l)) {
            let p = norm(&path.to_string_lossy());
            out.push(Found {
                kind: LeftoverKind::Shortcut,
                location: path.to_string_lossy().into_owned(),
                size: std::fs::metadata(&path).ok().map(|m| m.len()),
                target: Target::Path(path),
                level,
                reason: if level == SafetyLevel::Safe { SHORTCUT_OWN } else { SHORTCUT_NAMED }.into(),
                needs_admin: places.needs_admin(&p),
            });
        }
    }
}

/// Scheduled tasks and services an app left behind.
#[cfg(windows)]
mod jobs {
    use super::*;

    /// Removing a task needs administrator rights unless it runs as the current user.
    pub fn task_needs_admin(t: &crate::tasks::ScheduledTask) -> bool {
        let me = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
        let runs_as_me = t.run_as.as_deref().is_some_and(|r| !me.is_empty() && r.to_lowercase().rsplit('\\').next() == Some(me.as_str()));
        t.highest_privileges || !runs_as_me
    }

    pub fn search(own: &[String], names: &Names, out: &mut Vec<Found>) {
        match crate::tasks::list() {
            Ok(tasks) => {
                for t in tasks.iter().filter(|t| !t.windows && !t.stored_password && t.safety.level != SafetyLevel::Protected) {
                    let command = t.command.as_deref().unwrap_or("");
                    let Some(level) = job_rating(&[key(&t.name)], command, t.target_path.as_deref(), t.target_exists, own, names) else { continue };
                    out.push(Found {
                        kind: LeftoverKind::Task,
                        target: Target::Task { id: t.id.clone(), program: t.target_path.clone() },
                        location: t.id.clone(),
                        size: None,
                        level,
                        reason: if level == SafetyLevel::Safe { TASK_OWN } else { TASK_NAMED }.into(),
                        needs_admin: task_needs_admin(t),
                    });
                }
            }
            Err(e) => tracing::warn!(error = %e, "scheduled tasks weren't searched"),
        }
        match crate::services::list() {
            Ok(services) => {
                let usable = |s: &&crate::services::ServiceItem| {
                    !s.windows
                        && !s.running
                        && s.safety.level != SafetyLevel::Protected
                        && crate::services::built_in_account(s.account.as_deref().unwrap_or(""))
                };
                for s in services.iter().filter(usable) {
                    let Some(level) = job_rating(&[key(&s.name), key(&s.id)], &s.command, s.target_path.as_deref(), s.target_exists, own, names) else {
                        continue;
                    };
                    out.push(Found {
                        kind: LeftoverKind::Service,
                        target: Target::Service { id: s.id.clone(), command: s.command.clone() },
                        location: if s.name.to_lowercase().contains(&s.id.to_lowercase()) { s.name.clone() } else { format!("{} ({})", s.name, s.id) },
                        size: None,
                        level,
                        reason: if level == SafetyLevel::Safe { SERVICE_OWN } else { SERVICE_NAMED }.into(),
                        needs_admin: true,
                    });
                }
            }
            Err(e) => tracing::warn!(error = %e, "services weren't searched"),
        }
    }
}

#[cfg(windows)]
mod registry {
    use super::*;
    use crate::winreg::{Key, Value};

    pub const VIEWS: [(RegHive, RegView); 3] = [(RegHive::CurrentUser, RegView::Native), (RegHive::LocalMachine, RegView::Native), (RegHive::LocalMachine, RegView::Wow32)];

    fn at(hive: RegHive, view: RegView, key: String) -> RegLocation {
        RegLocation { hive, view, key }
    }

    pub fn open(l: &RegLocation) -> Option<Key> {
        let (h, v) = l.hive_view();
        Key::open(h, &l.key, v)
    }

    /// Does this command or path start something in one of the app's folders? A quick text
    /// check first, then the program is worked out properly.
    pub fn points_into(text: &str, own: &[String]) -> bool {
        if own.is_empty() {
            return false;
        }
        let expanded = if text.contains('%') { crate::winreg::expand_env(text) } else { text.to_string() };
        let lower = expanded.to_lowercase().replace('/', "\\");
        if !own.iter().any(|f| lower.contains(f.as_str())) {
            return false;
        }
        let program = crate::startup::executable_of(&expanded, |p| p.exists()).map(|p| norm(&p.to_string_lossy())).unwrap_or_else(|| norm(expanded.trim_matches('"')));
        own.iter().any(|f| under(&program, f))
    }

    fn key_found(l: RegLocation, level: SafetyLevel, reason: &str) -> Found {
        Found {
            kind: LeftoverKind::RegistryKey,
            location: l.path(),
            needs_admin: l.hive == RegHive::LocalMachine,
            target: Target::Key(l),
            size: None,
            level,
            reason: reason.into(),
        }
    }

    pub fn search(t: &Trace, forced: bool, own: &[String], names: &Names, out: &mut Vec<Found>) {
        for (hive, view) in VIEWS {
            let software = at(hive, view, "Software".into());
            if let Some(root) = open(&software) {
                for sub in root.subkey_names() {
                    let k = key(&sub);
                    if SOFTWARE_SHARED.contains(&sub.to_lowercase().as_str()) {
                        continue;
                    }
                    if names.app.contains(&k) && !names.publisher.contains(&k) {
                        out.push(key_found(at(hive, view, format!(r"Software\{sub}")), SafetyLevel::Review, KEY_NAMED));
                    }
                    if names.publisher.contains(&k)
                        && let Some(pub_key) = root.subkey(&sub, view.into_view())
                    {
                        for inner in pub_key.subkey_names() {
                            if names.app.contains(&key(&inner)) {
                                out.push(key_found(at(hive, view, format!(r"Software\{sub}\{inner}")), SafetyLevel::Safe, KEY_PUBLISHER_APP));
                            }
                        }
                    }
                }
            }
            // Run values.
            let run = at(hive, view, RUN.into());
            if let Some(k) = open(&run) {
                for (name, value) in k.values() {
                    let Value::Str(cmd) = value else { continue };
                    let level = if points_into(&cmd, own) {
                        Some((SafetyLevel::Safe, RUN_VALUE))
                    } else {
                        let gone = crate::startup::executable_of(&cmd, |p| p.exists()).is_some_and(|p| !p.exists());
                        (gone && names.app.contains(&key(&name))).then_some((SafetyLevel::Review, RUN_NAMED))
                    };
                    if let Some((level, reason)) = level {
                        out.push(Found {
                            kind: LeftoverKind::RegistryValue,
                            location: format!(r"{}\{name}", run.path()),
                            needs_admin: hive == RegHive::LocalMachine,
                            target: Target::Value(run.clone(), name),
                            size: None,
                            level,
                            reason: reason.into(),
                        });
                    }
                }
            }
            // App Paths.
            let app_paths = at(hive, view, APP_PATHS.into());
            if let Some(k) = open(&app_paths) {
                for sub in k.subkey_names() {
                    let target = k.subkey(&sub, view.into_view()).and_then(|s| s.string(""));
                    if target.is_some_and(|p| points_into(&p, own)) {
                        out.push(key_found(at(hive, view, format!(r"{APP_PATHS}\{sub}")), SafetyLevel::Safe, APP_PATH));
                    }
                }
            }
            classes(hive, view, own, names, out);
        }
        if forced && let Some(entry) = uninstall_entry(&t.id) {
            out.push(key_found(entry, SafetyLevel::Safe, ENTRY));
        }
    }

    /// File type and link handlers (Software\Classes\<ProgID>, Applications\<exe>) whose
    /// commands all start the app's program, and COM classes served from the app's folders.
    fn classes(hive: RegHive, view: RegView, own: &[String], names: &Names, out: &mut Vec<Found>) {
        if own.is_empty() {
            return;
        }
        let base = at(hive, view, r"Software\Classes".into());
        let Some(root) = open(&base) else { return };
        let v = view.into_view();
        // ProgIDs: the 32-bit view shares them with the 64-bit one, so read them once.
        if view == RegView::Native {
            for name in root.subkey_names() {
                let lower = name.to_lowercase();
                if lower.starts_with('.') || CLASSES_SHARED.contains(&lower.as_str()) || windows_prog_id(&lower) {
                    continue;
                }
                let Some(programs) = root.subkey(&name, v).and_then(|k| handler(&k, v, own)) else { continue };
                // Safe when it's named after the app or its program ("ChromeHTML" opens
                // chrome.exe); otherwise another app or Windows may use the name too.
                let k = key(&name);
                let named = programs.iter().any(|p| p.chars().count() >= 3 && k.contains(p.as_str()))
                    || names.app.iter().chain(&names.publisher).any(|n| n.chars().count() >= 4 && k.contains(n.as_str()));
                let (level, reason) = if named { (SafetyLevel::Safe, HANDLER) } else { (SafetyLevel::Review, HANDLER_SHARED) };
                out.push(key_found(at(hive, view, format!(r"Software\Classes\{name}")), level, reason));
            }
            if let Some(apps) = root.subkey("Applications", v) {
                for exe in apps.subkey_names() {
                    if apps.subkey(&exe, v).and_then(|k| handler(&k, v, own)).is_some() {
                        out.push(key_found(at(hive, view, format!(r"Software\Classes\Applications\{exe}")), SafetyLevel::Safe, HANDLER));
                    }
                }
            }
        }
        if let Some(clsid) = root.subkey("CLSID", v) {
            for guid in clsid.subkey_names().into_iter().filter(|g| is_guid(g)) {
                let served = ["InprocServer32", "LocalServer32"]
                    .iter()
                    .any(|s| clsid.subkey(&format!(r"{guid}\{s}"), v).and_then(|k| k.string("")).is_some_and(|p| points_into(&p, own)));
                if served {
                    out.push(key_found(at(hive, view, format!(r"Software\Classes\CLSID\{guid}")), SafetyLevel::Safe, COM));
                }
            }
        }
    }

    /// If every command of a handler (`shell\<verb>\command`) starts a program in the app's
    /// folders, those programs' names; None if it has none, or any starts something else.
    fn handler(k: &Key, v: crate::winreg::View, own: &[String]) -> Option<Vec<String>> {
        let shell = k.subkey("shell", v)?;
        let mut programs = Vec::new();
        for verb in shell.subkey_names() {
            let Some(cmd) = shell.subkey(&format!(r"{verb}\command"), v).and_then(|c| c.string("")) else { continue };
            if !points_into(&cmd, own) {
                return None;
            }
            let expanded = if cmd.contains('%') { crate::winreg::expand_env(&cmd) } else { cmd };
            if let Some(stem) = crate::startup::executable_of(&expanded, |p| p.exists()).and_then(|p| p.file_stem().map(|s| key(&s.to_string_lossy()))) {
                programs.push(stem);
            }
        }
        (!programs.is_empty()).then_some(programs)
    }

    /// The Uninstall key behind an app id (`HKLM|64|{key}`).
    pub fn uninstall_entry(id: &str) -> Option<RegLocation> {
        let mut parts = id.splitn(3, '|');
        let (h, v, k) = (parts.next()?, parts.next()?, parts.next()?);
        if k.is_empty() || k.contains('\\') {
            return None;
        }
        let hive = if h == "HKLM" { RegHive::LocalMachine } else { RegHive::CurrentUser };
        let view = if v == "32" { RegView::Wow32 } else { RegView::Native };
        Some(at(hive, view, format!(r"{UNINSTALL}\{k}")))
    }
}

// ---------------------------------------------------------------- removing

/// Remove the chosen leftovers. `places` and `installed` are read again by the caller
/// (`Places::current`, `apps::list`). With the Recycle Bin remover, run on a thread with COM
/// initialised single-threaded (`removal::with_sta`).
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn remove(
    conn: &Connection,
    s: &Session,
    ids: &[u32],
    acknowledge_review: bool,
    restore_point: bool,
    remover: &dyn crate::removal::Remover,
    places: &Places,
    installed: &[InstalledApp],
) -> AppResult<LeftoverRemoval> {
    use crate::changes::{self, Area, Change};
    use crate::winreg;

    let name = &s.trace.name;
    if ids.is_empty() {
        return Err(AppError::InvalidInput("Choose what to remove first.".into()));
    }
    let chosen: Vec<&Leftover> = ids
        .iter()
        .map(|id| s.items.iter().find(|i| i.id == *id).ok_or_else(|| AppError::InvalidInput("Search for leftovers again, then try again.".into())))
        .collect::<AppResult<_>>()?;
    if !acknowledge_review && chosen.iter().any(|i| i.level != SafetyLevel::Safe) {
        return Err(AppError::InvalidInput("Confirm that you've checked the items marked Review first.".into()));
    }
    // The app must still be gone (or, forced, still without an uninstaller).
    let current = crate::apps::find(&s.trace.id);
    match (&current, s.forced) {
        (Some(_), false) => return Err(AppError::InvalidInput(format!("{name} is installed again, so these are its files now. Nothing was removed."))),
        (Some(app), true) if crate::uninstall::plan(app, true, &crate::uninstall::program_exists, &crate::uninstall::program_dirs()).is_ok() => {
            return Err(AppError::InvalidInput(format!("{name} has an uninstaller again. Uninstall it the usual way first.")));
        }
        _ => {}
    }

    let restore = if restore_point {
        match crate::restore::create(&format!("Sift: before removing what {name} left"))? {
            crate::restore::RestorePoint::Created { sequence } => Some(sequence),
            crate::restore::RestorePoint::Off => {
                return Err(AppError::InvalidInput(
                    "System Protection is off, so Windows can't make a restore point. Untick \"Create a restore point first\" to go on without one; nothing was removed.".into(),
                ));
            }
        }
    } else {
        None
    };

    let others = Others::new(installed, &s.trace.id, places);
    let elevated = crate::platform::is_elevated();
    let denied = |code: u32| match code {
        5 if !elevated => "Needs administrator rights. Restart Sift as administrator, then try again.".to_string(),
        5 => "Windows doesn't allow removing it.".to_string(),
        2 => "Already gone.".to_string(),
        c => format!("Windows refused (error {c})."),
    };

    let mut results = Vec::new();
    let mut recorded: Vec<Change> = Vec::new();
    let mut recycled = 0u64;
    let mut also = Vec::new();
    let result = |id, outcome, message: Option<String>| ItemResult { id, outcome, message };

    for item in chosen {
        let r = match &item.target {
            Target::Key(l) => {
                if !key_allowed(&l.key) {
                    result(item.id, "skipped", Some("Sift doesn't remove this key.".into()))
                } else {
                    let (h, v) = l.hive_view();
                    match winreg::read_tree(h, &l.key, v) {
                        Ok(None) => result(item.id, "skipped", Some("Already gone.".into())),
                        Err(_) => result(item.id, "failed", Some("Part of it can't be read, so it wasn't removed: Sift only removes what it can put back.".into())),
                        Ok(Some(saved)) => match winreg::delete_tree(h, &l.key, v) {
                            Ok(()) => {
                                recorded.push(Change::RegistryKey { at: l.clone(), before: Some(saved), after: None });
                                // Software\Publisher left empty goes too.
                                let parts: Vec<&str> = l.key.split('\\').collect();
                                if parts.len() == 3 && parts[0].eq_ignore_ascii_case("software") {
                                    let parent = RegLocation { key: format!(r"{}\{}", parts[0], parts[1]), ..l.clone() };
                                    if !others.names.contains(&key(parts[1]))
                                        && let Ok(Some(rest)) = winreg::read_tree(h, &parent.key, v)
                                        && rest.values.is_empty()
                                        && rest.keys.is_empty()
                                        && winreg::delete_tree(h, &parent.key, v).is_ok()
                                    {
                                        also.push(parent.path());
                                        recorded.push(Change::RegistryKey { at: parent, before: Some(rest), after: None });
                                    }
                                }
                                result(item.id, "removed", None)
                            }
                            Err(code) => result(item.id, "failed", Some(denied(code))),
                        },
                    }
                }
            }
            Target::Value(l, value) => {
                let (h, v) = l.hive_view();
                if !value_allowed(&l.key) {
                    result(item.id, "skipped", Some("Sift doesn't remove this value.".into()))
                } else if let Some(before) = winreg::read_raw(h, &l.key, v, value) {
                    match winreg::delete_value(h, &l.key, v, value) {
                        Ok(()) => {
                            recorded.push(Change::RegistryValue { at: l.clone(), name: value.clone(), before: Some(before), after: None });
                            result(item.id, "removed", None)
                        }
                        Err(code) => result(item.id, "failed", Some(denied(code))),
                    }
                } else {
                    result(item.id, "skipped", Some("Already gone.".into()))
                }
            }
            Target::Task { id, program } => match crate::tasks::get(id) {
                Err(_) => result(item.id, "skipped", Some("Already gone.".into())),
                Ok(t) if t.windows || t.stored_password || t.target_path != *program => {
                    result(item.id, "skipped", Some("It changed since the search. Search again.".into()))
                }
                Ok(_) => match crate::tasks::delete(id) {
                    Ok(xml) => {
                        recorded.push(Change::Task { id: id.clone(), before: Some(xml), after: None });
                        result(item.id, "removed", None)
                    }
                    Err(e) => result(item.id, "failed", Some(e.to_string())),
                },
            },
            Target::Service { id, command } => match crate::services::get(id) {
                Err(_) => result(item.id, "skipped", Some("Already gone.".into())),
                Ok(s) if s.windows || s.command != *command => result(item.id, "skipped", Some("It changed since the search. Search again.".into())),
                Ok(s) if s.running => result(item.id, "skipped", Some("It's running now, so something still uses it.".into())),
                Ok(_) => match crate::services::remove(id) {
                    Ok(snapshot) => {
                        recorded.push(Change::Service { id: id.clone(), before: Some(Box::new(snapshot)), after: None });
                        result(item.id, "removed", None)
                    }
                    Err(e) => result(item.id, "failed", Some(e.to_string())),
                },
            },
            Target::Path(path) => {
                let p = norm(&path.to_string_lossy());
                let is_dir = item.kind == LeftoverKind::Folder;
                let fresh = if is_dir {
                    path.is_dir() && files::offerable(path, places, &others)
                        || (places.in_start_menu(&p) && path.is_dir() && !files::is_link_or_junction(path) && files::only_shortcuts(path))
                } else {
                    path.is_file() && !files::is_link_or_junction(path) && (places.in_start_menu(&p) || places.desktops.iter().any(|d| under(&p, &norm(d))))
                };
                if !path.exists() {
                    result(item.id, "skipped", Some("Already gone.".into()))
                } else if !fresh {
                    result(item.id, "skipped", Some("It changed since the search (it's now a link, or another app uses it). Search again.".into()))
                } else {
                    let bytes = if is_dir { crate::removal::walk(path).bytes } else { std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) };
                    let outcome = remover.remove(path, is_dir);
                    let (outcome, message) = match outcome {
                        Ok(()) => {
                            recycled += bytes;
                            // A publisher's folder left empty goes too.
                            if let Some(parent) = path.parent() {
                                let pn = norm(&parent.to_string_lossy());
                                let parent_name = parent.file_name().map(|n| key(&n.to_string_lossy())).unwrap_or_default();
                                let empty = std::fs::read_dir(parent).is_ok_and(|mut d| d.next().is_none());
                                if empty
                                    && !places.shared.iter().any(|s| under(s, &pn))
                                    && !others.clash(&pn)
                                    && !others.names.contains(&parent_name)
                                    && places.data_roots.iter().chain(&places.start_menus).any(|r| parent.parent().is_some_and(|pp| norm(&pp.to_string_lossy()) == norm(r)))
                                    && std::fs::remove_dir(parent).is_ok()
                                {
                                    also.push(parent.to_string_lossy().into_owned());
                                }
                            }
                            ("removed", None)
                        }
                        Err(e) => ("failed", Some(e)),
                    };
                    let mode = remover.mode();
                    if let Err(e) = conn.execute(
                        "INSERT INTO removal_log (at_ms, scan_id, path, kind, bytes, mode, outcome, message) VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            crate::db::now_ms(),
                            path.to_string_lossy(),
                            if is_dir { EntryKind::Directory } else { EntryKind::File }.to_db(),
                            bytes as i64,
                            if mode == crate::removal::RemovalMode::Recycle { "recycle" } else { "permanent" },
                            outcome,
                            message.clone().unwrap_or_else(|| format!("Left behind by {name}.")),
                        ],
                    ) {
                        tracing::warn!(error = %e, "could not write the removal log");
                    }
                    result(item.id, outcome, message)
                }
            }
        };
        results.push(r);
    }

    let change_id = if recorded.is_empty() {
        None
    } else {
        changes::record(conn, Area::Uninstall, &format!("Removed what {name} left behind"), restore, &recorded)
            .inspect_err(|e| tracing::warn!(error = %e, "could not record the registry changes"))
            .ok()
    };
    tracing::info!(app = %name, removed = results.iter().filter(|r| r.outcome == "removed").count(), "leftovers removed");
    Ok(LeftoverRemoval { results, change_id, restore_point: restore, recycled_bytes: recycled, also_removed: also })
}

/// Start a search: for an app Sift uninstalled (from its saved trace), or for a listed app
/// whose uninstaller is missing (forced).
#[cfg(windows)]
pub fn search(conn: &Connection, id: &str) -> AppResult<Session> {
    let installed = crate::apps::list();
    let (trace, forced) = match installed.iter().find(|a| a.id == id) {
        Some(app) => {
            if app.package_full_name.is_some() {
                return Err(AppError::InvalidInput("Windows removes Store and packaged apps with their data, so there's nothing left to look for.".into()));
            }
            if app.safety.level == SafetyLevel::Protected {
                return Err(AppError::InvalidInput(format!("Sift doesn't remove this app. {}", app.safety.reason)));
            }
            if crate::uninstall::is_sift(app) {
                return Err(AppError::InvalidInput("Sift doesn't remove itself.".into()));
            }
            if crate::uninstall::plan(app, true, &crate::uninstall::program_exists, &crate::uninstall::program_dirs()).is_ok() {
                return Err(AppError::InvalidInput(format!(
                    "{} is still installed. Uninstall it first; when its uninstaller finishes, Sift offers to look for what it left behind.",
                    app.name
                )));
            }
            (Trace::from(app), true)
        }
        None => {
            let recorded = || tracking::records_for(conn, id).ok().and_then(|r| r.into_iter().find_map(|r| r.apps.into_iter().find(|a| a.id == id)));
            let trace = saved(conn, id)?.or_else(recorded).ok_or_else(|| {
                AppError::NotFound("Sift has no record of this app. It looks for leftovers of apps it uninstalled, or whose install it recorded.".into())
            })?;
            (trace, false)
        }
    };
    let tracked: Vec<tracking::Added> = tracking::records_for(conn, id)?.into_iter().flat_map(|r| r.added).collect();
    let places = Places::current();
    let items = find(&trace, forced, &places, &installed, &tracked);
    tracing::info!(app = %trace.name, forced, found = items.len(), "leftover search finished");
    Ok(Session { trace, forced, items })
}

#[cfg(not(windows))]
pub fn search(_: &Connection, _: &str) -> AppResult<Session> {
    Err(AppError::InvalidInput("Leftovers can only be found on Windows.".into()))
}

pub mod tracking;

#[cfg(test)]
mod tests;
