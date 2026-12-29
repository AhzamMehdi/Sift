//! SQLite persistence.
//!
//! Design notes:
//! - Full paths are NOT stored per row; they are rebuilt from the parent chain on demand.
//!   This keeps a multi-million-entry scan to a fraction of the size.
//! - Each scan's entry IDs form a contiguous range `[id_first, id_last]`, so deleting
//!   an old scan is a cheap primary-key range delete and needs no extra index.
//! - `PRAGMA user_version` tracks the schema version so future milestones
//!   (applications, classification, cleanup history) can migrate forward.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::categories::Category;
use crate::error::{AppError, AppResult};
use crate::model::*;
use crate::scan::links::LinkRow;

pub const SCHEMA_VERSION: i64 = 3;

/// Per-folder byte columns, one per file category, in `Category::FILE_CATEGORIES` order.
/// Added in schema v3; v2's media_bytes and program_bytes are left in place, unused.
pub const CAT_COLUMNS: [&str; 9] = [
    "video_bytes",
    "audio_bytes",
    "image_bytes",
    "document_bytes",
    "archive_bytes",
    "executable_bytes",
    "code_bytes",
    "data_bytes",
    "system_bytes",
];
pub const CAT_SLOTS: usize = CAT_COLUMNS.len();

const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS scans (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    root_path     TEXT    NOT NULL,
    started_at    INTEGER NOT NULL,
    finished_at   INTEGER,
    status        TEXT    NOT NULL CHECK (status IN ('running','completed','cancelled','failed')),
    root_entry_id INTEGER,
    id_first      INTEGER NOT NULL,
    id_last       INTEGER,
    file_count    INTEGER NOT NULL DEFAULT 0,
    dir_count     INTEGER NOT NULL DEFAULT 0,
    total_size    INTEGER NOT NULL DEFAULT 0,
    error_count   INTEGER NOT NULL DEFAULT 0,
    elevated      INTEGER NOT NULL DEFAULT 0,
    message       TEXT
);

CREATE TABLE IF NOT EXISTS entries (
    id          INTEGER PRIMARY KEY,
    scan_id     INTEGER NOT NULL,
    parent_id   INTEGER,
    name        TEXT    NOT NULL,
    kind        INTEGER NOT NULL,            -- 0 file, 1 directory, 2 link
    extension   TEXT,
    size        INTEGER NOT NULL DEFAULT 0,  -- logical size, each hard-linked file once; directories: sum of descendants
    file_count  INTEGER NOT NULL DEFAULT 0,  -- directories: descendant files
    dir_count   INTEGER NOT NULL DEFAULT 0,  -- directories: descendant directories
    child_count INTEGER NOT NULL DEFAULT 0,  -- directories: direct children
    modified_ms INTEGER,
    created_ms  INTEGER,
    attributes  INTEGER NOT NULL DEFAULT 0,
    scan_state  INTEGER NOT NULL DEFAULT 0,  -- 0 scanned, 1 not followed (link), 2 not scanned (cancelled)
    access      INTEGER NOT NULL DEFAULT 0,  -- 0 ok, 1 denied, 2 error
    depth       INTEGER NOT NULL DEFAULT 0
);

-- Children of a folder, largest first: the hot path for the treemap.
CREATE INDEX IF NOT EXISTS idx_entries_parent_size ON entries(parent_id, size DESC);

-- Every removal attempt and its outcome (see removal.rs). Kept when scan history is cleared.
CREATE TABLE IF NOT EXISTS removal_log (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms    INTEGER NOT NULL,
    scan_id  INTEGER,
    path     TEXT    NOT NULL,
    kind     INTEGER NOT NULL,
    bytes    INTEGER NOT NULL DEFAULT 0,
    mode     TEXT    NOT NULL,
    outcome  TEXT    NOT NULL,
    message  TEXT
);
"#;

/// Change history (changes.rs), uninstalled apps (leftovers.rs) and recorded installs (leftovers/tracking.rs). New tables only, so the schema version stays at 3: builds
/// before 0.1.2 open the same database and ignore them. Kept when scan history is cleared.
const SCHEMA_CHANGES: &str = r#"
CREATE TABLE IF NOT EXISTS change_sets (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms         INTEGER NOT NULL,
    area          TEXT    NOT NULL,
    title         TEXT    NOT NULL,
    restore_point INTEGER,           -- Windows restore point made first, if any
    undone_at_ms  INTEGER
);

