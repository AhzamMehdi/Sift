//! Tweaks: Windows settings Sift can turn on and off (the Tweaks tab).
//!
//! Each tweak is one or more registry settings Windows itself reads (`catalog.rs`), with
//! the value that turns it on and Windows' default. Sift reads them to show whether a tweak
//! is on, off or partly on, and changes nothing until Apply. Apply can make a restore point
//! first, then writes the values and records each one, with what it replaced, in the change
//! history (`changes.rs`), so Undo puts back exactly what was there before. Turning a tweak
//! off puts back Windows' default instead.
//!
//! Tweaks for one account write to HKCU. Sift runs as administrator, which is normally the
//! signed-in account; when an administrator's password was typed in instead, HKCU belongs to
//! that administrator, so those tweaks are offered as unavailable rather than changing the
//! wrong account's settings.

mod catalog;
#[cfg(test)]
mod tests;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::changes::{self, Area, Change, RegData, RegHive, RegLocation, RegView};
use crate::error::{AppError, AppResult};
use crate::safety::{Safety, SafetyLevel};

pub use catalog::CATALOG;

/// The Tweaks tab's groups, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Group {
    Explorer,
    Taskbar,
    Appearance,
    Input,
    Privacy,
    Performance,
    System,
}

/// When a change takes effect, from soonest to latest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Applies {
    Now,
    /// When File Explorer (the taskbar, Start and file windows) restarts.
    Explorer,
    SignOut,
    Restart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    /// HKCU: the account Sift runs as.
    User,
    /// HKLM: every account on the PC.
    Machine,
}

impl Hive {
    fn reg(self) -> RegHive {
        match self {
            Hive::User => RegHive::CurrentUser,
            Hive::Machine => RegHive::LocalMachine,
        }
    }
}

/// A registry value a tweak writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Val {
    Dword(u32),
    Text(&'static str),
}

