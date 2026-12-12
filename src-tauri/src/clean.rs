//! Junk cleaning: deletes the files inside the locations `junk` measures, and empties the
//! Recycle Bin. With `removal`, the only code in Sift that deletes files.
//!
//! The UI names categories and nothing else; the locations are derived again here from the
//! list `junk::measure` uses, and each is rated again by the safety rules.
//! - Protected locations are never cleaned; Review locations only after the user confirms.
//! - Only what is inside a location is removed, never the location folder itself, and a
//!   location whose path looks wrong (a drive root, a profile folder, a TEMP variable that
//!   doesn't point at a temp folder) is left alone.
//! - Links and junctions are left alone and never followed.
//! - Temporary files created or changed in the last 24 hours are kept, because apps that
//!   are running may still need them. Files in use are skipped; Windows refuses to delete
//!   them anyway.
//! - Junk is deleted permanently. In the Recycle Bin it would still take the same space.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::junk::{self, Spec};
use crate::model::attr;
use crate::removal::Outcome;
use crate::safety::{self, Safety, SafetyLevel};
use crate::scan::walker::timestamps;

/// Temporary files newer than this are kept.
pub const KEEP_RECENT_TEMP_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanedLocation {
    pub category_id: &'static str,
    pub label: String,
    /// Empty for the Recycle Bin.
    pub path: String,
    pub outcome: Outcome,
    /// Files removed (items, for the Recycle Bin).
    pub files_removed: u64,
    pub bytes_freed: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanReport {
    pub locations: Vec<CleanedLocation>,
    pub files_removed: u64,
    pub bytes_freed: u64,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanProgress {
    /// The location being cleaned now.
    pub label: String,
    /// Running totals for the whole request.
    pub files_removed: u64,
    pub bytes_freed: u64,
}

pub struct Request<'a> {
    pub category_ids: &'a [String],
    pub acknowledge_review: bool,
    /// Only changes the wording of "access denied" results.
    pub elevated: bool,
    pub cancel: &'a AtomicBool,
    /// Window that owns anything Windows shows while emptying the Recycle Bin.
    pub owner: isize,
}

/// What cleaning one folder location did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Tally {
    pub files: u64,
    pub bytes: u64,
    /// Empty folders removed inside the location.
    pub dirs: u64,
    pub in_use: u64,
    pub denied: u64,
    pub recent: u64,
    pub failed: u64,
    pub last_error: Option<String>,
}

pub(crate) struct Rules<'a> {
    pub filter: Option<fn(&str) -> bool>,
    pub recursive: bool,
    /// Keep files and folders created or modified after this (Unix ms).
    pub keep_after_ms: Option<i64>,
    pub cancel: &'a AtomicBool,
}

fn is_reparse(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        md.file_attributes() & attr::REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        let _ = attr::REPARSE_POINT;
        md.file_type().is_symlink()
    }
}

fn is_recent(md: &fs::Metadata, rules: &Rules) -> bool {
    let Some(after) = rules.keep_after_ms else { return false };
    let (modified, created, _) = timestamps(md);
    modified.unwrap_or(0).max(created.unwrap_or(0)) > after
}

fn remove_file(path: &Path, md: &fs::Metadata) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && md.permissions().readonly() => {
            let mut p = md.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            fs::set_permissions(path, p)?;
            fs::remove_file(path)
        }
        r => r,
    }
}

fn count_error(t: &mut Tally, e: &std::io::Error) {
    match e.raw_os_error() {
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
        Some(32 | 33) => t.in_use += 1,
        // ERROR_ACCESS_DENIED: also what Windows says for a running program's file.
        Some(5) => t.denied += 1,
        // Already gone.
        Some(2 | 3) => {}
        _ => {
            t.failed += 1;
            t.last_error = Some(e.to_string());
        }
    }
}

