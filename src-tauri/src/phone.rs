//! Phones, tablets and cameras connected by USB.
//!
//! Windows gives these no drive letter: their files are reached through the Windows Portable
//! Devices API (MTP), where every file is an "object" with an ID that is only valid while
//! connected. Sift gives each storage a path of its own, `Phone:\<name> #<code>\<storage>`,
//! so the rest of the app can treat a scan of a phone like any other. The code comes from
//! the device's Windows ID, so two phones with the same name stay apart.
//!
//! - Scanning never changes the phone: deleting needs `connect` with `Access::Delete`.
//! - Objects are always found again by path before removal; saved IDs are never trusted.
//! - A phone may hold two items with the same name in one folder. Sift lists both, but never
//!   deletes either, because it couldn't be sure which one it had.
//! - "Gone" is only believed while the phone still answers, so unplugging it halfway can't
//!   be mistaken for a deletion.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{AppError, AppResult};
use crate::model::{DriveInfo, DriveType, EntryKind, attr};
use crate::removal::{Look, Place, RemovalMode, Remover, Seen, Walk};
use crate::scan::listing::Item;

const PREFIX: &str = r"Phone:\";
const CONNECT: &str = "Connect the phone, unlock it and allow file transfer, then try again.";
const TWINS: &str = "Two items in this folder have the same name, so Sift can't tell which one this is.";

pub fn is_phone_path(path: &str) -> bool {
    path.get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub id: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<i64>,
    pub hidden: bool,
    pub system: bool,
    pub can_delete: bool,
    /// Another item in the same folder has this name.
    pub twin: bool,
}

pub struct Storage {
    pub id: String,
    pub name: String,
    pub total: Option<u64>,
    pub free: Option<u64>,
}

/// One open connection to a device.
pub trait Device {
    fn storages(&self) -> io::Result<Vec<Storage>>;
    /// The objects in a folder, and how many could not be read.
    fn children(&self, id: &str, cancel: &AtomicBool) -> io::Result<(Vec<Object>, u64)>;
    fn exists(&self, id: &str) -> bool;
    fn delete(&self, id: &str) -> io::Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Delete,
}

/// (Windows device ID, name) of every connected phone.
fn devices() -> io::Result<Vec<(String, String)>> {
    #[cfg(test)]
    return Ok(tests::fake_devices());
    #[cfg(all(windows, not(test)))]
    return wpd::devices();
    #[cfg(all(not(windows), not(test)))]
    return Ok(Vec::new());
}

fn open(id: &str, access: Access) -> io::Result<Box<dyn Device>> {
    #[cfg(test)]
    return tests::fake_open(id, access);
    #[cfg(all(windows, not(test)))]
    return wpd::open(id, access);
    #[cfg(all(not(windows), not(test)))]
    {
        let _ = (id, access);
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// A name that is safe as one part of a path.
fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if matches!(c, '\\' | '/' | ':') || c.is_control() { '_' } else { c }).collect();
    match s.as_str() {
        "" | "." | ".." => "_".into(),
        _ => s,
    }
}

/// `<name> #<code>`, where the code (FNV-1a) tells devices with the same name apart.
fn device_label(id: &str, name: &str) -> String {
    let code = id.to_lowercase().bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    format!("{} #{code:08x}", clean(name))
}

