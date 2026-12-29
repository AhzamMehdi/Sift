//! Safe removal: the only code in Sift that changes the user's files.
//!
//! The UI sends entry ids and nothing else; every request is planned again here from the
//! scan database. An item is removed only when all of these hold:
//! - it is not rated Protected, and a Review item has been explicitly confirmed;
//! - it is not a link or junction, not the scanned folder itself, and the scan read all
//!   of it;
//! - it is unchanged since the scan. A file must have the same size and modified time. A
//!   folder is walked again just before removal (links inside are never followed) and must
//!   hold the same bytes, files and folders, with nothing created or modified after the
//!   scan finished.
//!
//! Removal goes to the Recycle Bin unless permanent deletion is asked for. Afterwards the
//! scan is updated in place: the removed rows go and every ancestor shrinks (size, counts
//! and per-type bytes). Every outcome is written to the removal log.
//!
//! Removing one name of a hard-linked file frees nothing while another name remains, so the
//! sizes reported here leave such files out, and the scan counts them at a remaining name.
//! Names outside the scanned folder aren't known.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::categories::Category;
use crate::db::{self, CAT_COLUMNS, CAT_SLOTS};
use crate::error::{AppError, AppResult};
use crate::model::*;
use crate::safety::{Safety, SafetyLevel};
use crate::scan::walker::timestamps;

/// Most entries one request may name.
pub const MAX_ITEMS: usize = 10_000;

const CHANGED: &str = "Changed since the scan. Rescan, then try again.";
const UNREADABLE: &str = "Sift could not read everything inside it, so it can't check what would be removed.";

/// Path rules used to rate an entry; `safety::classify` in the app, a stub in tests.
pub type Classifier = dyn Fn(&str, EntryKind, u32) -> Safety;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemovalMode {
    Recycle,
    Permanent,
}

