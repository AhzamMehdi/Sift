//! VORP account sign-in.
//!
//! Sift signs in with a VORP account (the same accounts as the VORP file-sharing app).
//! All network calls happen here, in Rust; the UI's CSP still allows IPC only.
//!
//! What leaves the PC: the sign-in itself, and a small usage summary (app version,
//! number of scans kept, total bytes of the latest scan of each location, time of the
//! last scan). File names, paths and scan contents never do.
//!
//! The session token is stored encrypted with Windows DPAPI (current user), so it can
//! only be read back by the same Windows account on the same PC.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::State;

use crate::commands::{AppState, blocking};
use crate::error::{AppError, AppResult};

const DEFAULT_API: &str = "https://projectvorp.com/api";

fn api_base() -> String {
    std::env::var("SIFT_VORP_API").unwrap_or_else(|_| DEFAULT_API.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VorpUser {
    pub user_id: String,
    pub username: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Session {
    token: String,
    user: VorpUser,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SignInOutcome {
    #[serde(rename_all = "camelCase")]
    SignedIn { user: VorpUser },
    #[serde(rename_all = "camelCase")]
    Needs2fa { pending_token: String },
}

pub struct VorpState {
    path: PathBuf,
    session: Mutex<Option<Session>>,
}

impl VorpState {
    pub fn load(path: PathBuf) -> Self {
        let session = std::fs::read(&path)
            .ok()
            .and_then(|b| unprotect(&b))
            .and_then(|b| serde_json::from_slice::<Session>(&b).ok());
        VorpState { path, session: Mutex::new(session) }
    }

    /// The session token, if signed in.
    pub fn token(&self) -> Option<String> {
        self.get().map(|s| s.token)
    }

    fn get(&self) -> Option<Session> {
        self.session.lock().ok().and_then(|s| s.clone())
    }

    fn set(&self, session: Option<Session>) -> AppResult<()> {
        match &session {
            Some(s) => {
                let plain = serde_json::to_vec(s).map_err(|e| AppError::Internal(e.to_string()))?;
                let sealed = protect(&plain).ok_or_else(|| AppError::Internal("could not encrypt the session".into()))?;
                std::fs::write(&self.path, sealed)?;
            }
            None => match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            },
        }
        if let Ok(mut slot) = self.session.lock() {
            *slot = session;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- HTTP

enum Failure {
    /// The server answered with an error status; message is its `error` field.
    Status(u16, String),
    /// No answer (offline, DNS, TLS, timeout).
    Network(String),
}

impl From<Failure> for AppError {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Status(_, msg) => AppError::Vorp(msg),
            Failure::Network(_) => AppError::Vorp("Can't reach VORP. Check your internet connection and try again.".into()),
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Sift/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn call(method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> Result<Value, Failure> {
    let mut req = agent().request(method, &format!("{}{}", api_base(), path));
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    let result = match body {
        Some(b) => req.send_json(b),
        None => req.call(),
    };
    match result {
        Ok(resp) => resp.into_json::<Value>().map_err(|e| Failure::Network(e.to_string())),
        Err(ureq::Error::Status(code, resp)) => {
            let msg = resp
                .into_json::<Value>()
                .ok()
                .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
                .unwrap_or_else(|| format!("VORP returned an error ({code})."));
            Err(Failure::Status(code, msg))
        }
        Err(e) => {
            tracing::warn!(error = %e, path, "VORP request failed");
            Err(Failure::Network(e.to_string()))
        }
    }
}

fn user_from(v: &Value) -> AppResult<VorpUser> {
    serde_json::from_value(v.clone()).map_err(|_| AppError::Vorp("VORP sent an unexpected answer. Try again.".into()))
}

/// Turn a sign-in answer (`{ token, user }` or `{ requires2fa, pendingToken }`) into an outcome.
fn finish_sign_in(vorp: &VorpState, v: Value) -> AppResult<SignInOutcome> {
    if v.get("requires2fa").and_then(Value::as_bool) == Some(true) {
        let pending_token = v.get("pendingToken").and_then(Value::as_str).unwrap_or_default().to_string();
        return Ok(SignInOutcome::Needs2fa { pending_token });
    }
    let token = v.get("token").and_then(Value::as_str).ok_or_else(|| AppError::Vorp("VORP sent an unexpected answer. Try again.".into()))?;
    let user = user_from(v.get("user").unwrap_or(&Value::Null))?;
    vorp.set(Some(Session { token: token.to_string(), user: user.clone() }))?;
    tracing::info!(username = %user.username, "signed in to VORP");
    Ok(SignInOutcome::SignedIn { user })
}

// ---------------------------------------------------------------- commands

/// The signed-in user, or None. Checks the saved session with VORP; if VORP can't be
/// reached the saved session is trusted, so Sift still opens offline.
#[tauri::command]
pub async fn vorp_session(vorp: State<'_, VorpState>) -> AppResult<Option<VorpUser>> {
    let Some(session) = vorp.get() else { return Ok(None) };
    let token = session.token.clone();
    match blocking(move || Ok(call("GET", "/auth/me", Some(&token), None))).await? {
        Ok(v) => {
            let user = user_from(&v).unwrap_or(session.user.clone());
            vorp.set(Some(Session { token: session.token, user: user.clone() }))?;
            Ok(Some(user))
        }
        Err(Failure::Status(401 | 403 | 404, _)) => {
            vorp.set(None)?;
            Ok(None)
        }
        Err(_) => Ok(Some(session.user)),
    }
}

#[tauri::command]
pub async fn vorp_sign_in(vorp: State<'_, VorpState>, email: String, password: String) -> AppResult<SignInOutcome> {
    let email = email.trim().to_string();
    if email.is_empty() || password.is_empty() {
        return Err(AppError::InvalidInput("Enter your email and password.".into()));
    }
    let v = blocking(move || Ok(call("POST", "/auth/login", None, Some(json!({ "email": email, "password": password })))?)).await?;
    finish_sign_in(&vorp, v)
}

#[tauri::command]
pub async fn vorp_verify_2fa(vorp: State<'_, VorpState>, pending_token: String, code: String) -> AppResult<SignInOutcome> {
    let v = blocking(move || {
        Ok(call("POST", "/auth/2fa/verify-login", None, Some(json!({ "pendingToken": pending_token, "code": code.trim() })))?)
    })
    .await?;
    finish_sign_in(&vorp, v)
}

#[tauri::command]
pub async fn vorp_request_code(email: String) -> AppResult<()> {
    let email = email.trim().to_string();
    if email.is_empty() {
        return Err(AppError::InvalidInput("Enter your email.".into()));
    }
    blocking(move || Ok(call("POST", "/auth/otp/request", None, Some(json!({ "email": email, "purpose": "login" })))?)).await?;
    Ok(())
}

#[tauri::command]
pub async fn vorp_verify_code(vorp: State<'_, VorpState>, email: String, code: String) -> AppResult<SignInOutcome> {
    let v = blocking(move || {
        Ok(call("POST", "/auth/otp/verify-login", None, Some(json!({ "email": email.trim(), "otp": code.trim() })))?)
    })
    .await?;
    finish_sign_in(&vorp, v)
}

#[tauri::command]
pub fn vorp_sign_out(vorp: State<'_, VorpState>) -> AppResult<()> {
    vorp.set(None)?;
    tracing::info!("signed out of VORP");
    Ok(())
}

/// Send the usage summary. Best effort: failures are logged, never shown.
#[tauri::command]
pub async fn vorp_report_usage(vorp: State<'_, VorpState>, state: State<'_, AppState>) -> AppResult<()> {
    let Some(session) = vorp.get() else { return Ok(()) };
    let db_path = state.db_path.clone();
    blocking(move || {
        let conn = crate::db::open(&db_path)?;
        let (scan_count, last_scan_at): (i64, Option<i64>) =
            conn.query_row("SELECT COUNT(*), MAX(finished_at) FROM scans WHERE status = 'completed'", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        // Latest completed scan of each location, so rescans aren't counted twice.
        let scanned_bytes: i64 = conn.query_row(
            "SELECT COALESCE(SUM(total_size), 0) FROM scans s WHERE status = 'completed'
               AND id = (SELECT MAX(id) FROM scans t WHERE t.root_path = s.root_path AND t.status = 'completed')",
            [],
            |r| r.get(0),
        )?;
        let body = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "scanCount": scan_count,
            "scannedBytes": scanned_bytes,
            "lastScanAt": last_scan_at,
        });
        // VORP's server still names this route after the app's old name, WinBS.
        match call("POST", "/winbs/usage", Some(&session.token), Some(body)) {
            Ok(_) => {}
            Err(Failure::Status(code, msg)) => tracing::warn!(code, %msg, "usage report refused"),
            Err(Failure::Network(msg)) => tracing::warn!(%msg, "usage report not sent"),
        }
        Ok(())
    })
    .await
}

/// Open vorpit.com in the default browser (to get VORP and create an account).
/// The URL is fixed here; the UI can't open arbitrary links.
#[tauri::command]
pub fn vorp_open_site() -> AppResult<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (verb, url) = (wide("open"), wide("https://vorpit.com"));
        // SAFETY: valid null-terminated strings; null optional params.
        let rc = unsafe {
            ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), url.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
        } as isize;
        if rc <= 32 {
            return Err(AppError::Io(std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- DPAPI

#[cfg(windows)]
fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: input points at `data` for the duration of the call; output is allocated
    // by the system and released with LocalFree after copying.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as _);
        Some(out)
    }
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, true)
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, false)
}

// Other platforms are only used for tests; there is no OS vault to lean on.
#[cfg(not(windows))]
fn protect(data: &[u8]) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

#[cfg(not(windows))]
fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_round_trips_through_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vorp-session.bin");
        let vorp = VorpState::load(path.clone());
        assert!(vorp.get().is_none());
        let user = VorpUser { user_id: "u1".into(), username: "ahzam".into(), email: "a@example.com".into() };
        vorp.set(Some(Session { token: "secret-token".into(), user })).unwrap();
        let raw = std::fs::read(&path).unwrap();
        #[cfg(windows)]
        assert!(!raw.windows(12).any(|w| w == b"secret-token"), "token must not be stored in clear text");
        let again = VorpState::load(path.clone());
        assert_eq!(again.get().unwrap().user.username, "ahzam");
        again.set(None).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn sign_in_answers_are_parsed() {
        let dir = tempfile::tempdir().unwrap();
        let vorp = VorpState::load(dir.path().join("s.bin"));
        let pending = finish_sign_in(&vorp, json!({ "requires2fa": true, "pendingToken": "p" })).unwrap();
        assert!(matches!(pending, SignInOutcome::Needs2fa { pending_token } if pending_token == "p"));
        let ok = finish_sign_in(
            &vorp,
            json!({ "token": "t", "user": { "userId": "u", "username": "n", "email": "e", "usageBytes": 0 } }),
        )
        .unwrap();
        assert!(matches!(ok, SignInOutcome::SignedIn { .. }));
        assert_eq!(vorp.get().unwrap().token, "t");
    }
}
