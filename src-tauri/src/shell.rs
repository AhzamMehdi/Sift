//! Windows shell integration: native icons and type names, "Show in File Explorer",
//! the Properties dialog and elevated restart. Nothing here modifies files.
//!
//! Shell calls need a COM single-threaded apartment, so they run on one dedicated
//! worker thread that owns COM for its lifetime.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum IconKind {
    /// A file type, by extension without dot (`value`), or "" for files without one.
    Extension,
    Folder,
    /// A drive root such as `C:\`.
    Drive,
    /// The icon of a specific existing file (e.g. an .exe).
    File,
    /// An icon location as stored in the registry: `path[,index]`.
    Location,
    /// A Microsoft Store or other packaged app's logo, by package full name (`value`).
    Package,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct IconRequest {
    pub kind: IconKind,
    #[serde(default)]
    pub value: String,
    /// true for 32px (large), false for 16px (small) — scaled by Windows for the display DPI.
    #[serde(default)]
    pub large: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeName {
    pub extension: String,
    pub name: String,
}

enum Job {
    Icons(Vec<IconRequest>, Sender<Vec<Option<String>>>),
    TypeNames(Vec<String>, Sender<Vec<TypeName>>),
    Properties(String, Sender<AppResult<()>>),
}

fn worker() -> &'static Mutex<Sender<Job>> {
    static W: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    W.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("winbs-shell".into())
            .spawn(move || {
                #[cfg(windows)]
                win::init_com();
                let mut icon_cache: HashMap<IconRequest, Option<String>> = HashMap::new();
                let mut type_cache: HashMap<String, String> = HashMap::new();
                for job in rx {
                    match job {
                        Job::Icons(reqs, reply) => {
                            let out = reqs
                                .into_iter()
                                .map(|r| {
                                    if let Some(hit) = icon_cache.get(&r) {
                                        return hit.clone();
                                    }
                                    #[cfg(windows)]
                                    let v = win::icon(&r);
                                    #[cfg(not(windows))]
                                    let v = None;
                                    // Specific files can change; only cache type-level icons.
                                    if !matches!(r.kind, IconKind::File) {
                                        icon_cache.insert(r, v.clone());
                                    }
                                    v
                                })
                                .collect();
                            let _ = reply.send(out);
                        }
                        Job::TypeNames(exts, reply) => {
                            let out = exts
                                .into_iter()
                                .map(|e| {
                                    let name = type_cache
                                        .entry(e.clone())
                                        .or_insert_with(|| {
                                            #[cfg(windows)]
                                            let n = win::type_name(&e);
                                            #[cfg(not(windows))]
                                            let n = String::new();
                                            n
                                        })
                                        .clone();
                                    TypeName { extension: e, name }
                                })
                                .collect();
                            let _ = reply.send(out);
                        }
                        Job::Properties(path, reply) => {
                            #[cfg(windows)]
                            let r = win::properties(&path);
                            #[cfg(not(windows))]
                            let r = Err(AppError::Internal(format!("not supported: {path}")));
                            let _ = reply.send(r);
                        }
                    }
                }
            })
            .expect("failed to start shell worker");
        Mutex::new(tx)
    })
}

fn submit<T>(make: impl FnOnce(Sender<T>) -> Job) -> AppResult<T> {
    let (tx, rx) = channel();
    worker()
        .lock()
        .map_err(|_| AppError::Internal("shell worker lock poisoned".into()))?
        .send(make(tx))
        .map_err(|_| AppError::Internal("shell worker stopped".into()))?;
    rx.recv().map_err(|_| AppError::Internal("shell worker stopped".into()))
}

/// PNG data URLs (or None) for each request, in order.
pub fn icons(reqs: Vec<IconRequest>) -> AppResult<Vec<Option<String>>> {
    submit(|tx| Job::Icons(reqs, tx))
}

/// Windows' friendly type names ("PDF Document") for extensions.
pub fn type_names(exts: Vec<String>) -> AppResult<Vec<TypeName>> {
    submit(|tx| Job::TypeNames(exts, tx))
}

/// Validate a path received from the UI before handing it to the shell:
/// it must be an absolute local or UNC path that currently exists.
pub fn validate_existing_path(path: &str) -> AppResult<std::path::PathBuf> {
    let p = Path::new(path);
    let s = path.as_bytes();
    let absolute = (s.len() >= 3 && s[0].is_ascii_alphabetic() && s[1] == b':' && s[2] == b'\\') || path.starts_with(r"\\");
    if !absolute || path.contains('"') || path.contains('\0') {
        return Err(AppError::InvalidInput(format!("Not an absolute path: {path}")));
    }
    if std::fs::symlink_metadata(p).is_err() {
        return Err(AppError::NotFound(format!("{path} no longer exists")));
    }
    Ok(p.to_path_buf())
}

