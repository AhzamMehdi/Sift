//! Parallel, cancellable, read-only directory traversal.
//!
//! - Worker threads pull directories from a shared LIFO stack (depth-first keeps the
//!   pending set small). Directory enumeration is blocking I/O, so OS threads are used
//!   rather than async tasks.
//! - Names, sizes and dates come from the directory listing itself (`listing.rs`); no file
//!   is opened and no content is read.
//! - Name-surrogate reparse points (symbolic links, junctions, volume mount points) are
//!   recorded as `Link` and never followed, which rules out cycles and double counting.
//! - Records stream to the database writer through a bounded channel (back-pressure keeps
//!   memory flat). Kept in memory: directory nodes, as atomic size accumulators, and each
//!   file's ID where the drive has them, to count hard-linked files once (`links.rs`).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Condvar, Mutex};

use crate::categories::{Category, extension_of};
use crate::db::{CAT_SLOTS, DirTotal, WriteMsg};
use crate::model::*;
use super::links::FileRef;
use super::listing::{self, Lister};

/// In-memory accumulator for one directory.
pub struct DirNode {
    pub id: i64,
    /// The folder's own name; for the scan root, its full path.
    pub name: Box<str>,
    pub parent: Option<Arc<DirNode>>,
    /// Sum of all descendant file sizes discovered so far.
    pub size: AtomicU64,
    /// Descendant bytes counted at another name of the same file (see `links.rs`).
    pub linked: AtomicU64,
    /// Descendant bytes per file category, in `Category::FILE_CATEGORIES` order.
    pub cats: [AtomicU64; CAT_SLOTS],
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub children: AtomicU64,
    pub access: Mutex<AccessStatus>,
    pub scanned: AtomicBool,
}

impl DirNode {
    fn new(id: i64, name: &str, parent: Option<Arc<DirNode>>) -> Arc<Self> {
        Arc::new(DirNode {
            id,
            name: name.into(),
            parent,
            size: AtomicU64::new(0),
            linked: AtomicU64::new(0),
            cats: Default::default(),
            files: AtomicU64::new(0),
            dirs: AtomicU64::new(0),
            children: AtomicU64::new(0),
            access: Mutex::new(AccessStatus::Ok),
            scanned: AtomicBool::new(false),
        })
    }

    /// Add a directory's own (non-recursive) contribution to it and all its ancestors.
    fn propagate(self: &Arc<Self>, bytes: u64, cats: [u64; CAT_SLOTS], files: u64, dirs: u64) {
        let mut cur: Option<&DirNode> = Some(self);
        while let Some(n) = cur {
            n.size.fetch_add(bytes, Ordering::Relaxed);
            for (slot, add) in n.cats.iter().zip(cats) {
                if add > 0 {
                    slot.fetch_add(add, Ordering::Relaxed);
                }
            }
            n.files.fetch_add(files, Ordering::Relaxed);
            n.dirs.fetch_add(dirs, Ordering::Relaxed);
            cur = n.parent.as_deref();
        }
    }

    pub fn total(&self) -> DirTotal {
        DirTotal {
            id: self.id,
            size: self.size.load(Ordering::Relaxed),
            linked_bytes: self.linked.load(Ordering::Relaxed),
            cats: std::array::from_fn(|i| self.cats[i].load(Ordering::Relaxed)),
            file_count: self.files.load(Ordering::Relaxed),
            dir_count: self.dirs.load(Ordering::Relaxed),
            child_count: self.children.load(Ordering::Relaxed),
            access: *self.access.lock().unwrap_or_else(|e| e.into_inner()),
            scan_state: if self.scanned.load(Ordering::Relaxed) { ScanState::Scanned } else { ScanState::NotScanned },
        }
    }
}

/// Live counters, readable from the progress reporter while workers run.
#[derive(Default)]
pub struct Counters {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub current_path: Mutex<String>,
}

/// Items directly under the scan root, kept for live partial results.
#[derive(Default)]
pub struct TopLevel {
    pub dirs: Mutex<Vec<(String, Arc<DirNode>)>>,
    pub root_files_bytes: AtomicU64,
}