/// Every storage of every connected phone, as rows for the Drives list.
pub fn list() -> Vec<DriveInfo> {
    let found = devices().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "cannot list phones");
        Vec::new()
    });
    let mut out = Vec::new();
    for (id, name) in found {
        let base = format!("{PREFIX}{}", device_label(&id, &name));
        let row = |root: String, label: String, s: Option<&Storage>, error: Option<String>| DriveInfo {
            root,
            letter: String::new(),
            label: Some(label),
            filesystem: None,
            drive_type: DriveType::Phone,
            total_bytes: s.and_then(|s| s.total),
            free_bytes: s.and_then(|s| s.free),
            used_bytes: s.and_then(|s| Some(s.total?.saturating_sub(s.free?))),
            available: error.is_none(),
            error,
        };
        match open(&id, Access::Read).and_then(|d| d.storages()) {
            Ok(storages) if !storages.is_empty() => {
                for s in &storages {
                    out.push(row(format!("{base}\\{}", clean(&s.name)), format!("{name}: {}", s.name), Some(s), None));
                }
            }
            // A locked phone, or one set to only charge, shows no storage.
            Ok(_) => out.push(row(base, name, None, Some("Unlock it and allow file transfer".into()))),
            Err(e) => out.push(row(base, name, None, Some(format!("Windows could not open it: {e}")))),
        }
    }
    out
}

/// One storage of a connected phone, found from its Sift path.
pub struct Phone {
    dev: Box<dyn Device>,
    root: String,
    storage: String,
    cancel: Arc<AtomicBool>,
    /// Folder path -> object ID, for folders seen in this connection.
    folders: RefCell<HashMap<String, String>>,
    /// Folder path -> contents, kept while checking and removing.
    contents: RefCell<HashMap<String, Vec<Object>>>,
}

pub fn connect(root: &str, access: Access, cancel: Arc<AtomicBool>) -> AppResult<Phone> {
    let not_connected = || AppError::InvalidInput(format!("This phone isn't available. {CONNECT}"));
    let rest = if is_phone_path(root) { &root[PREFIX.len()..] } else { "" };
    let (device, storage) = rest.trim_end_matches('\\').split_once('\\').ok_or_else(not_connected)?;
    let code = device.rsplit_once(" #").map(|(_, c)| c).ok_or_else(not_connected)?;
    let (id, _) = devices()
        .map_err(|e| AppError::InvalidInput(format!("Windows could not list phones: {e}")))?
        .into_iter()
        .find(|(id, name)| device_label(id, name).rsplit_once(" #").is_some_and(|(_, c)| c == code))
        .ok_or_else(not_connected)?;
    let dev = open(&id, access).map_err(|e| AppError::InvalidInput(format!("Windows could not open the phone: {e}")))?;
    let storages = dev.storages().map_err(|_| not_connected())?;
    let mut matching = storages.into_iter().filter(|s| clean(&s.name) == storage);
    let found = matching.next().ok_or_else(not_connected)?;
    if matching.next().is_some() {
        return Err(AppError::InvalidInput("This phone has two storages with the same name, so Sift can't tell them apart.".into()));
    }
    Ok(Phone {
        dev,
        root: root.trim_end_matches('\\').to_string(),
        storage: found.id,
        cancel,
        folders: RefCell::default(),
        contents: RefCell::default(),
    })
}

/// Make names safe and unique, and mark the ones that weren't unique.
fn tidy(objects: &mut [Object]) {
    let mut count: HashMap<String, u32> = HashMap::new();
    for o in objects.iter_mut() {
        o.name = clean(&o.name);
        *count.entry(o.name.clone()).or_default() += 1;
    }
    let mut taken: HashSet<String> = count.keys().cloned().collect();
    let mut first: HashSet<String> = HashSet::new();
    for o in objects.iter_mut().filter(|o| count[&o.name] > 1) {
        o.twin = true;
        if !first.insert(o.name.clone()) {
            let name = (2u32..).map(|n| format!("{} ({n})", o.name)).find(|n| !taken.contains(n)).unwrap_or_default();
            taken.insert(name.clone());
            o.name = name;
        }
    }
}

impl Phone {
    fn read(&self, path: &str) -> io::Result<(Vec<Object>, u64)> {
        let id = self.folder_id(path)?;
        let (mut objects, unreadable) = self.dev.children(&id, &self.cancel)?;
        tidy(&mut objects);
        let mut folders = self.folders.borrow_mut();
        for o in objects.iter().filter(|o| o.is_dir) {
            folders.insert(format!("{path}\\{}", o.name), o.id.clone());
        }
        Ok((objects, unreadable))
    }

