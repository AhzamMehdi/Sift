//! Reads one folder's listing, with each file's ID where the drive provides one.
//!
//! On a local NTFS drive the listing carries every file's ID at no extra cost, and names
//! with the same ID are hard links to one file (see `links.rs`). No file is opened. Other
//! drives (and any folder that can't be listed this way) use the standard library's
//! listing, without IDs.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::walker::timestamps;
use crate::model::EntryKind;
use crate::phone::{self, Phone};

pub struct Item {
    pub name: OsString,
    pub kind: EntryKind,
    pub size: u64,
    pub modified_ms: Option<i64>,
    pub created_ms: Option<i64>,
    pub attributes: u32,
    /// Unique on its volume; `None` when unknown.
    pub file_id: Option<u64>,
}

/// Lists folders for one scan thread.
pub struct Lister {
    with_ids: bool,
    /// Set when scanning a phone; the error is why it could not be opened.
    phone: Option<Result<Phone, String>>,
    /// `u64` so the records Windows writes are aligned.
    #[cfg(windows)]
    buf: Vec<u64>,
}

impl Lister {
    /// `with_ids`: the result of `has_file_ids` for the scanned folder.
    pub fn new(with_ids: bool) -> Self {
        Lister {
            with_ids,
            phone: None,
            #[cfg(windows)]
            buf: if with_ids { vec![0; 8 * 1024] } else { Vec::new() },
        }
    }

    /// For a storage of a phone. Call it on the thread that will use it.
    pub fn for_phone(root: &str, cancel: Arc<AtomicBool>) -> Self {
        Lister { phone: Some(phone::connect(root, phone::Access::Read, cancel).map_err(|e| e.to_string())), ..Self::new(false) }
    }

    /// Everything in `dir`. Items that can't be read are left out; the count says how many.
    pub fn list(&mut self, dir: &Path) -> io::Result<(Vec<Item>, u64)> {
        match &self.phone {
            Some(Ok(phone)) => return phone.list(dir),
            Some(Err(e)) => return Err(io::Error::other(e.clone())),
            None => {}
        }
        #[cfg(windows)]
        if self.with_ids {
            if let Ok(items) = windows_impl::list_with_ids(dir, &mut self.buf) {
                return Ok((items, 0));
            }
        }
        list_std(dir)
    }
}

fn list_std(dir: &Path) -> io::Result<(Vec<Item>, u64)> {
    let mut items = Vec::new();
    let mut errors = 0;
    for entry in fs::read_dir(dir)? {
        // On Windows `DirEntry::metadata()` comes from the listing itself.
        let (entry, md) = match entry.and_then(|e| e.metadata().map(|m| (e, m))) {
            Ok(x) => x,
            Err(e) => {
                tracing::debug!(path = %dir.display(), error = %e, "directory entry error");
                errors += 1;
                continue;
            }
        };
        let (modified_ms, created_ms, attributes) = timestamps(&md);
        let ft = md.file_type();
        let kind = if ft.is_symlink() {
            EntryKind::Link
        } else if ft.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        items.push(Item { name: entry.file_name(), kind, size: md.len(), modified_ms, created_ms, attributes, file_id: None });
    }
    Ok((items, errors))
}

#[cfg(not(windows))]
pub fn has_file_ids(_: &Path) -> bool {
    false
}

#[cfg(windows)]
pub use windows_impl::has_file_ids;

#[cfg(windows)]
mod windows_impl {
    use std::mem::offset_of;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::PathBuf;

