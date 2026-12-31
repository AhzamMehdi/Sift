//! Name rules, folder rules and registry shapes; on Windows, a full search and removal in
//! a temporary folder layout and under HKCU, undone afterwards.

use super::*;

fn set(items: &[&str]) -> HashSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn names() {
    assert_eq!(key("Notepad++"), "notepad++");
    assert_eq!(key("VLC media player"), "vlcmediaplayer");
    assert_eq!(stripped_name("7-Zip 23.01 (x64)"), "7-Zip");
    assert_eq!(stripped_name("Python 3.11.4 (64-bit)"), "Python");
    assert_eq!(stripped_name("Foo - v2.0 x64 [beta]"), "Foo");
    assert_eq!(publisher_core("Mozilla Corporation"), "Mozilla");
    assert_eq!(publisher_core("Notepad++ Team"), "Notepad++");
    assert_eq!(publisher_core("Acme Software, Inc."), "Acme");

    let n = names_of("Mozilla Firefox (x64 en-US)", Some("Mozilla"));
    assert!(n.app.contains("mozillafirefox") && n.app.contains("firefox"), "{n:?}");
    assert_eq!(n.publisher, set(&["mozilla"]));
    // "GitHub CLI" minus its publisher is too short to be a name.
    assert_eq!(names_of("GitHub CLI", Some("GitHub, Inc.")).app, set(&["githubcli"]));
    // Too general to mean one app.
    let n = names_of("Updater", Some("Microsoft Corporation"));
    assert!(n.app.is_empty() && n.publisher.is_empty(), "{n:?}");
}

fn places(base: &str) -> Places {
    let known = Known {
        windows: r"c:\windows".into(),
        program_files: vec![norm(&format!(r"{base}\pf"))],
        program_data: norm(&format!(r"{base}\pd")),
        local_app_data: norm(&format!(r"{base}\local")),
        app_data: norm(&format!(r"{base}\roaming")),
        temp: r"z:\no-temp".into(),
        user_profile: norm(&format!(r"{base}\profile")),
    };
    let base = base.to_string();
    Places::new(known, move |name| {
        let sub = match name {
            "ProgramFiles" => "pf",
            "ProgramData" => "pd",
            "APPDATA" => "roaming",
            "LOCALAPPDATA" => "local",
            "USERPROFILE" => "profile",
            "PUBLIC" => "public",
            _ => return None,
        };
        Some(format!(r"{base}\{sub}"))
    })
}