    fn folder_id(&self, path: &str) -> io::Result<String> {
        if path == self.root {
            return Ok(self.storage.clone());
        }
        if let Some(id) = self.folders.borrow().get(path) {
            return Ok(id.clone());
        }
        match self.find(path)? {
            Some(o) if o.is_dir => Ok(o.id),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// The object at `path`. `None` only if the phone answered and it isn't there.
    fn find(&self, path: &str) -> io::Result<Option<Object>> {
        let outside = || io::Error::new(io::ErrorKind::InvalidInput, "not on this phone");
        let inside = path.strip_prefix(&self.root).and_then(|r| r.strip_prefix('\\')).filter(|r| !r.is_empty()).ok_or_else(outside)?;
        let mut parent = self.root.clone();
        let mut found = None;
        for name in inside.split('\\') {
            if !self.contents.borrow().contains_key(&parent) {
                let (objects, _) = self.read(&parent)?;
                self.contents.borrow_mut().insert(parent.clone(), objects);
            }
            found = self.contents.borrow()[&parent].iter().find(|o| o.name == name).cloned();
            match &found {
                // A twin folder might be the wrong one of the two: don't look inside.
                Some(o) if o.twin && format!("{parent}\\{name}") != path => return Err(io::Error::other(TWINS)),
                Some(_) => parent = format!("{parent}\\{name}"),
                None if self.answers() => return Ok(None),
                None => return Err(io::Error::other(CONNECT)),
            }
        }
        Ok(found)
    }

    /// Still connected and unlocked. A locked phone can answer with empty folders.
    fn answers(&self) -> bool {
        self.dev.storages().is_ok_and(|s| s.iter().any(|s| s.id == self.storage))
    }

    /// The contents of a folder, for the scanner.
    pub fn list(&self, dir: &Path) -> io::Result<(Vec<Item>, u64)> {
        let (objects, unreadable) = self.read(&dir.to_string_lossy())?;
        let items = objects
            .into_iter()
            .map(|o| Item {
                name: OsString::from(o.name),
                kind: if o.is_dir { EntryKind::Directory } else { EntryKind::File },
                size: o.size,
                modified_ms: o.modified_ms,
                created_ms: None,
                attributes: (if o.is_dir { attr::DIRECTORY } else { 0 })
                    | (if o.hidden { attr::HIDDEN } else { 0 })
                    | (if o.system { attr::SYSTEM } else { 0 }),
                file_id: None,
            })
            .collect();
        Ok((items, unreadable))
    }

    fn count(&self, id: &str, w: &mut Walk) {
        match self.dev.children(id, &self.cancel) {
            Ok((objects, unreadable)) => {
                w.unreadable |= unreadable > 0;
                for o in objects {
                    // Deleting a folder must not remove something the phone protects.
                    w.unreadable |= !o.can_delete;
                    if o.is_dir {
                        w.dirs += 1;
                        self.count(&o.id, w);
                    } else {
                        w.files += 1;
                        w.bytes += o.size;
                        w.newest_ms = w.newest_ms.max(o.modified_ms.unwrap_or(0));
                    }
                }
            }
            Err(_) => w.unreadable = true,
        }
    }
}

impl Place for Phone {
    fn look(&self, path: &Path) -> Look {
        match self.find(&path.to_string_lossy()) {
            Ok(None) => Look::Gone,
            Ok(Some(o)) if o.twin => Look::Blocked(TWINS.into()),
            Ok(Some(o)) if !o.can_delete => Look::Blocked("The phone doesn't allow this to be deleted.".into()),
            Ok(Some(o)) => Look::Found(Seen { is_link: false, is_dir: o.is_dir, size: o.size, modified_ms: o.modified_ms }),
            Err(e) => Look::Blocked(format!("Can't be checked now: {e}")),
        }
    }
    fn walk(&self, path: &Path) -> Walk {
        let mut w = Walk::default();
        match self.folder_id(&path.to_string_lossy()) {
            Ok(id) => self.count(&id, &mut w),
            Err(_) => w.unreadable = true,
        }
        w
    }
    fn gone(&self, path: &Path) -> bool {
        matches!(self.find(&path.to_string_lossy()), Ok(None))
    }
    fn has_recycle_bin(&self) -> bool {
        false
    }
    fn uses_pc_clock(&self) -> bool {
        false
    }
}

impl Remover for Phone {
    fn mode(&self) -> RemovalMode {
        RemovalMode::Permanent
    }
    fn remove(&self, path: &Path, _is_dir: bool) -> Result<(), String> {
        let path = path.to_string_lossy();
        let object = self.find(&path).map_err(|e| e.to_string())?.ok_or("It is no longer on the phone.")?;
        if object.twin {
            return Err(TWINS.into());
        }
        let result = self.dev.delete(&object.id).map_err(|e| format!("The phone refused: {e}"));
        let Some((parent, _)) = path.rsplit_once('\\') else { return result };
        if !self.dev.exists(&object.id) && self.answers() {
            if let Some(list) = self.contents.borrow_mut().get_mut(parent) {
                list.retain(|o| o.id != object.id);
            }
        } else if result.is_ok() {
            // Look at the folder afresh rather than trust the answer about one ID.
            self.contents.borrow_mut().remove(parent);
        }
        result
    }
}

/// Still connected, for a scan that has just ended.
pub fn check_connected(root: &str) -> io::Result<()> {
    connect(root, Access::Read, Arc::new(AtomicBool::new(false)))
        .map(|_| ())
        .map_err(|_| io::Error::new(io::ErrorKind::NotConnected, "the phone was disconnected or locked"))
}

fn interrupted(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) }
}