impl RemovalMode {
    fn as_str(self) -> &'static str {
        match self {
            RemovalMode::Recycle => "recycle",
            RemovalMode::Permanent => "permanent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// Will be removed.
    Ready,
    /// Will be removed only if the user confirms they have reviewed it.
    Review,
    /// Will not be removed; the item's `reason` says why.
    Blocked,
    /// Already gone from disk; it is only cleared from the scan.
    Gone,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedItem {
    pub entry_id: i64,
    pub name: String,
    pub path: String,
    pub kind: EntryKind,
    /// Bytes its removal frees, after the items before it in the plan.
    pub size: u64,
    /// Bytes in it that stay on disk under another name (hard links).
    pub kept_bytes: u64,
    pub file_count: u64,
    pub safety: Safety,
    pub verdict: Verdict,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovalPlan {
    pub scan_id: i64,
    pub items: Vec<PlannedItem>,
    /// Bytes in Ready and Review items.
    pub bytes: u64,
    /// There is no Recycle Bin here (a phone).
    pub permanent_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Removed,
    /// A folder of which only some contents could be removed.
    Partial,
    Skipped,
    Failed,
}

impl Outcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Outcome::Removed => "removed",
            Outcome::Partial => "partial",
            Outcome::Skipped => "skipped",
            Outcome::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemResult {
    pub entry_id: i64,
    pub name: String,
    pub path: String,
    pub outcome: Outcome,
    pub bytes_freed: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovalReport {
    pub mode: RemovalMode,
    pub results: Vec<ItemResult>,
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub at_ms: i64,
    pub path: String,
    pub kind: EntryKind,
    pub bytes: u64,
    pub mode: String,
    pub outcome: String,
    pub message: Option<String>,
}

/// What is at a path right now.
pub enum Look {
    Gone,
    /// Can't be removed, or can't be checked; says why.
    Blocked(String),
    Found(Seen),
}

pub struct Seen {
    pub is_link: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<i64>,
}

/// Where the items are: a disk, or a phone (`phone.rs`).
pub trait Place {
    fn look(&self, path: &Path) -> Look;
    /// Walk a folder again, now.
    fn walk(&self, path: &Path) -> Walk;
    /// After a removal: it is certain that nothing is left at `path`.
    fn gone(&self, path: &Path) -> bool;
    fn has_recycle_bin(&self) -> bool;
    /// File times come from this PC's clock, so they can be compared with the scan's.
    fn uses_pc_clock(&self) -> bool;
}

/// Anything with a normal path, USB drives included.
pub struct Disk;

impl Place for Disk {
    fn look(&self, path: &Path) -> Look {
        match fs::symlink_metadata(path) {
            Ok(md) => Look::Found(Seen { is_link: is_reparse(&md), is_dir: md.is_dir(), size: md.len(), modified_ms: timestamps(&md).0 }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Look::Gone,
            Err(e) => Look::Blocked(format!("Can't be checked now: {e}")),
        }
    }
    fn walk(&self, path: &Path) -> Walk {
        walk(path)
    }
    fn gone(&self, path: &Path) -> bool {
        fs::symlink_metadata(path).is_err()
    }
    fn has_recycle_bin(&self) -> bool {
        true
    }
    fn uses_pc_clock(&self) -> bool {
        true
    }
}

/// Does the actual removal of one path. The app uses the Recycle Bin or `Permanent`.
pub trait Remover {
    fn mode(&self) -> RemovalMode;
    fn remove(&self, path: &Path, is_dir: bool) -> Result<(), String>;
}

/// Permanent deletion. `remove_dir_all` removes links inside a folder without following them.
pub struct Permanent;

impl Remover for Permanent {
    fn mode(&self) -> RemovalMode {
        RemovalMode::Permanent
    }
    fn remove(&self, path: &Path, is_dir: bool) -> Result<(), String> {
        let r = if is_dir { fs::remove_dir_all(path) } else { fs::remove_file(path) };
        r.map_err(|e| e.to_string())
    }
}

/// Moves items to the Recycle Bin through the Windows shell, as File Explorer does. Call it
/// on a thread with COM initialised as single-threaded (see `with_sta`). If Windows cannot
/// recycle an item (too large, or no Recycle Bin on that drive), it asks before deleting
/// it permanently; declining skips the item.
#[cfg(windows)]
pub struct RecycleBin {
    /// Window that owns any prompt Windows shows.
    pub owner: isize,
}

#[cfg(windows)]
impl Remover for RecycleBin {
    fn mode(&self) -> RemovalMode {
        RemovalMode::Recycle
    }
    fn remove(&self, path: &Path, _is_dir: bool) -> Result<(), String> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
            SHFileOperationW,
        };
        // The shell takes a list of paths ending in an empty string: two NULs.
        let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
        from.extend([0, 0]);
        // SAFETY: SHFILEOPSTRUCTW is plain data; every pointer field is null or points into
        // `from`, which outlives the call.
        let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
        op.hwnd = self.owner as _;
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING) as u16;
        // SAFETY: `op` is fully initialised above.
        let rc = unsafe { SHFileOperationW(&mut op) };
        if op.fAnyOperationsAborted != 0 {
            return Err("Not removed: Windows could not move it to the Recycle Bin, and permanent deletion was declined.".into());
        }
        if rc != 0 {
            return Err(format!("Windows could not move it to the Recycle Bin (shell error {rc:#x})."));
        }
        Ok(())
    }
}

/// Run `f` on a new thread with COM initialised single-threaded, as shell file operations need.
#[cfg(windows)]
pub fn with_sta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> AppResult<T> {
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    std::thread::Builder::new()
        .name("sift-removal".into())
        .spawn(move || {
            // SAFETY: balanced with CoUninitialize below on this same thread.
            let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
            let out = f();
            if hr >= 0 {
                unsafe { CoUninitialize() };
            }
            out
        })
        .map_err(|e| AppError::Internal(format!("could not start the removal thread: {e}")))?
        .join()
        .map_err(|_| AppError::Internal("the removal thread stopped unexpectedly".into()))
}

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------

/// One planned entry plus what execution needs to update the scan.
struct Candidate {
    entry: EntryDto,
    path: PathBuf,
    /// Ancestor ids, root first, excluding the entry itself.
    ancestors: Vec<i64>,
    item: PlannedItem,
}

struct Context {
    scan_id: i64,
    /// Anything created or modified after this (Unix ms) means the item changed.
    changed_after_ms: i64,
}

/// What a fresh read-only walk of a folder found.
#[derive(Debug, Default)]
pub struct Walk {
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub newest_ms: i64,
    pub unreadable: bool,
}

/// Walk a folder without following links, using the same directory-listing metadata the
/// scanner records (so unchanged contents give identical totals).
pub(crate) fn walk(dir: &Path) -> Walk {
    let mut w = Walk::default();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else {
            w.unreadable = true;
            continue;
        };
        for item in rd {
            let Ok(item) = item else {
                w.unreadable = true;
                continue;
            };
            let Ok(md) = item.metadata() else {
                w.unreadable = true;
                continue;
            };
            let (modified, created, _) = timestamps(&md);
            w.newest_ms = w.newest_ms.max(modified.unwrap_or(0)).max(created.unwrap_or(0));
            let ft = md.file_type();
            if ft.is_symlink() {
                // Recorded by the scanner as a link with no size; never followed.
            } else if ft.is_dir() {
                w.dirs += 1;
                stack.push(item.path());
            } else {
                w.files += 1;
                w.bytes += md.len();
            }
        }
    }
    w
}

fn is_reparse(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        md.file_attributes() & attr::REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        md.file_type().is_symlink()
    }
}

