//! Typed data model shared by the scanner, the database layer and the IPC layer.

use serde::Serialize;

use crate::categories::Category;

/// Windows file attribute bits we care about (see `FILE_ATTRIBUTE_*`).
pub mod attr {
    pub const READONLY: u32 = 0x1;
    pub const HIDDEN: u32 = 0x2;
    pub const SYSTEM: u32 = 0x4;
    #[cfg_attr(windows, allow(dead_code))]
    pub const DIRECTORY: u32 = 0x10;
    #[cfg_attr(not(windows), allow(dead_code))]
    pub const REPARSE_POINT: u32 = 0x400;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    File,
    Directory,
    /// Symbolic link, junction or mount point. Recorded, never traversed.
    Link,
}

impl EntryKind {
    pub fn to_db(self) -> i64 {
        match self {
            EntryKind::File => 0,
            EntryKind::Directory => 1,
            EntryKind::Link => 2,
        }
    }
    pub fn from_db(v: i64) -> Self {
        match v {
            1 => EntryKind::Directory,
            2 => EntryKind::Link,
            _ => EntryKind::File,
        }
    }
}

/// Whether the scanner was able to read the entry (relevant for directories).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AccessStatus {
    Ok,
    Denied,
    Error,
}

impl AccessStatus {
    pub fn to_db(self) -> i64 {
        match self {
            AccessStatus::Ok => 0,
            AccessStatus::Denied => 1,
            AccessStatus::Error => 2,
        }
    }
    pub fn from_db(v: i64) -> Self {
        match v {
            1 => AccessStatus::Denied,
            2 => AccessStatus::Error,
            _ => AccessStatus::Ok,
        }
    }
}

/// Whether the scanner looked inside the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanState {
    /// Fully scanned (or a file, which needs no traversal).
    Scanned,
    /// A link / reparse point that was deliberately not followed.
    NotFollowed,
    /// The scan was cancelled before this directory was reached.
    NotScanned,
}

impl ScanState {
    pub fn to_db(self) -> i64 {
        match self {
            ScanState::Scanned => 0,
            ScanState::NotFollowed => 1,
            ScanState::NotScanned => 2,
        }
    }
    pub fn from_db(v: i64) -> Self {
        match v {
            1 => ScanState::NotFollowed,
            2 => ScanState::NotScanned,
            _ => ScanState::Scanned,
        }
    }
}

/// A row produced by the scanner and written to SQLite.
#[derive(Debug, Clone)]
pub struct EntryRecord {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub kind: EntryKind,
    pub extension: Option<String>,
    pub size: u64,
    pub modified_ms: Option<i64>,
    pub created_ms: Option<i64>,
    pub attributes: u32,
    pub scan_state: ScanState,
    pub depth: u32,
}

/// Entry as returned to the frontend.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryDto {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub kind: EntryKind,
    pub extension: Option<String>,
    pub category: Category,
    pub size: u64,
    /// Descendant file count (directories only).
    pub file_count: u64,
    /// Descendant directory count (directories only).
    pub dir_count: u64,
    /// Direct child count (directories only).
    pub child_count: u64,
    pub modified_ms: Option<i64>,
    pub created_ms: Option<i64>,
    pub attributes: u32,
    pub hidden: bool,
    pub system: bool,
    pub read_only: bool,
    pub scan_state: ScanState,
    pub access: AccessStatus,
    /// Folders: descendant bytes per file category, in `Category::FILE_CATEGORIES` order
    /// (video, audio, image, document, archive, executable, code, data, system). The rest
    /// of `size` is "other". Zero for files and for scans made before schema v3.
    pub category_bytes: [u64; 9],
    /// Hard links (scan/links.rs): bytes left out of `size` because the same file is counted
    /// at another of its names. Folders: the sum below them.
    pub linked_bytes: u64,
    /// Set on every name of a file that had several when scanned; the same for each.
    pub link_group: Option<i64>,
    /// Rule-based safety guidance; filled in once the entry's full path is known.
    pub safety: Option<crate::safety::Safety>,
}

