//! A made-up phone, driven through the real scan, database and removal code.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;

use super::*;
use crate::db::{self, SortKey};
use crate::model::{EntryDto, ScanStatus, ScanSummary};
use crate::removal::{self, Outcome, Verdict};
use crate::safety;
use crate::scan::{self, RunOptions};

#[derive(Default)]
struct State {
    /// (parent ID, object)
    objects: Vec<(String, Object)>,
    locked: bool,
    /// Unplug when this object is deleted, before it goes.
    unplug_on_delete: bool,
    refuse_delete: bool,
    opened_for_delete: bool,
}

type Shared = Arc<Mutex<State>>;
static PHONES: Mutex<Vec<(String, String, Shared)>> = Mutex::new(Vec::new());

pub fn fake_devices() -> Vec<(String, String)> {
    PHONES.lock().unwrap().iter().map(|(id, name, _)| (id.clone(), name.clone())).collect()
}

pub fn fake_open(id: &str, access: Access) -> io::Result<Box<dyn Device>> {
    let state = PHONES.lock().unwrap().iter().find(|p| p.0 == id).map(|p| p.2.clone()).ok_or(io::ErrorKind::NotFound)?;
    state.lock().unwrap().opened_for_delete |= access == Access::Delete;
    Ok(Box::new(Fake { state, access }))
}

struct Fake {
    state: Shared,
    access: Access,
}

impl Device for Fake {
    fn storages(&self) -> io::Result<Vec<Storage>> {
        if self.state.lock().unwrap().locked {
            return Ok(Vec::new());
        }
        Ok(vec![Storage { id: "s1".into(), name: "Internal storage".into(), total: Some(1_000_000), free: Some(400_000) }])
    }
    fn children(&self, id: &str, cancel: &AtomicBool) -> io::Result<(Vec<Object>, u64)> {
        interrupted(cancel)?;
        let s = self.state.lock().unwrap();
        // Like a real one: once locked, folders look empty.
        let list = if s.locked { Vec::new() } else { s.objects.iter().filter(|o| o.0 == id).map(|o| o.1.clone()).collect() };
        Ok((list, 0))
    }
    fn exists(&self, id: &str) -> bool {
        let s = self.state.lock().unwrap();
        !s.locked && s.objects.iter().any(|o| o.1.id == id)
    }
    fn delete(&self, id: &str) -> io::Result<()> {
        assert_eq!(self.access, Access::Delete);
        let mut s = self.state.lock().unwrap();
        if s.unplug_on_delete {
            s.locked = true;
            return Err(io::Error::other("device not responding"));
        }
        if s.refuse_delete {
            return Err(io::Error::other("access denied"));
        }
        let mut doomed = vec![id.to_string()];
        while let Some(d) = doomed.pop() {
            doomed.extend(s.objects.iter().filter(|o| o.0 == d).map(|o| o.1.id.clone()));
            s.objects.retain(|o| o.1.id != d);
        }
        Ok(())
    }
}

fn object(id: &str, name: &str, size: Option<u64>) -> Object {
    Object {
        id: id.into(),
        name: name.into(),
        is_dir: size.is_none(),
        size: size.unwrap_or(0),
        modified_ms: size.map(|_| 1_700_000_000_000),
        hidden: false,
        system: false,
        can_delete: true,
        twin: false,
    }
}

struct Env {
    _dir: tempfile::TempDir,
    db: PathBuf,
    root: String,
    state: Shared,
}

/// DCIM/a.jpg (1 000), DCIM/b.mp4 (5 000), DCIM/Trip/c.jpg (300), Android/data/app.bin (70), note.txt (10)
fn phone(id: &str) -> Env {
    let state: Shared = Shared::default();
    state.lock().unwrap().objects = [
        ("s1", object("d1", "DCIM", None)),
        ("s1", object("d3", "Android", None)),
        ("s1", object("f5", "note.txt", Some(10))),
        ("d1", object("f1", "a.jpg", Some(1_000))),
        ("d1", object("f2", "b.mp4", Some(5_000))),
        ("d1", object("d2", "Trip", None)),
        ("d2", object("f3", "c.jpg", Some(300))),
        ("d3", object("d4", "data", None)),
        ("d4", object("f4", "app.bin", Some(70))),
    ]
    .map(|(p, o)| (p.to_string(), o))
    .to_vec();
    PHONES.lock().unwrap().push((id.into(), "My Phone".into(), state.clone()));
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("test.sqlite");
    db::init(&db).unwrap();
    Env { db, root: format!("{PREFIX}{}\\Internal storage", device_label(id, "My Phone")), state, _dir: dir }
}

