//! Windows' own checks and repairs (the System tab): system files (sfc), the Windows image
//! (DISM), the DNS cache and the network settings (netsh). A fixed list; each result is
//! shown in the tool's own words. Repairs can't be undone, so they need a confirmation.
//!
//! Resetting Windows Update isn't here: it means stopping Windows' services, which Sift
//! doesn't do.

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::jobs::{self, DISM, IPCONFIG, JobProgress, NETSH, SFC, Tool};

struct Repair {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    time: &'static str,
    /// What to know first. None for checks, which change nothing, and harmless repairs.
    warning: Option<&'static str>,
    admin: bool,
    /// The PC has to restart for it to take effect.
    restart: bool,
    steps: &'static [(Tool, &'static [&'static str])],
}

const REPAIRS: &[Repair] = &[
    Repair {
        id: "check-image",
        name: "Check the Windows image",
        description: "Asks Windows whether it has already noticed damage to the copy of its files it repairs itself from. Changes nothing.",
        time: "Seconds",
        warning: None,
        admin: true,
        restart: false,
        steps: &[(DISM, &["/Online", "/Cleanup-Image", "/CheckHealth"])],
    },
    Repair {
        id: "check-files",
        name: "Check system files",
        description: "Compares Windows' protected files with their originals. Changes nothing.",
        time: "5 to 20 minutes",
        warning: None,
        admin: true,
        restart: false,
        steps: &[(SFC, &["/verifyonly"])],
    },
    Repair {
        id: "repair-image",
        name: "Repair the Windows image",
        description: "Repairs the copy of its files Windows repairs itself from. If system files can't be repaired, do this first, then Repair system files.",
        time: "10 to 40 minutes",
        warning: Some("Windows may download replacement files from Windows Update. It can't be stopped partway, so keep the PC on."),
        admin: true,
        restart: false,
        steps: &[(DISM, &["/Online", "/Cleanup-Image", "/RestoreHealth", "/NoRestart"])],
    },
    Repair {
        id: "repair-files",
        name: "Repair system files",
        description: "Checks Windows' protected files and replaces damaged ones with their originals.",
        time: "5 to 30 minutes",
        warning: Some("System files changed on purpose, for example by a theme patcher, are put back to Microsoft's. It can't be stopped partway, so keep the PC on."),
        admin: true,
        restart: false,
        steps: &[(SFC, &["/scannow"])],
    },
    Repair {
        id: "flush-dns",
        name: "Clear the DNS cache",
        description: "Makes Windows look up website addresses again. Helps when a site moved or DNS servers changed.",
        time: "Seconds",
        warning: None,
        admin: false,
        restart: false,
        steps: &[(IPCONFIG, &["/flushdns"])],
    },
    Repair {
        id: "reset-network",
        name: "Reset network settings",
        description: "Puts Windows' network connections (Winsock and TCP/IP) back to how they were when Windows was installed.",
        time: "Seconds, then a restart",
        warning: Some(
            "Fixed IP addresses and DNS servers set on this PC are lost, so note them down first. VPN and security programs may need to be installed again. Wi-Fi passwords are kept.",
        ),
        admin: true,
        restart: true,
        steps: &[(NETSH, &["winsock", "reset"]), (NETSH, &["int", "ip", "reset"])],
    },
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairItem {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub time: &'static str,
    pub warning: Option<&'static str>,
}

pub fn list() -> Vec<RepairItem> {
    REPAIRS.iter().map(|r| RepairItem { id: r.id, name: r.name, description: r.description, time: r.time, warning: r.warning }).collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairReport {
    /// Every tool ended with code 0 (or "restart to finish"). sfc and netsh also use other
    /// codes for results that aren't failures, so read `lines`.
    pub ok: bool,
    pub restart: bool,
    /// What the tools said, in Windows' language.
    pub lines: Vec<String>,
}

fn find(id: &str, acknowledge: bool) -> AppResult<&'static Repair> {
    let r = REPAIRS.iter().find(|r| r.id == id).ok_or_else(|| AppError::InvalidInput(format!("There's no repair called {id}.")))?;
    if r.warning.is_some() && !acknowledge {
        return Err(AppError::InvalidInput("Confirm that you've read what this repair does, then try again. Nothing was changed.".into()));
    }
    Ok(r)
}

pub fn run(id: &str, acknowledge: bool, on_progress: &mut dyn FnMut(JobProgress)) -> AppResult<RepairReport> {
    let r = find(id, acknowledge)?;
    if r.admin {
        jobs::ensure_admin("run this")?;
    }
    let mut report = RepairReport { ok: true, restart: r.restart, lines: Vec::new() };
    for (tool, args) in r.steps {
        let done = jobs::run(*tool, args, on_progress)?;
        report.ok &= matches!(done.code, 0 | 3010);
        report.restart |= done.code == 3010;
        report.lines.extend(done.summary);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_need_a_confirmation() {
        for id in ["repair-image", "repair-files", "reset-network"] {
            assert!(find(id, false).is_err(), "{id}");
            assert!(find(id, true).is_ok(), "{id}");
        }
        for id in ["check-image", "check-files", "flush-dns"] {
            assert!(find(id, false).is_ok(), "{id}");
        }
        assert!(find("format", true).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn refuses_without_administrator_rights() {
        if !crate::platform::is_elevated() {
            assert!(matches!(run("check-image", false, &mut |_| {}), Err(AppError::NeedsAdmin(_))));
        }
    }
}
