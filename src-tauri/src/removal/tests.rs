//! Removal against real temporary folders and a real scan database. Only the permanent
//! remover is used here, so the tests never touch the user's Recycle Bin.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::*;
use crate::db::SortKey;
use crate::scan::{self, RunOptions};

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    let db = dir.path().join("test.sqlite");
    db::init(&db).unwrap();
    Env { root, db, _dir: dir }
}

fn write(path: &Path, len: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![7u8; len]).unwrap();
}

/// root/a.txt (100), root/sub/b.mp4 (1 000), root/sub/deep/c.bin (5 000), root/empty/
fn scanned() -> (Env, ScanSummary) {
    let env = env();
    write(&env.root.join("a.txt"), 100);
    write(&env.root.join("sub").join("b.mp4"), 1_000);
    write(&env.root.join("sub").join("deep").join("c.bin"), 5_000);
    fs::create_dir(env.root.join("empty")).unwrap();
    scan_env(env)
}

fn scan_env(env: Env) -> (Env, ScanSummary) {
    let root = scan::normalize_root(env.root.to_str().unwrap()).unwrap();
    let prepared = scan::prepare(&env.db, root, false).unwrap();
    let opts = RunOptions { threads: 2, batch_size: 3, progress_interval: Duration::from_millis(5) };
    let summary = scan::run(&env.db, prepared, Arc::new(AtomicBool::new(false)), opts, |_| {}).unwrap();
    assert_eq!(summary.status, ScanStatus::Completed);
    (env, summary)
}

fn child(conn: &Connection, parent: i64, name: &str) -> Option<EntryDto> {
    db::children_page(conn, parent, SortKey::Name, false, 0, 10_000).unwrap().items.into_iter().find(|e| e.name == name)
}

fn rated(level: SafetyLevel) -> impl Fn(&str, EntryKind, u32) -> Safety {
    move |_, _, _| Safety { level, rule: "test", reason: "Test rating." }
}

/// Every folder's size, counts and per-type bytes equal the sum over its children, and the
/// scan's totals equal its root's.
fn assert_consistent(conn: &Connection, scan: &ScanSummary) {
    let dirs: Vec<i64> = conn
        .prepare("SELECT id FROM entries WHERE scan_id = ?1 AND kind = 1")
        .unwrap()
        .query_map(params![scan.id], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for id in dirs {
        let d = db::get_entry(conn, id).unwrap();
        let kids = db::children_page(conn, id, SortKey::Name, false, 0, 10_000).unwrap().items;
        assert_eq!(d.size, kids.iter().map(|k| k.size).sum::<u64>(), "size of {}", d.name);
        assert_eq!(d.linked_bytes, kids.iter().map(|k| k.linked_bytes).sum::<u64>(), "linked bytes of {}", d.name);
        assert_eq!(d.child_count, kids.len() as u64, "child count of {}", d.name);
        let files: u64 = kids.iter().map(|k| if k.kind == EntryKind::File { 1 } else { k.file_count }).sum();
        assert_eq!(d.file_count, files, "file count of {}", d.name);
        let dirs: u64 = kids.iter().filter(|k| k.kind == EntryKind::Directory).map(|k| 1 + k.dir_count).sum();
        assert_eq!(d.dir_count, dirs, "folder count of {}", d.name);
        let mut cats = [0u64; CAT_SLOTS];
        for k in &kids {
            match k.kind {
                EntryKind::Directory => cats.iter_mut().zip(k.category_bytes).for_each(|(c, b)| *c += b),
                _ => {
                    if let Some(s) = k.category.bytes_slot() {
                        cats[s] += k.size;
                    }
                }
            }
        }
        assert_eq!(d.category_bytes, cats, "per-type bytes of {}", d.name);
    }
    let root = db::get_entry(conn, scan.root_entry_id.unwrap()).unwrap();
    let s = db::get_scan(conn, scan.id).unwrap();
    assert_eq!((s.total_size, s.file_count, s.dir_count), (root.size, root.file_count, root.dir_count));
}

fn log_rows(conn: &Connection) -> Vec<LogEntry> {
    recent_log(conn, 100).unwrap()
}

#[test]
fn removing_a_file_shrinks_every_ancestor() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let root = scan.root_entry_id.unwrap();
    let sub = child(&conn, root, "sub").unwrap();
    let mp4 = child(&conn, sub.id, "b.mp4").unwrap();

    let report = execute(&mut conn, &[mp4.id], false, &rated(SafetyLevel::Safe), &Disk, &Permanent).unwrap();
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.results[0].outcome, Outcome::Removed, "{:?}", report.results[0].message);
    assert_eq!(report.bytes_freed, 1_000);
    assert!(!env.root.join("sub").join("b.mp4").exists());

    assert!(child(&conn, sub.id, "b.mp4").is_none());
    let sub = db::get_entry(&conn, sub.id).unwrap();
    assert_eq!((sub.size, sub.file_count, sub.child_count), (5_000, 1, 1));
    assert_eq!(sub.category_bytes[0], 0, "video bytes gone");
    assert_eq!(db::get_entry(&conn, root).unwrap().size, 5_100);
    assert_consistent(&conn, &scan);

    let log = log_rows(&conn);
    assert_eq!(log.len(), 1);
    assert_eq!((log[0].outcome.as_str(), log[0].mode.as_str(), log[0].bytes), ("removed", "permanent", 1_000));
}

