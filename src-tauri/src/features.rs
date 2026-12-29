//! Optional Windows features (the System tab): a chosen list of the ones people look for,
//! whether each is on, and turning them on or off through DISM.
//!
//! The state comes from WMI (`Win32_OptionalFeature`), which any account can read. Changes
//! run Windows' own `Dism.exe`, which may download a feature's files from Windows Update.
//! These changes aren't in Sift's change history: Windows does them, often finishing after
//! a restart, so there is no exact earlier state for Sift to save. Turning the feature back
//! is the way back. Windows' own Windows Features window has the rest.

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::jobs::{self, Finished, JobProgress};

struct Feature {
    /// Windows' name for it.
    id: &'static str,
    name: &'static str,
    description: &'static str,
    /// What to know before turning it on or off. Needs a confirmation.
    on_warning: Option<&'static str>,
    off_warning: Option<&'static str>,
}

const VIRTUAL: &str = "It turns on Windows' hypervisor. Some older virtual machine programs, emulators and game anti-cheat tools run slower or stop working with it on.";

const FEATURES: &[Feature] = &[
    Feature {
        id: "Containers-DisposableClientVM",
        name: "Windows Sandbox",
        description: "A throwaway copy of Windows in a window, for trying programs safely. Everything in it is gone when you close it.",
        on_warning: Some(VIRTUAL),
        off_warning: None,
    },
    Feature {
        id: "Microsoft-Windows-Subsystem-Linux",
        name: "Windows Subsystem for Linux",
        description: "Runs Linux tools and distributions on Windows. WSL 2 also needs Virtual Machine Platform.",
        on_warning: None,
        off_warning: Some("Linux distributions you have installed may stop starting until it's on again. Their files are kept."),
    },
    Feature {
        id: "VirtualMachinePlatform",
        name: "Virtual Machine Platform",
        description: "The part of Windows that WSL 2 and some emulators use to run virtual machines.",
        on_warning: Some(VIRTUAL),
        off_warning: Some("WSL 2 distributions, Docker Desktop and emulators that use it stop working until it's on again."),
    },
    Feature {
        id: "HypervisorPlatform",
        name: "Windows Hypervisor Platform",
        description: "Lets other virtual machine programs, such as VirtualBox and Android emulators, use Windows' hypervisor.",
        on_warning: Some(VIRTUAL),
        off_warning: Some("Virtual machine programs and emulators that use it stop working until it's on again."),
    },
    Feature {
        id: "Microsoft-Hyper-V-All",
        name: "Hyper-V",
        description: "Microsoft's virtual machines, with the tools to manage them. Not in Windows Home.",
        on_warning: Some(VIRTUAL),
        off_warning: Some("Hyper-V virtual machines stop working until it's on again. Their files are kept."),
    },
    Feature {
        id: "NetFx3",
        name: ".NET Framework 3.5",
        description: "Runs older apps made for .NET 2.0, 3.0 and 3.5.",
        on_warning: None,
        off_warning: Some("Apps made for .NET 2.0 to 3.5 stop starting."),
    },
    Feature {
        id: "DirectPlay",
        name: "DirectPlay",
        description: "Networking that some games from around 2000 need to start.",
        on_warning: None,
        off_warning: None,
    },
    Feature {
        id: "WindowsMediaPlayer",
        name: "Windows Media Player Legacy",
        description: "The classic media player. The newer Media Player app is separate.",
        on_warning: None,
        off_warning: None,
    },
    Feature {
        id: "Printing-PrintToPDFServices-Features",
        name: "Microsoft Print to PDF",
        description: "The printer that saves what you print as a PDF file.",
        on_warning: None,
        off_warning: None,
    },
    Feature {
        id: "Printing-XPSServices-Features",
        name: "Microsoft XPS Document Writer",
        description: "The printer that saves what you print as an XPS file.",
        on_warning: None,
        off_warning: None,
    },
    Feature {
        id: "Printing-Foundation-InternetPrinting-Client",
        name: "Internet Printing Client",
        description: "Prints to printers shared over the web (IPP).",
        on_warning: None,
        off_warning: Some("Printers you added by a web address stop working."),
    },
    Feature {
        id: "ClientForNFS-Infrastructure",
        name: "Client for NFS",
        description: "Opens folders shared by Unix and Linux servers over NFS. Not in Windows Home.",
        on_warning: None,
        off_warning: Some("Drives connected to NFS shares stop working."),
    },
    Feature {
        id: "Client-ProjFS",
        name: "Windows Projected File System",
        description: "Lets tools show files that aren't on the disk yet, such as large Git repositories.",
        on_warning: None,
        off_warning: Some("Tools that show their files this way stop working."),
    },
    Feature {
        id: "TelnetClient",
        name: "Telnet Client",
        description: "The telnet command, for testing connections and old devices.",
        on_warning: Some("Telnet sends everything you type, passwords included, without encryption."),
        off_warning: None,
    },
    Feature {
        id: "SMB1Protocol",
        name: "SMB 1.0 file sharing",
        description: "An old way to share files that some old network drives and printers still need.",
        on_warning: Some("SMB 1.0 is outdated and unsafe: ransomware such as WannaCry spread through it. Turn it on only for a device that can't use anything newer."),
        off_warning: None,
    },
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureItem {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub on: bool,
    pub on_warning: Option<&'static str>,
    pub off_warning: Option<&'static str>,
}

/// What a tool did, for the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureReport {
    /// Windows finishes the change when the PC restarts.
    pub restart: bool,
}