-- One row per change: JSON with the state before and after (changes.rs Change).
CREATE TABLE IF NOT EXISTS changes (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    set_id  INTEGER NOT NULL,
    detail  TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_changes_set ON changes(set_id);

-- Apps Sift uninstalled: what it knew about each (leftovers.rs Trace), for the leftover search.
CREATE TABLE IF NOT EXISTS uninstalled_apps (
    id      TEXT    PRIMARY KEY,
    at_ms   INTEGER NOT NULL,
    detail  TEXT    NOT NULL
);

-- Installs Sift watched: the apps that appeared and what the install added (JSON,
-- leftovers/tracking.rs), for the leftover search when those apps are uninstalled.
CREATE TABLE IF NOT EXISTS install_records (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms   INTEGER NOT NULL,
    apps    TEXT    NOT NULL,
    added   TEXT    NOT NULL
);
"#;

pub fn open(path: &Path) -> AppResult<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -32000;",
    )?;
    Ok(conn)
}

/// Open the database, creating / migrating the schema and recovering from crashes.
pub fn init(path: &Path) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = open(path)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(AppError::Internal(format!(
            "database schema version {version} is newer than this build supports ({SCHEMA_VERSION})"
        )));
    }
    conn.execute_batch(SCHEMA_V1)?;
    conn.execute_batch(SCHEMA_CHANGES)?;
    if version < 3 {
        // v3: per-folder bytes by file category, for the treemap colours and legend.
        // Scans made before it keep zeros, so their folders show as "other" until rescanned.
        let cols: Vec<String> =
            conn.prepare("SELECT name FROM pragma_table_info('entries')")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for col in CAT_COLUMNS {
            if !cols.iter().any(|c| c == col) {
                conn.execute_batch(&format!("ALTER TABLE entries ADD COLUMN {col} INTEGER NOT NULL DEFAULT 0;"))?;
            }
        }
    }
    // Hard links (scan/links.rs). Older builds ignore these columns, so the version stays at 3.
    // Scans made before them keep zeros: every name counts until the next scan.
    let has_links: bool =
        conn.query_row("SELECT COUNT(*) > 0 FROM pragma_table_info('entries') WHERE name = 'link_group'", [], |r| r.get(0))?;
    if !has_links {
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE entries ADD COLUMN linked_bytes INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE entries ADD COLUMN link_group INTEGER;
             COMMIT;",
        )?;
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_entries_link_group ON entries(link_group) WHERE link_group IS NOT NULL;")?;
    conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;

    // Any scan still marked running belongs to a previous process that exited mid-scan.
    let stale: Vec<(i64, i64, Option<i64>)> = {
        let mut stmt = conn.prepare("SELECT id, id_first, id_last FROM scans WHERE status = 'running'")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    for (scan_id, first, _) in stale {
        tracing::warn!(scan_id, "marking interrupted scan as failed");
        conn.execute("DELETE FROM entries WHERE id >= ?1 AND scan_id = ?2", params![first, scan_id])?;
        conn.execute(
            "UPDATE scans SET status = 'failed', message = 'Interrupted: the application closed during the scan.' WHERE id = ?1",
            params![scan_id],
        )?;
    }
    Ok(())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Create a scan row and reserve the start of its ID range.
pub fn create_scan(conn: &Connection, root_path: &str, elevated: bool) -> AppResult<(i64, i64)> {
    let id_first: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM entries", [], |r| r.get(0))?;
    conn.execute(
        "INSERT INTO scans (root_path, started_at, status, id_first, elevated) VALUES (?1, ?2, 'running', ?3, ?4)",
        params![root_path, now_ms(), id_first, elevated],
    )?;
    Ok((conn.last_insert_rowid(), id_first))
}

pub struct ScanTotals {
    pub root_entry_id: Option<i64>,
    pub id_last: i64,
    pub file_count: u64,
    pub dir_count: u64,
    pub total_size: u64,
    pub error_count: u64,
}

pub fn finish_scan(
    conn: &Connection,
    scan_id: i64,
    status: ScanStatus,
    totals: &ScanTotals,
    message: Option<&str>,
) -> AppResult<()> {
    conn.execute(
        "UPDATE scans SET status = ?2, finished_at = ?3, root_entry_id = ?4, id_last = ?5,
             file_count = ?6, dir_count = ?7, total_size = ?8, error_count = ?9, message = ?10
         WHERE id = ?1",
        params![
            scan_id,
            status.as_str(),
            now_ms(),
            totals.root_entry_id,
            totals.id_last,
            totals.file_count as i64,
            totals.dir_count as i64,
            totals.total_size as i64,
            totals.error_count as i64,
            message,
        ],
    )?;
    Ok(())
}

/// Remove superseded scans of the same root so the database does not grow without bound.
/// A completed scan supersedes everything older; a cancelled one only supersedes older
/// incomplete scans (so the last complete result is kept).
pub fn prune_superseded(conn: &Connection, keep_scan_id: i64) -> AppResult<u64> {
    let (root, status): (String, String) = conn.query_row(
        "SELECT root_path, status FROM scans WHERE id = ?1",
        params![keep_scan_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let sql = if status == "completed" {
        "SELECT id, id_first, id_last FROM scans WHERE root_path = ?1 AND id < ?2 AND status != 'running'"
    } else {
        "SELECT id, id_first, id_last FROM scans WHERE root_path = ?1 AND id < ?2 AND status IN ('cancelled','failed')"
    };
    let victims: Vec<(i64, i64, Option<i64>)> = {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![root, keep_scan_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut removed = 0u64;
    for (id, first, last) in victims {
        let n = match last {
            Some(last) => conn.execute(
                "DELETE FROM entries WHERE id BETWEEN ?1 AND ?2 AND scan_id = ?3",
                params![first, last, id],
            )?,
            None => conn.execute("DELETE FROM entries WHERE id >= ?1 AND scan_id = ?2", params![first, id])?,
        };
        removed += n as u64;
        conn.execute("DELETE FROM scans WHERE id = ?1", params![id])?;
    }
    Ok(removed)
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

/// Final aggregated totals for one directory, computed in memory by the scanner.
#[derive(Debug, Clone, Copy)]
pub struct DirTotal {
    pub id: i64,
    pub size: u64,
    pub linked_bytes: u64,
    pub cats: [u64; CAT_SLOTS],
    pub file_count: u64,
    pub dir_count: u64,
    pub child_count: u64,
    pub access: AccessStatus,
    pub scan_state: ScanState,
}

pub enum WriteMsg {
    Entries(Vec<EntryRecord>),
    /// Names of files that have several. Sent after every entry is.
    Links(Vec<LinkRow>),
    DirTotals(Vec<DirTotal>),
}

const COMMIT_EVERY: usize = 100_000;

/// Consume write messages until the channel closes. Runs on its own thread with its own connection.
pub fn run_writer(conn: Connection, scan_id: i64, rx: Receiver<WriteMsg>) -> AppResult<u64> {
    let mut written = 0u64;
    let mut since_commit = 0usize;
    conn.execute_batch("BEGIN")?;
    for msg in rx {
        match msg {
            WriteMsg::Entries(batch) => {
                let mut stmt = conn.prepare_cached(
                    "INSERT INTO entries (id, scan_id, parent_id, name, kind, extension, size, modified_ms,
                                          created_ms, attributes, scan_state, depth)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )?;
                for e in &batch {
                    stmt.execute(params![
                        e.id,
                        scan_id,
                        e.parent_id,
                        e.name,
                        e.kind.to_db(),
                        e.extension,
                        e.size as i64,
                        e.modified_ms,
                        e.created_ms,
                        e.attributes,
                        e.scan_state.to_db(),
                        e.depth,
                    ])?;
                }
                written += batch.len() as u64;
                since_commit += batch.len();
            }
            WriteMsg::Links(rows) => {
                let mut stmt = conn
                    .prepare_cached("UPDATE entries SET size = size - ?2, linked_bytes = ?2, link_group = ?3 WHERE id = ?1")?;
                for r in &rows {
                    stmt.execute(params![r.entry_id, r.linked_bytes as i64, r.group])?;
                }
                since_commit += rows.len();
            }
            WriteMsg::DirTotals(totals) => {
                let mut stmt = conn.prepare_cached(&format!(
                    "UPDATE entries SET size = ?2, file_count = ?3, dir_count = ?4, child_count = ?5,
                                        access = ?6, scan_state = ?7, linked_bytes = ?8, {}
                     WHERE id = ?1",
                    CAT_COLUMNS.iter().enumerate().map(|(i, c)| format!("{c} = ?{}", i + 9)).collect::<Vec<_>>().join(", ")
                ))?;
                for t in &totals {
                    let c = t.cats.map(|b| b as i64);
                    stmt.execute(params![
                        t.id,
                        t.size as i64,
                        t.file_count as i64,
                        t.dir_count as i64,
                        t.child_count as i64,
                        t.access.to_db(),
                        t.scan_state.to_db(),
                        t.linked_bytes as i64,
                        c[0],
                        c[1],
                        c[2],
                        c[3],
                        c[4],
                        c[5],
                        c[6],
                        c[7],
                        c[8],
                    ])?;
                }
                since_commit += totals.len();
            }
        }
        if since_commit >= COMMIT_EVERY {
            conn.execute_batch("COMMIT; BEGIN")?;
            since_commit = 0;
        }
    }
    conn.execute_batch("COMMIT")?;
    Ok(written)
}

// ---------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------

pub(crate) const ENTRY_COLS: &str = "id, parent_id, name, kind, extension, size, file_count, dir_count, child_count,
                          modified_ms, created_ms, attributes, scan_state, access,
                          video_bytes, audio_bytes, image_bytes, document_bytes, archive_bytes,
                          executable_bytes, code_bytes, data_bytes, system_bytes, linked_bytes, link_group";

pub(crate) fn entry_from_row(r: &Row<'_>) -> rusqlite::Result<EntryDto> {
    let kind = EntryKind::from_db(r.get(3)?);
    let extension: Option<String> = r.get(4)?;
    let attributes: u32 = r.get(11)?;
    let category = match kind {
        EntryKind::Directory => Category::Folder,
        EntryKind::Link => Category::Other,
        EntryKind::File => Category::for_extension(extension.as_deref()),
    };
    Ok(EntryDto {
        id: r.get(0)?,
        parent_id: r.get(1)?,
        name: r.get(2)?,
        kind,
        extension,
        category,
        size: r.get::<_, i64>(5)? as u64,
        file_count: r.get::<_, i64>(6)? as u64,
        dir_count: r.get::<_, i64>(7)? as u64,
        child_count: r.get::<_, i64>(8)? as u64,
        modified_ms: r.get(9)?,
        created_ms: r.get(10)?,
        attributes,
        hidden: attributes & attr::HIDDEN != 0,
        system: attributes & attr::SYSTEM != 0,
        read_only: attributes & attr::READONLY != 0,
        scan_state: ScanState::from_db(r.get(12)?),
        access: AccessStatus::from_db(r.get(13)?),
        category_bytes: {
            let mut b = [0u64; CAT_SLOTS];
            for (i, slot) in b.iter_mut().enumerate() {
                *slot = r.get::<_, i64>(14 + i)? as u64;
            }
            b
        },
        linked_bytes: r.get::<_, i64>(14 + CAT_SLOTS)? as u64,
        link_group: r.get(15 + CAT_SLOTS)?,
        safety: None,
    })
}

fn scan_from_row(r: &Row<'_>) -> rusqlite::Result<ScanSummary> {
    Ok(ScanSummary {
        id: r.get(0)?,
        root_path: r.get(1)?,
        root_entry_id: r.get(2)?,
        status: ScanStatus::parse(&r.get::<_, String>(3)?),
        started_at_ms: r.get(4)?,
        finished_at_ms: r.get(5)?,
        file_count: r.get::<_, i64>(6)? as u64,
        dir_count: r.get::<_, i64>(7)? as u64,
        total_size: r.get::<_, i64>(8)? as u64,
        error_count: r.get::<_, i64>(9)? as u64,
        elevated: r.get(10)?,
        message: r.get(11)?,
    })
}

const SCAN_COLS: &str = "id, root_path, root_entry_id, status, started_at, finished_at, file_count, dir_count,
                         total_size, error_count, elevated, message";

pub fn list_scans(conn: &Connection) -> AppResult<Vec<ScanSummary>> {
    let mut stmt = conn.prepare(&format!("SELECT {SCAN_COLS} FROM scans ORDER BY id DESC LIMIT 100"))?;
    let rows = stmt.query_map([], scan_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get_scan(conn: &Connection, scan_id: i64) -> AppResult<ScanSummary> {
    conn.query_row(&format!("SELECT {SCAN_COLS} FROM scans WHERE id = ?1"), params![scan_id], scan_from_row)
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("scan {scan_id}")))
}

pub fn get_entry(conn: &Connection, id: i64) -> AppResult<EntryDto> {
    conn.query_row(&format!("SELECT {ENTRY_COLS} FROM entries WHERE id = ?1"), params![id], entry_from_row)
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("entry {id}")))
}

/// Ancestors from the scan root down to (and including) `id`.
pub fn ancestors(conn: &Connection, id: i64) -> AppResult<Vec<Crumb>> {
    let mut stmt = conn.prepare_cached(
        "WITH RECURSIVE anc(id, parent_id, name, lvl) AS (
             SELECT id, parent_id, name, 0 FROM entries WHERE id = ?1
             UNION ALL
             SELECT e.id, e.parent_id, e.name, anc.lvl + 1 FROM entries e JOIN anc ON e.id = anc.parent_id
         )
         SELECT id, name FROM anc ORDER BY lvl DESC",
    )?;
    let rows = stmt.query_map(params![id], |r| Ok(Crumb { id: r.get(0)?, name: r.get(1)? }))?;
    let crumbs: Vec<Crumb> = rows.collect::<Result<_, _>>()?;
    if crumbs.is_empty() {
        return Err(AppError::NotFound(format!("entry {id}")));
    }
    Ok(crumbs)
}

/// The other names of a hard-linked file within its scan, the counted one first.
pub fn other_names(conn: &Connection, e: &EntryDto, limit: u64) -> AppResult<Vec<LinkName>> {
    let Some(group) = e.link_group else { return Ok(vec![]) };
    let ids: Vec<i64> = conn
        .prepare("SELECT id FROM entries WHERE link_group = ?1 AND id != ?2 ORDER BY linked_bytes, id LIMIT ?3")?
        .query_map(params![group, e.id, limit as i64], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    ids.into_iter()
        .map(|id| Ok(LinkName { entry_id: id, path: path_from_crumbs(&ancestors(conn, id)?).to_string_lossy().into_owned() }))
        .collect()
}

/// Rebuild a filesystem path from a root-first ancestor list.
/// The root entry's name is the absolute scan root path.
pub fn path_from_crumbs(crumbs: &[Crumb]) -> PathBuf {
    let mut p = PathBuf::new();
    for c in crumbs {
        p.push(&c.name);
    }
    p
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortKey {
    Size,
    Name,
    Type,
    Modified,
    Files,
}

fn order_clause(sort: SortKey, descending: bool) -> String {
    let dir = if descending { "DESC" } else { "ASC" };
    match sort {
        SortKey::Size => format!("size {dir}, name COLLATE NOCASE ASC"),
        SortKey::Name => format!("name COLLATE NOCASE {dir}"),
        // Folders first, then by extension.
        SortKey::Type => format!("kind = 1 DESC, extension COLLATE NOCASE {dir}, size DESC"),
        SortKey::Modified => format!("modified_ms {dir}, size DESC"),
        SortKey::Files => format!("file_count {dir}, size DESC"),
    }
}

pub fn children_page(
    conn: &Connection,
    parent_id: i64,
    sort: SortKey,
    descending: bool,
    offset: u64,
    limit: u64,
) -> AppResult<ChildrenPage> {
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM entries WHERE parent_id = ?1", params![parent_id], |r| {
        r.get(0)
    })?;
    let sql = format!(
        "SELECT {ENTRY_COLS} FROM entries WHERE parent_id = ?1 ORDER BY {} LIMIT ?2 OFFSET ?3",
        order_clause(sort, descending)
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![parent_id, limit as i64, offset as i64], entry_from_row)?;
    let parent_path = path_from_crumbs(&ancestors(conn, parent_id)?);
    let items = rows
        .map(|r| r.map(|e| { let p = parent_path.join(&e.name); e.with_path(&p) }))
        .collect::<Result<_, _>>()?;
    Ok(ChildrenPage { items, total: total as u64, offset })
}

fn largest_children(conn: &Connection, parent_id: i64, limit: u64) -> AppResult<Vec<EntryDto>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {ENTRY_COLS} FROM entries WHERE parent_id = ?1 ORDER BY size DESC LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![parent_id, limit as i64], entry_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn others_for(entry: &EntryDto, shown: &[TreeNode]) -> Option<Aggregate> {
    let shown_size: u64 = shown.iter().map(|c| c.entry.size).sum();
    let shown_count = shown.len() as u64;
    let count = entry.child_count.saturating_sub(shown_count);
    let size = entry.size.saturating_sub(shown_size);
    (count > 0 || size > 0).then_some(Aggregate { count, size })
}

/// Build a treemap subtree rooted at `id`, `depth` levels deep (1 or 2).
/// Only the largest `top_limit` children (and `nested_limit` grandchildren per folder)
/// are returned; the rest are summarised in `others` so relative areas stay exact.
pub fn tree(conn: &Connection, id: i64, depth: u32, top_limit: u64, nested_limit: u64) -> AppResult<TreeNode> {
    let base = path_from_crumbs(&ancestors(conn, id)?);
    let entry = get_entry(conn, id)?.with_path(&base);
    if entry.kind != EntryKind::Directory {
        return Ok(TreeNode { entry, children: vec![], others: None });
    }
    let mut children = Vec::new();
    for child in largest_children(conn, id, top_limit)? {
        if child.size == 0 {
            continue;
        }
        let child_path = base.join(&child.name);
        let child = child.with_path(&child_path);
        let node = if depth >= 2 && child.kind == EntryKind::Directory && child.child_count > 0 {
            let mut grand = Vec::new();
            for g in largest_children(conn, child.id, nested_limit)? {
                if g.size > 0 {
                    let gp = child_path.join(&g.name);
                    grand.push(TreeNode { entry: g.with_path(&gp), children: vec![], others: None });
                }
            }
            let others = others_for(&child, &grand);
            TreeNode { entry: child, children: grand, others }
        } else {
            TreeNode { entry: child, children: vec![], others: None }
        };
        children.push(node);
    }
    let others = others_for(&entry, &children);
    Ok(TreeNode { entry, children, others })
}

/// SQL condition (starting with " AND") restricting rows to a file-type category.
/// Extensions are compile-time constants, so inlining them is safe.
pub(crate) fn category_clause(cat: Category) -> String {
    if cat == Category::Folder {
        return " AND kind = 1".into();
    }
    let exts = cat.extensions();
    if exts.is_empty() {
        let all: Vec<String> = Category::FILE_CATEGORIES.iter().flat_map(|c| c.extensions().iter()).map(|e| format!("'{e}'")).collect();
        format!(" AND kind = 0 AND (extension IS NULL OR extension NOT IN ({}))", all.join(","))
    } else {
        let list: Vec<String> = exts.iter().map(|e| format!("'{e}'")).collect();
        format!(" AND kind = 0 AND extension IN ({})", list.join(","))
    }
}

/// Escape `%`, `_` and `\` for a LIKE pattern using `\` as the escape character.
pub(crate) fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KindFilter {
    All,
    Files,
    Folders,
}

/// Name search within one scan, largest matches first.
pub fn search(
    conn: &Connection,
    scan_id: i64,
    query: &str,
    kind: KindFilter,
    category: Option<Category>,
    limit: u64,
) -> AppResult<SearchResult> {
    let (first, last): (i64, Option<i64>) = conn
        .query_row("SELECT id_first, id_last FROM scans WHERE id = ?1", params![scan_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("scan {scan_id}")))?;
    let last = last.unwrap_or(i64::MAX);

    let mut sql = format!(
        "SELECT {ENTRY_COLS} FROM entries WHERE id BETWEEN ?1 AND ?2 AND scan_id = ?3 AND name LIKE ?4 ESCAPE '\\'"
    );
    match kind {
        KindFilter::All => {}
        KindFilter::Files => sql.push_str(" AND kind = 0"),
        KindFilter::Folders => sql.push_str(" AND kind = 1"),
    }
    if let Some(cat) = category {
        sql.push_str(&category_clause(cat));
    }
    sql.push_str(" ORDER BY size DESC LIMIT ?5");

    let pattern = format!("%{}%", like_escape(query.trim()));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![first, last, scan_id, pattern, (limit + 1) as i64], entry_from_row)?;
    let mut entries: Vec<EntryDto> = rows.collect::<Result<_, _>>()?;
    let truncated = entries.len() as u64 > limit;
    entries.truncate(limit as usize);

    let mut hits = Vec::with_capacity(entries.len());
    for entry in entries {
        let crumbs = ancestors(conn, entry.id)?;
        let path_buf = path_from_crumbs(&crumbs);
        let path = path_buf.to_string_lossy().into_owned();
        hits.push(SearchHit { entry: entry.with_path(&path_buf), path });
    }
    Ok(SearchResult { hits, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_escaping() {
        assert_eq!(like_escape("a_b%c\\d"), "a\\_b\\%c\\\\d");
    }

    #[test]
    fn path_rebuild() {
        let crumbs = vec![
            Crumb { id: 1, name: "C:\\".into() },
            Crumb { id: 2, name: "Users".into() },
            Crumb { id: 3, name: "file.txt".into() },
        ];
        assert_eq!(path_from_crumbs(&crumbs), PathBuf::from("C:\\Users\\file.txt"));
    }
}
