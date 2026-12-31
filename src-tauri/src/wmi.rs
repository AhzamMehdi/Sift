//! Read-only WMI queries (`ROOT\CIMV2`), for what Windows reports nowhere simpler:
//! optional features (`features.rs`) and installed drivers (`drivers.rs`).
//! Queries are fixed text from those modules; nothing from the UI becomes part of one.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, EOAC_NONE,
    RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VT_NULL};
use windows::Win32::System::Wmi::{IWbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_S_TIMEDOUT, WbemLocator};
use windows::core::{BSTR, HSTRING, PCWSTR};

/// COM for the current thread. Declare it before any COM object, so that it goes last.
pub struct Com(bool);

impl Com {
    pub fn start() -> Com {
        // SAFETY: balanced by Drop when it succeeds. If the thread already has COM in
        // another mode, that is used and left alone.
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx in `start`.
            unsafe { CoUninitialize() };
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    TimedOut,
    Windows(String),
}

impl From<windows::core::Error> for Failure {
    fn from(e: windows::core::Error) -> Self {
        Failure::Windows(e.message())
    }
}

/// Run a query. Each row has the named properties in order, as text (None: no value).
pub fn query(wql: &str, properties: &[&str]) -> Result<Vec<Vec<Option<String>>>, Failure> {
    let names: Vec<HSTRING> = properties.iter().map(|p| HSTRING::from(*p)).collect();
    let _com = Com::start();
    // SAFETY: COM is initialised for this thread, and released after every object below
    // (they drop first). All pointers passed are valid for their calls.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let none = BSTR::new();
        let services = locator.ConnectServer(&BSTR::from(r"ROOT\CIMV2"), &none, &none, &none, 0, &none, None)?;
        CoSetProxyBlanket(&services, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        let rows = services.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        let mut out = Vec::new();
        loop {
            let mut row = [None];
            let mut n = 0u32;
            let hr = rows.Next(60_000, &mut row, &mut n);
            if hr.0 == WBEM_S_TIMEDOUT.0 {
                return Err(Failure::TimedOut);
            }
            hr.ok()?;
            let [Some(o)] = row else { break };
            let mut values = Vec::with_capacity(names.len());
            for name in &names {
                let mut v = VARIANT::default();
                o.Get(PCWSTR(name.as_ptr()), 0, &mut v, None, None)?;
                let empty = v.is_empty() || v.vt() == VT_NULL;
                values.push(if empty { None } else { BSTR::try_from(&v).ok().map(|s| s.to_string()) });
            }
            out.push(values);
        }
        Ok(out)
    }
}
