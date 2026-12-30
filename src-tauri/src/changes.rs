//! Sift's change history: every change it makes to Windows settings, with what it
//! replaced, so each one can be undone exactly.
//!
//! A change set is one thing the user did ("Disabled Discord at startup"); it holds one or
//! more changes. Each change keeps the state before and after: registry values as their
//! exact type and bytes, whole registry keys as a snapshot, a task's Enabled flag, a
//! service's start type, a deleted task as its XML, a deleted service as its settings and
//! registry key. Undo puts the "before" back, newest change first, after checking
//! that nothing else has changed the setting since (if something has, it asks first).
//! Change sets live in Sift's database and are kept when scan history is cleared.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::power::PlanRef;
use crate::services::{ServiceSnapshot, StartType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RegHive {
    CurrentUser,
    LocalMachine,
}

/// Which registry view: 64-bit (native) or the 32-bit one under WOW6432Node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RegView {
    Native,
    Wow32,
}

/// A registry key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegLocation {
    pub hive: RegHive,
    pub view: RegView,
    pub key: String,
}

#[cfg(windows)]
impl RegView {
    pub fn into_view(self) -> crate::winreg::View {
        match self {
            RegView::Native => crate::winreg::View::Native,
            RegView::Wow32 => crate::winreg::View::Wow64_32,
        }
    }
}

impl RegLocation {
    #[cfg(windows)]
    pub fn hive_view(&self) -> (crate::winreg::Hive, crate::winreg::View) {
        let hive = match self.hive {
            RegHive::CurrentUser => crate::winreg::Hive::CurrentUser,
            RegHive::LocalMachine => crate::winreg::Hive::LocalMachine,
        };
        (hive, self.view.into_view())
    }

    pub fn path(&self) -> String {
        let hive = match self.hive {
            RegHive::CurrentUser => "HKCU",
            RegHive::LocalMachine => "HKLM",
        };
        let view = if self.view == RegView::Wow32 { " (32-bit)" } else { "" };
        format!(r"{hive}\{}{view}", self.key)
    }
}

/// A registry value exactly as stored: its type (REG_SZ = 1, REG_DWORD = 4...) and bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegData {
    pub kind: u32,
    #[serde(with = "hex")]
    pub data: Vec<u8>,
}

/// A registry key with all its values and subkeys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySnapshot {
    pub values: Vec<(String, RegData)>,
    pub keys: Vec<(String, KeySnapshot)>,
}

impl KeySnapshot {
    fn counts(&self) -> (usize, usize) {
        self.keys.iter().fold((self.values.len(), self.keys.len()), |(v, k), (_, sub)| {
            let (sv, sk) = sub.counts();
            (v + sv, k + sk)
        })
    }
}

/// One change to Windows. `None` means "did not exist".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Change {
    RegistryValue { at: RegLocation, name: String, before: Option<RegData>, after: Option<RegData> },
    RegistryKey { at: RegLocation, before: Option<KeySnapshot>, after: Option<KeySnapshot> },
    TaskEnabled { id: String, before: bool, after: bool },
    ServiceStart { id: String, before: StartType, after: StartType },
    /// A whole scheduled task, as Task Scheduler's XML.
    Task { id: String, before: Option<String>, after: Option<String> },
    /// A whole service: its settings and registry key.
    Service { id: String, before: Option<Box<ServiceSnapshot>>, after: Option<Box<ServiceSnapshot>> },
    /// The power plan in use.
    PowerPlan { before: PlanRef, after: PlanRef },
    /// A power plan copied from one Windows ships (`template`, its id).
    PowerPlanAdded { plan: PlanRef, template: String },
    /// The power mode (its id) for battery, or for when the PC is plugged in.
    PowerMode { battery: bool, before: String, after: String },
    /// A network adapter's own DNS servers for IPv4 or IPv6, as stored; "" means the network's.
    Dns { adapter: String, name: String, v6: bool, before: String, after: String },
}