/// The verdict for one entry. With `deep`, folders are walked again (done just before
/// removal); it holds the newest time their contents may have.
fn judge(place: &dyn Place, e: &EntryDto, path: &Path, safety: &Safety, deep: Option<i64>) -> (Verdict, Option<String>) {
    let blocked = |why: &str| (Verdict::Blocked, Some(why.to_string()));
    if e.parent_id.is_none() {
        return blocked("This is the scanned folder itself. Remove items inside it instead.");
    }
    if e.kind == EntryKind::Link {
        return blocked("Links and junctions take no space, so Sift does not remove them.");
    }
    if safety.level == SafetyLevel::Protected {
        return blocked(safety.reason);
    }
    if e.scan_state != ScanState::Scanned || e.access != AccessStatus::Ok {
        return blocked(UNREADABLE);
    }
    let seen = match place.look(path) {
        Look::Found(seen) => seen,
        Look::Gone => return (Verdict::Gone, None),
        Look::Blocked(why) => return blocked(&why),
    };
    if seen.is_link || seen.is_dir != (e.kind == EntryKind::Directory) {
        return blocked(CHANGED);
    }
    if e.kind == EntryKind::File {
        if seen.size != e.full_size() || seen.modified_ms != e.modified_ms {
            return blocked(CHANGED);
        }
    } else if let Some(newest_ms) = deep {
        let w = place.walk(path);
        if w.unreadable {
            return blocked(UNREADABLE);
        }
        if w.bytes != e.full_size() || w.files != e.file_count || w.dirs != e.dir_count || w.newest_ms > newest_ms {
            return blocked(CHANGED);
        }
    }
    let verdict = if safety.level == SafetyLevel::Review { Verdict::Review } else { Verdict::Ready };
    (verdict, None)
}

/// The latest modified time of any file the scan found in a folder.
fn newest_file(conn: &Connection, id: i64) -> AppResult<i64> {
    Ok(conn.query_row(
        "WITH RECURSIVE sub(id) AS (
             SELECT ?1 UNION ALL SELECT c.id FROM entries c JOIN sub ON c.parent_id = sub.id
         )
         SELECT COALESCE(MAX(e.modified_ms), 0) FROM sub JOIN entries e ON e.id = sub.id WHERE e.kind = ?2",
        params![id, EntryKind::File.to_db()],
        |r| r.get(0),
    )?)
}

/// The root path of the scan these entries belong to.
pub fn scan_root(conn: &Connection, entry_ids: &[i64]) -> AppResult<String> {
    let id = entry_ids.first().ok_or_else(|| AppError::InvalidInput("Nothing to remove.".into()))?;
    let root = conn
        .query_row("SELECT s.root_path FROM entries e JOIN scans s ON s.id = e.scan_id WHERE e.id = ?1", params![id], |r| r.get(0))
        .optional()?;
    root.ok_or_else(|| AppError::NotFound(format!("entry {id}. Rescan, then try again")))
}