fn scan(env: &Env) -> ScanSummary {
    let root = scan::normalize_root(&env.root).unwrap();
    let prepared = scan::prepare(&env.db, root, false).unwrap();
    let opts = RunOptions { threads: 4, batch_size: 3, progress_interval: Duration::from_millis(5) };
    scan::run(&env.db, prepared, Arc::new(AtomicBool::new(false)), opts, |_| {}).unwrap()
}

fn entry(conn: &Connection, scan: &ScanSummary, path: &[&str]) -> Option<EntryDto> {
    let mut e = db::get_entry(conn, scan.root_entry_id.unwrap()).unwrap();
    for name in path {
        e = db::children_page(conn, e.id, SortKey::Name, false, 0, 1_000).unwrap().items.into_iter().find(|c| c.name == *name)?;
    }
    Some(e)
}

fn open_for_delete(env: &Env) -> Phone {
    connect(&env.root, Access::Delete, Arc::default()).unwrap()
}

fn delete(env: &Env, conn: &mut Connection, ids: &[i64], ack: bool) -> removal::RemovalReport {
    let p = open_for_delete(env);
    removal::execute(conn, ids, ack, &safety::classify, &p, &p).unwrap()
}

#[test]
fn a_phone_scans_like_a_drive_and_read_only() {
    let env = phone("scan");
    let s = scan(&env);
    assert_eq!((s.status, s.total_size, s.file_count, s.dir_count), (ScanStatus::Completed, 6_380, 5, 4));
    let conn = db::open(&env.db).unwrap();
    assert_eq!(entry(&conn, &s, &["DCIM"]).unwrap().size, 6_300);
    let trip = entry(&conn, &s, &["DCIM", "Trip", "c.jpg"]).unwrap();
    let path = db::path_from_crumbs(&db::ancestors(&conn, trip.id).unwrap());
    assert_eq!(path.to_string_lossy(), format!(r"{}\DCIM\Trip\c.jpg", env.root));
    assert!(!env.state.lock().unwrap().opened_for_delete);
}

#[test]
fn drives_list_shows_each_storage_and_locked_phones() {
    let env = phone("list");
    let mine = |all: Vec<DriveInfo>| all.into_iter().find(|d| env.root.starts_with(&d.root)).unwrap();
    let d = mine(list());
    assert_eq!((d.root.as_str(), d.used_bytes, d.available), (env.root.as_str(), Some(600_000), true));
    env.state.lock().unwrap().locked = true;
    let d = mine(list());
    assert!(!d.available && d.error.is_some());
}

#[test]
fn deleting_needs_confirmation_and_updates_the_scan() {
    let env = phone("delete");
    let s = scan(&env);
    let mut conn = db::open(&env.db).unwrap();
    let id = entry(&conn, &s, &["DCIM", "a.jpg"]).unwrap().id;
    let plan = removal::plan(&conn, &[id], &safety::classify, &open_for_delete(&env)).unwrap();
    assert!(plan.permanent_only);
    assert_eq!(plan.items[0].verdict, Verdict::Review);

    assert_eq!(delete(&env, &mut conn, &[id], false).results[0].outcome, Outcome::Skipped);
    assert_eq!(env.state.lock().unwrap().objects.len(), 9);

    let r = delete(&env, &mut conn, &[id], true);
    assert_eq!((r.results[0].outcome, r.bytes_freed, r.mode), (Outcome::Removed, 1_000, RemovalMode::Permanent));
    assert!(!env.state.lock().unwrap().objects.iter().any(|o| o.1.id == "f1"));
    assert_eq!(entry(&conn, &s, &["DCIM"]).unwrap().size, 5_300);
}

#[test]
fn a_whole_folder_goes_but_not_if_it_changed() {
    let env = phone("folder");
    let s = scan(&env);
    let mut conn = db::open(&env.db).unwrap();
    let id = entry(&conn, &s, &["DCIM"]).unwrap().id;
    // Same number of files and bytes, but one was replaced since.
    env.state.lock().unwrap().objects.iter_mut().find(|o| o.1.id == "f3").unwrap().1.modified_ms = Some(1_800_000_000_000);
    assert_eq!(delete(&env, &mut conn, &[id], true).results[0].outcome, Outcome::Skipped);
    env.state.lock().unwrap().objects.iter_mut().find(|o| o.1.id == "f3").unwrap().1.modified_ms = Some(1_700_000_000_000);
    let r = delete(&env, &mut conn, &[id], true);
    assert_eq!((r.results[0].outcome, r.bytes_freed), (Outcome::Removed, 6_300));
    assert_eq!(env.state.lock().unwrap().objects.len(), 4);
}

