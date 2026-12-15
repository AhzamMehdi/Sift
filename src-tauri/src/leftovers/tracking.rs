//! Install tracking: what an install adds, found by comparing what's on the PC before and
//! after it.
//!
//! `take` notes, in memory, the places installers add to: folders two levels deep in
//! Program Files, ProgramData and AppData; Start menu folders and shortcuts, and desktop
//! shortcuts; registry keys `Software\<X>` and `Software\<X>\<Y>`, file types, COM classes,
//! App Paths and Run values, in both hives and views; services; scheduled tasks; installed
//! apps. Windows' own and shared places are left out, as the leftover search leaves them
//! out. `added` compares two snapshots and keeps what's new, outermost only (a new folder,
//! not every folder inside it).
//!
//! The record is kept with the apps that appeared during the install (a `Trace` each).
//! When one of them is uninstalled, in Sift or not, the leftover search offers what the
//! install added and is still there: Generally safe when it's named after the app or
//! belongs to its folders, Review first otherwise, since something else may have added it
//! while the install ran.

use std::collections::{HashMap, HashSet};

use super::*;

/// One thing an install added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Added {
    Folder { path: String },
    Shortcut { path: String },
    Key { at: RegLocation },
    Value { at: RegLocation, name: String },
    Task { id: String },
    Service { id: String },
}

fn key_identity(hive: RegHive, view: RegView, key: &str) -> String {
    format!("k|{hive:?}|{view:?}|{}", key.to_lowercase())
}

impl Added {
    /// The same thing in two snapshots has the same identity.
    fn identity(&self) -> String {
        match self {
            Added::Folder { path } => format!("f|{}", norm(path)),
            Added::Shortcut { path } => format!("s|{}", norm(path)),
            Added::Key { at } => key_identity(at.hive, at.view, &at.key),
            Added::Value { at, name } => format!("v|{:?}|{:?}|{}|{}", at.hive, at.view, at.key.to_lowercase(), name.to_lowercase()),
            Added::Task { id } => format!("t|{}", id.to_lowercase()),
            Added::Service { id } => format!("x|{}", id.to_lowercase()),
        }
    }

    /// The identity of the folder or key it is in.
    fn parent(&self) -> Option<String> {
        let folder = |p: &str| Path::new(p).parent().map(|d| format!("f|{}", norm(&d.to_string_lossy())));
        match self {
            Added::Folder { path } | Added::Shortcut { path } => folder(path),
            Added::Key { at } => at.key.rsplit_once('\\').map(|(p, _)| key_identity(at.hive, at.view, p)),
            _ => None,
        }
    }

    pub fn kind(&self) -> LeftoverKind {
        match self {
            Added::Folder { .. } => LeftoverKind::Folder,
            Added::Shortcut { .. } => LeftoverKind::Shortcut,
            Added::Key { .. } => LeftoverKind::RegistryKey,
            Added::Value { .. } => LeftoverKind::RegistryValue,
            Added::Task { .. } => LeftoverKind::Task,
            Added::Service { .. } => LeftoverKind::Service,
        }
    }

    pub fn location(&self) -> String {
        match self {
            Added::Folder { path } | Added::Shortcut { path } => path.clone(),
            Added::Key { at } => at.path(),
            Added::Value { at, name } => format!(r"{}\{name}", at.path()),
            Added::Task { id } | Added::Service { id } => id.clone(),
        }
    }
}

/// What's on the PC at one moment.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub items: HashMap<String, Added>,
    /// Installed desktop apps, by id.
    pub apps: HashMap<String, Trace>,
}

impl Snapshot {
    pub fn insert(&mut self, a: Added) {
        self.items.insert(a.identity(), a);
    }
}

/// What's in `after` and not in `before`, outermost only, sorted.
pub fn added(before: &Snapshot, after: &Snapshot) -> Vec<Added> {
    let new: HashMap<&String, &Added> = after.items.iter().filter(|(k, _)| !before.items.contains_key(*k)).collect();
    let mut out: Vec<Added> = new
        .values()
        .filter(|a| a.parent().is_none_or(|p| !new.contains_key(&p)))
        .map(|a| (*a).clone())
        .collect();
    out.sort_by_key(|a| a.identity());
    out
}

/// Apps that appeared between the snapshots.
pub fn new_apps(before: &Snapshot, after: &Snapshot) -> Vec<Trace> {
    let mut apps: Vec<Trace> = after.apps.iter().filter(|(id, _)| !before.apps.contains_key(*id)).map(|(_, t)| t.clone()).collect();
    apps.sort_by_key(|t| t.name.to_lowercase());
    apps
}