#[test]
fn removing_a_folder_drops_its_whole_subtree() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let root = scan.root_entry_id.unwrap();
    let sub = child(&conn, root, "sub").unwrap();
    let deep = child(&conn, sub.id, "deep").unwrap();

    let report = execute(&mut conn, &[sub.id], false, &rated(SafetyLevel::Safe), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Removed, "{:?}", report.results[0].message);
    assert_eq!(report.bytes_freed, 6_000);
    assert!(!env.root.join("sub").exists());
    assert!(env.root.join("a.txt").exists());

    for id in [sub.id, deep.id] {
        assert!(db::get_entry(&conn, id).is_err(), "row {id} should be gone");
    }
    let root_e = db::get_entry(&conn, root).unwrap();
    assert_eq!((root_e.size, root_e.file_count, root_e.dir_count, root_e.child_count), (100, 1, 1, 2));
    assert_consistent(&conn, &scan);
}

#[test]
fn a_file_changed_since_the_scan_is_left_alone() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let a = child(&conn, scan.root_entry_id.unwrap(), "a.txt").unwrap();
    write(&env.root.join("a.txt"), 150);

    let plan = plan(&conn, &[a.id], &rated(SafetyLevel::Safe), &Disk).unwrap();
    assert_eq!(plan.items[0].verdict, Verdict::Blocked);
    assert_eq!(plan.items[0].reason.as_deref(), Some(CHANGED));

    let report = execute(&mut conn, &[a.id], false, &rated(SafetyLevel::Safe), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Skipped);
    assert_eq!(fs::metadata(env.root.join("a.txt")).unwrap().len(), 150);
    assert_consistent(&conn, &scan);
}

#[test]
fn a_folder_with_new_contents_is_left_alone() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let sub = child(&conn, scan.root_entry_id.unwrap(), "sub").unwrap();
    write(&env.root.join("sub").join("deep").join("new.txt"), 10);

    // The quick plan cannot see inside; the walk just before removal does.
    assert_eq!(plan(&conn, &[sub.id], &rated(SafetyLevel::Safe), &Disk).unwrap().items[0].verdict, Verdict::Ready);
    let report = execute(&mut conn, &[sub.id], false, &rated(SafetyLevel::Safe), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Skipped);
    assert_eq!(report.results[0].message.as_deref(), Some(CHANGED));
    assert!(env.root.join("sub").join("b.mp4").exists());
    assert_consistent(&conn, &scan);
}

#[test]
fn protected_items_are_never_removed() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let a = child(&conn, scan.root_entry_id.unwrap(), "a.txt").unwrap();

    let plan = plan(&conn, &[a.id], &rated(SafetyLevel::Protected), &Disk).unwrap();
    assert_eq!(plan.items[0].verdict, Verdict::Blocked);
    assert_eq!(plan.bytes, 0);
    let report = execute(&mut conn, &[a.id], true, &rated(SafetyLevel::Protected), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Skipped);
    assert!(env.root.join("a.txt").exists());
}