    use windows_sys::Win32::Foundation::ERROR_NO_MORE_FILES;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileIdBothDirectoryInfo, GetDriveTypeW, GetFileInformationByHandleEx, GetVolumeInformationW, GetVolumePathNameW, SYNCHRONIZE,
    };

    use super::*;
    use crate::model::{attr, filetime_to_unix_ms};

    const DRIVE_REMOTE: u32 = 4;
    /// Set in the tag of links, junctions and mount points; the standard library's test too.
    const NAME_SURROGATE: u32 = 0x2000_0000;

    /// Whether `path` is on a local NTFS drive. Elsewhere IDs may be missing or not unique.
    pub fn has_file_ids(path: &Path) -> bool {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut volume = [0u16; 512];
        let mut fs_name = [0u16; 64];
        // SAFETY: NUL-terminated inputs, and out buffers valid for the lengths passed.
        let ok = unsafe {
            GetVolumePathNameW(wide.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) != 0
                && GetDriveTypeW(volume.as_ptr()) != DRIVE_REMOTE
                && GetVolumeInformationW(
                    volume.as_ptr(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    fs_name.as_mut_ptr(),
                    fs_name.len() as u32,
                ) != 0
        };
        ok && fs_name.starts_with(&[b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16, 0])
    }

    /// `C:\x` as `\\?\C:\x`: no length limit, and names ending in a dot or a space stay exact.
    fn verbatim(p: &Path) -> PathBuf {
        let b = p.as_os_str().as_encoded_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            let mut s = OsString::from(r"\\?\");
            s.push(p);
            return s.into();
        }
        p.to_path_buf()
    }

    /// Read a `T` at `at`, or fail if it would pass the end of `buf`.
    fn read<T: Copy>(buf: &[u8], at: usize) -> io::Result<T> {
        if at.checked_add(size_of::<T>()).is_none_or(|end| end > buf.len()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: in bounds (checked above); only used for plain integers.
        Ok(unsafe { std::ptr::read_unaligned(buf.as_ptr().add(at).cast()) })
    }

    pub fn list_with_ids(dir: &Path, buf: &mut [u64]) -> io::Result<Vec<Item>> {
        let handle = fs::OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | SYNCHRONIZE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(verbatim(dir))?;
        let len = size_of_val(buf);
        let mut items = Vec::new();
        loop {
            // SAFETY: an open directory handle and a writable buffer of `len` bytes.
            let ok = unsafe {
                GetFileInformationByHandleEx(handle.as_raw_handle(), FileIdBothDirectoryInfo, buf.as_mut_ptr().cast(), len as u32)
            };
            if ok == 0 {
                let e = io::Error::last_os_error();
                return if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) { Ok(items) } else { Err(e) };
            }
            // SAFETY: the same initialised buffer, viewed as bytes.
            let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) };
            let mut at = 0usize;
            loop {
                macro_rules! field {
                    ($name:ident as $t:ty) => {
                        read::<$t>(bytes, at + offset_of!(FILE_ID_BOTH_DIR_INFO, $name))?
                    };
                }
                let start = at + offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
                let name = bytes.get(start..start + field!(FileNameLength as u32) as usize).ok_or(io::ErrorKind::InvalidData)?;
                let name: Vec<u16> = name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                const DOT: u16 = b'.' as u16;
                if name != [DOT] && name != [DOT, DOT] {
                    let attributes = field!(FileAttributes as u32);
                    // For reparse points Windows puts the tag in EaSize.
                    let link = attributes & attr::REPARSE_POINT != 0 && field!(EaSize as u32) & NAME_SURROGATE != 0;
                    let id = field!(FileId as u64);
                    items.push(Item {
                        name: OsString::from_wide(&name),
                        kind: if link {
                            EntryKind::Link
                        } else if attributes & attr::DIRECTORY != 0 {
                            EntryKind::Directory
                        } else {
                            EntryKind::File
                        },
                        size: field!(EndOfFile as u64),
                        modified_ms: filetime_to_unix_ms(field!(LastWriteTime as u64)),
                        created_ms: filetime_to_unix_ms(field!(CreationTime as u64)),
                        attributes,
                        file_id: (id != 0 && id != u64::MAX).then_some(id),
                    });
                }
                match field!(NextEntryOffset as u32) {
                    0 => break,
                    next => at += next as usize,
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// (name, kind, size, modified, created, attributes)
    type Row = (OsString, EntryKind, u64, Option<i64>, Option<i64>, u32);

    fn rows(items: Vec<Item>) -> Vec<Row> {
        let mut v: Vec<Row> =
            items.into_iter().map(|i| (i.name, i.kind, i.size, i.modified_ms, i.created_ms, i.attributes)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    #[test]
    fn listing_with_ids_matches_the_standard_listing() {
        let windows = std::env::var("SystemRoot").unwrap();
        let system32 = Path::new(&windows).join("System32");
        if !has_file_ids(&system32) {
            return; // Windows isn't on NTFS here.
        }
        // Many buffers' worth of names, folders and links among them.
        let mut buf = vec![0u64; 8 * 1024];
        let users = Path::new(&windows).parent().unwrap().join("Users");
        for dir in [system32, users] {
            let ours = windows_impl::list_with_ids(&dir, &mut buf).unwrap();
            assert!(ours.iter().all(|i| i.file_id.is_some()));
            assert_eq!(rows(ours), rows(list_std(&dir).unwrap().0), "{}", dir.display());
        }
    }

    #[test]
    fn lists_long_paths_and_names_ending_in_a_space_or_dot() {
        let tmp = tempfile::tempdir().unwrap();
        if !has_file_ids(tmp.path()) {
            return;
        }
        let mut deep = tmp.path().to_path_buf();
        for _ in 0..12 {
            deep.push("a folder with a fairly long name");
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("x.bin"), [0; 10]).unwrap();
        // Only \\?\ paths can make these; Windows would otherwise drop the last character.
        for odd in ["odd ", "odd."] {
            let p = format!(r"\\?\{}\{odd}", tmp.path().display());
            fs::create_dir(&p).unwrap();
            fs::write(format!(r"{p}\{}", odd.len()), [0; 3]).unwrap();
        }
        fs::create_dir(tmp.path().join("odd")).unwrap();

        let mut buf = vec![0u64; 8 * 1024];
        let deep = windows_impl::list_with_ids(&deep, &mut buf).unwrap();
        assert_eq!((deep.len(), deep[0].size), (1, 10));
        for (name, count) in [("odd ", 1), ("odd.", 1), ("odd", 0)] {
            assert_eq!(windows_impl::list_with_ids(&tmp.path().join(name), &mut buf).unwrap().len(), count, "{name:?}");
        }
        for odd in ["odd ", "odd."] {
            fs::remove_dir_all(format!(r"\\?\{}\{odd}", tmp.path().display())).unwrap();
        }
    }
}