impl Val {
    /// As stored: REG_DWORD little-endian, or REG_SZ UTF-16 with its terminating NUL.
    pub fn data(self) -> RegData {
        match self {
            Val::Dword(n) => RegData { kind: 4, data: n.to_le_bytes().to_vec() },
            Val::Text(s) => RegData { kind: 1, data: s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() },
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Setting {
    /// A value: `on` turns the tweak on; `off` is Windows' default (None: no value).
    Value { hive: Hive, key: &'static str, name: &'static str, on: Val, off: Option<Val> },
    /// A key that exists only while the tweak is on: on sets `sub`'s (Default) value to
    /// `on`, creating the keys; off deletes `key` with everything in it.
    Key { hive: Hive, key: &'static str, sub: &'static str, on: Val },
}

impl Setting {
    fn hive(&self) -> Hive {
        match *self {
            Setting::Value { hive, .. } | Setting::Key { hive, .. } => hive,
        }
    }
}

pub struct Def {
    pub id: &'static str,
    pub group: Group,
    pub name: &'static str,
    pub description: &'static str,
    /// Safe or Review. Review tweaks are turned on only after a confirmation.
    pub level: SafetyLevel,
    /// Why it's rated Review. Safe tweaks get a standard reason.
    pub reason: Option<&'static str>,
    pub applies: Applies,
    /// The first Windows build that has the setting (0: every supported Windows).
    pub min_build: u32,
    pub settings: &'static [Setting],
}

impl Def {
    pub fn for_all_users(&self) -> bool {
        self.settings.iter().any(|s| s.hive() == Hive::Machine)
    }

    fn for_one_account(&self) -> bool {
        self.settings.iter().any(|s| s.hive() == Hive::User)
    }

    pub fn safety(&self) -> Safety {
        match (self.level, self.reason) {
            (SafetyLevel::Review, reason) => Safety::new(SafetyLevel::Review, "tweak.review", reason.unwrap_or("Check what it changes first.")),
            (level, Some(reason)) => Safety::new(level, "tweak.safe", reason),
            (level, None) if self.for_all_users() => Safety::new(
                level,
                "tweak.safe.machine",
                "A setting for every account on this PC, with no known downside. Turning it off puts back Windows' default.",
            ),
            (level, None) => Safety::new(level, "tweak.safe.user", "A setting for your account only. Turning it off puts back Windows' default."),
        }
    }
}

pub fn find(id: &str) -> Option<&'static Def> {
    CATALOG.iter().find(|d| d.id == id)
}

// ---------------------------------------------------------------- reading

/// Registry reads, so state can be worked out from a fake registry in tests.
pub trait Read {
    fn value(&self, hive: Hive, key: &str, name: &str) -> Option<RegData>;
}

/// Does the stored value equal `want`? Text is compared up to its first NUL, so a value
/// stored with or without its terminator matches; a DWORD must be a DWORD.
pub fn holds(data: Option<&RegData>, want: Val) -> bool {
    let Some(d) = data else { return false };
    match want {
        Val::Dword(n) => d.kind == 4 && d.data.len() >= 4 && u32::from_le_bytes([d.data[0], d.data[1], d.data[2], d.data[3]]) == n,
        Val::Text(s) => {
            if d.kind != 1 && d.kind != 2 {
                return false;
            }
            let units: Vec<u16> = d.data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            String::from_utf16_lossy(&units[..end]) == s
        }
    }
}

fn is_on(setting: &Setting, r: &dyn Read) -> bool {
    match *setting {
        Setting::Value { hive, key, name, on, .. } => holds(r.value(hive, key, name).as_ref(), on),
        Setting::Key { hive, key, sub, on } => holds(r.value(hive, &format!(r"{key}\{sub}"), "").as_ref(), on),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    On,
    Off,
    /// Some of its settings are as the tweak sets them, some aren't.
    Partly,
}

pub fn state(def: &Def, r: &dyn Read) -> State {
    let on = def.settings.iter().filter(|s| is_on(s, r)).count();
    match on {
        0 => State::Off,
        n if n == def.settings.len() => State::On,
        _ => State::Partly,
    }
}

/// What Sift knows about where it runs, for what it can offer.
pub struct Context {
    /// Windows' build number (0 if unknown).
    pub build: u32,
    pub elevated: bool,
    /// When Sift runs as a different account from the one signed in: (Sift's, signed in).
    pub other_account: Option<(String, String)>,
}

/// Why a tweak can't be changed here, if it can't.
pub fn unavailable(def: &Def, ctx: &Context) -> Option<String> {
    if ctx.build != 0 && ctx.build < def.min_build {
        return Some(if ctx.build < catalog::WIN11 {
            "Only on Windows 11.".to_string()
        } else {
            format!("Needs a newer Windows 11 (build {} or later).", def.min_build)
        });
    }
    if def.for_all_users() && !ctx.elevated {
        return Some("Needs administrator rights, and Sift isn't running as administrator.".into());
    }
    if def.for_one_account()
        && let Some((sift, signed_in)) = &ctx.other_account
    {
        return Some(format!(
            "This is a setting for one account. Sift is running as {sift}, the administrator who approved it, not as {signed_in}, so it would change {sift}'s setting instead."
        ));
    }
    None
}

/// One setting of a tweak, for the details pane.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingInfo {
    /// The key, e.g. `HKCU\Software\...\Advanced`.
    pub key: String,
    pub name: String,
    pub now: String,
    pub on: String,
    pub off: String,
}

fn setting_info(setting: &Setting, r: &dyn Read) -> SettingInfo {
    let show = |d: Option<RegData>| changes::value_text(d.as_ref());
    match *setting {
        Setting::Value { hive, key, name, on, off } => SettingInfo {
            key: location(hive, key).path(),
            name: name.to_string(),
            now: show(r.value(hive, key, name)),
            on: show(Some(on.data())),
            off: show(off.map(Val::data)),
        },
        Setting::Key { hive, key, sub, on } => SettingInfo {
            key: location(hive, &format!(r"{key}\{sub}")).path(),
            name: "(Default)".into(),
            now: show(r.value(hive, &format!(r"{key}\{sub}"), "")),
            on: show(Some(on.data())),
            off: "key removed".into(),
        },
    }
}

fn location(hive: Hive, key: &str) -> RegLocation {
    RegLocation { hive: hive.reg(), view: RegView::Native, key: key.to_string() }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TweakItem {
    pub id: &'static str,
    pub group: Group,
    pub name: &'static str,
    pub description: &'static str,
    pub state: State,
    pub safety: Safety,
    pub applies: Applies,
    pub for_all_users: bool,
    /// Why it can't be changed here, if it can't.
    pub unavailable: Option<String>,
    pub settings: Vec<SettingInfo>,
}

pub fn item(def: &Def, r: &dyn Read, ctx: &Context) -> TweakItem {
    TweakItem {
        id: def.id,
        group: def.group,
        name: def.name,
        description: def.description,
        state: state(def, r),
        safety: def.safety(),
        applies: def.applies,
        for_all_users: def.for_all_users(),
        unavailable: unavailable(def, ctx),
        settings: def.settings.iter().map(|s| setting_info(s, r)).collect(),
    }
}

pub fn list_with(r: &dyn Read, ctx: &Context) -> Vec<TweakItem> {
    CATALOG.iter().map(|d| item(d, r, ctx)).collect()
}

// ---------------------------------------------------------------- changing

/// One registry write that turning a tweak on or off makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Set { hive: Hive, key: &'static str, name: &'static str, val: Val },
    Delete { hive: Hive, key: &'static str, name: &'static str },
    /// Set `key\sub`'s (Default) value, creating the keys.
    CreateKey { hive: Hive, key: &'static str, sub: &'static str, val: Val },
    /// Delete `key` and everything in it.
    DeleteKey { hive: Hive, key: &'static str },
}

pub fn plan(def: &Def, on: bool) -> Vec<Write> {
    def.settings
        .iter()
        .map(|s| match (*s, on) {
            (Setting::Value { hive, key, name, on: val, .. }, true) => Write::Set { hive, key, name, val },
            (Setting::Value { hive, key, name, off: Some(val), .. }, false) => Write::Set { hive, key, name, val },
            (Setting::Value { hive, key, name, off: None, .. }, false) => Write::Delete { hive, key, name },
            (Setting::Key { hive, key, sub, on: val }, true) => Write::CreateKey { hive, key, sub, val },
            (Setting::Key { hive, key, .. }, false) => Write::DeleteKey { hive, key },
        })
        .collect()
}

/// Turn a tweak on (`on: true`) or off.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub id: String,
    pub on: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceResult {
    pub id: String,
    pub ok: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub results: Vec<ChoiceResult>,
    /// The change history entry, for Undo. None when nothing changed.
    pub change_id: Option<i64>,
    /// Windows' sequence number for the restore point made first, if one was.
    pub restore_point: Option<i64>,
    /// When the last of the changes takes effect.
    pub applies: Option<Applies>,
    /// Every tweak as it is now.
    pub tweaks: Vec<TweakItem>,
}

/// Look up the choices. Review tweaks are turned on only with `acknowledge_review`.
fn resolve(choices: &[Choice], acknowledge_review: bool) -> AppResult<Vec<(&'static Def, bool)>> {
    if choices.is_empty() {
        return Err(AppError::InvalidInput("Choose a tweak to change first.".into()));
    }
    let picked = choices
        .iter()
        .map(|c| find(&c.id).map(|d| (d, c.on)).ok_or_else(|| AppError::InvalidInput(format!("There's no tweak called {}.", c.id))))
        .collect::<AppResult<Vec<_>>>()?;
    if !acknowledge_review && picked.iter().any(|(d, on)| *on && d.level == SafetyLevel::Review) {
        return Err(AppError::InvalidInput(
            "Some of these tweaks are marked Review first. Confirm them, then apply again. Nothing was changed.".into(),
        ));
    }
    Ok(picked)
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::winreg::{self, View};

    fn title(changed: &[(&Def, bool)]) -> String {
        match changed {
            [(def, on)] => format!("Tweak turned {}: {}", if *on { "on" } else { "off" }, def.name),
            _ => format!("Changed {} tweaks", changed.len()),
        }
    }

    /// This PC's registry.
    pub struct Live;

    impl Read for Live {
        fn value(&self, hive: Hive, key: &str, name: &str) -> Option<RegData> {
            let (h, v) = location(hive, key).hive_view();
            winreg::read_raw(h, key, v, name)
        }
    }

    impl Context {
        pub fn current() -> Context {
            let build = winreg::Key::open(winreg::Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", View::Native)
                .and_then(|k| k.string("CurrentBuild"))
                .and_then(|b| b.parse().ok())
                .unwrap_or(0);
            let sift = std::env::var("USERNAME").unwrap_or_default();
            let other_account = crate::platform::signed_in_user()
                .filter(|u| !sift.is_empty() && !u.eq_ignore_ascii_case(&sift))
                .map(|u| (sift.clone(), u));
            Context { build, elevated: crate::platform::is_elevated(), other_account }
        }
    }

    pub fn list() -> Vec<TweakItem> {
        list_with(&Live, &Context::current())
    }

    fn refused(code: u32) -> String {
        match code {
            5 if !crate::platform::is_elevated() => "Needs administrator rights, and Sift isn't running as administrator.".into(),
            5 => "Windows didn't allow the change.".into(),
            c => format!("Windows refused the change (error {c})."),
        }
    }

    /// Make one write. Returns the change, or None when the setting was already like that.
    pub fn execute(w: &Write) -> Result<Option<Change>, String> {
        match *w {
            Write::Set { hive, key, name, val } => {
                let at = location(hive, key);
                let (h, v) = at.hive_view();
                let before = winreg::read_raw(h, key, v, name);
                if holds(before.as_ref(), val) {
                    return Ok(None);
                }
                winreg::write_raw(h, key, v, name, &val.data()).map_err(refused)?;
                let after = winreg::read_raw(h, key, v, name);
                Ok(Some(Change::RegistryValue { at, name: name.to_string(), before, after }))
            }
            Write::Delete { hive, key, name } => {
                let at = location(hive, key);
                let (h, v) = at.hive_view();
                let Some(before) = winreg::read_raw(h, key, v, name) else { return Ok(None) };
                winreg::delete_value(h, key, v, name).map_err(refused)?;
                let after = winreg::read_raw(h, key, v, name);
                Ok(Some(Change::RegistryValue { at, name: name.to_string(), before: Some(before), after }))
            }
            Write::CreateKey { hive, key, sub, val } => {
                let at = location(hive, key);
                let (h, v) = at.hive_view();
                let inner = format!(r"{key}\{sub}");
                if holds(winreg::read_raw(h, &inner, v, "").as_ref(), val) {
                    return Ok(None);
                }
                let before = winreg::read_tree(h, key, v).map_err(refused)?;
                winreg::write_raw(h, &inner, v, "", &val.data()).map_err(refused)?;
                let after = winreg::read_tree(h, key, v).map_err(refused)?;
                Ok(Some(Change::RegistryKey { at, before, after }))
            }
            Write::DeleteKey { hive, key } => {
                let at = location(hive, key);
                let (h, v) = at.hive_view();
                let Some(before) = winreg::read_tree(h, key, v).map_err(refused)? else { return Ok(None) };
                winreg::delete_tree(h, key, v).map_err(refused)?;
                Ok(Some(Change::RegistryKey { at, before: Some(before), after: None }))
            }
        }
    }

    /// Apply the chosen tweaks; returns each one's result, the changes made, and the
    /// tweaks that changed something. Nothing is recorded or announced here.
    pub(super) fn run(picked: &[(&'static Def, bool)], ctx: &Context) -> (Vec<ChoiceResult>, Vec<Change>, Vec<(&'static Def, bool)>) {
        let mut results = Vec::new();
        let mut made = Vec::new();
        let mut changed = Vec::new();
        for &(def, on) in picked {
            if let Some(why) = unavailable(def, ctx) {
                results.push(ChoiceResult { id: def.id.into(), ok: false, message: Some(why) });
                continue;
            }
            let mut these = Vec::new();
            let mut error = None;
            for w in plan(def, on) {
                match execute(&w) {
                    Ok(change) => these.extend(change),
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
            }
            let message = match (&error, these.is_empty()) {
                (Some(e), true) => Some(e.clone()),
                (Some(e), false) => Some(format!("Only partly changed. {e}")),
                (None, _) => None,
            };
            if !these.is_empty() {
                changed.push((def, on));
            }
            tracing::info!(tweak = def.id, on, changes = these.len(), error = ?error, "tweak applied");
            results.push(ChoiceResult { id: def.id.into(), ok: error.is_none(), message });
            made.extend(these);
        }
        (results, made, changed)
    }

    pub fn apply(conn: &Connection, choices: &[Choice], acknowledge_review: bool, restore_point: bool) -> AppResult<ApplyReport> {
        let picked = resolve(choices, acknowledge_review)?;
        let ctx = Context::current();
        let restore = if restore_point && picked.iter().any(|(d, _)| unavailable(d, &ctx).is_none()) {
            let what = match picked.as_slice() {
                [(def, _)] => format!("Sift: before changing {}", def.name),
                _ => "Sift: before changing tweaks".to_string(),
            };
            match crate::restore::create(&what)? {
                crate::restore::RestorePoint::Created { sequence } => Some(sequence),
                crate::restore::RestorePoint::Off => {
                    return Err(AppError::InvalidInput(
                        "System Protection is off, so Windows can't make a restore point. Untick \"Create a restore point first\" to go on without one; nothing was changed.".into(),
                    ));
                }
            }
        } else {
            None
        };
        let (results, made, changed) = run(&picked, &ctx);
        let change_id = if made.is_empty() {
            None
        } else {
            changes::record(conn, Area::Tweaks, &title(&changed), restore, &made)
                .inspect_err(|e| tracing::warn!(error = %e, "could not record the tweaks"))
                .ok()
        };
        if !changed.is_empty() {
            announce(&changed);
        }
        Ok(ApplyReport {
            results,
            change_id,
            restore_point: restore,
            applies: changed.iter().map(|(d, _)| d.applies).max(),
            tweaks: list(),
        })
    }

    /// Tell open windows that settings changed, so what can update now does: colours,
    /// environment variables for programs started from now on, policies, the taskbar.
    fn announce(changed: &[(&Def, bool)]) {
        use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};

        let keys = || changed.iter().flat_map(|(d, _)| d.settings.iter()).map(|s| match *s {
            Setting::Value { key, .. } | Setting::Key { key, .. } => key,
        });
        let mut topics = Vec::new();
        if changed.iter().any(|(d, _)| d.group == Group::Appearance) {
            topics.push("ImmersiveColorSet");
        }
        if keys().any(|k| k.ends_with(r"Session Manager\Environment")) {
            topics.push("Environment");
        }
        if keys().any(|k| k.contains("Policies")) {
            topics.push("Policy");
        }
        let shell = changed.iter().any(|(d, _)| matches!(d.group, Group::Explorer | Group::Taskbar | Group::Privacy));
        if shell {
            topics.push("TraySettings");
        }
        for topic in topics {
            let text = winreg::wide(topic);
            let mut result = 0usize;
            // SAFETY: a NUL-terminated string that outlives the call; hung windows are skipped.
            unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, text.as_ptr() as isize, SMTO_ABORTIFHUNG, 500, &mut result) };
        }
        if shell {
            // SAFETY: no items are passed with this event.
            unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
        }
    }
}

#[cfg(windows)]
pub use win::{Live, apply, execute, list};

#[cfg(not(windows))]
pub fn list() -> Vec<TweakItem> {
    struct Nothing;
    impl Read for Nothing {
        fn value(&self, _: Hive, _: &str, _: &str) -> Option<RegData> {
            None
        }
    }
    list_with(&Nothing, &Context { build: 0, elevated: false, other_account: None })
}

#[cfg(not(windows))]
pub fn apply(_: &Connection, choices: &[Choice], acknowledge_review: bool, _: bool) -> AppResult<ApplyReport> {
    resolve(choices, acknowledge_review)?;
    Err(AppError::InvalidInput("Tweaks can only be changed on Windows.".into()))
}
