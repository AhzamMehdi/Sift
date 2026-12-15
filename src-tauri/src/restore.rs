//! Windows restore points, through System Restore (`SRSetRestorePointW`).
//!
//! Windows needs administrator rights for this and System Protection turned on for the
//! system drive. It also makes at most one restore point a day by default: if one was made
//! in the last 24 hours, Windows keeps that one instead of making another.

use serde::Serialize;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RestorePoint {
    /// Windows' sequence number for it.
    Created { sequence: i64 },
    /// System Protection is off, so Windows can't make restore points.
    Off,
}

#[cfg(windows)]
pub fn create(description: &str) -> AppResult<RestorePoint> {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SERVICE_DISABLED};
    use windows_sys::Win32::System::Restore::{
        BEGIN_SYSTEM_CHANGE, END_SYSTEM_CHANGE, MODIFY_SETTINGS, RESTOREPOINTINFOW, SRSetRestorePointW, STATEMGRSTATUS,
    };

    if !crate::platform::is_elevated() {
        return Err(AppError::NeedsAdmin(
            "Windows only lets an administrator make restore points. Choose File > Restart as administrator, then try again.".into(),
        ));
    }
    // System Restore shows up to 64 characters. (The structures are packed, so fields are
    // copied in and out rather than borrowed.)
    let mut text = [0u16; 256];
    for (slot, unit) in text.iter_mut().zip(description.encode_utf16().take(63)) {
        *slot = unit;
    }
    let mut info = RESTOREPOINTINFOW { dwEventType: BEGIN_SYSTEM_CHANGE, dwRestorePtType: MODIFY_SETTINGS, llSequenceNumber: 0, szDescription: text };
    let mut status = STATEMGRSTATUS { nStatus: 0, llSequenceNumber: 0 };
    // SAFETY: valid, initialised structures for the call's lifetime.
    let ok = unsafe { SRSetRestorePointW(&info, &mut status) } != 0;
    let (code, sequence) = (status.nStatus, status.llSequenceNumber);
    if !ok {
        return match code {
            ERROR_SERVICE_DISABLED => Ok(RestorePoint::Off),
            ERROR_ACCESS_DENIED => Err(AppError::InvalidInput("Windows didn't let Sift make a restore point.".into())),
            code => Err(AppError::Internal(format!("Windows didn't make a restore point (error {code})."))),
        };
    }
    // Close it: nothing else is part of this restore point.
    info.dwEventType = END_SYSTEM_CHANGE;
    info.llSequenceNumber = sequence;
    let mut end = STATEMGRSTATUS { nStatus: 0, llSequenceNumber: 0 };
    // SAFETY: as above.
    unsafe { SRSetRestorePointW(&info, &mut end) };
    tracing::info!(sequence, "restore point made");
    Ok(RestorePoint::Created { sequence })
}

#[cfg(not(windows))]
pub fn create(_: &str) -> AppResult<RestorePoint> {
    Err(AppError::InvalidInput("Restore points exist only on Windows.".into()))
}

/// Open System Properties at System Protection, where restore points are turned on and
/// used. Windows asks for administrator rights itself.
#[cfg(windows)]
pub fn open_settings() -> AppResult<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let exe = crate::winreg::wide(&format!(r"{system}\System32\SystemPropertiesProtection.exe"));
    let verb = crate::winreg::wide("open");
    // SAFETY: valid NUL-terminated strings; optional parameters are null.
    let rc = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), exe.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) } as isize;
    if rc > 32 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(1223) {
        return Ok(()); // the user declined the administrator prompt
    }
    Err(AppError::Io(err))
}

#[cfg(not(windows))]
pub fn open_settings() -> AppResult<()> {
    Err(AppError::InvalidInput("System Protection exists only on Windows.".into()))
}