#[cfg_attr(not(windows), allow(dead_code))]
mod mtp;

#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
mod wpd {
    //! The Windows Portable Devices side. Everything here runs on the calling thread.

    use std::cell::Cell;
    use std::mem::ManuallyDrop;

    use windows::Win32::Devices::PortableDevices::*;
    use windows::Win32::Foundation::{FILETIME, GENERIC_READ, GENERIC_WRITE, PROPERTYKEY, SYSTEMTIME};
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
    use windows::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
    use windows::Win32::System::Variant::{VT_DATE, VT_LPWSTR, VariantTimeToSystemTime};
    use windows::core::{GUID, HSTRING, PWSTR};

    use super::*;

    struct Com(bool);
    impl Com {
        fn new() -> Self {
            // SAFETY: balanced in Drop when it succeeds.
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
        }
    }

    fn io_err(e: windows::core::Error) -> io::Error {
        // Devices have error codes of their own, which Windows has no text for.
        let text = e.message();
        io::Error::other(if text.is_empty() { format!("error {:#010x}", e.code().0) } else { text })
    }

    /// Take a string Windows allocated for us.
    fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: a NUL-terminated string from the API, freed exactly once here.
        unsafe {
            let s = String::from_utf16_lossy(p.as_wide());
            CoTaskMemFree(Some(p.0 as _));
            s
        }
    }

    fn device_text(read: impl Fn(PWSTR, *mut u32) -> windows::core::Result<()>) -> Option<String> {
        let mut len = 0u32;
        let _ = read(PWSTR::null(), &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        read(PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    pub fn devices() -> io::Result<Vec<(String, String)>> {
        let _com = Com::new();
        // SAFETY: standard COM calls; every pointer refers to a live local.
        unsafe {
            let manager: IPortableDeviceManager = CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            let _ = manager.RefreshDeviceList();
            let mut count = 0u32;
            manager.GetDevices(std::ptr::null_mut(), &mut count).map_err(io_err)?;
            if count == 0 {
                return Ok(Vec::new());
            }
            let mut ids = vec![PWSTR::null(); count as usize];
            manager.GetDevices(ids.as_mut_ptr(), &mut count).map_err(io_err)?;
            let mut out = Vec::new();
            for id in ids {
                let id = take(id);
                // USB drives and card readers appear here too; they have a drive letter.
                if id.is_empty() || id.to_lowercase().contains("wpdbusenum") {
                    continue;
                }
                let wide = HSTRING::from(&id);
                let name = device_text(|p, n| manager.GetDeviceFriendlyName(&wide, p, n))
                    .or_else(|| device_text(|p, n| manager.GetDeviceDescription(&wide, p, n)))
                    .unwrap_or_else(|| "Phone".into());
                out.push((id, name));
            }
            Ok(out)
        }
    }

    pub fn open(id: &str, access: Access) -> io::Result<Box<dyn Device>> {
        open_wpd(id, access).map(|d| Box::new(d) as Box<dyn Device>)
    }

    pub fn open_wpd(id: &str, access: Access) -> io::Result<Wpd> {
        let com = Com::new();
        // SAFETY: standard COM calls with live arguments.
        unsafe {
            let info: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            info.SetStringValue(&WPD_CLIENT_NAME, windows::core::w!("Sift")).map_err(io_err)?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1).map_err(io_err)?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0).map_err(io_err)?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0).map_err(io_err)?;
            // Windows allows the whole-folder request only on a read-write connection. `access`
            // is what Sift itself allows: `delete` checks it.
            info.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, GENERIC_READ.0 | GENERIC_WRITE.0).map_err(io_err)?;
            let device: IPortableDevice = CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            device.Open(&HSTRING::from(id), &info).map_err(io_err)?;
            let content = device.Content().map_err(io_err)?;
            let properties = content.Properties().map_err(io_err)?;
            let keys: IPortableDeviceKeyCollection = CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            for key in [
                &WPD_OBJECT_NAME,
                &WPD_OBJECT_ORIGINAL_FILE_NAME,
                &WPD_OBJECT_SIZE,
                &WPD_OBJECT_CONTENT_TYPE,
                &WPD_OBJECT_DATE_MODIFIED,
                &WPD_OBJECT_ISHIDDEN,
                &WPD_OBJECT_ISSYSTEM,
                &WPD_OBJECT_CAN_DELETE,
                &WPD_FUNCTIONAL_OBJECT_CATEGORY,
                &WPD_STORAGE_CAPACITY,
                &WPD_STORAGE_FREE_SPACE_IN_BYTES,
            ] {
                keys.Add(key).map_err(io_err)?;
            }
            Ok(Wpd { access, refusals: Cell::new(0), properties, keys, content, device, _com: com })
        }
    }

    /// Fields drop in order: every COM object before COM itself.
    pub struct Wpd {
        access: Access,
        /// Whole-folder requests refused in a row.
        refusals: Cell<u32>,
        properties: IPortableDeviceProperties,
        keys: IPortableDeviceKeyCollection,
        content: IPortableDeviceContent,
        device: IPortableDevice,
        _com: Com,
    }

    impl Drop for Wpd {
        fn drop(&mut self) {
            // SAFETY: the device was opened in `open`.
            let _ = unsafe { self.device.Close() };
        }
    }

    /// A device's local date and time as Unix milliseconds.
    fn date(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<i64> {
        // SAFETY: the union is only read as a date after checking its type.
        unsafe {
            let value = v.GetValue(key).ok()?;
            if value.vt() != VT_DATE {
                return None;
            }
            let days = value.Anonymous.Anonymous.Anonymous.date;
            let mut local = SYSTEMTIME::default();
            if VariantTimeToSystemTime(days, &mut local) == 0 {
                return None;
            }
            unix_ms(&local)
        }
    }

    fn unix_ms(local: &SYSTEMTIME) -> Option<i64> {
        let (mut utc, mut ft) = (SYSTEMTIME::default(), FILETIME::default());
        // SAFETY: every pointer refers to a live local.
        unsafe {
            TzSpecificLocalTimeToSystemTime(None, local, &mut utc).ok()?;
            SystemTimeToFileTime(&utc, &mut ft).ok()?;
        }
        crate::model::filetime_to_unix_ms(((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64)
    }

    impl Wpd {
        fn values(&self, id: &str) -> io::Result<IPortableDeviceValues> {
            // SAFETY: live COM objects and a NUL-terminated ID.
            unsafe { self.properties.GetValues(&HSTRING::from(id), &self.keys) }.map_err(io_err)
        }

        fn ids(&self, parent: &HSTRING, cancel: &AtomicBool) -> io::Result<Vec<String>> {
            let mut out = Vec::new();
            // SAFETY: `batch` outlives each call, and each returned string is freed by `take`.
            unsafe {
                let list = self.content.EnumObjects(0, parent, None).map_err(io_err)?;
                loop {
                    interrupted(cancel)?;
                    let mut batch = [PWSTR::null(); 64];
                    let mut n = 0u32;
                    let hr = list.Next(&mut batch, &mut n);
                    out.extend(batch.iter().take(n as usize).map(|p| take(*p)));
                    hr.ok().map_err(io_err)?;
                    // S_FALSE: fewer than asked for, so this was the last batch.
                    if hr.0 != 0 || n == 0 {
                        return Ok(out);
                    }
                }
            }
        }
    }

    /// Object IDs in the form the API takes them.
    fn id_list(ids: &[String]) -> io::Result<IPortableDevicePropVariantCollection> {
        // SAFETY: `Add` copies the string. The PROPVARIANT only borrows it, so it must not
        // free it: ManuallyDrop skips PropVariantClear.
        unsafe {
            let list: IPortableDevicePropVariantCollection =
                CoCreateInstance(&PortableDevicePropVariantCollection, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            for id in ids {
                let wide = HSTRING::from(id);
                let mut value = ManuallyDrop::new(PROPVARIANT::default());
                let inner = &mut *value.Anonymous.Anonymous;
                inner.vt = VT_LPWSTR;
                inner.Anonymous.pwszVal = PWSTR(wide.as_ptr() as *mut u16);
                list.Add(&*value).map_err(io_err)?;
            }
            Ok(list)
        }
    }

    fn object(id: String, v: &IPortableDeviceValues) -> Option<Object> {
        let name = text(v, &WPD_OBJECT_ORIGINAL_FILE_NAME).or_else(|| text(v, &WPD_OBJECT_NAME))?;
        let kind = guid(v, &WPD_OBJECT_CONTENT_TYPE);
        let is_dir = kind == Some(WPD_CONTENT_TYPE_FOLDER) || kind == Some(WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT);
        Some(Object {
            id,
            name,
            is_dir,
            size: if is_dir { 0 } else { number(v, &WPD_OBJECT_SIZE).unwrap_or(0) },
            modified_ms: date(v, &WPD_OBJECT_DATE_MODIFIED),
            hidden: flag(v, &WPD_OBJECT_ISHIDDEN).unwrap_or(false),
            system: flag(v, &WPD_OBJECT_ISSYSTEM).unwrap_or(false),
            can_delete: flag(v, &WPD_OBJECT_CAN_DELETE).unwrap_or(true),
            twin: false,
        })
    }

    fn text(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<String> {
        // SAFETY: the returned string is freed by `take`.
        unsafe { v.GetStringValue(key) }.ok().map(take).filter(|s| !s.is_empty())
    }

    fn guid(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<GUID> {
        // SAFETY: plain getter.
        unsafe { v.GetGuidValue(key) }.ok()
    }

    fn number(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<u64> {
        // SAFETY: plain getter.
        unsafe { v.GetUnsignedLargeIntegerValue(key) }.ok()
    }

    fn flag(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<bool> {
        // SAFETY: plain getter.
        unsafe { v.GetBoolValue(key) }.ok().map(|b| b.as_bool())
    }

    fn command(key: &PROPERTYKEY) -> windows::core::Result<IPortableDeviceValues> {
        // SAFETY: standard COM calls with live arguments.
        unsafe {
            let v: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
            v.SetGuidValue(&WPD_PROPERTY_COMMON_COMMAND_CATEGORY, &key.fmtid)?;
            v.SetUnsignedIntegerValue(&WPD_PROPERTY_COMMON_COMMAND_ID, key.pid)?;
            Ok(v)
        }
    }

    impl Wpd {
        fn send(&self, params: &IPortableDeviceValues) -> windows::core::Result<IPortableDeviceValues> {
            // SAFETY: live COM objects.
            unsafe {
                let reply = self.device.SendCommand(0, params)?;
                reply.GetErrorValue(&WPD_PROPERTY_COMMON_HRESULT)?.ok()?;
                Ok(reply)
            }
        }

        /// Send an MTP operation that returns data. Gives the response code and the data.
        fn mtp(&self, operation: u32, params: &[u32]) -> windows::core::Result<(u32, Vec<u8>)> {
            // SAFETY: live COM objects and buffers; the returned buffer is freed once.
            unsafe {
                let start = command(&WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_READ)?;
                start.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_OPERATION_CODE, operation)?;
                let list: IPortableDevicePropVariantCollection = CoCreateInstance(&PortableDevicePropVariantCollection, None, CLSCTX_INPROC_SERVER)?;
                for p in params {
                    list.Add(&PROPVARIANT::from(*p))?;
                }
                start.SetIPortableDevicePropVariantCollectionValue(&WPD_PROPERTY_MTP_EXT_OPERATION_PARAMS, &list)?;
                let reply = self.send(&start)?;
                let context = reply.GetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT).map(take)?;
                let context = HSTRING::from(context);
                let total = reply.GetUnsignedLargeIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE).unwrap_or(0);

                let mut data = Vec::new();
                let mut failed = None;
                while (data.len() as u64) < total {
                    let want = (total - data.len() as u64).min(1 << 20) as u32;
                    let part = (|| {
                        let read = command(&WPD_COMMAND_MTP_EXT_READ_DATA)?;
                        read.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &context)?;
                        read.SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &vec![0; want as usize])?;
                        read.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_READ, want)?;
                        let reply = self.send(&read)?;
                        let got = reply.GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_READ)?;
                        let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                        reply.GetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &mut p, &mut n)?;
                        if !p.is_null() {
                            data.extend_from_slice(std::slice::from_raw_parts(p, n.min(got) as usize));
                            CoTaskMemFree(Some(p as _));
                        }
                        Ok::<u32, windows::core::Error>(got.min(n))
                    })();
                    match part {
                        Ok(1..) => {}
                        Ok(0) => break,
                        Err(e) => {
                            failed = Some(e);
                            break;
                        }
                    }
                }
                // Always, or the phone keeps waiting for this transfer to finish.
                let end = command(&WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER)?;
                end.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &context)?;
                let reply = self.send(&end)?;
                if let Some(e) = failed {
                    return Err(e);
                }
                Ok((reply.GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_RESPONSE_CODE)?, data))
            }
        }

        /// A folder's contents with a few requests, however many items it has. `None` if the phone can't do that,
        /// or its answer isn't complete.
        pub fn whole_folder(&self, folder: u32) -> Option<Vec<Object>> {
            const EVERYTHING: u32 = 0xFFFF_FFFF;
            // Each direct child (depth 1), with the property or properties asked for.
            let ask = |property: u32| match self.mtp(mtp::GET_OBJECT_PROP_LIST, &[folder, 0, property, 0, 1]) {
                Ok((mtp::OK, data)) => Some(data),
                Ok((code, _)) => {
                    tracing::debug!(code, "phone refused a whole-folder request");
                    None
                }
                Err(e) => {
                    tracing::debug!(error = %e, "cannot send a whole-folder request");
                    None
                }
            };
            let date = |s: &str| {
                let [year, month, day, hour, minute, second] = mtp::date_parts(s)?;
                unix_ms(&SYSTEMTIME { wYear: year, wMonth: month, wDay: day, wHour: hour, wMinute: minute, wSecond: second, ..Default::default() })
            };
            // Kinds first: quick, and enough for an empty folder, which many are.
            let kinds = ask(mtp::FORMAT as u32)?;
            let count = mtp::count(&kinds)?;
            if count <= 1 {
                return mtp::parse(folder, &[kinds], date);
            }
            // Android refuses "everything" for a big folder, and takes seconds to do so.
            if count <= 50 {
                if let Some(objects) = ask(EVERYTHING).and_then(|data| mtp::parse(folder, &[data], date)) {
                    return Some(objects);
                }
            }
            let mut answers = vec![kinds];
            for property in mtp::NEEDED {
                answers.push(ask(property as u32)?);
            }
            mtp::parse(folder, &answers, date)
        }

        pub fn one_by_one(&self, id: &str, cancel: &AtomicBool) -> io::Result<(Vec<Object>, u64)> {
            let ids = self.ids(&HSTRING::from(id), cancel)?;
            let mut out = Vec::with_capacity(ids.len());
            let mut unreadable = 0;
            for id in ids {
                interrupted(cancel)?;
                match self.values(&id).ok().and_then(|v| object(id, &v)) {
                    Some(o) => out.push(o),
                    None => unreadable += 1,
                }
            }
            Ok((out, unreadable))
        }
    }

    impl Device for Wpd {
        fn storages(&self) -> io::Result<Vec<Storage>> {
            let mut out = Vec::new();
            for id in self.ids(&HSTRING::from("DEVICE"), &AtomicBool::new(false))? {
                let Ok(v) = self.values(&id) else { continue };
                if guid(&v, &WPD_FUNCTIONAL_OBJECT_CATEGORY) != Some(WPD_FUNCTIONAL_CATEGORY_STORAGE) {
                    continue;
                }
                out.push(Storage {
                    name: text(&v, &WPD_OBJECT_NAME).unwrap_or_else(|| "Storage".into()),
                    total: number(&v, &WPD_STORAGE_CAPACITY),
                    free: number(&v, &WPD_STORAGE_FREE_SPACE_IN_BYTES),
                    id,
                });
            }
            Ok(out)
        }

        fn children(&self, id: &str, cancel: &AtomicBool) -> io::Result<(Vec<Object>, u64)> {
            interrupted(cancel)?;
            // Not worth asking a device that has only ever said no.
            if let Some(folder) = mtp::handle_of(id).filter(|_| self.refusals.get() < 5) {
                if let Some(objects) = self.whole_folder(folder) {
                    self.refusals.set(0);
                    return Ok((objects, 0));
                }
                self.refusals.set(self.refusals.get() + 1);
            }
            self.one_by_one(id, cancel)
        }

        fn exists(&self, id: &str) -> bool {
            self.values(id).is_ok_and(|v| text(&v, &WPD_OBJECT_NAME).or_else(|| text(&v, &WPD_OBJECT_ORIGINAL_FILE_NAME)).is_some())
        }

        fn delete(&self, id: &str) -> io::Result<()> {
            if self.access != Access::Delete {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let list = id_list(&[id.to_string()])?;
            // SAFETY: live COM objects; the results pointer may be null.
            unsafe {
                self.content
                    .Delete(PORTABLE_DEVICE_DELETE_WITH_RECURSION.0 as u32, &list, std::ptr::null_mut())
                    .map_err(io_err)
            }
        }
    }
}

#[cfg(test)]
mod tests;