/// Open File Explorer with the item selected (or the drive open, for a drive root).
pub fn reveal(path: &str) -> AppResult<()> {
    let p = validate_existing_path(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let s = p.to_string_lossy();
        let mut cmd = std::process::Command::new("explorer.exe");
        if s.len() <= 3 {
            cmd.raw_arg(format!("\"{s}\""));
        } else {
            cmd.raw_arg(format!("/select,\"{s}\""));
        }
        cmd.spawn().map_err(AppError::Io)?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        Err(AppError::Internal("not supported".into()))
    }
}

/// Open a folder in File Explorer. For folders whose parent can't be listed, such as an
/// app package in WindowsApps, where `reveal` would land on an access-denied folder.
pub fn open_folder(path: &str) -> AppResult<()> {
    let p = validate_existing_path(path)?;
    if !p.is_dir() {
        return Err(AppError::InvalidInput(format!("Not a folder: {path}")));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer.exe").raw_arg(format!("\"{}\"", p.to_string_lossy())).spawn().map_err(AppError::Io)?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err(AppError::Internal("not supported".into()))
}

/// Show the native Windows Properties dialog for a path.
pub fn properties(path: &str) -> AppResult<()> {
    let p = validate_existing_path(path)?;
    submit(|tx| Job::Properties(p.to_string_lossy().into_owned(), tx))?
}

/// Relaunch WinBS elevated. Returns Ok(true) when the elevated copy started.
pub fn restart_elevated() -> AppResult<bool> {
    #[cfg(windows)]
    {
        win::runas_self()
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

// ---------------------------------------------------------------------------
// PNG encoding (uncompressed deflate) and base64 — enough for small icons.
// ---------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, slot) in t.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *slot = c;
        }
        t
    });
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = Vec::with_capacity(4 + data.len());
    body.extend_from_slice(kind);
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for row in rgba.chunks_exact(width as usize * 4) {
        raw.push(0); // filter: none
        raw.extend_from_slice(row);
    }
    // zlib stream with stored (uncompressed) deflate blocks.
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(if i + 1 == blocks.len() { 1 } else { 0 });
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    png
}

