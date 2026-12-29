//! Integration-style tests for traversal, folder-size aggregation and persistence.
//! They run against real temporary directories and a real SQLite file.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::*;
use crate::db::{self, KindFilter, SortKey};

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
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(path, vec![0u8; len]).unwrap();
}

fn scan_with(env: &Env, cancel: bool, threads: usize) -> ScanSummary {
    let root = normalize_root(env.root.to_str().unwrap()).unwrap();
    let prepared = prepare(&env.db, root, false).unwrap();
    let opts = RunOptions { threads, batch_size: 3, progress_interval: Duration::from_millis(5) };
    run(&env.db, prepared, Arc::new(AtomicBool::new(cancel)), opts, |_| {}).unwrap()
}

fn scan(env: &Env) -> ScanSummary {
    scan_with(env, false, 4)
}

fn child(conn: &rusqlite::Connection, parent: i64, name: &str) -> EntryDto {
    db::children_page(conn, parent, SortKey::Name, false, 0, 10_000)
        .unwrap()
        .items
        .into_iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("no child named {name}"))
}

#[test]
fn folder_sizes_equal_sum_of_descendants() {
    let env = env();
    write(&env.root.join("a.txt"), 100);
    write(&env.root.join("sub").join("b.bin"), 1_000);
    write(&env.root.join("sub").join("deep").join("c.bin"), 5_000);
    write(&env.root.join("sub").join("deep").join("d.MP4"), 7);
    fs::create_dir(env.root.join("empty")).unwrap();

    let summary = scan(&env);
    assert_eq!(summary.status, ScanStatus::Completed);
    assert_eq!(summary.total_size, 6_107);
    assert_eq!(summary.file_count, 4);
    assert_eq!(summary.dir_count, 3);
    assert_eq!(summary.error_count, 0);

    let conn = db::open(&env.db).unwrap();
    let root_id = summary.root_entry_id.unwrap();
    let root = db::get_entry(&conn, root_id).unwrap();
    assert_eq!(root.size, 6_107);
    assert_eq!(root.child_count, 3);

    let sub = child(&conn, root_id, "sub");
    assert_eq!(sub.kind, EntryKind::Directory);
    assert_eq!(sub.size, 6_007);
    assert_eq!(sub.file_count, 3);
    assert_eq!(sub.dir_count, 1);
    assert_eq!(sub.child_count, 2);
    assert_eq!(sub.scan_state, ScanState::Scanned);

    let deep = child(&conn, sub.id, "deep");
    assert_eq!(deep.size, 5_007);
    // Per-category bytes (video, audio, image, document, archive, executable, code, data,
    // system): the 7-byte .MP4 is video, .bin files are data, a.txt is a document.
    assert_eq!(deep.category_bytes, [7, 0, 0, 0, 0, 0, 0, 5_000, 0]);
    assert_eq!(sub.category_bytes, [7, 0, 0, 0, 0, 0, 0, 6_000, 0]);
    assert_eq!(root.category_bytes, [7, 0, 0, 100, 0, 0, 0, 6_000, 0]);
    let mp4 = child(&conn, deep.id, "d.MP4");
    assert_eq!(mp4.extension.as_deref(), Some("mp4"));
    assert_eq!(mp4.category, crate::categories::Category::Video);

    assert_eq!(child(&conn, root_id, "empty").size, 0);

    // Every directory's size equals the sum of its direct children.
    let mut stmt = conn
        .prepare(
            "SELECT p.id, p.size, COALESCE((SELECT SUM(c.size) FROM entries c WHERE c.parent_id = p.id), 0)
             FROM entries p WHERE p.kind = 1 AND p.scan_id = ?1",
        )
        .unwrap();
    let rows: Vec<(i64, i64, i64)> = stmt
        .query_map([summary.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows.len(), 4);
    for (id, size, sum) in rows {
        assert_eq!(size, sum, "directory {id} size mismatch");
    }
}

#[test]
fn single_thread_and_many_threads_agree() {
    let env = env();
    for i in 0..20 {
        for j in 0..5 {
            write(&env.root.join(format!("d{i}")).join(format!("s{j}")).join("f.dat"), i * 10 + j);
        }
    }
    let a = scan_with(&env, false, 1);
    let b = scan_with(&env, false, 8);
    assert_eq!(a.total_size, b.total_size);
    assert_eq!(a.file_count, 100);
    assert_eq!(b.file_count, 100);
    assert_eq!(a.dir_count, b.dir_count);
}

#[test]
fn tree_query_preserves_total_area() {
    let env = env();
    for i in 0..30 {
        write(&env.root.join(format!("f{i:02}.bin")), (i + 1) * 100);
    }
    write(&env.root.join("dir").join("x.bin"), 50_000);
    let summary = scan(&env);
    let conn = db::open(&env.db).unwrap();
    let tree = db::tree(&conn, summary.root_entry_id.unwrap(), 2, 10, 5).unwrap();
    assert_eq!(tree.children.len(), 10);
    let shown: u64 = tree.children.iter().map(|c| c.entry.size).sum();
    let others = tree.others.as_ref().unwrap();
    assert_eq!(shown + others.size, tree.entry.size);
    assert_eq!(others.count, 31 - 10);
    // Largest first.
    assert_eq!(tree.children[0].entry.name, "dir");
}

#[test]
fn search_finds_entries_with_paths() {
    let env = env();
    write(&env.root.join("photos").join("holiday_2024.JPG"), 300);
    write(&env.root.join("docs").join("holiday plan.pdf"), 200);
    write(&env.root.join("100%_real.txt"), 10);
    let summary = scan(&env);
    let conn = db::open(&env.db).unwrap();

    let r = db::search(&conn, summary.id, "HOLIDAY", KindFilter::All, None, 50).unwrap();
    assert_eq!(r.hits.len(), 2);
    assert_eq!(r.hits[0].entry.name, "holiday_2024.JPG");
    assert!(r.hits[0].path.ends_with(r"root\photos\holiday_2024.JPG"));

    let r = db::search(&conn, summary.id, "holiday", KindFilter::All, Some(crate::categories::Category::Image), 50).unwrap();
    assert_eq!(r.hits.len(), 1);

    // LIKE wildcards in user input are treated literally.
    let r = db::search(&conn, summary.id, "%_", KindFilter::All, None, 50).unwrap();
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].entry.name, "100%_real.txt");

    let r = db::search(&conn, summary.id, "o", KindFilter::Folders, None, 50).unwrap();
    assert!(r.hits.iter().all(|h| h.entry.kind == EntryKind::Directory));
    assert_eq!(r.hits.len(), 3); // root, photos, docs
}