// ---------------------------------------------------------------- records

/// One recorded install.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallRecord {
    pub at_ms: i64,
    pub apps: Vec<Trace>,
    pub added: Vec<Added>,
}

fn to_json<T: Serialize + ?Sized>(v: &T) -> AppResult<String> {
    serde_json::to_string(v).map_err(|e| AppError::Internal(e.to_string()))
}

pub fn save(conn: &Connection, apps: &[Trace], added: &[Added]) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO install_records (at_ms, apps, added) VALUES (?1, ?2, ?3)",
        params![crate::db::now_ms(), to_json(apps)?, to_json(added)?],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Every recorded install, newest first.
pub fn records(conn: &Connection) -> AppResult<Vec<InstallRecord>> {
    let mut stmt = conn.prepare("SELECT at_ms, apps, added FROM install_records ORDER BY id DESC")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(at_ms, apps, added)| Some(InstallRecord { at_ms, apps: serde_json::from_str(&apps).ok()?, added: serde_json::from_str(&added).ok()? }))
        .collect())
}

/// Recorded installs that include this app.
pub fn records_for(conn: &Connection, app_id: &str) -> AppResult<Vec<InstallRecord>> {
    Ok(records(conn)?.into_iter().filter(|r| r.apps.iter().any(|a| a.id == app_id)).collect())
}

// ---------------------------------------------------------------- offering

const TRACKED: &str = "Its installer added this (Sift recorded the install).";
const TRACKED_UNSURE: &str =
    "Added while it was being installed (Sift recorded the install), but it isn't named after the app: check that nothing else added it.";

/// Is this text a name of the app (or contains one long enough to mean it)?
fn named_after(text: &str, names: &HashSet<String>) -> bool {
    let k = key(text);
    !k.is_empty() && names.iter().any(|n| k == *n || (n.chars().count() >= 4 && k.contains(n.as_str())))
}