/// Which part of Sift made a change, so the UI can refresh it after an undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Area {
    Startup,
    Tasks,
    Services,
    /// Leftovers removed after an uninstall (`leftovers.rs`).
    Uninstall,
    /// Tweaks turned on or off (`tweaks.rs`).
    Tweaks,
    /// Power plans and DNS servers (`power.rs`, `dns.rs`).
    System,
}

impl Area {
    fn as_str(self) -> &'static str {
        match self {
            Area::Startup => "startup",
            Area::Tasks => "tasks",
            Area::Services => "services",
            Area::Uninstall => "uninstall",
            Area::Tweaks => "tweaks",
            Area::System => "system",
        }
    }

    fn parse(s: &str) -> Option<Area> {
        match s {
            "startup" => Some(Area::Startup),
            "tasks" => Some(Area::Tasks),
            "services" => Some(Area::Services),
            "uninstall" => Some(Area::Uninstall),
            "tweaks" => Some(Area::Tweaks),
            "system" => Some(Area::System),
            _ => None,
        }
    }
}

/// A change set for the Change history dialog.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSetInfo {
    pub id: i64,
    pub at_ms: i64,
    pub area: Option<Area>,
    pub title: String,
    /// The Windows restore point made before this change, if any.
    pub restore_point: Option<i64>,
    pub undone_at_ms: Option<i64>,
    /// What changed, one line each.
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum UndoOutcome {
    Done { area: Option<Area>, title: String },
    /// Something else changed these settings after Sift did; undoing would overwrite that.
    /// Nothing was changed; ask, then undo again with `force`.
    ChangedSince { lines: Vec<String> },
}

/// Save a change set. Returns its id.
pub fn record(conn: &Connection, area: Area, title: &str, restore_point: Option<i64>, changes: &[Change]) -> AppResult<i64> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO change_sets (at_ms, area, title, restore_point) VALUES (?1, ?2, ?3, ?4)",
        params![crate::db::now_ms(), area.as_str(), title, restore_point],
    )?;
    let id = tx.last_insert_rowid();
    for change in changes {
        let detail = serde_json::to_string(change).map_err(|e| AppError::Internal(e.to_string()))?;
        tx.execute("INSERT INTO changes (set_id, detail) VALUES (?1, ?2)", params![id, detail])?;
    }
    tx.commit()?;
    tracing::info!(id, title, changes = changes.len(), "change recorded");
    Ok(id)
}

