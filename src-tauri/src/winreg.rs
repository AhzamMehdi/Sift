//! Minimal Windows registry access. Reading is general; the one write is `set_binary`,
//! which `startup::set_enabled` uses for the `StartupApproved` values Task Manager writes.

#![cfg(windows)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FILETIME};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_BINARY,
    REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_QWORD, REG_SZ, RegCloseKey, RegCreateKeyExW, RegEnumKeyExW,
    RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW, RegSetValueExW,
};

pub fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    LocalMachine,
    CurrentUser,
}

impl Hive {
    fn handle(self) -> HKEY {
        match self {
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
            Hive::CurrentUser => HKEY_CURRENT_USER,
        }
    }
    pub fn short_name(self) -> &'static str {
        match self {
            Hive::LocalMachine => "HKLM",
            Hive::CurrentUser => "HKCU",
        }
    }
}

/// Which registry view to open on 64-bit Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Native,
    Wow64_32,
}

#[derive(Debug, Clone)]
pub enum Value {
    Str(String),
    Dword(u32),
    Qword(u64),
    Binary(Vec<u8>),
}

/// An open registry key, closed on drop.
pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by RegOpenKeyExW and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    pub fn open(hive: Hive, path: &str, view: View) -> Option<Key> {
        Self::open_from(hive.handle(), path, view)
    }

    fn open_from(parent: HKEY, path: &str, view: View) -> Option<Key> {
        let flags = KEY_READ | view_flag(view);
        let mut out: HKEY = std::ptr::null_mut();
        let w = wide(path);
        // SAFETY: valid NUL-terminated path and out pointer.
        let rc = unsafe { RegOpenKeyExW(parent, w.as_ptr(), 0, flags, &mut out) };
        (rc == ERROR_SUCCESS).then_some(Key(out))
    }

    pub fn subkey(&self, name: &str, view: View) -> Option<Key> {
        Self::open_from(self.0, name, view)
    }

    /// Names of direct subkeys.
    pub fn subkey_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut buf = vec![0u16; 512];
        for index in 0.. {
            let mut len = buf.len() as u32;
            // SAFETY: buffer and length are valid; optional params null.
            let rc = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    buf.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        names
    }

    /// Last time the key was written, as Unix milliseconds.
    pub fn last_write_ms(&self) -> Option<i64> {
        let mut ft = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        // SAFETY: only the FILETIME out param is requested.
        let rc = unsafe {
            RegQueryInfoKeyW(
                self.0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut ft,
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        crate::model::filetime_to_unix_ms(((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64)
    }

    pub fn value(&self, name: &str) -> Option<Value> {
        let w = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        // SAFETY: query size first with a null data pointer.
        let rc = unsafe { RegQueryValueExW(self.0, w.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let mut data = vec![0u8; size as usize + 2];
        let mut size2 = size;
        // SAFETY: data buffer holds `size2` bytes.
        let rc = unsafe { RegQueryValueExW(self.0, w.as_ptr(), std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut size2) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        data.truncate(size2 as usize);
        decode(kind, data)
    }

    pub fn string(&self, name: &str) -> Option<String> {
        match self.value(name)? {
            Value::Str(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            Value::Dword(d) => Some(d.to_string()),
            Value::Qword(q) => Some(q.to_string()),
            Value::Binary(_) => None,
        }
    }

    pub fn dword(&self, name: &str) -> Option<u32> {
        match self.value(name)? {
            Value::Dword(d) => Some(d),
            Value::Qword(q) => u32::try_from(q).ok(),
            Value::Str(s) => s.trim().parse().ok(),
            Value::Binary(_) => None,
        }
    }

    pub fn binary(&self, name: &str) -> Option<Vec<u8>> {
        match self.value(name)? {
            Value::Binary(b) => Some(b),
            _ => None,
        }
    }

    /// All values as (name, value) pairs.
    pub fn values(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        let mut name = vec![0u16; 16_384];
        for index in 0.. {
            let mut name_len = name.len() as u32;
            let mut kind = 0u32;
            let mut size = 0u32;
            // SAFETY: first call obtains the data size.
            let rc = unsafe {
                RegEnumValueW(
                    self.0,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    &mut kind,
                    std::ptr::null_mut(),
                    &mut size,
                )
            };
            if rc != ERROR_SUCCESS {
                break;
            }
            let mut data = vec![0u8; size as usize + 2];
            let mut name_len2 = name.len() as u32;
            let mut size2 = size;
            // SAFETY: buffers sized from the first call.
            let rc = unsafe {
                RegEnumValueW(
                    self.0,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len2,
                    std::ptr::null(),
                    &mut kind,
                    data.as_mut_ptr(),
                    &mut size2,
                )
            };
            if rc != ERROR_SUCCESS {
                continue;
            }
            data.truncate(size2 as usize);
            let value_name = String::from_utf16_lossy(&name[..name_len2 as usize]);
            if let Some(v) = decode(kind, data) {
                out.push((value_name, v));
            }
        }
        out
    }
}

fn view_flag(view: View) -> u32 {
    match view {
        View::Native => KEY_WOW64_64KEY,
        View::Wow64_32 => KEY_WOW64_32KEY,
    }
}

/// Write a REG_BINARY value, creating the key if it does not exist yet. Returns the
/// Win32 error code on failure (5 = access denied, e.g. HKLM without elevation).
pub fn set_binary(hive: Hive, path: &str, view: View, name: &str, data: &[u8]) -> Result<(), u32> {
    let mut key: HKEY = std::ptr::null_mut();
    let wpath = wide(path);
    // SAFETY: valid NUL-terminated path; class, security attributes and disposition are optional.
    let rc = unsafe {
        RegCreateKeyExW(
            hive.handle(),
            wpath.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | view_flag(view),
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(rc);
    }
    let key = Key(key);
    let wname = wide(name);
    let len = u32::try_from(data.len()).map_err(|_| 87u32)?; // ERROR_INVALID_PARAMETER
    // SAFETY: `data` holds `len` bytes; the key is open with KEY_SET_VALUE.
    let rc = unsafe { RegSetValueExW(key.0, wname.as_ptr(), 0, REG_BINARY, data.as_ptr(), len) };
    if rc == ERROR_SUCCESS { Ok(()) } else { Err(rc) }
}

fn decode(kind: u32, data: Vec<u8>) -> Option<Value> {
    match kind {
        k if k == REG_SZ || k == REG_EXPAND_SZ => {
            let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let s = from_wide(&units);
            Some(Value::Str(if k == REG_EXPAND_SZ { expand_env(&s) } else { s }))
        }
        k if k == REG_DWORD => data.get(..4).map(|b| Value::Dword(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
        k if k == REG_QWORD => data.get(..8).map(|b| Value::Qword(u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))),
        k if k == REG_BINARY => Some(Value::Binary(data)),
        _ => None,
    }
}

/// Expand `%VAR%` references using the process environment.
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_current_version_key() {
        let key = Key::open(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", View::Native).unwrap();
        assert!(key.string("CurrentBuild").is_some());
        assert!(key.last_write_ms().is_some());
    }

    #[test]
    fn writes_binary_values_and_creates_the_key() {
        use windows_sys::Win32::System::Registry::RegDeleteTreeW;
        let path = format!(r"Software\Sift-test-{}", std::process::id());
        let sub = format!(r"{path}\created\by\write");
        set_binary(Hive::CurrentUser, &sub, View::Native, "value", &[3, 0, 0, 0, 1, 2]).unwrap();
        let read = Key::open(Hive::CurrentUser, &sub, View::Native).and_then(|k| k.binary("value"));
        set_binary(Hive::CurrentUser, &sub, View::Native, "value", &[2]).unwrap();
        let overwritten = Key::open(Hive::CurrentUser, &sub, View::Native).and_then(|k| k.binary("value"));
        let w = wide(&path);
        // SAFETY: deletes only the test key created above.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w.as_ptr()) };
        assert_eq!(read.as_deref(), Some(&[3u8, 0, 0, 0, 1, 2][..]));
        assert_eq!(overwritten.as_deref(), Some(&[2u8][..]));
        assert!(Key::open(Hive::CurrentUser, &path, View::Native).is_none());
    }

    #[test]
    fn expands_environment() {
        let expanded = expand_env("%SystemRoot%\\x");
        assert!(!expanded.contains('%'));
        assert_eq!(expand_env("100%"), "100%");
        assert_eq!(expand_env("%NOT_A_REAL_VAR_SIFT%"), "%NOT_A_REAL_VAR_SIFT%");
    }
}
