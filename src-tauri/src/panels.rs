//! Windows' own settings windows and tools, opened from the System tab. A fixed list: the
//! UI sends an id, never a command. Tools this edition of Windows doesn't have (such as the
//! Group Policy editor on Home) aren't listed.

use serde::Serialize;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PanelGroup {
    ControlPanel,
    Tools,
}

struct Panel {
    id: &'static str,
    group: PanelGroup,
    name: &'static str,
    description: &'static str,
    /// The file that must exist, under the Windows folder. Control Panel items (.cpl) open
    /// through control.exe, the rest by themselves.
    file: &'static str,
}

const fn cpl(id: &'static str, name: &'static str, file: &'static str, description: &'static str) -> Panel {
    Panel { id, group: PanelGroup::ControlPanel, name, description, file }
}

const fn tool(id: &'static str, name: &'static str, file: &'static str, description: &'static str) -> Panel {
    Panel { id, group: PanelGroup::Tools, name, description, file }
}

const PANELS: &[Panel] = &[
    cpl("control-panel", "Control Panel", r"System32\control.exe", "All of the classic settings."),
    cpl("programs", "Programs and Features", r"System32\appwiz.cpl", "Uninstall or repair desktop apps, and see installed updates."),
    cpl("network", "Network Connections", r"System32\ncpa.cpl", "Network adapters: turn them on or off and change their settings."),
    cpl("power", "Power Options", r"System32\powercfg.cpl", "Power plans, sleep, and what the power button does."),
    cpl("sound", "Sound", r"System32\mmsys.cpl", "Playback and recording devices, and Windows sounds."),
    cpl("system", "System Properties", r"System32\sysdm.cpl", "Computer name, performance, user profiles, System Protection and remote access."),
    cpl("mouse", "Mouse", r"System32\main.cpl", "Buttons, pointers and wheel."),
    cpl("region", "Region", r"System32\intl.cpl", "Formats for dates, times and numbers, and the language for older programs."),
    cpl("date-time", "Date and Time", r"System32\timedate.cpl", "Clock, time zone and extra clocks."),
    cpl("internet", "Internet Properties", r"System32\inetcpl.cpl", "Proxy, security zones and certificates that Windows and some apps use."),
    cpl("firewall", "Windows Defender Firewall", r"System32\Firewall.cpl", "Turn the firewall on or off and allow apps through it."),
    tool("windows-features", "Windows Features", r"System32\OptionalFeatures.exe", "Turn optional parts of Windows on or off."),
    tool("user-accounts", "User Accounts", r"System32\netplwiz.exe", "Accounts on this PC and their groups."),
    tool("device-manager", "Device Manager", r"System32\devmgmt.msc", "Devices and their drivers."),
    tool("disk-management", "Disk Management", r"System32\diskmgmt.msc", "Disks, partitions and drive letters."),
    tool("computer-management", "Computer Management", r"System32\compmgmt.msc", "Several of these tools in one window."),
    tool("services", "Services", r"System32\services.msc", "Every service: start, stop and how it starts."),
    tool("task-scheduler", "Task Scheduler", r"System32\taskschd.msc", "Every scheduled task."),
    tool("event-viewer", "Event Viewer", r"System32\eventvwr.msc", "Windows' logs of errors, warnings and events."),
    tool("resource-monitor", "Resource Monitor", r"System32\resmon.exe", "What uses the processor, memory, disk and network now."),
    tool("performance-monitor", "Performance Monitor", r"System32\perfmon.msc", "Performance counters over time."),
    tool("system-information", "System Information", r"System32\msinfo32.exe", "Hardware, drivers and software in detail."),
    tool("system-configuration", "System Configuration", r"System32\msconfig.exe", "Startup options, such as Safe Mode."),
    tool("group-policy", "Local Group Policy Editor", r"System32\gpedit.msc", "Policies for this PC. Not in Windows Home."),
    tool("registry-editor", "Registry Editor", "regedit.exe", "The whole registry. A wrong change there can stop Windows from working."),
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelItem {
    pub id: &'static str,
    pub group: PanelGroup,
    pub name: &'static str,
    pub description: &'static str,
    /// The program or panel file, for the details pane.
    pub path: String,
}

/// Windows Update and the power mode in Settings: pages rather than files, so they aren't in the list.
#[cfg(windows)]
const WINDOWS_UPDATE: &str = "windows-update";
#[cfg(windows)]
const POWER_MODE: &str = "power-mode";

fn windows_dir() -> std::path::PathBuf {
    std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()).into()
}

pub fn list() -> Vec<PanelItem> {
    let windows = windows_dir();
    PANELS
        .iter()
        .map(|p| (p, windows.join(p.file)))
        .filter(|(_, path)| path.is_file())
        .map(|(p, path)| PanelItem { id: p.id, group: p.group, name: p.name, description: p.description, path: path.to_string_lossy().into_owned() })
        .collect()
}

#[cfg(windows)]
pub fn open(id: &str) -> AppResult<()> {
    if id == WINDOWS_UPDATE {
        return start("ms-settings:windowsupdate", "");
    }
    if id == POWER_MODE {
        return start("ms-settings:powersleep", "");
    }
    let item = list().into_iter().find(|p| p.id == id).ok_or_else(|| AppError::InvalidInput("This PC doesn't have that Windows tool.".into()))?;
    let (file, args) = if item.path.to_ascii_lowercase().ends_with(".cpl") {
        // control.exe takes the panel's file name; the panels are all in System32.
        let name = std::path::Path::new(&item.path).file_name().unwrap_or_default().to_string_lossy().into_owned();
        (windows_dir().join(r"System32\control.exe").to_string_lossy().into_owned(), name)
    } else {
        (item.path, String::new())
    };
    start(&file, &args)
}

#[cfg(windows)]
fn start(file: &str, args: &str) -> AppResult<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use crate::winreg::wide;

    let (verb, file, args) = (wide("open"), wide(file), wide(args));
    // SAFETY: valid NUL-terminated strings; the folder may be null.
    let rc = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), args.as_ptr(), std::ptr::null(), SW_SHOWNORMAL) } as isize;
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
pub fn open(_: &str) -> AppResult<()> {
    Err(AppError::InvalidInput("These tools exist only on Windows.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let ids: std::collections::HashSet<_> = PANELS.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), PANELS.len());
        assert!(open(r"C:\Windows\System32\cmd.exe").is_err());
    }

    /// Everything but the Group Policy editor is in every edition of Windows 10 and 11.
    #[cfg(windows)]
    #[test]
    fn finds_the_tools() {
        let found: Vec<_> = list().iter().map(|p| p.id).collect();
        let missing: Vec<_> = PANELS.iter().map(|p| p.id).filter(|id| !found.contains(id) && *id != "group-policy").collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