/// The last part of a path or key.
fn last(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// Offer what a recorded install added and is still there, under the same rules as the
/// rest of the search.
#[cfg(windows)]
pub(super) fn offer(added: &[Added], own: &[String], names: &Names, others: &Others, places: &Places, out: &mut Vec<Found>) {
    let rate = |related: bool| if related { (SafetyLevel::Safe, TRACKED) } else { (SafetyLevel::Review, TRACKED_UNSURE) };
    let in_own = |p: &str| {
        let p = norm(p);
        own.iter().any(|f| under(&p, f))
    };
    let another_apps = |name: &str| others.names.contains(&key(name));
    for a in added {
        let found = match a {
            Added::Folder { path } => {
                let p = Path::new(path);
                let n = norm(path);
                let start = places.in_start_menu(&n) && p.is_dir() && !files::is_link_or_junction(p) && files::only_shortcuts(p);
                if another_apps(last(path)) || !(start || files::offerable(p, places, others)) {
                    continue;
                }
                let (level, reason) = rate(named_after(last(path), &names.app) || in_own(path));
                Found {
                    kind: LeftoverKind::Folder,
                    target: Target::Path(p.to_path_buf()),
                    location: path.clone(),
                    size: if start { None } else { Some(crate::removal::walk(p).bytes) },
                    level,
                    reason: reason.into(),
                    needs_admin: places.needs_admin(&n),
                }
            }
            Added::Shortcut { path } => {
                let p = Path::new(path);
                if !p.is_file() || files::is_link_or_junction(p) {
                    continue;
                }
                let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                if another_apps(&stem) {
                    continue;
                }
                let into_own = files::lnk_target(p).is_some_and(|t| in_own(&t));
                let (level, reason) = rate(into_own || named_after(&stem, &names.app));
                Found {
                    kind: LeftoverKind::Shortcut,
                    target: Target::Path(p.to_path_buf()),
                    location: path.clone(),
                    size: std::fs::metadata(p).ok().map(|m| m.len()),
                    level,
                    reason: reason.into(),
                    needs_admin: places.needs_admin(&norm(path)),
                }
            }
            Added::Key { at } => {
                if !key_allowed(&at.key) || another_apps(last(&at.key)) || registry::open(at).is_none() {
                    continue;
                }
                let (level, reason) = rate(named_after(last(&at.key), &names.app));
                Found {
                    kind: LeftoverKind::RegistryKey,
                    target: Target::Key(at.clone()),
                    location: at.path(),
                    size: None,
                    level,
                    reason: reason.into(),
                    needs_admin: at.hive == RegHive::LocalMachine,
                }
            }
            Added::Value { at, name } => {
                if !value_allowed(&at.key) {
                    continue;
                }
                let Some(data) = registry::open(at).and_then(|k| k.string(name)) else { continue };
                let (level, reason) = rate(named_after(name, &names.app) || registry::points_into(&data, own));
                Found {
                    kind: LeftoverKind::RegistryValue,
                    target: Target::Value(at.clone(), name.clone()),
                    location: a.location(),
                    size: None,
                    level,
                    reason: reason.into(),
                    needs_admin: at.hive == RegHive::LocalMachine,
                }
            }
            Added::Task { id } => {
                let Ok(t) = crate::tasks::get(id) else { continue };
                if t.windows || t.stored_password || t.safety.level == SafetyLevel::Protected {
                    continue;
                }
                let (level, reason) = rate(named_after(&t.name, &names.app) || t.target_path.as_deref().is_some_and(in_own));
                Found {
                    kind: LeftoverKind::Task,
                    target: Target::Task { id: t.id.clone(), program: t.target_path.clone() },
                    location: t.id.clone(),
                    size: None,
                    level,
                    reason: reason.into(),
                    needs_admin: jobs::task_needs_admin(&t),
                }
            }
            Added::Service { id } => {
                let Ok(s) = crate::services::get(id) else { continue };
                let usable = !s.windows
                    && !s.running
                    && s.safety.level != SafetyLevel::Protected
                    && !s.command.to_lowercase().trim_matches('"').ends_with(".sys")
                    && crate::services::built_in_account(s.account.as_deref().unwrap_or(""));
                if !usable {
                    continue;
                }
                let related = named_after(&s.name, &names.app) || named_after(&s.id, &names.app) || s.target_path.as_deref().is_some_and(in_own);
                let (level, reason) = rate(related);
                Found {
                    kind: LeftoverKind::Service,
                    target: Target::Service { id: s.id.clone(), command: s.command.clone() },
                    location: if s.name.to_lowercase().contains(&s.id.to_lowercase()) { s.name.clone() } else { format!("{} ({})", s.name, s.id) },
                    size: None,
                    level,
                    reason: reason.into(),
                    needs_admin: true,
                }
            }
        };
        out.push(found);
    }
}

// ---------------------------------------------------------------- snapshots

/// Folders whose new subfolders are never an install's: caches and scratch space Windows
/// and drivers fill all the time.
const NOISE: [&str; 8] = ["temp", "tmp", "crashdumps", "d3dscache", "packages", "nvidia", "nvidia corporation", "connecteddevicesplatform"];

/// Note what's on the PC now, where installers add things. Reads only.
#[cfg(windows)]
pub fn take(places: &Places) -> Snapshot {
    use crate::winreg::{Hive, Key, View};

    let mut s = Snapshot::default();
    let skip = |p: &Path| {
        let n = norm(&p.to_string_lossy());
        files::is_link_or_junction(p)
            || in_shared_tree(&n)
            || places.windows_data.iter().any(|w| under(&n, w))
            || (!places.known.temp.is_empty() && under(&n, &places.known.temp))
            || NOISE.contains(&last(&n))
    };
    let path = |p: &Path| p.to_string_lossy().into_owned();

    // Folders, two levels deep.
    for root in &places.data_roots {
        for (_, d1) in files::subdirs(root) {
            if skip(&d1) {
                continue;
            }
            for (_, d2) in files::subdirs(&path(&d1)) {
                if !skip(&d2) {
                    s.insert(Added::Folder { path: path(&d2) });
                }
            }
            s.insert(Added::Folder { path: path(&d1) });
        }
    }
    // Start menu folders and shortcuts, desktop shortcuts.
    let is_shortcut = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"));
    for menu in &places.start_menus {
        for (_, d) in files::subdirs(menu) {
            s.insert(Added::Folder { path: path(&d) });
        }
        let mut found = Vec::new();
        files::files_in(Path::new(menu), 4, &mut found);
        for f in found.into_iter().filter(|f| is_shortcut(f)) {
            s.insert(Added::Shortcut { path: path(&f) });
        }
    }
    for desktop in &places.desktops {
        let mut found = Vec::new();
        files::files_in(Path::new(desktop), 0, &mut found);
        for f in found.into_iter().filter(|f| is_shortcut(f)) {
            s.insert(Added::Shortcut { path: path(&f) });
        }
    }

    // Registry, in each hive and view.
    for (hive, view) in registry::VIEWS {
        let at = |key: String| RegLocation { hive, view, key };
        let v = view.into_view();
        if let Some(software) = registry::open(&at("Software".into())) {
            for x in software.subkey_names() {
                if SOFTWARE_SHARED.contains(&x.to_lowercase().as_str()) {
                    continue;
                }
                if let Some(k) = software.subkey(&x, v) {
                    for y in k.subkey_names() {
                        s.insert(Added::Key { at: at(format!(r"Software\{x}\{y}")) });
                    }
                }
                s.insert(Added::Key { at: at(format!(r"Software\{x}")) });
            }
        }
        if let Some(classes) = registry::open(&at(r"Software\Classes".into())) {
            // ProgIDs: the 32-bit view shares them with the 64-bit one.
            if view == RegView::Native {
                for name in classes.subkey_names() {
                    let lower = name.to_lowercase();
                    if !lower.starts_with('.') && !CLASSES_SHARED.contains(&lower.as_str()) && !windows_prog_id(&lower) {
                        s.insert(Added::Key { at: at(format!(r"Software\Classes\{name}")) });
                    }
                }
                if let Some(apps) = classes.subkey("Applications", v) {
                    for exe in apps.subkey_names() {
                        s.insert(Added::Key { at: at(format!(r"Software\Classes\Applications\{exe}")) });
                    }
                }
            }
            if let Some(clsid) = classes.subkey("CLSID", v) {
                for guid in clsid.subkey_names().into_iter().filter(|g| is_guid(g)) {
                    s.insert(Added::Key { at: at(format!(r"Software\Classes\CLSID\{guid}")) });
                }
            }
        }
        if let Some(paths) = registry::open(&at(APP_PATHS.into())) {
            for exe in paths.subkey_names() {
                s.insert(Added::Key { at: at(format!(r"{APP_PATHS}\{exe}")) });
            }
        }
        if let Some(run) = registry::open(&at(RUN.into())) {
            for (name, _) in run.values_raw() {
                s.insert(Added::Value { at: at(RUN.into()), name });
            }
        }
    }

    // Services and scheduled tasks.
    if let Some(services) = Key::open(Hive::LocalMachine, r"SYSTEM\CurrentControlSet\Services", View::Native) {
        for id in services.subkey_names() {
            s.insert(Added::Service { id });
        }
    }
    match crate::tasks::paths() {
        Ok(paths) => {
            for id in paths.into_iter().filter(|p| !crate::tasks::is_windows_task(p)) {
                s.insert(Added::Task { id });
            }
        }
        Err(e) => tracing::warn!(error = %e, "scheduled tasks weren't noted"),
    }

    s.apps = crate::apps::desktop_apps().iter().map(|a| (a.id.clone(), Trace::from(a))).collect();
    s
}

#[cfg(not(windows))]
pub fn take(_: &Places) -> Snapshot {
    Snapshot::default()
}

// ---------------------------------------------------------------- results

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedApp {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedItem {
    pub kind: LeftoverKind,
    pub location: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackResult {
    /// Apps that appeared; nothing is recorded without one.
    pub apps: Vec<TrackedApp>,
    pub items: Vec<TrackedItem>,
    pub saved: bool,
}

/// Compare and, if an app appeared, record the install.
pub fn finish(conn: &Connection, before: &Snapshot, after: &Snapshot) -> AppResult<TrackResult> {
    let added = added(before, after);
    let apps = new_apps(before, after);
    if !apps.is_empty() {
        save(conn, &apps, &added)?;
    }
    tracing::info!(apps = apps.len(), added = added.len(), "install tracked");
    Ok(TrackResult {
        saved: !apps.is_empty(),
        apps: apps.iter().map(|t| TrackedApp { id: t.id.clone(), name: t.name.clone() }).collect(),
        items: added.iter().map(|a| TrackedItem { kind: a.kind(), location: a.location() }).collect(),
    })
}

/// When each app's install was recorded (the latest record), for Installed apps.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedInstall {
    pub app_id: String,
    pub at_ms: i64,
    /// How many things the install added.
    pub items: usize,
}

pub fn recorded(conn: &Connection) -> AppResult<Vec<RecordedInstall>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in records(conn)? {
        for a in &r.apps {
            if seen.insert(a.id.clone()) {
                out.push(RecordedInstall { app_id: a.id.clone(), at_ms: r.at_ms, items: r.added.len() });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(key: &str) -> RegLocation {
        RegLocation { hive: RegHive::CurrentUser, view: RegView::Native, key: key.into() }
    }

    fn snapshot(items: &[Added], apps: &[&str]) -> Snapshot {
        let mut s = Snapshot::default();
        for a in items {
            s.insert(a.clone());
        }
        for id in apps {
            s.apps.insert(
                id.to_string(),
                Trace { id: id.to_string(), name: id.to_string(), publisher: None, install_location: None, uninstall_command: None, display_icon: None },
            );
        }
        s
    }

    #[test]
    fn compares_snapshots() {
        let folder = |p: &str| Added::Folder { path: p.into() };
        let before = snapshot(&[folder(r"C:\PF\Old"), folder(r"C:\PF\Shared"), Added::Key { at: at(r"Software\Old") }, Added::Task { id: r"\Old".into() }], &["old"]);
        let after = snapshot(
            &[
                folder(r"C:\PF\Old"),
                folder(r"C:\PF\Shared"),
                // A new folder and the folder inside it: only the outer one counts.
                folder(r"C:\PF\Widget"),
                folder(r"C:\PF\Widget\bin"),
                // A new folder inside an old one counts.
                folder(r"C:\pf\shared\Widget"),
                Added::Shortcut { path: r"C:\Menu\Widget\Widget.lnk".into() },
                folder(r"C:\Menu\Widget"),
                Added::Key { at: at(r"Software\Old") },
                Added::Key { at: at(r"Software\Zq") },
                Added::Key { at: at(r"Software\Zq\Widget") },
                Added::Key { at: at(r"Software\Old\Widget") },
                Added::Value { at: at(RUN), name: "Widget".into() },
                Added::Task { id: r"\Old".into() },
                Added::Task { id: r"\Widget Update".into() },
                Added::Service { id: "WidgetSvc".into() },
            ],
            &["old", "widget"],
        );
        let got: Vec<String> = added(&before, &after).iter().map(Added::location).collect();
        let mut want = vec![
            r"C:\PF\Widget".to_string(),
            r"C:\pf\shared\Widget".into(),
            r"C:\Menu\Widget".into(),
            r"HKCU\Software\Zq".into(),
            r"HKCU\Software\Old\Widget".into(),
            format!(r"HKCU\{RUN}\Widget"),
            r"\Widget Update".into(),
            "WidgetSvc".into(),
        ];
        want.sort();
        let mut got_sorted = got.clone();
        got_sorted.sort();
        assert_eq!(got_sorted, want, "{got:?}");
        assert_eq!(new_apps(&before, &after).iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["widget"]);
    }

    #[test]
    fn records_round_trip() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let db = std::env::temp_dir().join(format!("sift-tracking-{}-{nanos}.sqlite", std::process::id()));
        crate::db::init(&db).unwrap();
        let conn = crate::db::open(&db).unwrap();
        let before = snapshot(&[], &["old"]);
        let after = snapshot(&[Added::Folder { path: r"C:\PF\Widget".into() }], &["old", "widget"]);
        let result = finish(&conn, &before, &after).unwrap();
        let nothing_new = finish(&conn, &after, &after).unwrap();
        let for_widget = records_for(&conn, "widget").unwrap();
        let for_old = records_for(&conn, "old").unwrap();
        let listed = recorded(&conn).unwrap();
        drop(conn);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        assert!(result.saved);
        assert_eq!(result.apps.len(), 1);
        assert!(!nothing_new.saved, "no new app, nothing recorded");
        assert_eq!(for_widget.len(), 1);
        assert_eq!(for_widget[0].added, vec![Added::Folder { path: r"C:\PF\Widget".into() }]);
        assert!(for_old.is_empty());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].items, 1);
    }

    #[test]
    fn names_relate() {
        let names = HashSet::from(["widget".to_string(), "zq".to_string()]);
        assert!(named_after("Widget", &names));
        assert!(named_after("WidgetUpdateTask", &names));
        // Short names must match whole.
        assert!(named_after("ZQ", &names));
        assert!(!named_after("ZqTools", &names));
        assert!(!named_after("Gadget", &names));
    }

    /// Read-only: two snapshots of this PC a few seconds apart, with nothing installed in
    /// between, should differ very little. Prints sizes, timings and the differences.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn snapshot_noise() {
        let places = Places::current();
        let t = std::time::Instant::now();
        let first = take(&places);
        let took = t.elapsed();
        std::thread::sleep(std::time::Duration::from_secs(5));
        let second = take(&places);
        println!("snapshot: {} items, {} apps, {took:?}", first.items.len(), first.apps.len());
        for a in added(&first, &second) {
            println!("  new: {:?} {}", a.kind(), a.location());
        }
    }
}
