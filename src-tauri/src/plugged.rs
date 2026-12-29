//! Tells the window when a drive or phone is plugged in or removed, so the Drives list
//! updates by itself.

pub const EVENT: &str = "devices-changed";

#[cfg(windows)]
pub fn listen(app: &tauri::AppHandle) {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;

    use tauri::Emitter;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Devices::PortableDevices::GUID_DEVINTERFACE_WPD;
    use windows_sys::Win32::System::Ioctl::GUID_DEVINTERFACE_VOLUME;

    static CHANGED: OnceLock<Sender<()>> = OnceLock::new();

    unsafe extern "system" fn on_change(_: HCMNOTIFICATION, _: *const c_void, _: CM_NOTIFY_ACTION, _: *const CM_NOTIFY_EVENT_DATA, _: u32) -> u32 {
        if let Some(tx) = CHANGED.get() {
            let _ = tx.send(());
        }
        0
    }

    let (tx, rx) = channel();
    if CHANGED.set(tx).is_err() {
        return;
    }
    let app = app.clone();
    let started = std::thread::Builder::new().name("sift-devices".into()).spawn(move || {
        while rx.recv().is_ok() {
            // Changes come in bursts, and a drive letter follows shortly after its device.
            while rx.recv_timeout(Duration::from_millis(1500)).is_ok() {}
            let _ = app.emit(EVENT, ());
        }
    });
    if let Err(e) = started {
        tracing::warn!(error = %e, "cannot watch for new drives");
        return;
    }
    for class in [GUID_DEVINTERFACE_VOLUME, GUID_DEVINTERFACE_WPD] {
        // SAFETY: the filter is plain data that is copied by the call. The callback is a
        // static function, and the registration lasts as long as the app.
        let rc = unsafe {
            let mut filter: CM_NOTIFY_FILTER = std::mem::zeroed();
            filter.cbSize = size_of::<CM_NOTIFY_FILTER>() as u32;
            filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
            filter.u.DeviceInterface.ClassGuid = class;
            let mut handle: HCMNOTIFICATION = std::mem::zeroed();
            CM_Register_Notification(&filter, std::ptr::null(), Some(on_change), &mut handle)
        };
        if rc != CR_SUCCESS {
            tracing::warn!(code = rc, "cannot watch for new drives");
        }
    }
}

#[cfg(not(windows))]
pub fn listen(_: &tauri::AppHandle) {}