#[test]
fn own_folders_are_specific() {
    let p = places(r"C:\T");
    let none = HashSet::new();
    let named = set(&["foo"]);
    assert_eq!(own_folder(r"C:\T\pf\Acme Widget", &p, &none).as_deref(), Some(r"c:\t\pf\acme widget"));
    assert_eq!(own_folder(r#""C:\T\pf\Acme\Widget\""#, &p, &none).as_deref(), Some(r"c:\t\pf\acme\widget"));
    for shared in [r"C:\", r"C:\T\pf", r"C:\T\pf\Common Files", r"C:\T\local", r"C:\T\local\Programs", r"C:\Windows\Foo", r"C:\T", r"C:\T\pd\Package Cache"] {
        assert_eq!(own_folder(shared, &p, &named), None, "{shared}");
    }
    // Outside the known places: two levels, or one named after the app.
    assert_eq!(own_folder(r"D:\Foo", &p, &none), None);
    assert_eq!(own_folder(r"D:\Foo", &p, &named).as_deref(), Some(r"d:\foo"));
    assert_eq!(own_folder(r"D:\Games\Foo", &p, &none).as_deref(), Some(r"d:\games\foo"));
    // Windows' shared data, and anything inside shared trees.
    assert_eq!(own_folder(r"C:\T\pd\Microsoft\Foo", &p, &named), None);
    assert_eq!(own_folder(r"C:\T\local\Microsoft\WindowsApps\Foo", &p, &named), None);
    assert_eq!(own_folder(r"C:\T\pf\Common Files\Microsoft Shared\ClickToRun", &p, &named), None);
    assert_eq!(own_folder(r"C:\T\pd\Package Cache\{X}", &p, &named), None);
    assert_eq!(own_folder(r"C:\T\pf\Microsoft Visual Studio", &p, &named), None);
    assert_eq!(own_folder(r"C:\T\pf\Microsoft Visual Studio\2022\Community", &p, &named).as_deref(), Some(r"c:\t\pf\microsoft visual studio\2022\community"));
    // Not a path on a drive.
    assert_eq!(own_folder(r"\\server\share\Foo", &p, &named), None);
    assert_eq!(own_folder("Foo", &p, &named), None);
}

#[test]
fn other_apps_folders_clash() {
    let o = Others { folders: vec![r"c:\t\pf\acme\gadget".into()], names: HashSet::new() };
    assert!(o.clash(r"c:\t\pf\acme"), "around another app");
    assert!(o.clash(r"c:\t\pf\acme\gadget\plugins"), "inside another app");
    assert!(o.clash(r"c:\t\pf\acme\gadget"));
    assert!(!o.clash(r"c:\t\pf\acme\widget"));
}

#[test]
fn tasks_and_services() {
    let names = Names { app: set(&["widget", "zqwidget"]), publisher: set(&["zq"]) };
    let own = vec![r"c:\program files\zq widget".to_string()];
    let rate = |keys: &[&str], command: &str, program: Option<&str>, exists: bool| {
        let keys: Vec<String> = keys.iter().map(|k| key(k)).collect();
        job_rating(&keys, command, program, exists, &own, &names)
    };
    // Runs a program from the app's folder, quoted or not, there or not.
    let prog = r"C:\Program Files\Zq Widget\updater.exe";
    assert_eq!(rate(&["Anything"], &format!("\"{prog}\" /check"), Some(prog), true), Some(SafetyLevel::Safe));
    assert_eq!(rate(&["Anything"], &format!("{prog} /check"), Some(r"C:\Program"), false), Some(SafetyLevel::Safe));
    // Named after the app, program gone: review. Program still there elsewhere: not offered.
    assert_eq!(rate(&["Widget Update Task"], r"C:\Gone\upd.exe", Some(r"C:\Gone\upd.exe"), false), Some(SafetyLevel::Review));
    assert_eq!(rate(&["Widget Update Task"], r"C:\Other\upd.exe", Some(r"C:\Other\upd.exe"), true), None);
    assert_eq!(rate(&["Something Else"], r"C:\Gone\x.exe", Some(r"C:\Gone\x.exe"), false), None);
    // A folder whose name only starts like the app's is not the app's.
    assert_eq!(rate(&["x"], r"C:\Program Files\Zq Widget2\x.exe", Some(r"C:\Program Files\Zq Widget2\x.exe"), true), None);

    use crate::services::built_in_account;
    for ok in ["", "LocalSystem", r"NT AUTHORITY\LocalService", r"NT AUTHORITY\NetworkService", r"NT SERVICE\Widget"] {
        assert!(built_in_account(ok), "{ok}");
    }
    for no in [r".\alice", r"CONTOSO\svc-widget", "alice@contoso.com"] {
        assert!(!built_in_account(no), "{no}");
    }
}

#[test]
fn registry_shapes() {
    for ok in [
        r"Software\Acme",
        r"Software\Acme\Widget",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\widget.exe",
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{12345678-1234-1234-1234-123456789012}",
        r"Software\Classes\Acme.Widget.1",
        r"Software\Classes\Applications\widget.exe",
        r"Software\Classes\CLSID\{12345678-1234-1234-1234-123456789012}",
    ] {
        assert!(key_allowed(ok), "{ok}");
    }
    for no in [
        "Software",
        r"Software\Microsoft",
        r"Software\Microsoft\Windows",
        r"Software\Microsoft\Office",
        r"Software\Classes",
        r"Software\Classes\.txt",
        r"Software\Classes\CLSID",
        r"Software\Classes\CLSID\not-a-guid",
        r"Software\Classes\Directory",
        r"Software\Policies\Acme",
        r"Software\Acme\Widget\Deeper",
        r"Software\WOW6432Node\Acme",
        r"System\CurrentControlSet\Services\Acme",
        r"Software\Microsoft\Windows\CurrentVersion\App Paths",
        r"Software\Acme\\Widget",
    ] {
        assert!(!key_allowed(no), "{no}");
    }
    for windows in ["xmlfile", "http", "ms-settings", "microsoft.powershellscript.1", "appx123", "paint.picture"] {
        assert!(windows_prog_id(windows), "{windows}");
    }
    for app in ["chromehtml", "vscode.cpp", "excel.sheet.12", "discord"] {
        assert!(!windows_prog_id(app), "{app}");
    }
    assert!(!key_allowed(r"Software\Classes\xmlfile"));
    assert!(!key_allowed(r"Software\Classes\ms-settings"));
    assert!(value_allowed(r"Software\Microsoft\Windows\CurrentVersion\Run"));
    assert!(!value_allowed(r"Software\Microsoft\Windows\CurrentVersion\RunOnce"));
}

/// A minimal shell link (MS-SHLLINK) with a local target path.
#[cfg(windows)]
fn lnk(target: &str) -> Vec<u8> {
    let mut d = vec![0u8; 0x4C];
    d[0] = 0x4C;
    d[0x14] = 0x02; // HasLinkInfo
    let header = 0x1Cu32;
    let suffix_at = header + target.len() as u32 + 1;
    for v in [suffix_at + 1, header, 1, 0, header, 0, suffix_at] {
        d.extend(v.to_le_bytes());
    }
    d.extend(target.as_bytes());
    d.extend([0, 0]);
    d
}

#[cfg(windows)]
#[test]
fn finds_removes_and_undoes() {
    use crate::apps::{AppSafety, AppSource};
    use crate::winreg::{self, Hive, Key, View};
    use std::fs;

    let pid = std::process::id();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let base = std::env::temp_dir().join(format!("sift-leftovers-{pid}-{nanos}"));
    let b = base.to_string_lossy().into_owned();
    let pl = places(&b);
    let publisher = format!("Zq{pid}x");
    let app_name = format!("{publisher} Widget 2.1 (x64)");
    let install = format!(r"{b}\pf\{publisher} Widget");

    // Files: the install folder, publisher\app and name-only data folders, a Start menu
    // folder with the app's shortcut, a dead desktop shortcut, and folders to leave alone.
    for dir in [
        install.clone(),
        format!(r"{b}\roaming\{publisher}\Widget"),
        format!(r"{b}\local\{publisher}Widget"),
        format!(r"{b}\local\Widget\Gadget"),
        format!(r"{b}\roaming\Microsoft\Windows\Start Menu\Programs\{publisher} Widget"),
        format!(r"{b}\profile\Desktop"),
        format!(r"{b}\pd\Unrelated"),
    ] {
        fs::create_dir_all(&dir).unwrap();
    }
    fs::write(format!(r"{install}\widget.exe"), b"x").unwrap();
    fs::write(format!(r"{b}\roaming\{publisher}\Widget\settings.ini"), b"y").unwrap();
    fs::write(format!(r"{b}\roaming\Microsoft\Windows\Start Menu\Programs\{publisher} Widget\Widget.lnk"), lnk(&format!(r"{install}\widget.exe"))).unwrap();
    fs::write(format!(r"{b}\profile\Desktop\Widget.lnk"), lnk(&format!(r"{b}\gone\widget.exe"))).unwrap();
    fs::write(format!(r"{b}\profile\Desktop\Other.lnk"), lnk(&format!(r"{b}\gone\other.exe"))).unwrap();

    // Registry (HKCU): publisher\app (safe), name-only (review), a file handler and an App
    // Paths entry that start the app's program.
    let (h, v) = (Hive::CurrentUser, View::Native);
    let dword = |n: u32| crate::changes::RegData { kind: 4, data: n.to_le_bytes().to_vec() };
    let text = |s: &str| crate::changes::RegData { kind: 1, data: s.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect() };
    let pub_key = format!(r"Software\{publisher}");
    let named_key = format!(r"Software\{publisher} Widget");
    let prog_id = format!(r"Software\Classes\Zq{pid}.WidgetFile");
    let app_path = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\zqwidget{pid}.exe");
    winreg::write_raw(h, &format!(r"{pub_key}\Widget"), v, "Volume", &dword(7)).unwrap();
    winreg::write_raw(h, &named_key, v, "x", &dword(1)).unwrap();
    winreg::write_raw(h, &format!(r"{prog_id}\shell\open\command"), v, "", &text(&format!(r#""{install}\widget.exe" "%1""#))).unwrap();
    winreg::write_raw(h, &app_path, v, "", &text(&format!(r"{install}\widget.exe"))).unwrap();

    let trace = Trace {
        id: format!("HKCU|64|SiftLeftoverTest{pid}"),
        name: app_name.clone(),
        publisher: Some(format!("{publisher} Software Inc.")),
        install_location: Some(install.clone()),
        uninstall_command: Some(format!(r#""{install}\unins000.exe" /S"#)),
        display_icon: None,
    };
    // Another installed app lives inside a folder named "Widget".
    let other = InstalledApp {
        id: "HKCU|64|Gadget".into(),
        name: "Gadget Pro".into(),
        publisher: Some("Other Corp".into()),
        version: None,
        installed_ms: None,
        installed_from_key_time: false,
        estimated_size: None,
        measured_size: None,
        measured_entry_id: None,
        measured_scan_id: None,
        install_location: Some(format!(r"{b}\local\Widget\Gadget")),
        uninstall_command: None,
        uninstaller_missing: false,
        modify_available: false,
        windows_installer: false,
        scope: "currentUser".into(),
        architecture: "x64".into(),
        registry_key: None,
        display_icon: None,
        found_icon: None,
        help_link: None,
        about_url: None,
        comments: None,
        hidden_reason: None,
        safety: AppSafety { level: SafetyLevel::Safe, reason: String::new() },
        source: AppSource::Desktop,
        package_full_name: None,
        package_family_name: None,
        data_location: None,
        data_size: None,
    };
    let installed = vec![other];

    let items = find(&trace, false, &pl, &installed, &[]);
    let by = |loc: &str| items.iter().find(|i| i.location.eq_ignore_ascii_case(loc));
    let summary: Vec<String> = items.iter().map(|i| format!("{:?} {:?} {}", i.kind, i.level, i.location)).collect();

    let start_folder = format!(r"{b}\roaming\Microsoft\Windows\Start Menu\Programs\{publisher} Widget");
    let checks = [
        (install.clone(), LeftoverKind::Folder, SafetyLevel::Safe),
        (format!(r"{b}\roaming\{publisher}\Widget"), LeftoverKind::Folder, SafetyLevel::Review),
        (format!(r"{b}\local\{publisher}Widget"), LeftoverKind::Folder, SafetyLevel::Review),
        (start_folder.clone(), LeftoverKind::Folder, SafetyLevel::Safe),
        (format!(r"{b}\profile\Desktop\Widget.lnk"), LeftoverKind::Shortcut, SafetyLevel::Review),
        (format!(r"HKCU\{pub_key}\Widget"), LeftoverKind::RegistryKey, SafetyLevel::Safe),
        (format!(r"HKCU\{named_key}"), LeftoverKind::RegistryKey, SafetyLevel::Review),
        (format!(r"HKCU\{prog_id}"), LeftoverKind::RegistryKey, SafetyLevel::Safe),
        (format!(r"HKCU\{app_path}"), LeftoverKind::RegistryKey, SafetyLevel::Safe),
    ];
    let mut problems = Vec::new();
    for (loc, kind, level) in &checks {
        match by(loc) {
            Some(i) if i.kind == *kind && i.level == *level => {}
            other => problems.push(format!("{loc}: {:?}", other.map(|i| (i.kind, i.level)))),
        }
    }
    for absent in [format!(r"{b}\local\Widget"), format!(r"{b}\profile\Desktop\Other.lnk"), format!(r"{start_folder}\Widget.lnk"), format!(r"{b}\pd\Unrelated")] {
        if by(&absent).is_some() {
            problems.push(format!("{absent} should not be offered"));
        }
    }
    let ids: Vec<u32> = checks.iter().filter_map(|(loc, ..)| by(loc).map(|i| i.id)).collect();

    // Remove everything found (files permanently here, not to the Recycle Bin), then undo
    // the registry part.
    let db = base.join("db.sqlite");
    crate::db::init(&db).unwrap();
    let conn = crate::db::open(&db).unwrap();
    let session = Session { trace: trace.clone(), forced: false, items: items.clone() };
    let refused = remove(&conn, &session, &ids, false, false, &crate::removal::Permanent, &pl, &installed);
    let report = remove(&conn, &session, &ids, true, false, &crate::removal::Permanent, &pl, &installed);
    let gone_after: Vec<bool> = checks.iter().take(5).map(|(p, ..)| !Path::new(p).exists()).collect();
    let pub_key_gone = Key::open(h, &pub_key, v).is_none();
    let publisher_folder_gone = !Path::new(&format!(r"{b}\roaming\{publisher}")).exists();
    let undone = report.as_ref().ok().and_then(|r| r.change_id).map(|id| crate::changes::undo(&conn, id, false));
    let restored = winreg::read_raw(h, &format!(r"{pub_key}\Widget"), v, "Volume");
    let handler_back = Key::open(h, &format!(r"{prog_id}\shell\open\command"), v).is_some();
    let kept = Path::new(&format!(r"{b}\local\Widget\Gadget")).exists() && Path::new(&format!(r"{b}\profile\Desktop\Other.lnk")).exists();

    // Clean up before asserting.
    drop(conn);
    for k in [pub_key.clone(), named_key.clone(), prog_id.clone(), app_path.clone()] {
        let _ = winreg::delete_tree(h, &k, v);
    }
    let _ = fs::remove_dir_all(&base);

    assert!(problems.is_empty(), "{problems:#?}\nfound: {summary:#?}");
    assert!(refused.is_err(), "Review items need the acknowledgement");
    let report = report.unwrap();
    assert!(report.results.iter().all(|r| r.outcome == "removed"), "{:?}", report.results);
    assert_eq!(gone_after, vec![true; 5]);
    assert!(pub_key_gone, "the publisher key, left empty, goes too");
    assert!(publisher_folder_gone, "the publisher folder, left empty, goes too");
    assert_eq!(report.also_removed.len(), 2, "{:?}", report.also_removed);
    assert!(matches!(undone, Some(Ok(crate::changes::UndoOutcome::Done { .. }))), "{undone:?}");
    assert_eq!(restored, Some(dword(7)));
    assert!(handler_back);
    assert!(kept, "other apps' folders and unrelated shortcuts are left alone");
}

/// Read-only: pretend each installed desktop app was just uninstalled and print what the
/// search would offer, with timings. `cargo test --lib leftovers::tests::dry_run -- --ignored --nocapture`
#[cfg(windows)]
#[test]
#[ignore]
fn dry_run() {
    let places = Places::current();
    let installed = crate::apps::list();
    let filter = std::env::var("SIFT_DRY_RUN").unwrap_or_default().to_lowercase();
    for app in installed.iter().filter(|a| a.package_full_name.is_none() && a.safety.level != SafetyLevel::Protected) {
        if !filter.is_empty() && !app.name.to_lowercase().contains(&filter) {
            continue;
        }
        let started = std::time::Instant::now();
        let items = find(&Trace::from(app), false, &places, &installed, &[]);
        println!("== {} ({} items, {} ms)", app.name, items.len(), started.elapsed().as_millis());
        for i in &items {
            println!("   {:?} {:?} {}  [{}]", i.level, i.kind, i.location, i.reason);
        }
    }
}

/// A real (disabled, never-triggered) scheduled task in the current user's name, running a
/// program from the app's folder: found as Safe, deleted, put back by Undo, then removed.
#[cfg(windows)]
#[test]
fn task_left_behind() {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let base = std::env::temp_dir().join(format!("sift-task-{pid}-{nanos}"));
    let b = base.to_string_lossy().into_owned();
    let pl = places(&b);
    let install = format!(r"{b}\pf\Zq{pid} Widget");
    std::fs::create_dir_all(&install).unwrap();
    std::fs::write(format!(r"{install}\widget.exe"), b"x").unwrap();
    let task_id = format!(r"\Sift test {pid} Widget");
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Sift test task; safe to delete.</Description></RegistrationInfo>
  <Triggers><TimeTrigger><StartBoundary>2099-01-01T00:00:00</StartBoundary><Enabled>false</Enabled></TimeTrigger></Triggers>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings><Enabled>false</Enabled></Settings>
  <Actions Context="Author"><Exec><Command>"{install}\widget.exe"</Command><Arguments>--test</Arguments></Exec></Actions>
</Task>"#
    );
    crate::tasks::import(&task_id, &xml).unwrap();

    let trace = Trace {
        id: format!("HKCU|64|SiftTaskTest{pid}"),
        name: format!("Zq{pid} Widget"),
        publisher: None,
        install_location: Some(install.clone()),
        uninstall_command: None,
        display_icon: None,
    };
    let items = find(&trace, false, &pl, &[], &[]);
    let found = items.iter().find(|i| i.kind == LeftoverKind::Task && i.location.eq_ignore_ascii_case(&task_id)).cloned();

    let db = base.join("db.sqlite");
    crate::db::init(&db).unwrap();
    let conn = crate::db::open(&db).unwrap();
    let session = Session { trace, forced: false, items: items.clone() };
    let report = found.as_ref().map(|f| remove(&conn, &session, &[f.id], false, false, &crate::removal::Permanent, &pl, &[]));
    let gone = crate::tasks::xml(&task_id).ok().flatten().is_none();
    let undone = report.as_ref().and_then(|r| r.as_ref().ok()).and_then(|r| r.change_id).map(|id| crate::changes::undo(&conn, id, false));
    let back = crate::tasks::xml(&task_id).ok().flatten();

    // Clean up before asserting.
    let _ = crate::tasks::delete(&task_id);
    drop(conn);
    let _ = std::fs::remove_dir_all(&base);

    let found = found.unwrap_or_else(|| panic!("task not found among {:?}", items.iter().map(|i| &i.location).collect::<Vec<_>>()));
    assert_eq!(found.level, SafetyLevel::Safe);
    let report = report.unwrap().unwrap();
    assert_eq!(report.results[0].outcome, "removed", "{:?}", report.results);
    assert!(gone, "the task should be deleted");
    assert!(matches!(undone, Some(Ok(crate::changes::UndoOutcome::Done { .. }))), "{undone:?}");
    let back = back.expect("undo should register the task again");
    assert!(back.contains("--test"), "{back}");
}