fn candidates(conn: &Connection, entry_ids: &[i64], classify: &Classifier, place: &dyn Place, deep: bool) -> AppResult<(Context, Vec<Candidate>)> {
    if entry_ids.is_empty() {
        return Err(AppError::InvalidInput("Nothing to remove.".into()));
    }
    if entry_ids.len() > MAX_ITEMS {
        return Err(AppError::InvalidInput(format!("Remove at most {MAX_ITEMS} items at a time.")));
    }
    let mut seen = HashSet::new();
    let ids: Vec<i64> = entry_ids.iter().copied().filter(|id| seen.insert(*id)).collect();

    let mut scan_id = None;
    let mut loaded = Vec::with_capacity(ids.len());
    for id in &ids {
        let sid: i64 = conn
            .query_row("SELECT scan_id FROM entries WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("entry {id}. Rescan, then try again")))?;
        if *scan_id.get_or_insert(sid) != sid {
            return Err(AppError::InvalidInput("Items from different scans can't be removed together.".into()));
        }
        let entry = db::get_entry(conn, *id)?;
        let crumbs = db::ancestors(conn, *id)?;
        let path = db::path_from_crumbs(&crumbs);
        let ancestors: Vec<i64> = crumbs[..crumbs.len() - 1].iter().map(|c| c.id).collect();
        loaded.push((entry, path, ancestors));
    }
    let scan = db::get_scan(conn, scan_id.unwrap_or_default())?;
    if scan.status == ScanStatus::Running {
        return Err(AppError::ScanInProgress);
    }
    let ctx = Context { scan_id: scan.id, changed_after_ms: scan.finished_at_ms.unwrap_or(scan.started_at_ms) };

    // An item inside another selected folder goes with that folder.
    let chosen: HashSet<i64> = ids.iter().copied().collect();
    let mut out = Vec::new();
    for (entry, path, ancestors) in loaded {
        if ancestors.iter().any(|a| chosen.contains(a)) {
            continue;
        }
        let path_str = path.to_string_lossy().into_owned();
        let safety = classify(&path_str, entry.kind, entry.attributes);
        let newest = match deep {
            true if place.uses_pc_clock() || entry.kind != EntryKind::Directory => Some(ctx.changed_after_ms),
            true => Some(newest_file(conn, entry.id)?),
            false => None,
        };
        let (verdict, reason) = judge(place, &entry, &path, &safety, newest);
        let file_count = if entry.kind == EntryKind::File { 1 } else { entry.file_count };
        let item = PlannedItem {
            entry_id: entry.id,
            name: entry.name.clone(),
            path: path_str,
            kind: entry.kind,
            size: entry.full_size(),
            kept_bytes: 0,
            file_count,
            safety,
            verdict,
            reason,
        };
        out.push(Candidate { entry, path, ancestors, item });
    }
    Ok((ctx, out))
}

/// What would happen to these entries. Quick: folders are only re-walked at removal time.
pub fn plan(conn: &Connection, entry_ids: &[i64], classify: &Classifier, place: &dyn Place) -> AppResult<RemovalPlan> {
    let (ctx, cands) = candidates(conn, entry_ids, classify, place, false)?;
    let mut items: Vec<PlannedItem> = cands.into_iter().map(|c| c.item).collect();
    // A hard-linked file is freed by the item that takes its last name.
    let mut names_left: HashMap<i64, i64> = HashMap::new();
    for item in items.iter_mut().filter(|i| matches!(i.verdict, Verdict::Ready | Verdict::Review)) {
        for (group, names, bytes) in linked_files(conn, item.entry_id)? {
            let left = match names_left.get(&group) {
                Some(n) => *n,
                None => conn.query_row("SELECT COUNT(*) FROM entries WHERE link_group = ?1", params![group], |r| r.get(0))?,
            } - names;
            names_left.insert(group, left);
            // `size` starts as every name at full size: keep one if this frees it, else none.
            let kept = if left > 0 { names } else { names - 1 };
            item.size = item.size.saturating_sub(bytes * kept as u64);
            if left > 0 {
                item.kept_bytes += bytes;
            }
        }
    }
    let bytes = items.iter().filter(|i| matches!(i.verdict, Verdict::Ready | Verdict::Review)).map(|i| i.size).sum();
    Ok(RemovalPlan { scan_id: ctx.scan_id, items, bytes, permanent_only: !place.has_recycle_bin() })
}

/// Hard-linked files with names in this entry (itself or below): (group, names here, size).
fn linked_files(conn: &Connection, id: i64) -> AppResult<Vec<(i64, i64, u64)>> {
    let mut stmt = conn.prepare_cached(
        "WITH RECURSIVE sub(id) AS (
             SELECT ?1 UNION ALL SELECT c.id FROM entries c JOIN sub ON c.parent_id = sub.id
         )
         SELECT e.link_group, COUNT(*), MAX(e.size + e.linked_bytes) FROM sub JOIN entries e ON e.id = sub.id
         WHERE e.link_group IS NOT NULL GROUP BY e.link_group",
    )?;
    let rows = stmt.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

// ---------------------------------------------------------------------------
// Execution
// ---------------------------------------------------------------------------

/// Check every entry again, remove what passes, update the scan and log each outcome.
pub fn execute(
    conn: &mut Connection,
    entry_ids: &[i64],
    acknowledge_review: bool,
    classify: &Classifier,
    place: &dyn Place,
    remover: &dyn Remover,
) -> AppResult<RemovalReport> {
    let (ctx, cands) = candidates(conn, entry_ids, classify, place, true)?;
    let mode = remover.mode();
    let mut results = Vec::with_capacity(cands.len());
    for mut c in cands {
        // Removing an earlier item can move a hard-linked file's size into this one.
        c.entry = db::get_entry(conn, c.entry.id)?;
        let result = |outcome: Outcome, bytes_freed: u64, message: Option<String>| ItemResult {
            entry_id: c.entry.id,
            name: c.entry.name.clone(),
            path: c.item.path.clone(),
            outcome,
            bytes_freed,
            message,
        };
        let r = match c.item.verdict {
            Verdict::Blocked => result(Outcome::Skipped, 0, c.item.reason.clone()),
            Verdict::Review if !acknowledge_review => {
                result(Outcome::Skipped, 0, Some("Rated Review first and not confirmed.".into()))
            }
            Verdict::Gone => {
                forget(conn, &ctx, &c)?;
                result(Outcome::Removed, 0, Some("Already gone from disk; cleared from the scan.".into()))
            }
            Verdict::Ready | Verdict::Review => {
                let is_dir = c.entry.kind == EntryKind::Directory;
                let attempt = remover.remove(&c.path, is_dir);
                if place.gone(&c.path) {
                    let kept = forget(conn, &ctx, &c)?;
                    let note = (kept > 0).then(|| "Some of its space is still used: other hard links to the same files remain.".into());
                    result(Outcome::Removed, c.entry.size.saturating_sub(kept), note)
                } else {
                    let error = attempt.err().unwrap_or_else(|| "It is still there.".into());
                    let left = if is_dir { left_in(place, &c) } else { c.entry.full_size() };
                    if left < c.entry.full_size() {
                        let msg = format!("Only partly removed ({error}). Rescan to update sizes.");
                        result(Outcome::Partial, (c.entry.full_size() - left).min(c.entry.size), Some(msg))
                    } else {
                        result(Outcome::Failed, 0, Some(error))
                    }
                }
            }
        };
        log(conn, &ctx, &c, mode, &r)?;
        results.push(r);
    }
    let bytes_freed = results.iter().map(|r| r.bytes_freed).sum();
    Ok(RemovalReport { mode, results, bytes_freed })
}

/// Bytes still in a folder that wasn't fully removed. If it can't be read, assume all of them.
fn left_in(place: &dyn Place, c: &Candidate) -> u64 {
    let w = place.walk(&c.path);
    if w.unreadable && !place.uses_pc_clock() { c.entry.full_size() } else { w.bytes }
}

/// Drop a removed entry and everything under it from the scan, and shrink its ancestors.
/// Hard-linked files that still have a name elsewhere are counted there from now on;
/// returns their bytes, which removal didn't free.
fn forget(conn: &mut Connection, ctx: &Context, c: &Candidate) -> AppResult<u64> {
    let e = &c.entry;
    let (files, dirs, cats): (u64, u64, [u64; CAT_SLOTS]) = match e.kind {
        EntryKind::Directory => (e.file_count, e.dir_count + 1, e.category_bytes),
        EntryKind::File => {
            let mut cats = [0; CAT_SLOTS];
            if let Some(slot) = Category::for_extension(e.extension.as_deref()).bytes_slot() {
                cats[slot] = e.size;
            }
            (1, 0, cats)
        }
        EntryKind::Link => (0, 0, [0; CAT_SLOTS]),
    };
    let linked = linked_files(conn, e.id)?;
    let tx: Transaction<'_> = conn.transaction()?;
    tx.execute(
        "WITH RECURSIVE sub(id) AS (
             SELECT ?1 UNION ALL SELECT c.id FROM entries c JOIN sub ON c.parent_id = sub.id
         )
         DELETE FROM entries WHERE id IN (SELECT id FROM sub)",
        params![e.id],
    )?;
    let cat_sets: String = CAT_COLUMNS.iter().enumerate().map(|(i, col)| format!(", {col} = MAX(0, {col} - ?{})", i + 6)).collect();
    let sql = format!(
        "UPDATE entries SET size = MAX(0, size - ?2), file_count = MAX(0, file_count - ?3),
                            dir_count = MAX(0, dir_count - ?4), linked_bytes = MAX(0, linked_bytes - ?5){cat_sets}
         WHERE id = ?1"
    );
    {
        let mut stmt = tx.prepare(&sql)?;
        let k = cats.map(|b| b as i64);
        for a in &c.ancestors {
            stmt.execute(params![a, e.size as i64, files as i64, dirs as i64, e.linked_bytes as i64, k[0], k[1], k[2], k[3], k[4], k[5], k[6], k[7], k[8]])?;
        }
    }
    if let Some(parent) = e.parent_id {
        tx.execute("UPDATE entries SET child_count = MAX(0, child_count - 1) WHERE id = ?1", params![parent])?;
    }
    tx.execute(
        "UPDATE scans SET total_size = MAX(0, total_size - ?2), file_count = MAX(0, file_count - ?3),
                          dir_count = MAX(0, dir_count - ?4)
         WHERE id = ?1",
        params![ctx.scan_id, e.size as i64, files as i64, dirs as i64],
    )?;
    let mut kept = 0;
    for (group, _, _) in linked {
        kept += count_elsewhere(&tx, ctx.scan_id, group)?;
    }
    tx.commit()?;
    Ok(kept)
}