/// Remove what `rules` allows inside `dir`, deepest first, without following links.
/// `dir` itself is never removed; empty folders inside it are, unless they are recent.
pub(crate) fn clean_dir(dir: &Path, rules: &Rules, t: &mut Tally, progress: &mut dyn FnMut(&Tally)) {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => return count_error(t, &e),
    };
    for item in rd {
        if rules.cancel.load(Ordering::Relaxed) {
            return;
        }
        let item = match item {
            Ok(i) => i,
            Err(e) => {
                count_error(t, &e);
                continue;
            }
        };
        // On Windows this describes the entry itself; links are not followed.
        let md = match item.metadata() {
            Ok(md) => md,
            Err(e) => {
                count_error(t, &e);
                continue;
            }
        };
        if is_reparse(&md) {
            continue; // links, junctions and cloud placeholders are left alone
        }
        let path = item.path();
        if md.is_dir() {
            if !rules.recursive {
                continue;
            }
            clean_dir(&path, rules, t, progress);
            // `md` was read before its contents went, so a folder removal can't make it look recent.
            if !rules.cancel.load(Ordering::Relaxed) && !is_recent(&md, rules) && fs::remove_dir(&path).is_ok() {
                t.dirs += 1;
            }
        } else {
            if let Some(f) = rules.filter {
                if !f(&item.file_name().to_string_lossy().to_lowercase()) {
                    continue;
                }
            }
            if is_recent(&md, rules) {
                t.recent += 1;
                continue;
            }
            match remove_file(&path, &md) {
                Ok(()) => {
                    t.files += 1;
                    t.bytes += md.len();
                    progress(t);
                }
                Err(e) => count_error(t, &e),
            }
        }
    }
}

/// Refuse locations that can't be what they claim, such as a TEMP variable pointing at a
/// profile or a drive root. Returns why, if refused.
pub(crate) fn implausible(category_id: &str, path: &Path, known: &safety::Known) -> Option<&'static str> {
    let p = safety::norm(&path.to_string_lossy());
    let parts: Vec<&str> = p.split('\\').filter(|c| !c.is_empty()).collect();
    if parts.len() < 2 {
        return Some("It is a drive root.");
    }
    let roots = [&known.windows, &known.program_data, &known.local_app_data, &known.app_data, &known.user_profile];
    if roots.iter().any(|r| !r.is_empty() && **r == p) || known.program_files.iter().any(|r| *r == p) {
        return Some("It is a Windows, program or profile folder, not a junk location.");
    }
    if category_id == "temp" && !parts.iter().rev().take(2).any(|c| matches!(*c, "temp" | "tmp")) {
        return Some("The TEMP variable doesn't point at a temp folder.");
    }
    None
}

fn summarize(t: &Tally, cancelled: bool, elevated: bool) -> (Outcome, Option<String>) {
    let mut left = Vec::new();
    if t.in_use > 0 {
        left.push(format!("{} in use", t.in_use));
    }
    if t.denied > 0 {
        left.push(if elevated {
            format!("{} refused by Windows", t.denied)
        } else {
            format!("{} in use or needing administrator rights", t.denied)
        });
    }
    if t.failed > 0 {
        left.push(format!("{} not removed ({})", t.failed, t.last_error.as_deref().unwrap_or("unknown error")));
    }
    let blocked = t.in_use + t.denied + t.failed;
    let mut notes = Vec::new();
    if !left.is_empty() {
        notes.push(format!("Left {}.", left.join(", ")));
    }
    if t.recent > 0 {
        notes.push(format!("Kept {} changed in the last 24 hours.", t.recent));
    }
    if cancelled {
        notes.push("Stopped before the end.".into());
    }
    let outcome = match (t.files > 0, blocked > 0 || cancelled) {
        (true, false) => Outcome::Removed,
        (true, true) => Outcome::Partial,
        (false, _) if t.failed > 0 => Outcome::Failed,
        (false, _) => Outcome::Skipped,
    };
    if t.files == 0 && blocked == 0 && t.recent == 0 && !cancelled {
        notes.push("Nothing to remove.".into());
    }
    (outcome, (!notes.is_empty()).then(|| notes.join(" ")))
}

