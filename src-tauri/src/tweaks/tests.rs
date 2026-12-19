use std::collections::{HashMap, HashSet};

use super::*;
use crate::safety::SafetyLevel::{Review, Safe};

/// A registry in memory. Keys and names are case-insensitive, as in Windows.
#[derive(Default)]
struct Fake(HashMap<(bool, String, String), RegData>);

impl Fake {
    fn set(&mut self, hive: Hive, key: &str, name: &str, data: RegData) {
        self.0.insert((hive == Hive::Machine, key.to_lowercase(), name.to_lowercase()), data);
    }
}

impl Read for Fake {
    fn value(&self, hive: Hive, key: &str, name: &str) -> Option<RegData> {
        self.0.get(&(hive == Hive::Machine, key.to_lowercase(), name.to_lowercase())).cloned()
    }
}

fn def(id: &str) -> &'static Def {
    find(id).unwrap_or_else(|| panic!("no tweak {id}"))
}

fn text(s: &str, kind: u32) -> RegData {
    RegData { kind, data: s.encode_utf16().flat_map(u16::to_le_bytes).collect() }
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

#[test]
fn catalog_is_well_formed() {
    fn check_key(hive: Hive, key: &str) {
        assert!(!key.starts_with('\\') && !key.ends_with('\\') && !key.contains(r"\\"), "{key}");
        match hive {
            Hive::Machine => assert!(key.starts_with(r"SOFTWARE\") || key.starts_with(r"SYSTEM\"), "{key}"),
            Hive::User => assert!(!key.to_uppercase().starts_with("HKEY"), "{key}"),
        }
    }
    let mut ids = HashSet::new();
    let mut groups: Vec<Group> = Vec::new();
    for d in CATALOG {
        assert!(ids.insert(d.id), "two tweaks are called {}", d.id);
        assert!(d.id.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", d.id);
        assert!(!d.name.is_empty() && !d.name.ends_with('.'), "{}", d.id);
        assert!(d.description.ends_with('.'), "{}", d.id);
        assert!(!d.settings.is_empty(), "{}", d.id);
        assert!(matches!(d.level, Safe | Review), "{} must be Safe or Review", d.id);
        assert!(d.level == Safe || d.reason.is_some(), "{} is Review without a reason", d.id);
        // Each group's tweaks are together, so the tab can show them under one heading.
        if groups.last() != Some(&d.group) {
            assert!(!groups.contains(&d.group), "{:?} is split at {}", d.group, d.id);
            groups.push(d.group);
        }
        for s in d.settings {
            match *s {
                Setting::Value { hive, key, name, on, off } => {
                    check_key(hive, key);
                    assert!(!name.is_empty(), "{}", d.id);
                    assert_ne!(Some(on), off, "{}: on and off are the same", d.id);
                }
                Setting::Key { hive, key, sub, .. } => {
                    check_key(hive, key);
                    assert!(!sub.is_empty(), "{}", d.id);
                }
            }
        }
    }
    assert!(CATALOG.len() >= 30);
}

#[test]
fn values_are_stored_as_windows_does() {
    assert_eq!(Val::Dword(1).data(), RegData { kind: 4, data: vec![1, 0, 0, 0] });
    assert_eq!(Val::Text("2").data(), RegData { kind: 1, data: vec![b'2', 0, 0, 0] });
    assert!(holds(Some(&Val::Text("").data()), Val::Text("")));
    assert!(!holds(None, Val::Text("")));
}

#[test]
fn reads_state() {
    let dark = def("dark-mode");
    let mut r = Fake::default();
    assert_eq!(state(dark, &r), State::Off, "not set at all");
    r.set(Hive::User, PERSONALIZE, "AppsUseLightTheme", Val::Dword(0).data());
    assert_eq!(state(dark, &r), State::Partly);
    r.set(Hive::User, &PERSONALIZE.to_uppercase(), "systemuseslighttheme", Val::Dword(0).data());
    assert_eq!(state(dark, &r), State::On, "names are case-insensitive");
    r.set(Hive::User, PERSONALIZE, "AppsUseLightTheme", text("0", 1));
    assert_eq!(state(dark, &r), State::Partly, "a DWORD stored as text isn't the DWORD");

    // Text, with or without its terminator, and as REG_EXPAND_SZ.
    let num = def("num-lock");
    for stored in [text("2", 1), text("2\0", 1), text("2\0\0", 1), text("2", 2)] {
        r.set(Hive::User, r"Control Panel\Keyboard", "InitialKeyboardIndicators", stored);
        assert_eq!(state(num, &r), State::On);
    }
    r.set(Hive::User, r"Control Panel\Keyboard", "InitialKeyboardIndicators", text("2147483650", 1));
    assert_eq!(state(num, &r), State::Off);

    // A key-shaped tweak is on while the key's (Default) value is as it sets it.
    let menu = def("full-context-menu");
    let inner = r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32";
    assert_eq!(state(menu, &r), State::Off);
    r.set(Hive::User, inner, "", text("", 1));
    assert_eq!(state(menu, &r), State::On);
    r.set(Hive::User, inner, "", text(r"C:\Windows\System32\shell32.dll", 1));
    assert_eq!(state(menu, &r), State::Off);

    // What the details pane shows.
    let item = item(def("dark-mode"), &r, &Context { build: 26_100, elevated: true, other_account: None });
    assert_eq!(item.settings[0].key, format!(r"HKCU\{PERSONALIZE}"));
    assert_eq!((item.settings[0].now.as_str(), item.settings[0].on.as_str(), item.settings[0].off.as_str()), ("\"0\"", "0", "1"));
    assert!(!item.for_all_users);
}

#[test]
fn plans_writes() {
    let dark = plan(def("dark-mode"), true);
    assert_eq!(dark.len(), 2);
    assert!(dark.iter().all(|w| matches!(w, Write::Set { hive: Hive::User, val: Val::Dword(0), .. })));
    assert!(matches!(plan(def("dark-mode"), false)[0], Write::Set { val: Val::Dword(1), .. }), "off puts back Windows' default");
    assert!(matches!(plan(def("open-this-pc"), false)[..], [Write::Delete { name: "LaunchTo", .. }]), "no default value: off deletes it");
    assert!(matches!(plan(def("full-context-menu"), true)[..], [Write::CreateKey { sub: "InprocServer32", val: Val::Text(""), .. }]));
    assert!(matches!(plan(def("full-context-menu"), false)[..], [Write::DeleteKey { hive: Hive::User, .. }]));
    assert!(matches!(plan(def("long-paths"), true)[..], [Write::Set { hive: Hive::Machine, val: Val::Dword(1), .. }]));
}

#[test]
fn availability() {
    let ctx = |build, elevated, other: bool| Context { build, elevated, other_account: other.then(|| ("Admin".to_string(), "Sam".to_string())) };
    assert_eq!(unavailable(def("taskbar-left"), &ctx(19_045, true, false)).as_deref(), Some("Only on Windows 11."));
    assert!(unavailable(def("end-task"), &ctx(22_621, true, false)).unwrap().contains("22631"));
    assert_eq!(unavailable(def("end-task"), &ctx(22_631, true, false)), None);
    assert_eq!(unavailable(def("taskbar-left"), &ctx(0, true, false)), None, "an unknown build isn't held against it");
    assert!(unavailable(def("long-paths"), &ctx(26_100, false, false)).unwrap().contains("administrator"));
    assert_eq!(unavailable(def("dark-mode"), &ctx(26_100, false, false)), None, "your own settings need no administrator");
    let other = unavailable(def("dark-mode"), &ctx(26_100, true, true)).unwrap();
    assert!(other.contains("Admin") && other.contains("Sam"), "{other}");
    assert_eq!(unavailable(def("long-paths"), &ctx(26_100, true, true)), None, "settings for every account are the same from any account");
}

#[test]
fn review_needs_a_confirmation_to_turn_on() {
    let pick = |id: &str, on| Choice { id: id.into(), on };
    assert!(resolve(&[], true).is_err());
    assert!(resolve(&[pick("no-such-tweak", true)], true).is_err());
    assert!(resolve(&[pick("location-off", true)], false).is_err());
    assert!(resolve(&[pick("location-off", false)], false).is_ok(), "turning it off puts back Windows' default");
    assert_eq!(resolve(&[pick("location-off", true), pick("dark-mode", true)], true).unwrap().len(), 2);

    assert_eq!(def("dark-mode").safety().level, Safe);
    assert!(def("dark-mode").safety().reason.contains("your account"));
    assert!(def("long-paths").safety().reason.contains("every account"));
    assert_eq!(def("location-off").safety().level, Review);
}

#[cfg(windows)]
#[test]
fn applies_and_undoes_in_the_registry() {
    use crate::changes::UndoOutcome;
    use crate::winreg::{self, View};

    // A test-only tweak under HKCU\Software\Sift-test-tweaks-<pid>: a value with a default,
    // one without, and a key.
    let root: &'static str = Box::leak(format!(r"Software\Sift-test-tweaks-{}", std::process::id()).into_boxed_str());
    let menu: &'static str = Box::leak(format!(r"{root}\Menu").into_boxed_str());
    let settings: &'static [Setting] = Box::leak(Box::new([
        Setting::Value { hive: Hive::User, key: root, name: "WithDefault", on: Val::Dword(0), off: Some(Val::Dword(1)) },
        Setting::Value { hive: Hive::User, key: root, name: "NoDefault", on: Val::Text("yes"), off: None },
        Setting::Key { hive: Hive::User, key: menu, sub: "Inner", on: Val::Text("") },
    ]));
    let tweak: &'static Def = Box::leak(Box::new(Def {
        id: "test",
        group: Group::System,
        name: "Test tweak",
        description: "A test.",
        level: Safe,
        reason: None,
        applies: Applies::Now,
        min_build: 0,
        settings,
    }));
    let ctx = Context { build: 0, elevated: false, other_account: None };
    let (h, v) = (winreg::Hive::CurrentUser, View::Native);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let db = std::env::temp_dir().join(format!("sift-tweaks-test-{}-{nanos}.sqlite", std::process::id()));
    crate::db::init(&db).unwrap();
    let conn = crate::db::open(&db).unwrap();

    // What the user had before: a value of their own.
    winreg::write_raw(h, root, v, "WithDefault", &Val::Dword(7).data()).unwrap();

    let (results, on_made, changed) = win::run(&[(tweak, true)], &ctx);
    let on_state = state(tweak, &win::Live);
    let on_id = changes::record(&conn, Area::Tweaks, "On", None, &on_made).unwrap();
    let (_, again, _) = win::run(&[(tweak, true)], &ctx);

    let (_, off_made, _) = win::run(&[(tweak, false)], &ctx);
    let off_state = state(tweak, &win::Live);
    let off_values = (winreg::read_raw(h, root, v, "WithDefault"), winreg::read_raw(h, root, v, "NoDefault"));
    let off_key = winreg::read_tree(h, menu, v).unwrap();
    let off_id = changes::record(&conn, Area::Tweaks, "Off", None, &off_made).unwrap();

    // Undo both, newest first: back to exactly what the user had.
    let undo_off = changes::undo(&conn, off_id, false).unwrap();
    let back_on = state(tweak, &win::Live);
    let undo_on = changes::undo(&conn, on_id, false).unwrap();
    let before = (winreg::read_raw(h, root, v, "WithDefault"), winreg::read_raw(h, root, v, "NoDefault"));
    let before_key = winreg::read_tree(h, menu, v).unwrap();

    winreg::delete_tree(h, root, v).unwrap();
    drop(conn);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }

    assert!(results.iter().all(|r| r.ok && r.message.is_none()), "{results:?}");
    assert_eq!((on_made.len(), changed.len()), (3, 1));
    assert_eq!(on_state, State::On);
    assert!(again.is_empty(), "applying again changes nothing");
    assert_eq!(off_state, State::Off);
    assert_eq!(off_values, (Some(Val::Dword(1).data()), None), "off puts back the defaults");
    assert!(off_key.is_none());
    assert!(matches!(undo_off, UndoOutcome::Done { area: Some(Area::Tweaks), .. }), "{undo_off:?}");
    assert_eq!(back_on, State::On);
    assert!(matches!(undo_on, UndoOutcome::Done { .. }), "{undo_on:?}");
    assert_eq!(before, (Some(Val::Dword(7).data()), None), "Undo puts back the user's own value");
    assert!(before_key.is_none());
}

/// Read-only: every tweak's state on this PC.
/// `cargo test tweaks::tests::this_pc -- --ignored --nocapture`
#[cfg(windows)]
#[test]
#[ignore]
fn this_pc() {
    for t in list() {
        println!("{:<26} {:<7} {}", t.id, format!("{:?}", t.state), t.unavailable.unwrap_or_default());
        for s in &t.settings {
            println!("    {}\\{} = {} (on {}, off {})", s.key, s.name, s.now, s.on, s.off);
        }
    }
}
