//! Scan orchestration: creates the scan record, runs the walker and the database writer
//! concurrently, reports progress, then writes folder totals and finalises the scan.
//!
//! This module is independent of Tauri so it can be exercised directly from tests.

pub mod links;
pub mod listing;
pub mod walker;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::db::{self, ScanTotals, WriteMsg};
use crate::error::{AppError, AppResult};
use crate::model::*;
use walker::{Counters, TopLevel, WalkContext, WalkError};

pub struct PreparedScan {
    pub scan_id: i64,
    pub id_first: i64,
    pub root: PathBuf,
    pub root_display: String,
}

/// Validate and normalise a user-supplied scan root.
///
/// Accepts drive roots (`C:`, `C:\`) and absolute directory paths. The result is a
/// canonical, non-verbatim absolute path to an existing directory.
pub fn normalize_root(input: &str) -> AppResult<PathBuf> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("No path was provided.".into()));
    }
    if crate::phone::is_phone_path(trimmed) {
        crate::phone::connect(trimmed, crate::phone::Access::Read, Arc::default())?;
        return Ok(PathBuf::from(trimmed.trim_end_matches('\\')));
    }
    let bytes = trimmed.as_bytes();
    let is_drive = |b: &[u8]| b[0].is_ascii_alphabetic() && b[1] == b':';
    let candidate = if (bytes.len() == 2 && is_drive(bytes)) || (bytes.len() == 3 && is_drive(bytes) && (bytes[2] == b'\\' || bytes[2] == b'/')) {
        PathBuf::from(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        PathBuf::from(trimmed)
    };
    if !candidate.is_absolute() {
        return Err(AppError::InvalidInput(format!("Path must be absolute: {trimmed}")));
    }
    let canonical = std::fs::canonicalize(&candidate)
        .map_err(|e| AppError::InvalidInput(format!("Cannot access {}: {e}", candidate.display())))?;
    if !canonical.is_dir() {
        return Err(AppError::InvalidInput(format!("Not a directory: {}", candidate.display())));
    }
    Ok(strip_verbatim(&canonical))
}

/// `\\?\C:\x` -> `C:\x`, `\\?\UNC\server\share` -> `\\server\share`.
fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    p.to_path_buf()
}

pub fn prepare(db_path: &Path, root: PathBuf, elevated: bool) -> AppResult<PreparedScan> {
    let conn = db::open(db_path)?;
    let root_display = root.to_string_lossy().into_owned();
    let (scan_id, id_first) = db::create_scan(&conn, &root_display, elevated)?;
    tracing::info!(scan_id, root = %root_display, "scan prepared");
    Ok(PreparedScan { scan_id, id_first, root, root_display })
}

pub struct RunOptions {
    pub threads: usize,
    pub batch_size: usize,
    pub progress_interval: Duration,
}

impl Default for RunOptions {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        RunOptions { threads: cores.clamp(2, 8), batch_size: 2_000, progress_interval: Duration::from_millis(200) }
    }
}

