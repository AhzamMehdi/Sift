//! Windows services (not drivers), read from the Service Control Manager.
//!
//! The one change Sift makes to a service that is in use is how it starts: Automatic (with
//! Windows) or Manual (when something needs it), as the Services console does. It never
//! sets a service to Disabled, never starts or stops one, and leaves Windows' own services
//! alone.
//!
//! Leftover cleanup (`leftovers.rs`) also deletes a stopped service an uninstalled app left
//! behind: `remove` saves its settings and its whole registry key first, and `recreate`
//! puts it back for Undo. Services that run as a user account (whose password Sift can't
//! read) are never deleted.

use std::path::Path;

use serde::Serialize;

use crate::apps::AppSafety;
use crate::changes::{Change, KeySnapshot};
use crate::error::{AppError, AppResult};
use crate::safety::SafetyLevel;
use crate::startup::{in_windows_folder, is_hardware, is_security, is_updater};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StartType {
    Automatic,
    /// Automatic (delayed start).
    Delayed,
    Manual,
    Disabled,
    /// Boot or system start (drivers); not expected for the services listed here.
    Other,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceItem {
    /// The service's key name, e.g. `edgeupdate`.
    pub id: String,
    /// Its display name, e.g. "Microsoft Edge Update Service (edgeupdate)".
    pub name: String,
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub start: StartType,
    /// Starts when a trigger fires (a device, a network change...), as well as by `start`.
    pub triggered: bool,
    pub running: bool,
    pub process_id: Option<u32>,
    /// The command line the service runs.
    pub command: String,
    pub target_path: Option<String>,
    pub target_exists: bool,
    pub account: Option<String>,
    /// Shares its process with other services (svchost).
    pub shared_process: bool,
    /// One of Windows' own services (its program is in the Windows folder).
    pub windows: bool,
    pub safety: AppSafety,
}

/// Everything needed to create a deleted service again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSnapshot {
    pub display_name: String,
    /// SERVICE_WIN32_OWN_PROCESS and so on.
    pub kind: u32,
    /// SERVICE_AUTO_START, SERVICE_DEMAND_START...
    pub start: u32,
    pub error_control: u32,
    /// The image path exactly as registered.
    pub binary_path: String,
    pub load_order_group: String,
    pub dependencies: Vec<String>,
    pub account: String,
    /// `HKLM\SYSTEM\CurrentControlSet\Services\<id>` with all its values and subkeys
    /// (description, failure actions, parameters...).
    pub key: KeySnapshot,
}

/// Where Windows keeps a service's settings, below HKLM.
pub fn service_key(id: &str) -> String {
    format!(r"SYSTEM\CurrentControlSet\Services\{id}")
}