#[test]
fn a_changed_file_is_left_alone() {
    let env = phone("changed");
    let s = scan(&env);
    let mut conn = db::open(&env.db).unwrap();
    let id = entry(&conn, &s, &["note.txt"]).unwrap().id;
    env.state.lock().unwrap().objects.iter_mut().find(|o| o.1.id == "f5").unwrap().1.size = 11;
    assert_eq!(delete(&env, &mut conn, &[id], true).results[0].outcome, Outcome::Skipped);
}

#[test]
fn unplugging_or_locking_is_never_taken_for_a_deletion() {
    let env = phone("unplug");
    let s = scan(&env);
    let mut conn = db::open(&env.db).unwrap();
    let id = entry(&conn, &s, &["note.txt"]).unwrap().id;
    env.state.lock().unwrap().unplug_on_delete = true;
    assert_eq!(delete(&env, &mut conn, &[id], true).results[0].outcome, Outcome::Failed);
    assert!(entry(&conn, &s, &["note.txt"]).is_some());
    assert!(connect(&env.root, Access::Read, Arc::default()).is_err());

    // Locked between connecting and checking: folders look empty, but nothing is "gone".
    env.state.lock().unwrap().locked = false;
    let p = open_for_delete(&env);
    env.state.lock().unwrap().locked = true;
    let plan = removal::plan(&conn, &[id], &safety::classify, &p).unwrap();
    assert_eq!(plan.items[0].verdict, Verdict::Blocked);
}

#[test]
fn a_refused_delete_is_reported_and_already_gone_is_cleared() {
    let env = phone("refuse");
    let s = scan(&env);
    let mut conn = db::open(&env.db).unwrap();
    let id = entry(&conn, &s, &["note.txt"]).unwrap().id;
    env.state.lock().unwrap().refuse_delete = true;
    let r = delete(&env, &mut conn, &[id], true);
    assert_eq!(r.results[0].outcome, Outcome::Failed);
    assert!(r.results[0].message.as_ref().unwrap().contains("access denied"));
    env.state.lock().unwrap().objects.retain(|o| o.1.id != "f5");
    let r = delete(&env, &mut conn, &[id], true);
    assert_eq!((r.results[0].outcome, r.bytes_freed), (Outcome::Removed, 0));
    assert!(entry(&conn, &s, &["note.txt"]).is_none());
}

#[test]
fn odd_and_repeated_names_stay_safe() {
    let env = phone("names");
    {
        let mut s = env.state.lock().unwrap();
        s.objects.push(("s1".into(), object("x1", r"C:\Windows", Some(5))));
        s.objects.push(("s1".into(), object("x2", "..", Some(6))));
        s.objects.push(("s1".into(), object("x3", "note.txt", Some(10))));
    }
    let s = scan(&env);
    let mut conn = db::open(&env.db).unwrap();
    let odd = entry(&conn, &s, &["C__Windows"]).unwrap();
    let path = db::path_from_crumbs(&db::ancestors(&conn, odd.id).unwrap());
    assert!(path.to_string_lossy().starts_with(&env.root));
    assert!(entry(&conn, &s, &["_"]).is_some());
    // Two files called note.txt: both are counted, neither is deleted.
    for name in ["note.txt", "note.txt (2)"] {
        let id = entry(&conn, &s, &[name]).unwrap().id;
        assert_eq!(delete(&env, &mut conn, &[id], true).results[0].outcome, Outcome::Skipped);
    }
    assert_eq!(delete(&env, &mut conn, &[odd.id], true).results[0].outcome, Outcome::Removed);
}

#[test]
fn things_the_phone_or_sift_protects_are_left_alone() {
    let env = phone("protect");
    let s = scan(&env);
    let mut conn = db::open(&env.db).unwrap();
    let android = entry(&conn, &s, &["Android"]).unwrap().id;
    assert_eq!(delete(&env, &mut conn, &[android], true).results[0].outcome, Outcome::Skipped);
    env.state.lock().unwrap().objects.iter_mut().find(|o| o.1.id == "f3").unwrap().1.can_delete = false;
    // Neither the file, nor a folder that holds it.
    for path in [&["DCIM", "Trip", "c.jpg"][..], &["DCIM", "Trip"], &["DCIM"]] {
        let id = entry(&conn, &s, path).unwrap().id;
        assert_eq!(delete(&env, &mut conn, &[id], true).results[0].outcome, Outcome::Skipped);
    }
    assert_eq!(env.state.lock().unwrap().objects.len(), 9);
}