pub struct WalkContext {
    pub cancel: Arc<AtomicBool>,
    pub counters: Arc<Counters>,
    pub top_level: Arc<TopLevel>,
    pub next_id: AtomicI64,
    pub batch_size: usize,
}

struct Job {
    node: Arc<DirNode>,
    path: PathBuf,
    depth: u32,
}

#[derive(Default)]
struct QueueState {
    stack: Vec<Job>,
    /// Jobs pushed but not yet finished (queued + in progress).
    pending: usize,
}

struct WorkQueue {
    state: Mutex<QueueState>,
    cv: Condvar,
}

impl WorkQueue {
    fn push(&self, job: Job) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.pending += 1;
        st.stack.push(job);
        drop(st);
        self.cv.notify_one();
    }

    /// Next job, or `None` once everything is done or the scan was cancelled.
    fn pop(&self, cancel: &AtomicBool) -> Option<Job> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(job) = st.stack.pop() {
                return Some(job);
            }
            if st.pending == 0 {
                return None;
            }
            st = self.cv.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn finish(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.pending -= 1;
        let done = st.pending == 0;
        drop(st);
        if done {
            self.cv.notify_all();
        }
    }

    fn wake_all(&self) {
        self.cv.notify_all();
    }

    fn drain(&self) -> Vec<Job> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut st.stack)
    }
}

pub struct WalkOutcome {
    pub root: Arc<DirNode>,
    pub cancelled: bool,
    /// Every directory node created during the walk.
    pub dirs: Vec<Arc<DirNode>>,
    /// Every non-empty file whose ID is known.
    pub files: Vec<FileRef>,
}

#[derive(Debug, thiserror::Error)]
pub enum WalkError {
    #[error("cannot read scan root {0}: {1}")]
    Root(String, std::io::Error),
    #[error("scan root is not a directory: {0}")]
    NotADirectory(String),
    #[error("database writer stopped unexpectedly")]
    WriterGone,
}

pub(crate) fn timestamps(md: &fs::Metadata) -> (Option<i64>, Option<i64>, u32) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        (
            filetime_to_unix_ms(md.last_write_time()),
            filetime_to_unix_ms(md.creation_time()),
            md.file_attributes(),
        )
    }
    #[cfg(not(windows))]
    {
        let to_ms = |t: std::io::Result<std::time::SystemTime>| {
            t.ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
        };
        let mut attrs = 0;
        if md.is_dir() {
            attrs |= attr::DIRECTORY;
        }
        (to_ms(md.modified()), to_ms(md.created()), attrs)
    }
}

fn access_of(e: &std::io::Error) -> AccessStatus {
    if e.kind() == std::io::ErrorKind::PermissionDenied { AccessStatus::Denied } else { AccessStatus::Error }
}

