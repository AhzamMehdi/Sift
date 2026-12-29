//! Counts each hard-linked file once.
//!
//! One file can have several names in different folders (Windows does this heavily between
//! `WinSxS` and `System32`). Each name reports the file's whole size, so adding them up
//! counts it several times over. After the walk, one name of each such file keeps its size;
//! the others count as 0 and their size moves to `linked_bytes`, on them and on every folder
//! above them. For any file or folder, `size + linked_bytes` is therefore what a plain
//! listing adds up to, which is what removal compares with the disk.
//!
//! The name that counts doesn't depend on the order the scan threads ran in: names outside
//! `WinSxS` come first, then the least deeply nested, then alphabetical order.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use super::walker::DirNode;

/// One name of a non-empty file, as the walk found it.
pub struct FileRef {
    pub file_id: u64,
    pub entry_id: i64,
    pub dir_id: i64,
    pub size: u64,
    /// Its category's place in `DirNode::cats`.
    pub slot: Option<u8>,
}

/// A name of a file that has several.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRow {
    pub entry_id: i64,
    /// The same for every name of one file: the entry id of the name that counts.
    pub group: i64,
    /// Bytes counted at another name instead; 0 for the name that counts.
    pub linked_bytes: u64,
}

fn rank(dir: &DirNode) -> (bool, usize, String) {
    let mut names = Vec::new();
    let mut cur = Some(dir);
    while let Some(d) = cur {
        names.push(d.name.to_lowercase());
        cur = d.parent.as_deref();
    }
    // The scanned folder's own name is a full path, so look at each part of it.
    let in_store = names.iter().any(|n| n.split('\\').any(|part| part == "winsxs"));
    names.reverse();
    (in_store, names.len(), names.join("\\"))
}

/// Find files with several names and take all but one out of the folder totals.
/// Sorts `dirs` by id.
pub fn settle(dirs: &mut [Arc<DirNode>], mut files: Vec<FileRef>) -> Vec<LinkRow> {
    // Entry ids follow listing order within a folder, so ties there are alphabetical.
    files.sort_unstable_by_key(|f| (f.file_id, f.entry_id));
    dirs.sort_unstable_by_key(|d| d.id);
    let dir_of = |f: &FileRef| dirs.binary_search_by_key(&f.dir_id, |d| d.id).ok().map(|i| &dirs[i]);

    let mut rows = Vec::new();
    for names in files.chunk_by(|a, b| a.file_id == b.file_id).filter(|g| g.len() > 1) {
        let Some(counted) = names.iter().min_by_key(|f| (dir_of(f).map(|d| rank(d)), f.entry_id)) else { continue };
        for f in names {
            let extra = f.entry_id != counted.entry_id;
            if extra {
                if let Some(dir) = dir_of(f) {
                    dir.uncount(f.size, f.slot);
                }
            }
            rows.push(LinkRow { entry_id: f.entry_id, group: counted.entry_id, linked_bytes: if extra { f.size } else { 0 } });
        }
    }
    rows
}

impl DirNode {
    /// Move `bytes` from counted to linked, here and in every folder above.
    fn uncount(&self, bytes: u64, slot: Option<u8>) {
        let mut cur = Some(self);
        while let Some(d) = cur {
            d.size.fetch_sub(bytes, Relaxed);
            d.linked.fetch_add(bytes, Relaxed);
            if let Some(s) = slot {
                d.cats[s as usize].fetch_sub(bytes, Relaxed);
            }
            cur = d.parent.as_deref();
        }
    }
}