fn mklink_junction(link: &Path, target: &Path) -> bool {
    Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
#[test]
fn junctions_are_recorded_but_not_followed() {
    let env = env();
    write(&env.root.join("target").join("x.bin"), 4_096);
    assert!(mklink_junction(&env.root.join("link"), &env.root.join("target")));
    // A junction pointing back at the root would loop forever if followed.
    assert!(mklink_junction(&env.root.join("target").join("loop"), &env.root));

    let summary = scan(&env);
    assert_eq!(summary.status, ScanStatus::Completed);
    assert_eq!(summary.total_size, 4_096, "junction targets must not be counted twice");
    assert_eq!(summary.file_count, 1);

    let conn = db::open(&env.db).unwrap();
    let root_id = summary.root_entry_id.unwrap();
    let link = child(&conn, root_id, "link");
    assert_eq!(link.kind, EntryKind::Link);
    assert_eq!(link.scan_state, ScanState::NotFollowed);
    assert_eq!(link.size, 0);
    let target = child(&conn, root_id, "target");
    assert_eq!(child(&conn, target.id, "loop").kind, EntryKind::Link);
}

#[cfg(windows)]
#[test]
fn inaccessible_directories_are_reported_not_fatal() {
    let env = env();
    write(&env.root.join("ok").join("a.bin"), 10);
    let locked = env.root.join("locked");
    write(&locked.join("secret.bin"), 99);
    // Deny "list folder" to Everyone (S-1-1-0) on the directory itself.
    let denied = Command::new("icacls").arg(&locked).args(["/deny", "*S-1-1-0:(RD)"]).output().unwrap();
    assert!(denied.status.success(), "icacls failed: {}", String::from_utf8_lossy(&denied.stderr));

    let summary = scan(&env);
    // Restore access before asserting so the temp dir can be cleaned up.
    let _ = Command::new("icacls").arg(&locked).args(["/remove:d", "*S-1-1-0"]).output();

    assert_eq!(summary.status, ScanStatus::Completed);
    assert!(summary.error_count >= 1);
    assert_eq!(summary.total_size, 10);
    let conn = db::open(&env.db).unwrap();
    let locked_entry = child(&conn, summary.root_entry_id.unwrap(), "locked");
    assert_eq!(locked_entry.access, AccessStatus::Denied);
}

#[test]
fn cancelled_scan_is_marked_and_partial() {
    let env = env();
    for i in 0..10 {
        write(&env.root.join(format!("d{i}")).join("f.bin"), 10);
    }
    let summary = scan_with(&env, true, 2);
    assert_eq!(summary.status, ScanStatus::Cancelled);
    let conn = db::open(&env.db).unwrap();
    let root = db::get_entry(&conn, summary.root_entry_id.unwrap()).unwrap();
    // Cancelled before any directory was processed: root exists but was not scanned.
    assert_eq!(root.scan_state, ScanState::NotScanned);
    assert_eq!(summary.total_size, 0);
}

#[test]
fn completed_rescan_prunes_previous_scan() {
    let env = env();
    write(&env.root.join("a.bin"), 10);
    let first = scan(&env);
    write(&env.root.join("b.bin"), 20);
    let second = scan(&env);
    assert_eq!(second.total_size, 30);

    let conn = db::open(&env.db).unwrap();
    let scans = db::list_scans(&conn).unwrap();
    assert_eq!(scans.len(), 1);
    assert_eq!(scans[0].id, second.id);
    let leftover: i64 =
        conn.query_row("SELECT COUNT(*) FROM entries WHERE scan_id = ?1", [first.id], |r| r.get(0)).unwrap();
    assert_eq!(leftover, 0);
}

#[test]
fn scanning_does_not_modify_files() {
    let env = env();
    let f = env.root.join("keep.bin");
    write(&f, 1234);
    let before = fs::metadata(&f).unwrap().modified().unwrap();
    scan(&env);
    let md = fs::metadata(&f).unwrap();
    assert_eq!(md.len(), 1234);
    assert_eq!(md.modified().unwrap(), before);
}

#[test]
fn ancestors_rebuild_full_path() {
    let env = env();
    write(&env.root.join("a").join("b").join("c.txt"), 1);
    let summary = scan(&env);
    let conn = db::open(&env.db).unwrap();
    let a = child(&conn, summary.root_entry_id.unwrap(), "a");
    let b = child(&conn, a.id, "b");
    let c = child(&conn, b.id, "c.txt");
    let crumbs = db::ancestors(&conn, c.id).unwrap();
    assert_eq!(crumbs.len(), 4);
    let path = db::path_from_crumbs(&crumbs);
    assert_eq!(fs::canonicalize(path).unwrap(), fs::canonicalize(env.root.join("a/b/c.txt")).unwrap());
}

#[test]
fn normalize_root_rejects_bad_input() {
    assert!(normalize_root("").is_err());
    assert!(normalize_root("relative\\path").is_err());
    assert!(normalize_root("Z:\\definitely\\not\\here\\sift").is_err());
    let env = env();
    let file = env.root.join("f.txt");
    write(&file, 1);
    assert!(normalize_root(file.to_str().unwrap()).is_err());
    let ok = normalize_root(env.root.to_str().unwrap()).unwrap();
    assert!(!ok.to_string_lossy().starts_with(r"\\?\"));
}

#[test]
fn verbatim_prefix_is_stripped() {
    assert_eq!(strip_verbatim(Path::new(r"\\?\C:\Users")), PathBuf::from(r"C:\Users"));
    assert_eq!(strip_verbatim(Path::new(r"\\?\UNC\srv\share")), PathBuf::from(r"\\srv\share"));
}

/// Manual smoke test against a real path:
/// `SIFT_SCAN_PATH=C:\some\dir cargo test --release real_path_smoke -- --ignored --nocapture`
#[test]
#[ignore]
fn real_path_smoke() {
    let Ok(path) = std::env::var("SIFT_SCAN_PATH") else {
        eprintln!("SIFT_SCAN_PATH not set; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("smoke.sqlite");
    db::init(&db_path).unwrap();
    let root = normalize_root(&path).unwrap();
    let prepared = prepare(&db_path, root, crate::platform::is_elevated()).unwrap();
    let started = std::time::Instant::now();
    let updates = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let u = updates.clone();
    let summary = run(&db_path, prepared, Arc::new(AtomicBool::new(false)), RunOptions::default(), move |_| {
        u.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    })
    .unwrap();
    let elapsed = started.elapsed();
    let conn = db::open(&db_path).unwrap();
    let t0 = std::time::Instant::now();
    let tree = db::tree(&conn, summary.root_entry_id.unwrap(), 2, 250, 40).unwrap();
    let tree_ms = t0.elapsed().as_millis();
    let t1 = std::time::Instant::now();
    let hits = db::search(&conn, summary.id, "log", KindFilter::All, None, 200).unwrap();
    let search_ms = t1.elapsed().as_millis();
    let db_mb = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0) / (1024 * 1024);
    eprintln!(
        "status={:?} files={} dirs={} bytes={} errors={} elapsed={:.1}s progress_events={} db≈{}MB tree_query={}ms (children={}) search_query={}ms (hits={})",
        summary.status,
        summary.file_count,
        summary.dir_count,
        summary.total_size,
        summary.error_count,
        elapsed.as_secs_f64(),
        updates.load(std::sync::atomic::Ordering::Relaxed),
        db_mb,
        tree_ms,
        tree.children.len(),
        search_ms,
        hits.hits.len()
    );
    assert_eq!(summary.status, ScanStatus::Completed);
    let shown: u64 = tree.children.iter().map(|c| c.entry.size).sum::<u64>() + tree.others.map(|o| o.size).unwrap_or(0);
    assert_eq!(shown, tree.entry.size);
}

/// Opt-in real-world check: `SIFT_SCAN_PATH=D:\some\dir cargo test real_directory -- --ignored --nocapture`.
/// Verifies the size invariant on real data and reports throughput. Read-only.
#[test]
#[ignore]
fn real_directory_scan() {
    let Ok(path) = std::env::var("SIFT_SCAN_PATH") else {
        eprintln!("SIFT_SCAN_PATH not set; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("real.sqlite");
    db::init(&db_path).unwrap();
    let root = normalize_root(&path).unwrap();
    let prepared = prepare(&db_path, root, false).unwrap();
    let started = std::time::Instant::now();
    let summary = run(&db_path, prepared, Arc::new(AtomicBool::new(false)), RunOptions::default(), |_| {}).unwrap();
    let elapsed = started.elapsed();
    eprintln!(
        "scanned {} in {:.2?}: {} files, {} folders, {} bytes, {} unreadable ({:.0} entries/s)",
        summary.root_path,
        elapsed,
        summary.file_count,
        summary.dir_count,
        summary.total_size,
        summary.error_count,
        (summary.file_count + summary.dir_count) as f64 / elapsed.as_secs_f64()
    );
    let conn = db::open(&db_path).unwrap();
    let mismatches: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM entries p WHERE p.kind = 1 AND p.scan_id = ?1 AND p.size !=
               COALESCE((SELECT SUM(c.size) FROM entries c WHERE c.parent_id = p.id), 0)",
            [summary.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mismatches, 0, "folder sizes must equal the sum of their children");
}

/// root/app/tool.exe, root/Windows/WinSxS/x/tool.exe and root/z/deep/copy.exe are one file.
#[cfg(windows)]
#[test]
fn hard_linked_files_count_once_at_a_predictable_name() {
    let env = env();
    let store = env.root.join("Windows").join("WinSxS");
    let deep = env.root.join("z").join("deep");
    for d in [store.join("x"), deep.clone(), env.root.join("app")] {
        fs::create_dir_all(d).unwrap();
    }
    // Written in the store first, as Windows does; the name in `app` must still be the one
    // that counts. `own.dll` is only in the store.
    write(&store.join("x").join("tool.exe"), 1_000);
    write(&store.join("x").join("own.dll"), 50);
    write(&deep.join("same-size.exe"), 1_000);
    fs::hard_link(store.join("x").join("tool.exe"), env.root.join("app").join("tool.exe")).unwrap();
    fs::hard_link(store.join("x").join("tool.exe"), deep.join("copy.bin")).unwrap();
    if !listing::has_file_ids(&env.root) {
        return; // The temporary folder isn't on NTFS.
    }

    for threads in [1, 8, 8, 8] {
        let s = scan_with(&env, false, threads);
        assert_eq!((s.total_size, s.file_count), (2_050, 5));
        let conn = db::open(&env.db).unwrap();
        let root_id = s.root_entry_id.unwrap();
        let root = db::get_entry(&conn, root_id).unwrap();
        assert_eq!((root.size, root.linked_bytes), (2_050, 2_000));
        // Executables: tool.exe and same-size.exe, and own.dll. copy.bin (data) adds nothing.
        assert_eq!(root.category_bytes, [0, 0, 0, 0, 0, 2_050, 0, 0, 0]);

        let app = child(&conn, root_id, "app");
        let counted = child(&conn, app.id, "tool.exe");
        assert_eq!((app.size, app.linked_bytes, counted.size, counted.linked_bytes), (1_000, 0, 1_000, 0));
        assert_eq!(counted.link_group, Some(counted.id));

        let windows = child(&conn, root_id, "Windows");
        assert_eq!((windows.size, windows.linked_bytes), (50, 1_000));
        let z = child(&conn, root_id, "z");
        assert_eq!((z.size, z.linked_bytes), (1_000, 1_000));
        let deep = child(&conn, z.id, "deep");
        let extra = child(&conn, deep.id, "copy.bin");
        assert_eq!((extra.size, extra.linked_bytes, extra.link_group), (0, 1_000, Some(counted.id)));
        assert_eq!(child(&conn, deep.id, "same-size.exe").link_group, None, "same size, different file");

        let names = db::other_names(&conn, &extra, 20).unwrap();
        assert_eq!(names.len(), 2);
        assert!(names[0].path.ends_with(r"app\tool.exe"), "{}", names[0].path);
        assert!(db::other_names(&conn, &root, 20).unwrap().is_empty());
    }
}

#[test]
fn a_database_from_before_hard_links_is_upgraded_in_place() {
    let env = env();
    write(&env.root.join("a.txt"), 100);
    let s = scan(&env);
    let conn = db::open(&env.db).unwrap();
    conn.execute_batch(
        "DROP INDEX idx_entries_link_group;
         ALTER TABLE entries DROP COLUMN link_group;
         ALTER TABLE entries DROP COLUMN linked_bytes;",
    )
    .unwrap();
    drop(conn);
    db::init(&env.db).unwrap();
    db::init(&env.db).unwrap();
    let conn = db::open(&env.db).unwrap();
    let root = db::get_entry(&conn, s.root_entry_id.unwrap()).unwrap();
    assert_eq!((root.size, root.linked_bytes, root.link_group), (100, 0, None));
    assert_eq!(scan(&env).total_size, 100);
}