/// Run a prepared scan to completion (or cancellation). Blocks the calling thread.
pub fn run<F>(
    db_path: &Path,
    prepared: PreparedScan,
    cancel: Arc<AtomicBool>,
    opts: RunOptions,
    on_progress: F,
) -> AppResult<ScanSummary>
where
    F: Fn(ScanProgress) + Send + Sync + 'static,
{
    let scan_id = prepared.scan_id;
    let started = Instant::now();
    let on_progress = Arc::new(on_progress);

    let writer_conn = db::open(db_path)?;
    let (tx, rx) = sync_channel::<WriteMsg>(64);
    let writer = std::thread::Builder::new()
        .name("sift-db-writer".into())
        .spawn(move || db::run_writer(writer_conn, scan_id, rx))
        .map_err(|e| AppError::Internal(format!("cannot start writer thread: {e}")))?;

    let ctx = Arc::new(WalkContext {
        cancel: cancel.clone(),
        counters: Arc::new(Counters::default()),
        top_level: Arc::new(TopLevel::default()),
        next_id: AtomicI64::new(prepared.id_first),
        batch_size: opts.batch_size,
    });

    // Progress reporter.
    let phase = Arc::new(Mutex::new(ScanPhase::Enumerating));
    let reporter_stop = Arc::new(AtomicBool::new(false));
    let reporter = {
        let ctx = ctx.clone();
        let stop = reporter_stop.clone();
        let phase = phase.clone();
        let on_progress = on_progress.clone();
        let root_display = prepared.root_display.clone();
        let interval = opts.progress_interval;
        std::thread::Builder::new()
            .name("sift-scan-progress".into())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    on_progress(snapshot(scan_id, &root_display, &ctx, *phase.lock().unwrap(), started));
                    std::thread::sleep(interval);
                }
            })
            .map_err(|e| AppError::Internal(format!("cannot start progress thread: {e}")))?
    };

    let mut walk_result = walker::walk(prepared.root.clone(), ctx.clone(), opts.threads, tx.clone());

    *phase.lock().unwrap() = ScanPhase::Finalizing;
    on_progress(snapshot(scan_id, &prepared.root_display, &ctx, ScanPhase::Finalizing, started));

    // Folder totals are only known once the walk has finished.
    let mut root_entry_id = None;
    let mut cancelled = false;
    let mut walk_error: Option<String> = None;
    match &mut walk_result {
        Ok(outcome) => {
            // Before the totals: files with several names must count once.
            let rows = links::settle(&mut outcome.dirs, std::mem::take(&mut outcome.files));
            ctx.counters.bytes.fetch_sub(rows.iter().map(|r| r.linked_bytes).sum(), Ordering::Relaxed);
            for chunk in rows.chunks(20_000) {
                if tx.send(WriteMsg::Links(chunk.to_vec())).is_err() {
                    break;
                }
            }
            root_entry_id = Some(outcome.root.id);
            cancelled = outcome.cancelled;
            for chunk in outcome.dirs.chunks(20_000) {
                let totals = chunk.iter().map(|d| d.total()).collect();
                if tx.send(WriteMsg::DirTotals(totals)).is_err() {
                    break;
                }
            }
        }
        Err(e) => walk_error = Some(e.to_string()),
    }
    drop(tx);
    let writer_result = writer.join().map_err(|_| AppError::Internal("database writer panicked".into()))?;

    reporter_stop.store(true, Ordering::Relaxed);
    let _ = reporter.join();

    let conn = db::open(db_path)?;
    let (root_size, root_files, root_dirs) = match &walk_result {
        Ok(o) => {
            let t = o.root.total();
            (t.size, t.file_count, t.dir_count)
        }
        Err(_) => (0, 0, 0),
    };
    let totals = ScanTotals {
        root_entry_id,
        id_last: ctx.next_id.load(Ordering::Relaxed) - 1,
        file_count: root_files,
        dir_count: root_dirs,
        total_size: root_size,
        error_count: ctx.counters.errors.load(Ordering::Relaxed),
    };

    let (status, message) = match (&writer_result, &walk_error) {
        (Err(e), _) => (ScanStatus::Failed, Some(format!("Could not save scan results: {e}"))),
        (Ok(_), Some(msg)) => (ScanStatus::Failed, Some(msg.clone())),
        (Ok(_), None) if cancelled => (ScanStatus::Cancelled, Some("Cancelled by user. Results are partial.".into())),
        (Ok(_), None) => (ScanStatus::Completed, None),
    };

    if status == ScanStatus::Failed {
        // Failed scans are not browsable; remove any partial rows.
        conn.execute(
            "DELETE FROM entries WHERE id >= ?1 AND scan_id = ?2",
            rusqlite::params![prepared.id_first, scan_id],
        )?;
    }
    db::finish_scan(&conn, scan_id, status, &totals, message.as_deref())?;
    if status != ScanStatus::Failed {
        match db::prune_superseded(&conn, scan_id) {
            Ok(n) if n > 0 => tracing::info!(scan_id, removed = n, "pruned superseded scan entries"),
            Ok(_) => {}
            Err(e) => tracing::warn!(scan_id, error = %e, "could not prune old scans"),
        }
    }

    tracing::info!(
        scan_id,
        status = status.as_str(),
        files = totals.file_count,
        dirs = totals.dir_count,
        bytes = totals.total_size,
        errors = totals.error_count,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "scan finished"
    );
    if let Err(WalkError::Root(..) | WalkError::NotADirectory(..)) = &walk_result {
        tracing::warn!(scan_id, "scan root could not be read");
    }
    db::get_scan(&conn, scan_id)
}

fn snapshot(scan_id: i64, root: &str, ctx: &WalkContext, phase: ScanPhase, started: Instant) -> ScanProgress {
    let c = &ctx.counters;
    ScanProgress {
        scan_id,
        root_path: root.to_string(),
        phase,
        files: c.files.load(Ordering::Relaxed),
        dirs: c.dirs.load(Ordering::Relaxed),
        bytes: c.bytes.load(Ordering::Relaxed),
        errors: c.errors.load(Ordering::Relaxed),
        current_path: c.current_path.lock().map(|s| s.clone()).unwrap_or_default(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        top_level: walker::top_level_snapshot(&ctx.top_level, 12),
    }
}

#[cfg(test)]
mod tests;