/// Accounts that need no password, so a deleted service running as one can be created again.
pub fn built_in_account(account: &str) -> bool {
    let a = account.trim().to_lowercase();
    a.is_empty()
        || matches!(
            a.as_str(),
            "localsystem" | r".\localsystem" | r"nt authority\system" | r"nt authority\localservice" | r"nt authority\local service"
                | r"nt authority\networkservice" | r"nt authority\network service"
        )
        || a.starts_with(r"nt service\")
}

/// A service's image path as a normal command line: `\??\` and `\SystemRoot\` prefixes and
/// paths relative to the Windows folder (`system32\...`) are made absolute.
pub fn normalize_image_path(raw: &str, windows_dir: &str) -> String {
    let s = raw.trim();
    let s = s.strip_prefix(r"\??\").unwrap_or(s);
    let lower = s.to_lowercase();
    if lower.starts_with(r"\systemroot\") {
        return format!("{windows_dir}{}", &s[r"\SystemRoot".len()..]);
    }
    if lower.starts_with(r"system32\") || lower.starts_with(r"syswow64\") {
        return format!(r"{windows_dir}\{s}");
    }
    s.to_string()
}

/// Trim spaces and the invisible text-direction marks some descriptions start with.
pub fn clean_text(s: &str) -> String {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).to_string()
}

fn start_type(raw: u32, delayed: bool) -> StartType {
    match raw {
        2 if delayed => StartType::Delayed,
        2 => StartType::Automatic,
        3 => StartType::Manual,
        4 => StartType::Disabled,
        _ => StartType::Other,
    }
}

fn classify(s: &ServiceItem) -> AppSafety {
    let rate = |level, reason: &str| AppSafety { level, reason: reason.to_string() };
    if s.windows {
        return rate(SafetyLevel::Protected, "One of Windows' own services. Changing how it starts can break Windows features, so Sift leaves it alone.");
    }
    let n = format!("{} {}", s.name, s.id).to_lowercase();
    let p = s.publisher.as_deref().unwrap_or("").to_lowercase();
    let t = s.target_path.as_deref().unwrap_or("").to_lowercase();
    if is_security(&[&n, &p, &t]) {
        return rate(SafetyLevel::Protected, "Security software. Keep its service starting with Windows so protection stays on.");
    }
    // Before the hardware and updater rules: a leftover's program is gone whatever it was.
    if s.target_path.is_some() && !s.target_exists {
        return rate(SafetyLevel::Review, "The program it runs was not found. It may be left over from an app that was uninstalled.");
    }
    if is_hardware(&p) {
        return rate(SafetyLevel::Review, "A hardware service. Starting it manually can turn off device features until something starts it.");
    }
    if is_updater(&[&n, &t]) {
        return rate(SafetyLevel::Review, "Keeps an app up to date. Starting it manually can delay the app's updates, including security fixes.");
    }
    rate(
        SafetyLevel::Review,
        "Most apps start their service when they need it, but some expect it to be running already. If the app stops working, set its service back to Automatic.",
    )
}

/// Fill in what is worked out from the raw fields: program, Windows or not, publisher, safety.
fn finish(mut s: ServiceItem) -> ServiceItem {
    let exists = |p: &Path| p.is_file();
    if let Some((program, _)) = crate::startup::split_command(&s.command, exists) {
        s.target_exists = program.is_file();
        s.target_path = Some(program.to_string_lossy().into_owned());
    }
    let target = s.target_path.as_deref().unwrap_or("").to_lowercase();
    s.windows = in_windows_folder(&target);
    #[cfg(windows)]
    if s.target_exists {
        s.publisher = crate::startup::version_strings(Path::new(s.target_path.as_deref().unwrap_or(""))).0;
    }
    s.safety = classify(&s);
    s
}

#[cfg(windows)]
mod scm {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, GetLastError};
    use windows_sys::Win32::Storage::FileSystem::DELETE;
    use windows_sys::Win32::System::Services::{CreateServiceW, DeleteService, SC_MANAGER_CREATE_SERVICE};
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, ChangeServiceConfigW, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW,
        QUERY_SERVICE_CONFIGW, QueryServiceConfig2W, QueryServiceConfigW, SC_ENUM_PROCESS_INFO, SC_HANDLE, SC_MANAGER_CONNECT,
        ChangeServiceConfig2W, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
        SERVICE_DISABLED,
        SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_TRIGGER_INFO, SERVICE_DELAYED_AUTO_START_INFO, SERVICE_DEMAND_START, SERVICE_DESCRIPTIONW,
        SC_STATUS_PROCESS_INFO, SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATE_ALL,
        SERVICE_STATUS_PROCESS, SERVICE_TRIGGER_INFO, SERVICE_WIN32, SERVICE_WIN32_SHARE_PROCESS, QueryServiceStatusEx,
    };
    use windows_sys::Win32::UI::Shell::SHLoadIndirectString;

    use super::*;
    use crate::winreg::wide;

    /// Per-user service templates (`SERVICE_USER_SERVICE` without `SERVICE_USERSERVICE_INSTANCE`)
    /// describe services that only exist as per-user copies; the copies are listed instead.
    const USER_SERVICE: u32 = 0x40;
    const USER_SERVICE_INSTANCE: u32 = 0x80;

    struct Handle(SC_HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle this module opened and still owns.
            unsafe { CloseServiceHandle(self.0) };
        }
    }

    fn manager(access: u32) -> AppResult<Handle> {
        // SAFETY: null machine and database mean this PC's active database.
        let h = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), access) };
        if h.is_null() {
            return Err(AppError::Internal(format!("Windows didn't open its list of services (error {}).", unsafe { GetLastError() })));
        }
        Ok(Handle(h))
    }

    fn open(scm: &Handle, name: &str, access: u32) -> Result<Handle, u32> {
        let w = wide(name);
        // SAFETY: valid manager handle and null-terminated name.
        let h = unsafe { OpenServiceW(scm.0, w.as_ptr(), access) };
        if h.is_null() { Err(unsafe { GetLastError() }) } else { Ok(Handle(h)) }
    }

    /// Read a null-terminated UTF-16 string.
    ///
    /// SAFETY: `p` is null or points at a null-terminated string.
    unsafe fn read_wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0;
        // SAFETY: walks up to the terminator the caller guarantees.
        while unsafe { *p.add(len) } != 0 {
            len += 1;
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
    }

    /// Resolve `@file.dll,-123` resource strings; plain text is returned as is.
    fn indirect(s: String) -> String {
        if !s.starts_with('@') {
            return s;
        }
        let source = wide(&s);
        let mut out = vec![0u16; 1024];
        // SAFETY: buffer of `out.len()` UTF-16 units.
        let hr = unsafe { SHLoadIndirectString(source.as_ptr(), out.as_mut_ptr(), out.len() as u32, std::ptr::null()) };
        if hr < 0 {
            return String::new();
        }
        let end = out.iter().position(|&c| c == 0).unwrap_or(out.len());
        String::from_utf16_lossy(&out[..end])
    }

    /// A QueryServiceConfig(2)W answer in an 8-byte-aligned buffer, sized by asking first.
    fn query(fill: impl Fn(*mut u8, u32, &mut u32) -> i32) -> Option<Vec<u64>> {
        let mut needed = 0u32;
        if fill(std::ptr::null_mut(), 0, &mut needed) == 0 {
            // SAFETY: plain call.
            let err = unsafe { GetLastError() };
            if err != ERROR_INSUFFICIENT_BUFFER || needed == 0 {
                return None;
            }
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
        (fill(buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut needed) != 0).then_some(buf)
    }

    /// Everything Sift shows about one service. `status` (running, process id) comes from
    /// the listing; without it the service is asked directly.
    fn read(scm: &Handle, id: &str, status: Option<(bool, u32)>) -> Option<ServiceItem> {
        let service = open(scm, id, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS).ok()?;
        let h = service.0;
        let (running, process_id) = status.unwrap_or_else(|| {
            let mut st = SERVICE_STATUS_PROCESS::default();
            let mut needed = 0u32;
            // SAFETY: buffer is one SERVICE_STATUS_PROCESS.
            let ok = unsafe {
                QueryServiceStatusEx(h, SC_STATUS_PROCESS_INFO, (&mut st as *mut SERVICE_STATUS_PROCESS).cast(), size_of::<SERVICE_STATUS_PROCESS>() as u32, &mut needed)
            } != 0;
            (ok && st.dwCurrentState == SERVICE_RUNNING, if ok { st.dwProcessId } else { 0 })
        });
        // SAFETY: valid handle; buffers are sized by the first call.
        let config = query(|p, n, need| unsafe { QueryServiceConfigW(h, p.cast(), n, need) })?;
        // SAFETY: the buffer starts with a QUERY_SERVICE_CONFIGW whose strings point into it.
        let (kind, raw_start, command, account, name) = unsafe {
            let c = &*(config.as_ptr() as *const QUERY_SERVICE_CONFIGW);
            (c.dwServiceType, c.dwStartType, read_wide(c.lpBinaryPathName), read_wide(c.lpServiceStartName), read_wide(c.lpDisplayName))
        };
        let description = query(|p, n, need| unsafe { QueryServiceConfig2W(h, SERVICE_CONFIG_DESCRIPTION, p, n, need) })
            // SAFETY: the buffer starts with a SERVICE_DESCRIPTIONW.
            .map(|b| clean_text(&indirect(unsafe { read_wide((*(b.as_ptr() as *const SERVICE_DESCRIPTIONW)).lpDescription) })))
            .filter(|d| !d.is_empty());
        let delayed = query(|p, n, need| unsafe { QueryServiceConfig2W(h, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, p, n, need) })
            // SAFETY: the buffer starts with a SERVICE_DELAYED_AUTO_START_INFO.
            .is_some_and(|b| unsafe { (*(b.as_ptr() as *const SERVICE_DELAYED_AUTO_START_INFO)).fDelayedAutostart } != 0);
        let triggered = query(|p, n, need| unsafe { QueryServiceConfig2W(h, SERVICE_CONFIG_TRIGGER_INFO, p, n, need) })
            // SAFETY: the buffer starts with a SERVICE_TRIGGER_INFO.
            .is_some_and(|b| unsafe { (*(b.as_ptr() as *const SERVICE_TRIGGER_INFO)).cTriggers } > 0);
        let windows_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        Some(finish(ServiceItem {
            id: id.to_string(),
            name: if name.is_empty() { id.to_string() } else { name },
            description,
            publisher: None,
            start: start_type(raw_start, delayed),
            triggered,
            running,
            process_id: (running && process_id != 0).then_some(process_id),
            command: normalize_image_path(&command, &windows_dir),
            target_path: None,
            target_exists: false,
            account: Some(account).filter(|a| !a.is_empty()),
            shared_process: kind & SERVICE_WIN32_SHARE_PROCESS != 0,
            windows: false,
            safety: AppSafety { level: SafetyLevel::Safe, reason: String::new() },
        }))
    }

    pub fn list() -> AppResult<Vec<ServiceItem>> {
        let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
        // (key name, running, process id, service type)
        let mut found: Vec<(String, bool, u32, u32)> = Vec::new();
        let mut buf: Vec<u64> = Vec::new();
        let mut resume = 0u32;
        loop {
            let (mut needed, mut count) = (0u32, 0u32);
            // SAFETY: buffer of `buf.len() * 8` bytes; the resume handle carries between calls.
            let ok = unsafe {
                EnumServicesStatusExW(
                    scm.0,
                    SC_ENUM_PROCESS_INFO,
                    SERVICE_WIN32,
                    SERVICE_STATE_ALL,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 8) as u32,
                    &mut needed,
                    &mut count,
                    &mut resume,
                    std::ptr::null(),
                )
            } != 0;
            let err = if ok { 0 } else { unsafe { GetLastError() } };
            // SAFETY: the call wrote `count` entries at the start of the buffer, with
            // strings stored later in the same buffer.
            let entries = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize) };
            for e in entries {
                let status = e.ServiceStatusProcess;
                // SAFETY: strings written by the call above.
                let id = unsafe { read_wide(e.lpServiceName) };
                found.push((id, status.dwCurrentState == SERVICE_RUNNING, status.dwProcessId, status.dwServiceType));
            }
            if ok {
                break;
            }
            if err != ERROR_MORE_DATA {
                return Err(AppError::Internal(format!("Windows didn't list its services (error {err}).")));
            }
            buf = vec![0u64; (needed as usize).div_ceil(8) + 1];
        }
        let mut services: Vec<ServiceItem> = found
            .into_iter()
            .filter(|(.., kind)| kind & USER_SERVICE == 0 || kind & USER_SERVICE_INSTANCE != 0)
            .filter_map(|(id, running, pid, _)| read(&scm, &id, Some((running, pid))))
            .collect();
        services.sort_by_key(|s| s.name.to_lowercase());
        Ok(services)
    }

    /// One service, by key name, with its current state.
    fn find(scm: &Handle, id: &str) -> AppResult<ServiceItem> {
        read(scm, id, None).ok_or_else(|| AppError::InvalidInput("This service is no longer installed. Refresh the list, then try again.".into()))
    }

    /// One service as Windows reports it now.
    pub fn get(id: &str) -> AppResult<ServiceItem> {
        let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
        find(&scm, id)
    }

    /// Make a service start automatically or manually. Returns the service as Windows now
    /// reports it, and the change for the change history (None if nothing changed).
    pub fn set_automatic(id: &str, automatic: bool, acknowledge_review: bool) -> AppResult<(ServiceItem, Option<Change>)> {
        let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
        let item = find(&scm, id)?;
        let is_automatic = matches!(item.start, StartType::Automatic | StartType::Delayed);
        if (automatic && is_automatic) || (!automatic && item.start == StartType::Manual) {
            return Ok((item, None));
        }
        match item.safety.level {
            SafetyLevel::Protected => {
                return Err(AppError::InvalidInput(format!("Sift doesn't change how this service starts. {}", item.safety.reason)));
            }
            // Only taking a service off Automatic needs the confirmation.
            SafetyLevel::Review if is_automatic && !acknowledge_review => {
                return Err(AppError::InvalidInput("Confirm that you've checked this service before making it start manually.".into()));
            }
            _ => {}
        }
        let start = if automatic { SERVICE_AUTO_START } else { SERVICE_DEMAND_START };
        write_start(&scm, &item, start, None)?;
        let updated = find(&scm, id)?;
        let now_automatic = matches!(updated.start, StartType::Automatic | StartType::Delayed);
        if now_automatic != automatic || (!automatic && updated.start != StartType::Manual) {
            return Err(AppError::Internal("Windows accepted the change, but the service still shows its old start type.".into()));
        }
        tracing::info!(id, automatic, "service start type changed");
        let change = Change::ServiceStart { id: updated.id.clone(), before: item.start, after: updated.start };
        Ok((updated, Some(change)))
    }

    /// Undo: put a service's start type back exactly, whatever its rating.
    pub fn restore_start(id: &str, start: StartType) -> AppResult<ServiceItem> {
        let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
        let item = find(&scm, id)?;
        if item.start == start {
            return Ok(item);
        }
        let (code, delayed) = match start {
            StartType::Automatic => (SERVICE_AUTO_START, Some(false)),
            StartType::Delayed => (SERVICE_AUTO_START, Some(true)),
            StartType::Manual => (SERVICE_DEMAND_START, None),
            StartType::Disabled => (SERVICE_DISABLED, None),
            StartType::Other => return Err(AppError::InvalidInput("Sift doesn't change services that start with the system.".into())),
        };
        write_start(&scm, &item, code, delayed)?;
        let updated = find(&scm, id)?;
        if updated.start != start {
            return Err(AppError::Internal("Windows accepted the change, but the service still shows another start type.".into()));
        }
        tracing::info!(id, ?start, "service start type restored");
        Ok(updated)
    }

    const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
    const ERROR_SERVICE_MARKED_FOR_DELETE: u32 = 1072;
    const ERROR_SERVICE_EXISTS: u32 = 1073;

    fn needs_admin(what: &str) -> AppError {
        if crate::platform::is_elevated() {
            AppError::InvalidInput(format!("Windows doesn't let Sift {what}, even as administrator."))
        } else {
            AppError::NeedsAdmin(format!("Windows only lets an administrator {what}. Choose File > Restart as administrator, then try again."))
        }
    }

    /// Is a service with this key name installed? One Windows is deleting counts as gone.
    pub fn exists(id: &str) -> AppResult<bool> {
        let scm = manager(SC_MANAGER_CONNECT)?;
        match open(&scm, id, SERVICE_QUERY_STATUS) {
            Ok(_) => Ok(true),
            Err(ERROR_SERVICE_DOES_NOT_EXIST | ERROR_SERVICE_MARKED_FOR_DELETE) => Ok(false),
            // It's there, but this account may not look at it.
            Err(ERROR_ACCESS_DENIED) => Ok(true),
            Err(code) => Err(AppError::Internal(format!("Windows didn't open the service (error {code})."))),
        }
    }

    /// A list of null-terminated strings, ended by an empty one (REG_MULTI_SZ layout).
    ///
    /// SAFETY: `p` is null or points at such a list.
    unsafe fn read_multi(p: *const u16) -> Vec<String> {
        let mut out = Vec::new();
        if p.is_null() {
            return out;
        }
        let mut at = p;
        loop {
            // SAFETY: each string ends in a terminator; the list ends with an empty string.
            let s = unsafe { read_wide(at) };
            if s.is_empty() {
                return out;
            }
            at = unsafe { at.add(s.encode_utf16().count() + 1) };
            out.push(s);
        }
    }

    /// Delete a stopped service an app left behind. Returns everything needed to create it
    /// again; nothing is deleted unless all of it could be read.
    pub fn remove(id: &str) -> AppResult<ServiceSnapshot> {
        let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
        let item = find(&scm, id)?;
        if item.windows {
            return Err(AppError::InvalidInput("Sift doesn't delete Windows' own services.".into()));
        }
        if item.running {
            return Err(AppError::InvalidInput("It's running, so something still uses it. Sift only deletes services that are stopped.".into()));
        }
        let service = match open(&scm, id, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | DELETE) {
            Ok(h) => h,
            Err(ERROR_ACCESS_DENIED) => return Err(needs_admin("delete services")),
            Err(code) => return Err(AppError::Internal(format!("Windows didn't open the service (error {code})."))),
        };
        let h = service.0;
        // SAFETY: valid handle; the buffer is sized by the first call.
        let config = query(|p, n, need| unsafe { QueryServiceConfigW(h, p.cast(), n, need) })
            .ok_or_else(|| AppError::Internal("Windows didn't describe the service.".into()))?;
        // SAFETY: the buffer starts with a QUERY_SERVICE_CONFIGW whose strings point into it.
        let mut snapshot = unsafe {
            let c = &*(config.as_ptr() as *const QUERY_SERVICE_CONFIGW);
            ServiceSnapshot {
                display_name: read_wide(c.lpDisplayName),
                kind: c.dwServiceType,
                start: c.dwStartType,
                error_control: c.dwErrorControl,
                binary_path: read_wide(c.lpBinaryPathName),
                load_order_group: read_wide(c.lpLoadOrderGroup),
                dependencies: read_multi(c.lpDependencies),
                account: read_wide(c.lpServiceStartName),
                key: KeySnapshot { values: Vec::new(), keys: Vec::new() },
            }
        };
        if snapshot.kind & SERVICE_WIN32 == 0 {
            return Err(AppError::InvalidInput("It's a driver. Sift doesn't delete drivers.".into()));
        }
        if !built_in_account(&snapshot.account) {
            return Err(AppError::InvalidInput(format!(
                "It runs as {}, whose password Sift can't put back, so it doesn't delete it.",
                snapshot.account
            )));
        }
        snapshot.key = match crate::winreg::read_tree(crate::winreg::Hive::LocalMachine, &service_key(id), crate::winreg::View::Native) {
            Ok(Some(k)) => k,
            Ok(None) => return Err(AppError::Internal("Its settings weren't found in the registry.".into())),
            Err(_) => return Err(AppError::InvalidInput("Part of its settings can't be read, so it wasn't deleted: Sift only removes what it can put back.".into())),
        };
        // SAFETY: valid handle opened with DELETE.
        if unsafe { DeleteService(h) } == 0 {
            let code = unsafe { GetLastError() };
            return Err(match code {
                ERROR_ACCESS_DENIED => needs_admin("delete services"),
                ERROR_SERVICE_MARKED_FOR_DELETE => AppError::InvalidInput("Windows is already deleting it.".into()),
                code => AppError::Internal(format!("Windows didn't delete the service (error {code}).")),
            });
        }
        tracing::info!(id, "service deleted");
        Ok(snapshot)
    }

    /// Create a deleted service again, then put back the rest of its registry key (Undo of
    /// `remove`). It isn't started.
    pub fn recreate(id: &str, s: &ServiceSnapshot) -> AppResult<()> {
        let scm = match manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE) {
            Ok(h) => h,
            Err(_) => return Err(needs_admin("create services")),
        };
        let opt = |v: &str| if v.is_empty() { None } else { Some(wide(v)) };
        let ptr = |v: &Option<Vec<u16>>| v.as_ref().map_or(std::ptr::null(), |w| w.as_ptr());
        let name = wide(id);
        let display = opt(&s.display_name);
        let binary = wide(&s.binary_path);
        let group = opt(&s.load_order_group);
        let account = opt(&s.account);
        // Dependencies as a double-null-terminated list.
        let deps: Option<Vec<u16>> = (!s.dependencies.is_empty()).then(|| {
            let mut w: Vec<u16> = s.dependencies.iter().flat_map(|d| d.encode_utf16().chain(std::iter::once(0))).collect();
            w.push(0);
            w
        });
        // SAFETY: valid manager handle; every string is null-terminated and outlives the
        // call; a null password suits the built-in accounts `remove` allows.
        let h = unsafe {
            CreateServiceW(
                scm.0,
                name.as_ptr(),
                ptr(&display),
                SERVICE_QUERY_STATUS,
                s.kind,
                s.start,
                s.error_control,
                binary.as_ptr(),
                ptr(&group),
                std::ptr::null_mut(),
                ptr(&deps),
                ptr(&account),
                std::ptr::null(),
            )
        };
        if h.is_null() {
            let code = unsafe { GetLastError() };
            return Err(match code {
                ERROR_ACCESS_DENIED => needs_admin("create services"),
                ERROR_SERVICE_EXISTS => AppError::InvalidInput(format!("A service called {id} is installed again.")),
                ERROR_SERVICE_MARKED_FOR_DELETE => {
                    AppError::InvalidInput("Windows hasn't finished deleting it yet. Restart Windows, then undo again.".into())
                }
                code => AppError::Internal(format!("Windows didn't create the service (error {code}).")),
            });
        }
        drop(Handle(h));
        crate::winreg::write_tree(crate::winreg::Hive::LocalMachine, &service_key(id), crate::winreg::View::Native, &s.key).map_err(|code| {
            AppError::Internal(format!("The service is back, but some of its settings weren't (error {code})."))
        })?;
        tracing::info!(id, "service created again");
        Ok(())
    }

    /// Set the start type, and the delayed-start flag when given. Nothing else changes.
    fn write_start(scm: &Handle, item: &ServiceItem, start: u32, delayed: Option<bool>) -> AppResult<()> {
        let service = match open(scm, &item.id, SERVICE_CHANGE_CONFIG | SERVICE_QUERY_CONFIG) {
            Ok(h) => h,
            Err(ERROR_ACCESS_DENIED) if !crate::platform::is_elevated() => {
                return Err(AppError::NeedsAdmin(
                    "Windows only lets an administrator change how services start. Choose File > Restart as administrator, then try again.".into(),
                ));
            }
            Err(ERROR_ACCESS_DENIED) => {
                return Err(AppError::InvalidInput("Windows doesn't let Sift change this service, even as administrator. Its own software protects it.".into()));
            }
            Err(code) => return Err(AppError::Internal(format!("Windows didn't open the service (error {code})."))),
        };
        // SAFETY: valid handle; nulls leave every other setting unchanged.
        let ok = unsafe {
            ChangeServiceConfigW(
                service.0,
                SERVICE_NO_CHANGE,
                start,
                SERVICE_NO_CHANGE,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        } != 0;
        if !ok {
            let code = unsafe { GetLastError() };
            return Err(AppError::Internal(format!("Windows did not accept the change (error {code}).")));
        }
        if let Some(delayed) = delayed {
            let info = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: delayed.into() };
            // SAFETY: valid handle opened with SERVICE_CHANGE_CONFIG; `info` outlives the call.
            let ok = unsafe { ChangeServiceConfig2W(service.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, &info as *const _ as *const _) } != 0;
            if !ok {
                let code = unsafe { GetLastError() };
                return Err(AppError::Internal(format!("Windows did not accept the delayed-start setting (error {code}).")));
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use scm::{exists, get, list, recreate, remove, restore_start, set_automatic};

#[cfg(not(windows))]
pub fn exists(_: &str) -> AppResult<bool> {
    Ok(false)
}

#[cfg(not(windows))]
pub fn remove(_: &str) -> AppResult<ServiceSnapshot> {
    Err(AppError::InvalidInput("Services can only be changed on Windows.".into()))
}

#[cfg(not(windows))]
pub fn recreate(_: &str, _: &ServiceSnapshot) -> AppResult<()> {
    Err(AppError::InvalidInput("Services can only be changed on Windows.".into()))
}

#[cfg(not(windows))]
pub fn list() -> AppResult<Vec<ServiceItem>> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub fn set_automatic(_: &str, _: bool, _: bool) -> AppResult<(ServiceItem, Option<Change>)> {
    Err(AppError::InvalidInput("Services can only be changed on Windows.".into()))
}

#[cfg(not(windows))]
pub fn get(_: &str) -> AppResult<ServiceItem> {
    Err(AppError::InvalidInput("Services exist only on Windows.".into()))
}

#[cfg(not(windows))]
pub fn restore_start(_: &str, _: StartType) -> AppResult<ServiceItem> {
    Err(AppError::InvalidInput("Services can only be changed on Windows.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_paths() {
        let w = r"C:\Windows";
        assert_eq!(normalize_image_path(r"\SystemRoot\System32\svchost.exe -k netsvcs", w), r"C:\Windows\System32\svchost.exe -k netsvcs");
        assert_eq!(normalize_image_path(r"system32\svchost.exe -k LocalService", w), r"C:\Windows\system32\svchost.exe -k LocalService");
        assert_eq!(normalize_image_path(r"\??\C:\Program Files\App\svc.exe", w), r"C:\Program Files\App\svc.exe");
        assert_eq!(normalize_image_path(r#""C:\Program Files\App\svc.exe" /run"#, w), r#""C:\Program Files\App\svc.exe" /run"#);
    }

    #[test]
    fn descriptions_lose_direction_marks() {
        assert_eq!(clean_text("\u{202a}Manages resources\u{202c} "), "Manages resources");
        assert_eq!(clean_text("  Plain  "), "Plain");
    }

    #[test]
    fn start_types() {
        assert_eq!(start_type(2, false), StartType::Automatic);
        assert_eq!(start_type(2, true), StartType::Delayed);
        assert_eq!(start_type(3, true), StartType::Manual);
        assert_eq!(start_type(4, false), StartType::Disabled);
        assert_eq!(start_type(0, false), StartType::Other);
    }

    fn service(id: &str, publisher: Option<&str>, target: Option<&str>, exists: bool, windows: bool) -> ServiceItem {
        ServiceItem {
            id: id.into(),
            name: id.into(),
            description: None,
            publisher: publisher.map(Into::into),
            start: StartType::Automatic,
            triggered: false,
            running: true,
            process_id: None,
            command: String::new(),
            target_path: target.map(Into::into),
            target_exists: exists,
            account: None,
            shared_process: false,
            windows,
            safety: AppSafety { level: SafetyLevel::Safe, reason: String::new() },
        }
    }

    #[test]
    fn safety_ratings() {
        let level = |s: ServiceItem| classify(&s).level;
        assert_eq!(level(service("Dnscache", Some("Microsoft Corporation"), Some(r"C:\Windows\System32\svchost.exe"), true, true)), SafetyLevel::Protected);
        assert_eq!(level(service("WinDefend", Some("Microsoft Corporation"), Some(r"C:\ProgramData\Microsoft\Windows Defender\x.exe"), true, false)), SafetyLevel::Protected);
        assert_eq!(level(service("NVDisplay.ContainerLocalSystem", Some("NVIDIA Corporation"), Some(r"C:\x\nv.exe"), true, false)), SafetyLevel::Review);
        assert_eq!(level(service("edgeupdate", Some("Microsoft Corporation"), Some(r"C:\x\MicrosoftEdgeUpdate.exe"), true, false)), SafetyLevel::Review);
        // Third-party services are never rated Safe: some apps need theirs running.
        assert_eq!(level(service("SteamClient", Some("Valve"), Some(r"C:\x\steam.exe"), true, false)), SafetyLevel::Review);
    }

    #[cfg(windows)]
    #[test]
    fn lists_without_panicking() {
        let services = list().expect("the Service Control Manager should answer");
        assert!(services.iter().all(|s| !s.id.is_empty() && !s.name.is_empty()));
        // Every Windows install has its own services, and they are Protected.
        assert!(services.iter().any(|s| s.windows && s.safety.level == SafetyLevel::Protected));
    }
}