/// `states`: Windows' name for each feature and its InstallState (1: on, 2: off, 3: absent).
fn items(states: &[(String, i32)]) -> Vec<FeatureItem> {
    FEATURES
        .iter()
        .filter_map(|f| {
            let (_, state) = states.iter().find(|(name, _)| name.eq_ignore_ascii_case(f.id))?;
            matches!(state, 1 | 2).then_some(FeatureItem {
                id: f.id,
                name: f.name,
                description: f.description,
                on: *state == 1,
                on_warning: f.on_warning,
                off_warning: f.off_warning,
            })
        })
        .collect()
}

fn check(id: &str, on: bool, acknowledge: bool) -> AppResult<&'static Feature> {
    let f = FEATURES.iter().find(|f| f.id == id).ok_or_else(|| AppError::InvalidInput(format!("Sift doesn't change a feature called {id}.")))?;
    if !acknowledge && (if on { f.on_warning } else { f.off_warning }).is_some() {
        return Err(AppError::InvalidInput("Confirm that you've read what this change affects, then try again. Nothing was changed.".into()));
    }
    Ok(f)
}

/// DISM's exit code: 0 is done, 3010 done once the PC restarts.
fn outcome(name: &str, f: &Finished) -> AppResult<FeatureReport> {
    match f.code {
        0 | 3010 => Ok(FeatureReport { restart: f.code == 3010 }),
        740 => Err(AppError::NeedsAdmin("Windows only lets an administrator change Windows features. Sift isn't running as administrator.".into())),
        code => {
            // DISM says "Error: <code>", then why, then where its log is.
            let why: Vec<&str> = f
                .summary
                .iter()
                .skip_while(|l| !l.starts_with("Error:"))
                .skip(1)
                .take_while(|l| !l.contains("dism.log"))
                .map(String::as_str)
                .collect();
            let why = if why.is_empty() { format!("DISM stopped with code {code:#x}.") } else { why.join(" ") };
            Err(AppError::InvalidInput(format!("Windows didn't change {name}. {why}")))
        }
    }
}

/// Turn a feature on or off. Can take several minutes.
pub fn set(id: &str, on: bool, acknowledge: bool, on_progress: &mut dyn FnMut(JobProgress)) -> AppResult<FeatureReport> {
    let f = check(id, on, acknowledge)?;
    jobs::ensure_admin("change Windows features")?;
    let name = format!("/FeatureName:{}", f.id);
    // /All also turns on the features this one is part of or needs.
    let args: &[&str] = if on {
        &["/English", "/Online", "/Enable-Feature", &name, "/All", "/NoRestart"]
    } else {
        &["/English", "/Online", "/Disable-Feature", &name, "/NoRestart"]
    };
    outcome(f.name, &jobs::run(jobs::DISM, args, on_progress)?)
}

#[cfg(windows)]
mod win {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, EOAC_NONE,
        RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::Wmi::{
        IWbemClassObject, IWbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_S_TIMEDOUT, WbemLocator,
    };
    use windows::core::{BSTR, PCWSTR, w};

    use super::*;