fn now_ms() -> i64 {
    crate::db::now_ms()
}

/// Clean one folder location. None when there was nothing to report: the user left it out
/// (Review first, not included) or it held nothing at all.
fn clean_location(
    category_id: &'static str,
    spec: &Spec,
    sf: &Safety,
    req: &Request,
    progress: &mut dyn FnMut(CleanProgress),
) -> Option<CleanedLocation> {
    let path = spec.path.to_string_lossy().into_owned();
    let done = |outcome, files_removed, bytes_freed, message: Option<String>| CleanedLocation {
        category_id,
        label: spec.label.clone(),
        path: path.clone(),
        outcome,
        files_removed,
        bytes_freed,
        message,
    };
    match sf.level {
        SafetyLevel::Protected => return Some(done(Outcome::Skipped, 0, 0, Some(sf.reason.to_string()))),
        SafetyLevel::Review if !req.acknowledge_review => return None,
        _ => {}
    }
    if let Some(why) = implausible(category_id, &spec.path, safety::known()) {
        return Some(done(Outcome::Skipped, 0, 0, Some(format!("Left alone: {why}"))));
    }
    let rules = Rules {
        filter: spec.filter,
        recursive: spec.recursive,
        keep_after_ms: (category_id == "temp").then(|| now_ms() - KEEP_RECENT_TEMP_MS),
        cancel: req.cancel,
    };
    let mut t = Tally::default();
    let label = spec.label.clone();
    let mut last = std::time::Instant::now();
    progress(CleanProgress { label: label.clone(), files_removed: 0, bytes_freed: 0 });
    clean_dir(&spec.path, &rules, &mut t, &mut |t: &Tally| {
        if last.elapsed().as_millis() >= 100 {
            last = std::time::Instant::now();
            progress(CleanProgress { label: label.clone(), files_removed: t.files, bytes_freed: t.bytes });
        }
    });
    let cancelled = req.cancel.load(Ordering::Relaxed);
    if t == Tally::default() && !cancelled {
        return None;
    }
    let (outcome, message) = summarize(&t, cancelled, req.elevated);
    Some(done(outcome, t.files, t.bytes, message))
}