#[test]
fn a_scan_of_a_phone_that_is_not_there_fails_clearly() {
    let env = phone("missing");
    env.state.lock().unwrap().locked = true;
    assert!(scan::normalize_root(&env.root).is_err());
    assert!(scan::normalize_root(r"Phone:\Other #00000000\Internal storage").is_err());
    // Lost after the scan was started: a failed scan, not an empty phone.
    let prepared = scan::prepare(&env.db, PathBuf::from(&env.root), false).unwrap();
    let s = scan::run(&env.db, prepared, Arc::default(), RunOptions::default(), |_| {}).unwrap();
    assert_eq!(s.status, ScanStatus::Failed);
}

/// Lists real connected phones and the top folders of each; changes nothing:
/// `cargo test real_phones -- --ignored --nocapture`
#[test]
#[ignore]
#[cfg(windows)]
fn real_phones() {
    let found = wpd::devices().unwrap();
    println!("{} connected", found.len());
    for (id, name) in found {
        println!("{}", device_label(&id, &name));
        let d = wpd::open(&id, Access::Read).unwrap();
        for s in d.storages().unwrap() {
            println!("  {}: {:?} free of {:?}", s.name, s.free, s.total);
            let started = std::time::Instant::now();
            let (items, unreadable) = d.children(&s.id, &AtomicBool::new(false)).unwrap();
            println!("  {} items, {unreadable} unreadable, {:?}", items.len(), started.elapsed());
        }
    }
}

/// Reads every folder of a real phone in the way a scan does, then checks a sample against
/// the driver's own answers. Changes nothing. Windows and the phone remember what they have
/// read, so plug the phone in again first for a true time:
/// `cargo test whole_phone -- --ignored --nocapture`
#[test]
#[ignore]
#[cfg(windows)]
fn whole_phone_speed_and_match() {
    use std::time::Instant;
    let never = AtomicBool::new(false);
    let (id, _) = wpd::devices().unwrap().into_iter().next().expect("connect a phone");
    let d = wpd::open_wpd(&id, Access::Read).unwrap();
    let started = Instant::now();
    let (mut queue, mut read) = (vec![d.storages().unwrap().remove(0).id], Vec::new());
    let mut slowest = Vec::new();
    let (mut items, mut bytes, mut errors, mut slow_way) = (0, 0, 0, 0);
    while let Some(folder) = queue.pop().filter(|_| started.elapsed().as_secs() < 200) {
        let t = Instant::now();
        let fast = mtp::handle_of(&folder).and_then(|h| d.whole_folder(h));
        let took = t.elapsed();
        slow_way += fast.is_none() as u32;
        let Some(found) = fast.or_else(|| d.children(&folder, &never).ok().map(|r| r.0)) else {
            errors += 1;
            continue;
        };
        slowest.push((took, found.len()));
        items += found.len();
        bytes += found.iter().map(|o| o.size).sum::<u64>();
        queue.extend(found.iter().filter(|o| o.is_dir).map(|o| o.id.clone()));
        read.push((folder, found));
    }
    println!("{items} items, {bytes} bytes, {} folders in {:?}; slow way {slow_way}, unreadable {errors}, left {}", read.len(), started.elapsed(), queue.len());
    slowest.sort();
    println!("median {:?}, slowest {:?}", slowest[slowest.len() / 2], slowest.iter().rev().take(8).collect::<Vec<_>>());
    // Deleting goes through the driver, so it has to know objects it never listed itself.
    let unseen: Vec<_> = read.iter().rev().filter_map(|(_, f)| f.first()).take(20).collect();
    println!("known to the driver: {} of {}", unseen.iter().filter(|o| d.exists(&o.id)).count(), unseen.len());
    let slow = wpd::open_wpd(&id, Access::Read).unwrap();
    let (started, mut compared, mut differ) = (Instant::now(), 0, 0);
    let step = (read.len() / 997).max(1);
    for (folder, mut fast) in read.into_iter().step_by(step) {
        if started.elapsed().as_secs() > 25 {
            break;
        }
        let Ok((mut own, _)) = slow.one_by_one(&folder, &never) else { continue };
        fast.sort_by(|a, b| a.id.cmp(&b.id));
        own.sort_by(|a, b| a.id.cmp(&b.id));
        compared += own.len();
        if fast != own {
            differ += 1;
            println!("differs ({} and {} items): {:?}", fast.len(), own.len(), fast.iter().zip(&own).find(|(a, b)| a != b).filter(|_| differ <= 3));
        }
    }
    println!("compared {compared} items, folders that differ: {differ}");
}