/// If no remaining name of this hard-linked file counts its size, make one count it.
/// Returns the bytes moved.
fn count_elsewhere(tx: &Transaction<'_>, scan_id: i64, group: i64) -> AppResult<u64> {
    let heir: Option<(i64, i64)> = tx
        .prepare_cached("SELECT id, linked_bytes FROM entries WHERE link_group = ?1 ORDER BY linked_bytes, depth, id LIMIT 1")?
        .query_row(params![group], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    // The counted name has no linked bytes, so it sorts first if it is still there.
    let Some((id, bytes @ 1..)) = heir else { return Ok(0) };
    let entry = db::get_entry(tx, id)?;
    let cat = match Category::for_extension(entry.extension.as_deref()).bytes_slot() {
        Some(slot) => format!(", {col} = {col} + ?2", col = CAT_COLUMNS[slot]),
        None => String::new(),
    };
    let mut folder = tx.prepare_cached(&format!("UPDATE entries SET size = size + ?2, linked_bytes = linked_bytes - ?2{cat} WHERE id = ?1"))?;
    tx.execute("UPDATE entries SET size = linked_bytes, linked_bytes = 0 WHERE id = ?1", params![id])?;
    for crumb in db::ancestors(tx, id)?.iter().filter(|c| c.id != id) {
        folder.execute(params![crumb.id, bytes])?;
    }
    tx.execute("UPDATE scans SET total_size = total_size + ?2 WHERE id = ?1", params![scan_id, bytes])?;
    Ok(bytes as u64)
}

fn log(conn: &Connection, ctx: &Context, c: &Candidate, mode: RemovalMode, r: &ItemResult) -> AppResult<()> {
    conn.execute(
        "INSERT INTO removal_log (at_ms, scan_id, path, kind, bytes, mode, outcome, message)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            db::now_ms(),
            ctx.scan_id,
            r.path,
            c.entry.kind.to_db(),
            r.bytes_freed as i64,
            mode.as_str(),
            r.outcome.as_str(),
            r.message
        ],
    )?;
    Ok(())
}

/// Most recent removal log entries, newest first.
pub fn recent_log(conn: &Connection, limit: u64) -> AppResult<Vec<LogEntry>> {
    let mut stmt = conn.prepare(
        "SELECT at_ms, path, kind, bytes, mode, outcome, message FROM removal_log ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit as i64], |r| {
        Ok(LogEntry {
            at_ms: r.get(0)?,
            path: r.get(1)?,
            kind: EntryKind::from_db(r.get(2)?),
            bytes: r.get::<_, i64>(3)? as u64,
            mode: r.get(4)?,
            outcome: r.get(5)?,
            message: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests;
