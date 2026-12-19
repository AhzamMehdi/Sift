//! Thin, read-only wrappers around Win32 APIs. Nothing in here modifies the filesystem.

use std::path::Path;

use crate::model::DriveInfo;

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{GetLastError, NO_ERROR};
    use windows_sys::Win32::Storage::FileSystem::{
        GetCompressedFileSizeW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        INVALID_FILE_SIZE,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
    use windows_sys::Win32::UI::Shell::IsUserAnAdmin;

    use super::super::model::{DriveInfo, DriveType};

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    /// Suppress the "There is no disk in the drive" system dialog for this thread
    /// while querying removable/optical drives.
    struct ErrorModeGuard(u32);
    impl ErrorModeGuard {
        fn new() -> Self {
            let mut old = 0u32;
            // SAFETY: plain Win32 call with a valid out pointer.
            unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut old) };
            ErrorModeGuard(old)
        }
    }
    impl Drop for ErrorModeGuard {
        fn drop(&mut self) {
            // SAFETY: restoring the previous mode; null out pointer is allowed.
            unsafe { SetThreadErrorMode(self.0, std::ptr::null_mut()) };
        }
    }

    pub fn list_drives() -> Vec<DriveInfo> {
        let _guard = ErrorModeGuard::new();
        // SAFETY: no arguments.
        let mask = unsafe { GetLogicalDrives() };
        let mut drives = Vec::new();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = char::from(b'A' + i as u8);
            drives.push(query_drive(letter));
        }
        drives
    }

    fn query_drive(letter: char) -> DriveInfo {
        let root = format!("{letter}:\\");
        let root_w = wide(OsStr::new(&root));

        // SAFETY: root_w is a valid NUL-terminated wide string.
        let drive_type = match unsafe { GetDriveTypeW(root_w.as_ptr()) } {
            2 => DriveType::Removable,
            3 => DriveType::Fixed,
            4 => DriveType::Network,
            5 => DriveType::Optical,
            6 => DriveType::RamDisk,
            _ => DriveType::Unknown,
        };

        let mut label_buf = [0u16; 261];
        let mut fs_buf = [0u16; 261];
        // SAFETY: buffers are valid for the lengths passed; optional out params are null.
        let vol_ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                label_buf.as_mut_ptr(),
                label_buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            )
        } != 0;
        let vol_err = if vol_ok { None } else { Some(std::io::Error::last_os_error()) };

        let mut free_to_caller = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        // SAFETY: valid pointers to u64 out params.
        let space_ok = unsafe {
            GetDiskFreeSpaceExW(root_w.as_ptr(), &mut free_to_caller, &mut total, &mut total_free)
        } != 0;

        let label = vol_ok.then(|| from_wide(&label_buf)).filter(|s| !s.is_empty());
        let filesystem = vol_ok.then(|| from_wide(&fs_buf)).filter(|s| !s.is_empty());
        let available = vol_ok && space_ok;
        let error = if available {
            None
        } else {
            Some(
                vol_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| std::io::Error::last_os_error().to_string()),
            )
        };

        DriveInfo {
            root,
            letter: letter.to_string(),
            label,
            filesystem,
            drive_type,
            total_bytes: space_ok.then_some(total),
            free_bytes: space_ok.then_some(total_free),
            used_bytes: space_ok.then(|| total.saturating_sub(total_free)),
            available,
            error,
        }
    }

    pub fn is_elevated() -> bool {
        // SAFETY: no arguments.
        unsafe { IsUserAnAdmin() != 0 }
    }

    /// The user name of the account signed in to this Windows session.
    pub fn signed_in_user() -> Option<String> {
        use windows_sys::Win32::System::RemoteDesktop::{
            WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSQuerySessionInformationW, WTSUserName,
        };
        let mut buf: *mut u16 = std::ptr::null_mut();
        let mut bytes = 0u32;
        // SAFETY: out pointers are valid; the buffer is freed with WTSFreeMemory below.
        let ok = unsafe { WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSUserName, &mut buf, &mut bytes) } != 0;
        if !ok || buf.is_null() {
            return None;
        }
        // SAFETY: Windows returned `bytes` bytes of UTF-16 text at `buf`.
        let units = unsafe { std::slice::from_raw_parts(buf, bytes as usize / 2) };
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let name = String::from_utf16_lossy(&units[..end]);
        // SAFETY: allocated by WTSQuerySessionInformationW.
        unsafe { WTSFreeMemory(buf.cast()) };
        (!name.is_empty()).then_some(name)
    }

    /// Actual on-disk allocation for a file (accounts for compression and sparse files).
    pub fn allocated_size(path: &Path) -> Option<u64> {
        let w = wide(path.as_os_str());
        let mut high = 0u32;
        // SAFETY: valid wide string and out pointer.
        let low = unsafe { GetCompressedFileSizeW(w.as_ptr(), &mut high) };
        // SAFETY: no arguments.
        if low == INVALID_FILE_SIZE && unsafe { GetLastError() } != NO_ERROR {
            return None;
        }
        Some(((high as u64) << 32) | low as u64)
    }
}

pub fn list_drives() -> Vec<DriveInfo> {
    #[cfg(windows)]
    {
        win::list_drives()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        win::is_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The account signed in to this Windows session. Sift may run as another account when an
/// administrator's password was typed in to start it.
pub fn signed_in_user() -> Option<String> {
    #[cfg(windows)]
    {
        win::signed_in_user()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn allocated_size(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        win::allocated_size(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}