impl EntryDto {
    /// What the disk reports for this item: every name of a hard-linked file at full size.
    pub fn full_size(&self) -> u64 {
        self.size + self.linked_bytes
    }

    /// Attach safety guidance computed from the entry's absolute path.
    pub fn with_path(mut self, path: &std::path::Path) -> Self {
        self.safety = Some(crate::safety::classify(&path.to_string_lossy(), self.kind, self.attributes));
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanStatus {
    Running,
    Completed,
    Cancelled,
    Failed,
}

impl ScanStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ScanStatus::Running => "running",
            ScanStatus::Completed => "completed",
            ScanStatus::Cancelled => "cancelled",
            ScanStatus::Failed => "failed",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "running" => ScanStatus::Running,
            "completed" => ScanStatus::Completed,
            "cancelled" => ScanStatus::Cancelled,
            _ => ScanStatus::Failed,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub id: i64,
    pub root_path: String,
    pub root_entry_id: Option<i64>,
    pub status: ScanStatus,
    pub started_at_ms: i64,
    pub finished_at_ms: Option<i64>,
    pub file_count: u64,
    pub dir_count: u64,
    pub total_size: u64,
    pub error_count: u64,
    pub elevated: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanPhase {
    Enumerating,
    Finalizing,
}

/// Live, partial size of a top-level item while a scan is running.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialItem {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub scan_id: i64,
    pub root_path: String,
    pub phase: ScanPhase,
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub errors: u64,
    pub current_path: String,
    pub elapsed_ms: u64,
    pub top_level: Vec<PartialItem>,
}

/// Events streamed to the frontend over a Tauri channel while a scan runs.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ScanEvent {
    Progress(ScanProgress),
    Finished(ScanSummary),
}

/// Treemap node: an entry plus (for directories) a size-limited set of children.
/// Children that were cut off are aggregated into `others` so the areas stay exact.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    pub entry: EntryDto,
    pub children: Vec<TreeNode>,
    pub others: Option<Aggregate>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Aggregate {
    pub count: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildrenPage {
    pub items: Vec<EntryDto>,
    pub total: u64,
    pub offset: u64,
}

/// Metadata re-read from disk at inspection time (never cached).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveInfo {
    pub exists: bool,
    pub size: Option<u64>,
    pub allocated_size: Option<u64>,
    pub modified_ms: Option<i64>,
    pub changed_since_scan: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryDetails {
    pub entry: EntryDto,
    pub path: String,
    pub parent_path: Option<String>,
    pub ancestors: Vec<Crumb>,
    pub live: LiveInfo,
    /// Other names of this file in the scan, the counted one first (at most 20).
    pub other_names: Vec<LinkName>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkName {
    pub entry_id: i64,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub entry: EntryDto,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    /// Root path, e.g. `C:\`.
    pub root: String,
    pub letter: String,
    pub label: Option<String>,
    pub filesystem: Option<String>,
    pub drive_type: DriveType,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub available: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DriveType {
    Fixed,
    Removable,
    /// A phone, tablet or camera, read through `phone.rs`.
    Phone,
    Network,
    Optical,
    RamDisk,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub elevated: bool,
    pub database_path: String,
    pub version: String,
    /// Built with the `vorp` feature: VORP sign-in and in-app updates are available.
    pub vorp: bool,
}

/// Convert a Windows FILETIME (100ns ticks since 1601-01-01) to Unix milliseconds.
pub fn filetime_to_unix_ms(ft: u64) -> Option<i64> {
    if ft == 0 {
        return None;
    }
    const EPOCH_DIFF_MS: i64 = 11_644_473_600_000;
    Some((ft / 10_000) as i64 - EPOCH_DIFF_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filetime_conversion() {
        assert_eq!(filetime_to_unix_ms(0), None);
        // 1970-01-01T00:00:00Z
        assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000), Some(0));
    }
}