/// Walk `root`, streaming records to `sink`. Blocks until the walk finishes or is cancelled.
pub fn walk(root: PathBuf, ctx: Arc<WalkContext>, threads: usize, sink: SyncSender<WriteMsg>) -> Result<WalkOutcome, WalkError> {
    let root_display = root.to_string_lossy().into_owned();
    let on_phone = crate::phone::is_phone_path(&root_display);
    let (modified_ms, created_ms, attributes) = if on_phone {
        (None, None, attr::DIRECTORY)
    } else {
        let md = fs::metadata(&root).map_err(|e| WalkError::Root(root_display.clone(), e))?;
        if !md.is_dir() {
            return Err(WalkError::NotADirectory(root_display));
        }
        timestamps(&md)
    };
    // A phone answers one request at a time.
    let threads = if on_phone { 1 } else { threads };
    let root_id = ctx.next_id.fetch_add(1, Ordering::Relaxed);
    let root_node = DirNode::new(root_id, &root_display, None);
    sink.send(WriteMsg::Entries(vec![EntryRecord {
        id: root_id,
        parent_id: None,
        name: root_display.clone(),
        kind: EntryKind::Directory,
        extension: None,
        size: 0,
        modified_ms,
        created_ms,
        attributes,
        scan_state: ScanState::Scanned,
        depth: 0,
    }]))
    .map_err(|_| WalkError::WriterGone)?;
    ctx.counters.dirs.fetch_add(1, Ordering::Relaxed);

    let queue = Arc::new(WorkQueue { state: Mutex::new(QueueState::default()), cv: Condvar::new() });
    queue.push(Job { node: root_node.clone(), path: root.clone(), depth: 0 });

    let with_ids = !on_phone && listing::has_file_ids(&root);
    let phone_root = on_phone.then(|| root_display.clone());
    let writer_gone = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::with_capacity(threads);
    for i in 0..threads.max(1) {
        let queue = queue.clone();
        let ctx = ctx.clone();
        let sink = sink.clone();
        let writer_gone = writer_gone.clone();
        let phone_root = phone_root.clone();
        let handle = std::thread::Builder::new()
            .name(format!("sift-scan-{i}"))
            .spawn(move || worker(queue, ctx, sink, writer_gone, with_ids, phone_root))
            .expect("failed to spawn scan worker thread");
        handles.push(handle);
    }

    let mut dirs = vec![root_node.clone()];
    let mut files = Vec::new();
    for h in handles {
        match h.join() {
            Ok(local) => {
                dirs.extend(local.dirs);
                files.extend(local.files);
            }
            Err(_) => {
                tracing::error!("scan worker panicked");
                ctx.counters.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    // Directories still queued when a cancel arrived keep `scanned == false`,
    // so their totals are written as NotScanned.
    drop(queue.drain());

    if writer_gone.load(Ordering::Relaxed) {
        return Err(WalkError::WriterGone);
    }
    let cancelled = ctx.cancel.load(Ordering::Relaxed);
    if on_phone && !cancelled {
        // Unplugged or locked halfway, the rest would look empty: fail rather than save that.
        crate::phone::check_connected(&root_display).map_err(|e| WalkError::Root(root_display, e))?;
    }
    Ok(WalkOutcome { root: root_node, cancelled, dirs, files })
}

/// What one worker thread found.
#[derive(Default)]
struct Found {
    dirs: Vec<Arc<DirNode>>,
    files: Vec<FileRef>,
}

fn worker(
    queue: Arc<WorkQueue>,
    ctx: Arc<WalkContext>,
    sink: SyncSender<WriteMsg>,
    writer_gone: Arc<AtomicBool>,
    with_ids: bool,
    phone_root: Option<String>,
) -> Found {
    let mut found = Found::default();
    let mut lister = match phone_root {
        Some(root) => Lister::for_phone(&root, ctx.cancel.clone()),
        None => Lister::new(with_ids),
    };
    let mut batch: Vec<EntryRecord> = Vec::with_capacity(ctx.batch_size);

    let flush = |batch: &mut Vec<EntryRecord>| -> bool {
        if batch.is_empty() {
            return true;
        }
        let out = std::mem::replace(batch, Vec::with_capacity(ctx.batch_size));
        sink.send(WriteMsg::Entries(out)).is_ok()
    };

    while let Some(job) = queue.pop(&ctx.cancel) {
        process_dir(&job, &ctx, &queue, &mut lister, &mut batch, &mut found);
        if batch.len() >= ctx.batch_size && !flush(&mut batch) {
            writer_gone.store(true, Ordering::Relaxed);
            ctx.cancel.store(true, Ordering::Relaxed);
            queue.wake_all();
        }
        queue.finish();
        if ctx.cancel.load(Ordering::Relaxed) {
            queue.wake_all();
        }
    }
    if !flush(&mut batch) {
        writer_gone.store(true, Ordering::Relaxed);
    }
    found
}

fn process_dir(
    job: &Job,
    ctx: &WalkContext,
    queue: &WorkQueue,
    lister: &mut Lister,
    batch: &mut Vec<EntryRecord>,
    found: &mut Found,
) {
    if let Ok(mut cur) = ctx.counters.current_path.try_lock() {
        cur.clear();
        cur.push_str(&job.path.to_string_lossy());
    }

    let (items, unreadable) = match lister.list(&job.path) {
        Ok(x) => x,
        Err(e) => {
            tracing::debug!(path = %job.path.display(), error = %e, "cannot read directory");
            *job.node.access.lock().unwrap_or_else(|e| e.into_inner()) = access_of(&e);
            job.node.scanned.store(true, Ordering::Relaxed);
            ctx.counters.errors.fetch_add(1, Ordering::Relaxed);
            return;
        }
    };
    ctx.counters.errors.fetch_add(unreadable, Ordering::Relaxed);

    let is_root = job.node.parent.is_none();
    let mut local_bytes = 0u64;
    let mut local_cats = [0u64; CAT_SLOTS];
    let mut local_files = 0u64;
    let mut local_dirs_count = 0u64;
    let mut children = 0u64;

    for item in items {
        children += 1;
        let name = item.name.to_string_lossy().into_owned();
        let (modified_ms, created_ms, attributes) = (item.modified_ms, item.created_ms, item.attributes);
        let id = ctx.next_id.fetch_add(1, Ordering::Relaxed);

        if item.kind == EntryKind::Link {
            // Symlink / junction / mount point: record, never follow.
            batch.push(EntryRecord {
                id,
                parent_id: Some(job.node.id),
                name,
                kind: EntryKind::Link,
                extension: None,
                size: 0,
                modified_ms,
                created_ms,
                attributes,
                scan_state: ScanState::NotFollowed,
                depth: job.depth + 1,
            });
        } else if item.kind == EntryKind::Directory {
            let child = DirNode::new(id, &name, Some(job.node.clone()));
            if is_root {
                ctx.top_level.dirs.lock().unwrap_or_else(|e| e.into_inner()).push((name.clone(), child.clone()));
            }
            batch.push(EntryRecord {
                id,
                parent_id: Some(job.node.id),
                name,
                kind: EntryKind::Directory,
                extension: None,
                size: 0,
                modified_ms,
                created_ms,
                attributes,
                // Corrected from the in-memory node when totals are written.
                scan_state: ScanState::NotScanned,
                depth: job.depth + 1,
            });
            local_dirs_count += 1;
            found.dirs.push(child.clone());
            queue.push(Job { node: child, path: job.path.join(&item.name), depth: job.depth + 1 });
        } else {
            let size = item.size;
            local_bytes += size;
            local_files += 1;
            let extension = extension_of(&name);
            let slot = Category::for_extension(extension.as_deref()).bytes_slot();
            if let Some(slot) = slot {
                local_cats[slot] += size;
            }
            if let (Some(file_id), 1..) = (item.file_id, size) {
                found.files.push(FileRef { file_id, entry_id: id, dir_id: job.node.id, size, slot: slot.map(|s| s as u8) });
            }
            batch.push(EntryRecord {
                id,
                parent_id: Some(job.node.id),
                name,
                kind: EntryKind::File,
                extension,
                size,
                modified_ms,
                created_ms,
                attributes,
                scan_state: ScanState::Scanned,
                depth: job.depth + 1,
            });
        }
    }

    job.node.children.store(children, Ordering::Relaxed);
    job.node.scanned.store(true, Ordering::Relaxed);
    job.node.propagate(local_bytes, local_cats, local_files, local_dirs_count);
    if is_root {
        ctx.top_level.root_files_bytes.fetch_add(local_bytes, Ordering::Relaxed);
    }
    ctx.counters.files.fetch_add(local_files, Ordering::Relaxed);
    ctx.counters.dirs.fetch_add(local_dirs_count, Ordering::Relaxed);
    ctx.counters.bytes.fetch_add(local_bytes, Ordering::Relaxed);
}

/// Snapshot of the largest items under the root so far (for live partial results).
pub fn top_level_snapshot(top: &TopLevel, limit: usize) -> Vec<PartialItem> {
    let mut items: Vec<PartialItem> = top
        .dirs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(name, node)| PartialItem { name: name.clone(), size: node.size.load(Ordering::Relaxed), is_dir: true })
        .collect();
    let files = top.root_files_bytes.load(Ordering::Relaxed);
    if files > 0 {
        items.push(PartialItem { name: "Files in root".into(), size: files, is_dir: false });
    }
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items.truncate(limit);
    items
}