/// Change sets, newest first.
pub fn list(conn: &Connection, limit: u64) -> AppResult<Vec<ChangeSetInfo>> {
    let mut stmt = conn.prepare(
        "SELECT id, at_ms, area, title, restore_point, undone_at_ms FROM change_sets ORDER BY id DESC LIMIT ?1",
    )?;
    let sets = stmt
        .query_map(params![limit.min(1000) as i64], |r| {
            Ok(ChangeSetInfo {
                id: r.get(0)?,
                at_ms: r.get(1)?,
                area: Area::parse(&r.get::<_, String>(2)?),
                title: r.get(3)?,
                restore_point: r.get(4)?,
                undone_at_ms: r.get(5)?,
                lines: Vec::new(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    sets.into_iter()
        .map(|mut s| {
            s.lines = load(conn, s.id)?.iter().map(describe).collect();
            Ok(s)
        })
        .collect()
}

fn load(conn: &Connection, set_id: i64) -> AppResult<Vec<Change>> {
    let mut stmt = conn.prepare("SELECT detail FROM changes WHERE set_id = ?1 ORDER BY id")?;
    let rows = stmt.query_map(params![set_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    rows.iter()
        .map(|d| serde_json::from_str(d).map_err(|e| AppError::Internal(format!("A saved change can't be read: {e}"))))
        .collect()
}

/// Put back what a change set replaced. Without `force`, first checks that each setting is
/// still as Sift left it, and changes nothing if any isn't.
pub fn undo(conn: &Connection, set_id: i64, force: bool) -> AppResult<UndoOutcome> {
    let found: Option<(String, String, Option<i64>)> = conn
        .query_row("SELECT area, title, undone_at_ms FROM change_sets WHERE id = ?1", params![set_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((area, title, undone)) = found else {
        return Err(AppError::NotFound(format!("change {set_id}")));
    };
    if undone.is_some() {
        return Err(AppError::InvalidInput("This change has already been undone.".into()));
    }
    let changes = load(conn, set_id)?;
    if !force {
        let mut since = Vec::new();
        for change in &changes {
            if !platform::is_as_left(change)? {
                since.push(describe(change));
            }
        }
        if !since.is_empty() {
            return Ok(UndoOutcome::ChangedSince { lines: since });
        }
    }
    for (done, change) in changes.iter().rev().enumerate() {
        if let Err(e) = platform::revert(change) {
            return Err(if done == 0 {
                e
            } else {
                AppError::Internal(format!("Undo stopped partway ({done} of {} changes undone). {e}", changes.len()))
            });
        }
    }
    conn.execute("UPDATE change_sets SET undone_at_ms = ?2 WHERE id = ?1", params![set_id, crate::db::now_ms()])?;
    tracing::info!(set_id, title, force, "change undone");
    Ok(UndoOutcome::Done { area: Area::parse(&area), title })
}

// ---------------------------------------------------------------- descriptions

/// One line saying what a change did, e.g. "Service SteamClient: Automatic → Manual".
pub fn describe(change: &Change) -> String {
    match change {
        Change::RegistryValue { at, name, before, after } => {
            let name = if name.is_empty() { "(Default)" } else { name };
            format!(r"{}\{name}: {} → {}", at.path(), value_text(before.as_ref()), value_text(after.as_ref()))
        }
        Change::RegistryKey { at, before, after } => match (before, after) {
            (Some(b), None) => {
                let (values, keys) = b.counts();
                format!("Removed {} ({}, {}; saved for Undo)", at.path(), plural(values, "value"), plural(keys, "subkey"))
            }
            (None, Some(_)) => format!("Created {}", at.path()),
            _ => format!("Changed {}", at.path()),
        },
        Change::TaskEnabled { id, before, after } => format!("Scheduled task {id}: {} → {}", on_off(*before), on_off(*after)),
        Change::ServiceStart { id, before, after } => format!("Service {id}: {} → {}", start_text(*before), start_text(*after)),
        Change::Task { id, before, after } => match (before, after) {
            (Some(_), None) => format!("Removed scheduled task {id} (saved for Undo)"),
            (None, Some(_)) => format!("Created scheduled task {id}"),
            _ => format!("Changed scheduled task {id}"),
        },
        Change::Service { id, before, after } => {
            let name = before.as_ref().or(after.as_ref()).map(|s| s.display_name.as_str()).filter(|n| !n.is_empty() && *n != id);
            let name = name.map(|n| format!("{n} ({id})")).unwrap_or_else(|| id.clone());
            match (before, after) {
                (Some(_), None) => format!("Removed service {name} (saved for Undo)"),
                (None, Some(_)) => format!("Created service {name}"),
                _ => format!("Changed service {name}"),
            }
        }
        Change::PowerPlan { before, after } => format!("Power plan: {} → {}", before.name, after.name),
        Change::PowerPlanAdded { plan, .. } => format!("Added power plan {}", plan.name),
        Change::PowerMode { battery, before, after } => {
            let name = crate::power::mode_name;
            format!("Power mode {}: {} → {}", if *battery { "on battery" } else { "when plugged in" }, name(before), name(after))
        }
        Change::Dns { name, v6, before, after, .. } => {
            let show = |s: &str| if s.is_empty() { "from the network".to_string() } else { s.replace(',', ", ") };
            format!("{name}, {} DNS servers: {} → {}", if *v6 { "IPv6" } else { "IPv4" }, show(before), show(after))
        }
    }
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn on_off(enabled: bool) -> &'static str {
    if enabled { "Enabled" } else { "Disabled" }
}

fn start_text(start: StartType) -> &'static str {
    match start {
        StartType::Automatic => "Automatic",
        StartType::Delayed => "Automatic (delayed)",
        StartType::Manual => "Manual",
        StartType::Disabled => "Disabled",
        StartType::Other => "Other",
    }
}

pub(crate) fn value_text(value: Option<&RegData>) -> String {
    let Some(v) = value else { return "not set".into() };
    let text = || {
        let units: Vec<u16> = v.data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let s = String::from_utf16_lossy(&units[..end]);
        if s.chars().count() > 40 { format!("\"{}…\"", s.chars().take(39).collect::<String>()) } else { format!("\"{s}\"") }
    };
    match v.kind {
        1 | 2 => text(),                                                                           // REG_SZ, REG_EXPAND_SZ
        4 if v.data.len() >= 4 => format!("{}", u32::from_le_bytes([v.data[0], v.data[1], v.data[2], v.data[3]])), // REG_DWORD
        11 if v.data.len() >= 8 => format!("{}", u64::from_le_bytes(v.data[..8].try_into().unwrap_or([0; 8]))),   // REG_QWORD
        7 => "a list of text".into(),                                                              // REG_MULTI_SZ
        _ => plural(v.data.len(), "byte"),
    }
}

// ---------------------------------------------------------------- applying

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::winreg;

    fn registry_error(at: &RegLocation, code: u32) -> AppError {
        match code {
            5 if !crate::platform::is_elevated() => AppError::NeedsAdmin(format!(
                "Windows only lets an administrator change {}. Sift isn't running as administrator.",
                at.path()
            )),
            5 => AppError::InvalidInput(format!("Windows doesn't let Sift change {}, even as administrator.", at.path())),
            code => AppError::Internal(format!("Windows didn't accept the change to {} (error {code}).", at.path())),
        }
    }

    /// Is the setting still as Sift's change left it?
    pub fn is_as_left(change: &Change) -> AppResult<bool> {
        Ok(match change {
            Change::RegistryValue { at, name, after, .. } => {
                let (h, v) = at.hive_view();
                winreg::read_raw(h, &at.key, v, name).as_ref() == after.as_ref()
            }
            Change::RegistryKey { at, after, .. } => {
                let (h, v) = at.hive_view();
                winreg::read_tree(h, &at.key, v).map_err(|code| registry_error(at, code))?.as_ref() == after.as_ref()
            }
            Change::TaskEnabled { id, after, .. } => crate::tasks::get(id)?.enabled == *after,
            Change::ServiceStart { id, after, .. } => crate::services::get(id)?.start == *after,
            // Whole tasks and services: only whether they exist is compared.
            Change::Task { id, after, .. } => crate::tasks::xml(id)?.is_some() == after.is_some(),
            Change::Service { id, after, .. } => crate::services::exists(id)? == after.is_some(),
            Change::PowerPlan { after, .. } => crate::power::active_id()? == after.id,
            Change::PowerPlanAdded { plan, .. } => crate::power::exists(&plan.id)?,
            Change::PowerMode { battery, after, .. } => crate::power::mode(*battery)? == *after,
            Change::Dns { adapter, v6, after, .. } => crate::dns::same(&crate::dns::own_servers(adapter, *v6), after),
        })
    }

    /// Put back the state before the change.
    pub fn revert(change: &Change) -> AppResult<()> {
        match change {
            Change::RegistryValue { at, name, before, .. } => {
                let (h, v) = at.hive_view();
                match before {
                    Some(data) => winreg::write_raw(h, &at.key, v, name, data),
                    None => winreg::delete_value(h, &at.key, v, name),
                }
                .map_err(|code| registry_error(at, code))
            }
            Change::RegistryKey { at, before, .. } => {
                let (h, v) = at.hive_view();
                // Remove what is there now, so the key comes back exactly as it was.
                winreg::delete_tree(h, &at.key, v).map_err(|code| registry_error(at, code))?;
                match before {
                    Some(tree) => winreg::write_tree(h, &at.key, v, tree).map_err(|code| registry_error(at, code)),
                    None => Ok(()),
                }
            }
            Change::TaskEnabled { id, before, .. } => crate::tasks::restore_enabled(id, *before).map(|_| ()),
            Change::ServiceStart { id, before, .. } => crate::services::restore_start(id, *before).map(|_| ()),
            Change::Task { id, before, .. } => match before {
                Some(xml) => crate::tasks::import(id, xml),
                None => crate::tasks::delete(id).map(|_| ()),
            },
            Change::Service { id, before, .. } => match before {
                Some(s) => crate::services::recreate(id, s),
                None => crate::services::remove(id).map(|_| ()),
            },
            Change::PowerPlan { before, .. } => crate::power::activate(&before.id).map(|_| ()),
            Change::PowerPlanAdded { plan, .. } => crate::power::remove_added(&plan.id),
            Change::PowerMode { battery, before, .. } => crate::power::write_mode(*battery, before),
            Change::Dns { adapter, v6, before, .. } => crate::dns::write(adapter, *v6, before),
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn is_as_left(_: &Change) -> AppResult<bool> {
        Ok(true)
    }

    pub fn revert(_: &Change) -> AppResult<()> {
        Err(AppError::InvalidInput("Changes can only be undone on Windows.".into()))
    }
}

/// Put back one change that was just made and isn't recorded yet.
pub fn revert(change: &Change) -> AppResult<()> {
    platform::revert(change)
}

/// Bytes as a lowercase hex string in JSON.
mod hex {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(data: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&data.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        if text.len() % 2 != 0 {
            return Err(serde::de::Error::custom("odd-length hex"));
        }
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(serde::de::Error::custom))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (std::path::PathBuf, Connection) {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("sift-changes-test-{}-{nanos}.sqlite", std::process::id()));
        crate::db::init(&path).unwrap();
        let conn = crate::db::open(&path).unwrap();
        (path, conn)
    }

    fn cleanup(path: std::path::PathBuf, conn: Connection) {
        drop(conn);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    fn dword(n: u32) -> RegData {
        RegData { kind: 4, data: n.to_le_bytes().to_vec() }
    }

    #[test]
    fn changes_survive_the_database() {
        let at = RegLocation { hive: RegHive::CurrentUser, view: RegView::Native, key: r"Software\X".into() };
        let changes = vec![
            Change::RegistryValue { at: at.clone(), name: "Run".into(), before: None, after: Some(dword(1)) },
            Change::RegistryKey {
                at: at.clone(),
                before: Some(KeySnapshot { values: vec![("a".into(), dword(2))], keys: vec![("sub".into(), KeySnapshot { values: vec![], keys: vec![] })] }),
                after: None,
            },
            Change::TaskEnabled { id: r"\Updater".into(), before: true, after: false },
            Change::ServiceStart { id: "Svc".into(), before: StartType::Delayed, after: StartType::Manual },
        ];
        let json = serde_json::to_string(&changes[0]).unwrap();
        assert!(json.contains(r#""data":"01000000""#), "{json}");
        let (path, conn) = temp_db();
        let id = record(&conn, Area::Services, "Test change", Some(42), &changes).unwrap();
        assert_eq!(load(&conn, id).unwrap(), changes);
        let listed = list(&conn, 10).unwrap();
        cleanup(path, conn);
        assert_eq!(listed.len(), 1);
        let set = &listed[0];
        assert_eq!((set.id, set.area, set.title.as_str(), set.restore_point, set.undone_at_ms), (id, Some(Area::Services), "Test change", Some(42), None));
        assert_eq!(
            set.lines,
            vec![
                r"HKCU\Software\X\Run: not set → 1".to_string(),
                r"Removed HKCU\Software\X (1 value, 1 subkey; saved for Undo)".to_string(),
                r"Scheduled task \Updater: Enabled → Disabled".to_string(),
                "Service Svc: Automatic (delayed) → Manual".to_string(),
            ]
        );
    }

    #[test]
    fn system_changes_survive_the_database() {
        let plan = |id: &str, name: &str| PlanRef { id: id.into(), name: name.into() };
        let changes = vec![
            Change::PowerPlan { before: plan("a", "Balanced"), after: plan("b", "High performance") },
            Change::PowerPlanAdded { plan: plan("b", "High performance"), template: "c".into() },
            Change::PowerMode { battery: true, before: "00000000-0000-0000-0000-000000000000".into(), after: "ded574b5-45a0-4f42-8737-46345c09c238".into() },
            Change::Dns { adapter: "{x}".into(), name: "Wi-Fi".into(), v6: false, before: String::new(), after: "1.1.1.1,1.0.0.1".into() },
        ];
        let (path, conn) = temp_db();
        let id = record(&conn, Area::System, "Test", None, &changes).unwrap();
        let (loaded, listed) = (load(&conn, id).unwrap(), list(&conn, 1).unwrap());
        cleanup(path, conn);
        assert_eq!(loaded, changes);
        assert_eq!(listed[0].area, Some(Area::System));
        assert_eq!(
            listed[0].lines,
            ["Power plan: Balanced → High performance", "Added power plan High performance", "Power mode on battery: Balanced → Best performance", "Wi-Fi, IPv4 DNS servers: from the network → 1.1.1.1, 1.0.0.1"]
        );
    }

    #[test]
    fn value_descriptions() {
        let text = |s: &str, kind| RegData { kind, data: s.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect() };
        assert_eq!(value_text(Some(&text("on", 1))), "\"on\"");
        assert_eq!(value_text(Some(&text(&"x".repeat(50), 2))).chars().count(), 42);
        assert_eq!(value_text(Some(&RegData { kind: 3, data: vec![1, 2, 3] })), "3 bytes");
        assert_eq!(value_text(Some(&RegData { kind: 11, data: 5u64.to_le_bytes().to_vec() })), "5");
        assert_eq!(value_text(None), "not set");
        let wow = RegLocation { hive: RegHive::LocalMachine, view: RegView::Wow32, key: r"SOFTWARE\App".into() };
        assert_eq!(wow.path(), r"HKLM\SOFTWARE\App (32-bit)");
    }

    #[cfg(windows)]
    #[test]
    fn undoes_registry_changes_and_notices_later_ones() {
        use crate::winreg::{self, Hive, View};
        let key = format!(r"Software\Sift-test-undo-{}", std::process::id());
        let at = RegLocation { hive: RegHive::CurrentUser, view: RegView::Native, key: key.clone() };
        let (h, v) = (Hive::CurrentUser, View::Native);
        let (path, conn) = temp_db();

        // A value Sift changed from 1 to 2.
        winreg::write_raw(h, &key, v, "setting", &dword(2)).unwrap();
        let value_change = Change::RegistryValue { at: at.clone(), name: "setting".into(), before: Some(dword(1)), after: Some(dword(2)) };
        // A subkey Sift removed, saved first.
        winreg::write_raw(h, &format!(r"{key}\removed\deeper"), v, "x", &dword(9)).unwrap();
        let sub = RegLocation { key: format!(r"{key}\removed"), ..at.clone() };
        let saved = winreg::read_tree(h, &sub.key, v).unwrap();
        winreg::delete_tree(h, &sub.key, v).unwrap();
        let key_change = Change::RegistryKey { at: sub.clone(), before: saved.clone(), after: None };
        let id = record(&conn, Area::Startup, "Test", None, &[value_change, key_change]).unwrap();

        // Something else changes the value afterwards: Undo asks first and changes nothing.
        winreg::write_raw(h, &key, v, "setting", &dword(3)).unwrap();
        let asked = undo(&conn, id, false).unwrap();
        let untouched = winreg::read_raw(h, &key, v, "setting");
        // Undo anyway.
        let done = undo(&conn, id, true).unwrap();
        let value_after = winreg::read_raw(h, &key, v, "setting");
        let tree_after = winreg::read_tree(h, &sub.key, v).unwrap();
        let again = undo(&conn, id, true);
        let listed = list(&conn, 1).unwrap();
        winreg::delete_tree(h, &key, v).unwrap();
        cleanup(path, conn);

        assert!(matches!(asked, UndoOutcome::ChangedSince { ref lines } if lines.len() == 1 && lines[0].ends_with("1 → 2")), "{asked:?}");
        assert_eq!(untouched, Some(dword(3)));
        assert!(matches!(done, UndoOutcome::Done { area: Some(Area::Startup), .. }));
        assert_eq!(value_after, Some(dword(1)));
        assert_eq!(tree_after, saved);
        assert!(again.is_err(), "a second undo is refused");
        assert!(listed[0].undone_at_ms.is_some());
    }
}