#[test]
fn review_items_need_confirmation() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let a = child(&conn, scan.root_entry_id.unwrap(), "a.txt").unwrap();

    assert_eq!(plan(&conn, &[a.id], &rated(SafetyLevel::Review), &Disk).unwrap().items[0].verdict, Verdict::Review);
    let report = execute(&mut conn, &[a.id], false, &rated(SafetyLevel::Review), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Skipped);
    assert!(env.root.join("a.txt").exists());

    let report = execute(&mut conn, &[a.id], true, &rated(SafetyLevel::Review), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Removed);
    assert!(!env.root.join("a.txt").exists());
    assert_consistent(&conn, &scan);
}

#[test]
fn the_scanned_folder_itself_is_blocked() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let root = scan.root_entry_id.unwrap();
    assert_eq!(plan(&conn, &[root], &rated(SafetyLevel::Safe), &Disk).unwrap().items[0].verdict, Verdict::Blocked);
    let report = execute(&mut conn, &[root], true, &rated(SafetyLevel::Safe), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Skipped);
    assert!(env.root.join("a.txt").exists());
}

#[test]
fn items_inside_a_selected_folder_go_with_it() {
    let (env, scan) = scanned();
    let conn = db::open(&env.db).unwrap();
    let sub = child(&conn, scan.root_entry_id.unwrap(), "sub").unwrap();
    let deep = child(&conn, sub.id, "deep").unwrap();
    let plan = plan(&conn, &[deep.id, sub.id, sub.id], &rated(SafetyLevel::Safe), &Disk).unwrap();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].entry_id, sub.id);
    assert_eq!(plan.bytes, 6_000);
}

#[test]
fn something_already_gone_is_cleared_from_the_scan() {
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let a = child(&conn, scan.root_entry_id.unwrap(), "a.txt").unwrap();
    fs::remove_file(env.root.join("a.txt")).unwrap();

    assert_eq!(plan(&conn, &[a.id], &rated(SafetyLevel::Safe), &Disk).unwrap().items[0].verdict, Verdict::Gone);
    let report = execute(&mut conn, &[a.id], false, &rated(SafetyLevel::Safe), &Disk, &Permanent).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Removed);
    assert_eq!(report.bytes_freed, 0, "nothing was freed by Sift");
    assert!(db::get_entry(&conn, a.id).is_err());
    assert_consistent(&conn, &scan);
}

#[test]
fn a_remover_that_fails_leaves_the_scan_untouched() {
    struct Refuses;
    impl Remover for Refuses {
        fn mode(&self) -> RemovalMode {
            RemovalMode::Recycle
        }
        fn remove(&self, _: &Path, _: bool) -> Result<(), String> {
            Err("Access is denied.".into())
        }
    }
    let (env, scan) = scanned();
    let mut conn = db::open(&env.db).unwrap();
    let sub = child(&conn, scan.root_entry_id.unwrap(), "sub").unwrap();
    let report = execute(&mut conn, &[sub.id], false, &rated(SafetyLevel::Safe), &Disk, &Refuses).unwrap();
    assert_eq!(report.results[0].outcome, Outcome::Failed);
    assert_eq!(report.results[0].message.as_deref(), Some("Access is denied."));
    assert_eq!(db::get_entry(&conn, sub.id).unwrap().size, 6_000);
    assert_eq!(log_rows(&conn)[0].outcome, "failed");
    assert_consistent(&conn, &scan);
}

/// Exercises the real Windows shell path, so it is opt-in: it leaves one small text file
/// in this PC's Recycle Bin. Run with `cargo test --lib recycle_bin -- --ignored`.
#[cfg(windows)]
#[test]
#[ignore = "moves a small test file to this PC's Recycle Bin"]
fn recycle_bin_moves_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sift-recycle-test.txt");
    fs::write(&file, b"Sift removal test. Safe to delete.").unwrap();
    let target = file.clone();
    let result = with_sta(move || RecycleBin { owner: 0 }.remove(&target, false)).unwrap();
    assert_eq!(result, Ok(()));
    assert!(!file.exists());
}