    struct Com(bool);
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the successful CoInitializeEx in `states`.
                unsafe { CoUninitialize() };
            }
        }
    }

    fn failed(e: windows::core::Error) -> AppError {
        AppError::Internal(format!("Windows couldn't list its features ({}).", e.message()))
    }

    fn property(o: &IWbemClassObject, name: PCWSTR) -> windows::core::Result<VARIANT> {
        let mut v = VARIANT::default();
        // SAFETY: a valid name and out pointer.
        unsafe { o.Get(name, 0, &mut v, None, None)? };
        Ok(v)
    }

    fn states() -> AppResult<Vec<(String, i32)>> {
        // SAFETY: COM is initialised for this thread, and released after every object below
        // (they drop first). All pointers passed are valid for their calls.
        unsafe {
            let _com = Com(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(failed)?;
            let none = BSTR::new();
            let services = locator.ConnectServer(&BSTR::from(r"ROOT\CIMV2"), &none, &none, &none, 0, &none, None).map_err(failed)?;
            CoSetProxyBlanket(&services, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)
                .map_err(failed)?;
            let rows = services
                .ExecQuery(
                    &BSTR::from("WQL"),
                    &BSTR::from("SELECT Name, InstallState FROM Win32_OptionalFeature"),
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
                .map_err(failed)?;
            let mut out = Vec::new();
            loop {
                let mut row = [None];
                let mut n = 0u32;
                let hr = rows.Next(60_000, &mut row, &mut n);
                if hr.0 == WBEM_S_TIMEDOUT.0 {
                    return Err(AppError::Internal("Windows took too long to list its features. Try Refresh.".into()));
                }
                hr.ok().map_err(failed)?;
                let [Some(o)] = row else { break };
                let name = BSTR::try_from(&property(&o, w!("Name")).map_err(failed)?).map_err(failed)?.to_string();
                let state = i32::try_from(&property(&o, w!("InstallState")).map_err(failed)?).map_err(failed)?;
                out.push((name, state));
            }
            Ok(out)
        }
    }

    pub fn list() -> AppResult<Vec<FeatureItem>> {
        Ok(items(&states()?))
    }
}

#[cfg(windows)]
pub use win::list;

#[cfg(not(windows))]
pub fn list() -> AppResult<Vec<FeatureItem>> {
    Ok(items(&[]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(code: i32, lines: &[&str]) -> Finished {
        Finished { code, summary: lines.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn lists_only_what_this_windows_has() {
        let listed = items(&[("netfx3".into(), 1), ("TelnetClient".into(), 2), ("SMB1Protocol".into(), 3), ("IIS-WebServer".into(), 1)]);
        assert_eq!(listed.iter().map(|f| (f.id, f.on)).collect::<Vec<_>>(), [("NetFx3", true), ("TelnetClient", false)]);
    }

    #[test]
    fn warnings_need_a_confirmation() {
        assert!(check("SMB1Protocol", true, false).is_err());
        assert!(check("SMB1Protocol", true, true).is_ok());
        assert!(check("SMB1Protocol", false, false).is_ok());
        assert!(check("IIS-WebServer", true, true).is_err());
        assert!(check("NetFx3 /Remove", true, true).is_err());
    }

    #[test]
    fn dism_results() {
        assert!(!outcome("X", &done(0, &[])).unwrap().restart);
        assert!(outcome("X", &done(3010, &[])).unwrap().restart);
        assert!(matches!(outcome("X", &done(740, &[])), Err(AppError::NeedsAdmin(_))));
        let e = outcome(
            "X",
            &done(0x800f081fu32 as i32, &["Enabling feature(s)", "Error: 0x800f081f", "The source files could not be found.", r"The DISM log file can be found at C:\Windows\Logs\DISM\dism.log"]),
        );
        assert_eq!(e.unwrap_err().to_string(), "Windows didn't change X. The source files could not be found.");
        assert_eq!(outcome("X", &done(0x800f081fu32 as i32, &[])).unwrap_err().to_string(), "Windows didn't change X. DISM stopped with code 0x800f081f.");
    }

    #[cfg(windows)]
    #[test]
    fn reads_this_pcs_features() {
        let listed = list().unwrap();
        for f in &listed {
            println!("{} {}", if f.on { "on " } else { "off" }, f.name);
        }
        assert!(!listed.is_empty());
        if !crate::platform::is_elevated() {
            assert!(matches!(set("TelnetClient", false, true, &mut |_| {}), Err(AppError::NeedsAdmin(_))));
        }
    }
}