pub fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON, SHGFI_TYPENAME,
        SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, ShellExecuteExW, ShellExecuteW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO, SW_SHOWNORMAL};

    use super::{IconKind, IconRequest, base64, encode_png};
    use crate::error::{AppError, AppResult};
    use crate::winreg::wide;

    pub fn init_com() {
        // SAFETY: called once on this thread before any shell call.
        unsafe { CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
    }

    fn file_info(path: &str, attrs: u32, flags: u32) -> SHFILEINFOW {
        // SAFETY: zeroed POD struct filled by the shell.
        let mut info: SHFILEINFOW = unsafe { zeroed() };
        let w = wide(path);
        // SAFETY: valid string and struct pointer/size.
        unsafe { SHGetFileInfoW(w.as_ptr(), attrs, &mut info, size_of::<SHFILEINFOW>() as u32, flags) };
        info
    }

    pub fn icon(req: &IconRequest) -> Option<String> {
        let size_flag = if req.large { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
        let hicon: HICON = match req.kind {
            IconKind::Package => return crate::packages::logo_data_url(&req.value),
            IconKind::Extension => {
                let name = if req.value.is_empty() { "file".to_string() } else { format!("file.{}", req.value) };
                file_info(&name, FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES | size_flag).hIcon
            }
            IconKind::Folder => file_info("folder", FILE_ATTRIBUTE_DIRECTORY, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES | size_flag).hIcon,
            IconKind::Drive | IconKind::File => {
                super::validate_existing_path(&req.value).ok()?;
                file_info(&req.value, 0, SHGFI_ICON | size_flag).hIcon
            }
            IconKind::Location => {
                let (path, index) = parse_location(&req.value);
                let w = wide(&path);
                let mut large: HICON = std::ptr::null_mut();
                let mut small: HICON = std::ptr::null_mut();
                // SAFETY: valid string and out pointers; extracts one icon.
                let n = unsafe { ExtractIconExW(w.as_ptr(), index, &mut large, &mut small, 1) };
                if n == 0 || n == u32::MAX {
                    return None;
                }
                let (keep, drop) = if req.large { (large, small) } else { (small, large) };
                if !drop.is_null() {
                    // SAFETY: icon owned by us.
                    unsafe { DestroyIcon(drop) };
                }
                keep
            }
        };
        if hicon.is_null() {
            return None;
        }
        let out = hicon_to_png(hicon);
        // SAFETY: we own the icon handle.
        unsafe { DestroyIcon(hicon) };
        out.map(|png| format!("data:image/png;base64,{}", base64(&png)))
    }

    /// `"C:\x\app.exe",0` -> (C:\x\app.exe, 0)
    pub fn parse_location(s: &str) -> (String, i32) {
        let s = crate::winreg::expand_env(s.trim());
        let (path, index) = match s.rfind(',') {
            Some(i) if s[i + 1..].trim().parse::<i32>().is_ok() => (s[..i].to_string(), s[i + 1..].trim().parse().unwrap_or(0)),
            _ => (s.clone(), 0),
        };
        (path.trim().trim_matches('"').to_string(), index)
    }

    fn hicon_to_png(hicon: HICON) -> Option<Vec<u8>> {
        // SAFETY: standard GDI sequence; every handle obtained here is released below.
        unsafe {
            let mut info: ICONINFO = zeroed();
            if GetIconInfo(hicon, &mut info) == 0 {
                return None;
            }
            let result = (|| {
                if info.hbmColor.is_null() {
                    return None; // monochrome icons are not converted
                }
                let mut bm: BITMAP = zeroed();
                if GetObjectW(info.hbmColor, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void) == 0 {
                    return None;
                }
                let (w, h) = (bm.bmWidth, bm.bmHeight);
                if w <= 0 || h <= 0 || w > 256 || h > 256 {
                    return None;
                }
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                let mut bi: BITMAPINFO = zeroed();
                bi.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                };
                let mut px = vec![0u8; (w * h * 4) as usize];
                let ok = GetDIBits(dc, info.hbmColor, 0, h as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS) != 0;
                let mut mask = vec![0u8; (w * h * 4) as usize];
                let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
                let mask_ok = !has_alpha
                    && !info.hbmMask.is_null()
                    && GetDIBits(dc, info.hbmMask, 0, h as u32, mask.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS) != 0;
                DeleteDC(dc);
                if !ok {
                    return None;
                }
                for (i, p) in px.chunks_exact_mut(4).enumerate() {
                    p.swap(0, 2); // BGRA -> RGBA
                    if !has_alpha {
                        // Old-style icons: opaque where the AND mask is black.
                        p[3] = if mask_ok && mask[i * 4] != 0 { 0 } else { 255 };
                    }
                }
                Some(encode_png(w as u32, h as u32, &px))
            })();
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
            result
        }
    }

    pub fn type_name(ext: &str) -> String {
        let name = if ext.is_empty() { "file".to_string() } else { format!("file.{ext}") };
        let info = file_info(&name, FILE_ATTRIBUTE_NORMAL, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
        let len = info.szTypeName.iter().position(|&c| c == 0).unwrap_or(info.szTypeName.len());
        String::from_utf16_lossy(&info.szTypeName[..len])
    }

    pub fn properties(path: &str) -> AppResult<()> {
        let verb = wide("properties");
        let file = wide(path);
        // SAFETY: zeroed struct with required fields set; strings outlive the call.
        let ok = unsafe {
            let mut sei: SHELLEXECUTEINFOW = zeroed();
            sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            sei.fMask = SEE_MASK_INVOKEIDLIST;
            sei.lpVerb = verb.as_ptr();
            sei.lpFile = file.as_ptr();
            sei.nShow = SW_SHOWNORMAL;
            ShellExecuteExW(&mut sei) != 0
        };
        if ok { Ok(()) } else { Err(AppError::Io(std::io::Error::last_os_error())) }
    }

    pub fn runas_self() -> AppResult<bool> {
        let exe = std::env::current_exe().map_err(AppError::Io)?;
        let verb = wide("runas");
        let file = wide(&exe.to_string_lossy());
        // The new copy waits for this one to exit (launch::wait_for_previous).
        let params = wide(&format!("{} {}", crate::launch::AFTER_FLAG, std::process::id()));
        // SAFETY: valid strings; null optional params.
        let rc = unsafe {
            ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), SW_SHOWNORMAL)
        } as isize;
        if rc > 32 {
            return Ok(true);
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(1223) {
            return Ok(false); // the user declined the UAC prompt
        }
        Err(AppError::Io(err))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn icon_locations_parse() {
            assert_eq!(parse_location(r#""C:\a b\x.exe",-101"#), (r"C:\a b\x.exe".to_string(), -101));
            assert_eq!(parse_location(r"C:\x\y.ico"), (r"C:\x\y.ico".to_string(), 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_has_valid_structure() {
        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 128]);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        // IEND chunk CRC is a fixed, well-known value.
        assert_eq!(&png[png.len() - 4..], &[0xAE, 0x42, 0x60, 0x82]);
    }

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn path_validation() {
        assert!(validate_existing_path("relative\\x").is_err());
        assert!(validate_existing_path("C:\\\"quoted").is_err());
        assert!(validate_existing_path("Z:\\definitely-not-here-winbs\\x").is_err());
        let dir = std::env::temp_dir();
        assert!(validate_existing_path(&dir.to_string_lossy()).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn extracts_real_icons_and_type_names() {
        let icons = icons(vec![
            IconRequest { kind: IconKind::Extension, value: "txt".into(), large: false },
            IconRequest { kind: IconKind::Folder, value: String::new(), large: true },
        ])
        .unwrap();
        assert!(icons.iter().all(|i| i.as_deref().is_some_and(|s| s.starts_with("data:image/png;base64,"))));
        let names = type_names(vec!["txt".into()]).unwrap();
        assert!(!names[0].name.is_empty());
    }
}