/// one/a.mp4 (1 000), also named one/a2.mp4, two/b.bin and three/c.bin; one/own.txt (10).
/// `None` if the temporary folder isn't on NTFS, where Sift can't tell.
#[cfg(windows)]
fn linked() -> Option<(Env, ScanSummary)> {
    let env = env();
    let a = env.root.join("one").join("a.mp4");
    write(&a, 1_000);
    write(&env.root.join("one").join("own.txt"), 10);
    fs::hard_link(&a, env.root.join("one").join("a2.mp4")).unwrap();
    for (dir, name) in [("two", "b.bin"), ("three", "c.bin")] {
        fs::create_dir(env.root.join(dir)).unwrap();
        fs::hard_link(&a, env.root.join(dir).join(name)).unwrap();
    }
    if !scan::listing::has_file_ids(&env.root) {
        return None;
    }
    Some(scan_env(env))
}

/// Whatever the order, only the item that takes the last name frees the file, the plan says
/// the same as the result, and the scan stays consistent after every step.
#[cfg(windows)]
#[test]
fn a_hard_linked_file_is_freed_with_its_last_name() {
    for order in [["one", "two", "three"], ["three", "two", "one"], ["two", "one", "three"]] {
        for together in [true, false] {
            let Some((env, scan)) = linked() else { return };
            let mut conn = db::open(&env.db).unwrap();
            let root = scan.root_entry_id.unwrap();
            assert_eq!(scan.total_size, 1_010);
            assert_consistent(&conn, &scan);
            let ids: Vec<i64> = order.iter().map(|n| child(&conn, root, n).unwrap().id).collect();
            let expected: Vec<u64> = order
                .iter()
                .enumerate()
                .map(|(i, n)| if i == 2 { 1_000 } else { 0 } + if *n == "one" { 10 } else { 0 })
                .collect();

            let safe = rated(SafetyLevel::Safe);
            let mut freed = Vec::new();
            for step in if together { vec![ids.clone()] } else { ids.iter().map(|i| vec![*i]).collect() } {
                let plan = plan(&conn, &step, &safe, &Disk).unwrap();
                let report = execute(&mut conn, &step, false, &safe, &Disk, &Permanent).unwrap();
                assert!(report.results.iter().all(|r| r.outcome == Outcome::Removed), "{:?}", report.results);
                let got: Vec<u64> = report.results.iter().map(|r| r.bytes_freed).collect();
                assert_eq!(plan.items.iter().map(|i| i.size).collect::<Vec<_>>(), got, "plan and result");
                assert_eq!((plan.bytes, report.bytes_freed), (got.iter().sum(), got.iter().sum()));
                freed.extend(got);
                assert_consistent(&conn, &scan);
            }
            assert_eq!(freed, expected, "{order:?}, together: {together}");
            assert_eq!(db::get_scan(&conn, scan.id).unwrap().total_size, 0);
        }
    }
}

#[cfg(windows)]
#[test]
fn removing_the_counted_name_moves_the_size_to_another() {
    let Some((env, scan)) = linked() else { return };
    let mut conn = db::open(&env.db).unwrap();
    let root = scan.root_entry_id.unwrap();
    let one = child(&conn, root, "one").unwrap();
    let counted = child(&conn, one.id, "a.mp4").unwrap();
    assert_eq!(counted.size, 1_000);
    let safe = rated(SafetyLevel::Safe);

    let p = plan(&conn, &[counted.id], &safe, &Disk).unwrap();
    assert_eq!((p.bytes, p.items[0].size, p.items[0].kept_bytes), (0, 0, 1_000));
    let r = execute(&mut conn, &[counted.id], false, &safe, &Disk, &Permanent).unwrap();
    assert_eq!((r.results[0].outcome, r.bytes_freed), (Outcome::Removed, 0));
    assert!(r.results[0].message.is_some());
    assert_consistent(&conn, &scan);
    assert_eq!(db::get_scan(&conn, scan.id).unwrap().total_size, 1_010, "nothing was freed");

    // The name that took over can be removed too: it isn't mistaken for a changed file.
    let heir: i64 = conn.query_row("SELECT id FROM entries WHERE link_group IS NOT NULL AND linked_bytes = 0", [], |r| r.get(0)).unwrap();
    let r = execute(&mut conn, &[heir], false, &safe, &Disk, &Permanent).unwrap();
    assert_eq!((r.results[0].outcome, r.bytes_freed), (Outcome::Removed, 0));
    assert_consistent(&conn, &scan);
}
