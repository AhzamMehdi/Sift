//! Closing Sift: for the user (`quit`), and for Sift's installer, so an update doesn't need
//! the user to exit it first. Neither closes it in the middle of a change without a word.
//!
//! Sift runs as administrator and its installer doesn't, so Windows won't let the installer
//! close it. Instead Sift waits on a named event, which the installer signals
//! (`windows/hooks.nsh`) after asking the user. Sift then exits as File > Exit does, unless
//! it is changing something: then it stays open and says so.
//!
//! The event accepts a signal from normal programs of whoever is signed in, and not from
//! sandboxed ones (browser pages and the like). A signal can only ask Sift to close.

use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::commands::AppState;

#[cfg(windows)]
mod win {
    use tauri::{AppHandle, Emitter, Manager};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

    use crate::commands::AppState;
    use crate::winreg::wide;

    /// Full access for Windows and administrators; signed-in users may signal it
    /// (EVENT_MODIFY_STATE) and wait on it. Medium integrity, so programs that aren't
    /// elevated reach it and sandboxed ones don't.
    const ACCESS: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100002;;;IU)S:(ML;;NW;;;ME)";

    /// The name the installer opens. `Local\` keeps it to this Windows session.
    pub(super) fn event_name(identifier: &str) -> String {
        format!(r"Local\{identifier}-close")
    }

    pub(super) struct Event(HANDLE);

    // SAFETY: an event handle may be used from any thread.
    unsafe impl Send for Event {}

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by `create` and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    impl Event {
        pub(super) fn create(name: &str) -> Result<Self, u32> {
            let (name, access) = (wide(name), wide(ACCESS));
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            // SAFETY: both strings end in NUL and outlive the calls; the descriptor is freed
            // after CreateEventW has copied it.
            unsafe {
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(access.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) == 0 {
                    return Err(GetLastError());
                }
                let attributes = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
                // Resets itself after each wait; not signalled yet.
                let event = CreateEventW(&attributes, 0, 0, name.as_ptr());
                let error = GetLastError();
                LocalFree(sd as _);
                if event.is_null() { Err(error) } else { Ok(Event(event)) }
            }
        }

        /// Wait for a signal; false if none came in time.
        pub(super) fn wait(&self, milliseconds: u32) -> bool {
            // SAFETY: the handle is live while `self` is.
            unsafe { WaitForSingleObject(self.0, milliseconds) == WAIT_OBJECT_0 }
        }
    }

    pub fn listen(app: &AppHandle) {
        let event = match Event::create(&event_name(&app.config().identifier)) {
            Ok(event) => event,
            Err(code) => {
                tracing::warn!(code, "the installer won't be able to close Sift");
                return;
            }
        };
        let app = app.clone();
        let spawned = std::thread::Builder::new().name("sift-close".into()).spawn(move || {
            while event.wait(INFINITE) {
                let state = app.state::<AppState>();
                if super::changing(&state) {
                    tracing::info!("the installer asked Sift to close; not while something is being changed");
                    crate::cmd_system::bring_to_front(&app);
                    let _ = app.emit_to("main", super::REFUSED_EVENT, "installer");
                } else {
                    tracing::info!("closing for the installer");
                    app.exit(0);
                    return;
                }
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "the installer won't be able to close Sift");
        }
    }

    #[cfg(test)]
    mod tests {
        use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent};

        use super::*;

        #[test]
        fn the_installer_can_signal_and_no_more() {
            let name = format!(r"Local\sift-test-close-{}", std::process::id());
            let event = Event::create(&name).unwrap();
            assert!(!event.wait(0));
            let name = wide(&name);
            // SAFETY: a NUL-terminated name; the handles are closed below.
            unsafe {
                // EVENT_MODIFY_STATE, as the installer asks for.
                let signal = OpenEventW(0x0002, 0, name.as_ptr());
                assert!(!signal.is_null());
                assert_ne!(SetEvent(signal), 0);
                CloseHandle(signal);
                if !crate::platform::is_elevated() {
                    // Nothing beyond that; DELETE stands for the rest.
                    assert!(OpenEventW(0x0001_0002, 0, name.as_ptr()).is_null());
                }
            }
            assert!(event.wait(1000));
            assert!(!event.wait(0), "one signal, one request");
        }

        #[test]
        fn the_installer_uses_the_same_name() {
            let hooks = include_str!("../windows/hooks.nsh");
            assert!(hooks.contains(&event_name("${SIFT_ID}")));
            let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
            assert!(hooks.contains(&format!("!define SIFT_ID \"{}\"", config["identifier"].as_str().unwrap())));
        }
    }
}

/// Sent to the window when the installer asked and Sift is in the middle of a change.
#[cfg(windows)]
const REFUSED_EVENT: &str = "close-refused";

/// How long after a refusal asking again closes Sift anyway.
const INSIST: Duration = Duration::from_secs(10);

/// Is Sift deleting something or running a Windows tool, an installer or an update?
fn changing(state: &AppState) -> bool {
    state.removal_busy.load(Ordering::SeqCst) || state.tool_busy.load(Ordering::SeqCst)
}

/// Exit because the user asked to. In the middle of a change the first request is refused
/// and explained; a second one soon after is obeyed, so nothing stuck can keep Sift open.
pub fn quit(app: &AppHandle) {
    static REFUSED: Mutex<Option<Instant>> = Mutex::new(None);
    let mut refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    if changing(&app.state::<AppState>()) && !insisted(*refused, Instant::now()) {
        tracing::info!("asked to exit while something is being changed");
        *refused = Some(Instant::now());
        crate::cmd_system::bring_to_front(app);
        let _ = app.emit_to("main", REFUSED_EVENT, "user");
        return;
    }
    app.exit(0);
}

fn insisted(refused: Option<Instant>, now: Instant) -> bool {
    refused.is_some_and(|at| now.duration_since(at) < INSIST)
}

#[cfg(test)]
#[test]
fn asking_again_soon_closes() {
    let now = Instant::now();
    assert!(!insisted(None, now));
    assert!(insisted(Some(now), now + Duration::from_secs(3)));
    assert!(!insisted(Some(now), now + Duration::from_secs(11)));
}

/// Start listening for the installer. Called from the setup hook.
#[cfg(windows)]
pub use win::listen;

#[cfg(not(windows))]
pub fn listen(_app: &tauri::AppHandle) {}