#[cfg(windows)]
fn empty_recycle_bin(owner: isize) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW};
    // SAFETY: a null root empties the Recycle Bin on every drive.
    let hr = unsafe { SHEmptyRecycleBinW(owner as _, std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
    if hr < 0 { Err(format!("Windows could not empty the Recycle Bin (error {hr:#x}).")) } else { Ok(()) }
}

#[cfg(not(windows))]
fn empty_recycle_bin(_: isize) -> Result<(), String> {
    Err("The Recycle Bin is only available on Windows.".into())
}

/// Empty the Recycle Bin. None when it was left out or already empty.
fn clean_recycle_bin(req: &Request, progress: &mut dyn FnMut(CleanProgress)) -> Option<CleanedLocation> {
    let label = "Recycle Bin (all drives)".to_string();
    let done = |outcome, files_removed, bytes_freed, message: Option<String>| CleanedLocation {
        category_id: "recycleBin",
        label: label.clone(),
        path: String::new(),
        outcome,
        files_removed,
        bytes_freed,
        message,
    };
    let sf = junk::recycle_bin_safety();
    if sf.level == SafetyLevel::Protected {
        return Some(done(Outcome::Skipped, 0, 0, Some(sf.reason.to_string())));
    }
    if sf.level == SafetyLevel::Review && !req.acknowledge_review {
        return None;
    }
    let (items, bytes, ok) = junk::query_recycle_bin();
    if !ok {
        return Some(done(Outcome::Failed, 0, 0, Some("Windows didn't report what the Recycle Bin holds.".into())));
    }
    if items == 0 {
        return None;
    }
    progress(CleanProgress { label: label.clone(), files_removed: 0, bytes_freed: 0 });
    let result = empty_recycle_bin(req.owner);
    let (items_after, bytes_after, _) = junk::query_recycle_bin();
    let removed = items.saturating_sub(items_after);
    let freed = bytes.saturating_sub(bytes_after);
    Some(match (result, items_after) {
        (Ok(()), 0) => done(Outcome::Removed, removed, freed, None),
        (_, _) if removed > 0 => done(Outcome::Partial, removed, freed, Some(format!("{items_after} items are still in the Recycle Bin."))),
        (Err(e), _) => done(Outcome::Failed, 0, 0, Some(e)),
        (Ok(()), _) => done(Outcome::Failed, 0, 0, Some("The Recycle Bin wasn't emptied.".into())),
    })
}

/// Record a cleaned location in the removal log (File > Removal history).
pub fn log(conn: &rusqlite::Connection, r: &CleanedLocation) -> AppResult<()> {
    let path = if r.path.is_empty() { r.label.clone() } else { r.path.clone() };
    let unit = if r.category_id == "recycleBin" { "items" } else { "files" };
    let mut message = format!("Junk Cleaner, {}: {} {unit} removed.", r.label, r.files_removed);
    if let Some(m) = &r.message {
        message.push(' ');
        message.push_str(m);
    }
    conn.execute(
        "INSERT INTO removal_log (at_ms, scan_id, path, kind, bytes, mode, outcome, message)
         VALUES (?1, NULL, ?2, ?3, ?4, 'permanent', ?5, ?6)",
        rusqlite::params![
            now_ms(),
            path,
            crate::model::EntryKind::Directory.to_db(),
            r.bytes_freed as i64,
            r.outcome.as_str(),
            message
        ],
    )?;
    Ok(())
}

/// Clean the chosen categories. `logged` is called once per location as soon as it is done;
/// locations that were left out or held nothing are not reported.
pub fn clean(req: &Request, progress: &mut dyn FnMut(CleanProgress), logged: &mut dyn FnMut(&CleanedLocation)) -> AppResult<CleanReport> {
    if req.category_ids.is_empty() {
        return Err(AppError::InvalidInput("Choose at least one category to clean.".into()));
    }
    let mut chosen = Vec::new();
    for id in req.category_ids {
        let Some(&(cid, _, _)) = junk::CATEGORIES.iter().find(|(c, _, _)| *c == id.as_str()) else {
            return Err(AppError::InvalidInput(format!("Unknown junk category: {id}")));
        };
        if !chosen.contains(&cid) {
            chosen.push(cid);
        }
    }
    let cancelled = || req.cancel.load(Ordering::Relaxed);
    let mut locations: Vec<CleanedLocation> = Vec::new();
    for cid in chosen {
        let work: Vec<Option<(Spec, Safety)>> = if cid == "recycleBin" { vec![None] } else { junk::locations(cid).into_iter().map(Some).collect() };
        for loc in work {
            if cancelled() {
                break;
            }
            let (files, bytes) = (locations.iter().map(|l| l.files_removed).sum::<u64>(), locations.iter().map(|l| l.bytes_freed).sum::<u64>());
            let mut overall = |p: CleanProgress| progress(CleanProgress { files_removed: files + p.files_removed, bytes_freed: bytes + p.bytes_freed, ..p });
            let r = match &loc {
                None => clean_recycle_bin(req, &mut overall),
                Some((spec, sf)) => clean_location(cid, spec, sf, req, &mut overall),
            };
            if let Some(r) = r {
                logged(&r);
                locations.push(r);
            }
        }
    }
    Ok(CleanReport {
        files_removed: locations.iter().map(|l| l.files_removed).sum(),
        bytes_freed: locations.iter().map(|l| l.bytes_freed).sum(),
        cancelled: req.cancel.load(Ordering::Relaxed),
        locations,
    })
}

#[cfg(test)]
mod tests;
