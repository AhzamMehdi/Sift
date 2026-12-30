//! Power plans (the System tab): the plans on this PC, which one is in use, switching, and
//! adding a plan Windows ships but the PC doesn't list.
//!
//! Many PCs list only Balanced. High performance, Power saver and Ultimate Performance can
//! be copied from Windows' own definitions (`PowerDuplicateScheme`). Sift gives each copy a
//! fixed id of its own, so it can tell later that the plan was added; plan names are
//! translated by Windows and can't be used for that. Both changes go in the change history:
//! undoing a switch goes back to the plan used before, undoing an addition deletes the copy.
//!
//! PCs with Modern Standby are the exception: Windows accepts such a copy there but keeps it
//! hidden, and lists only plans based on Balanced. So Sift copies Balanced and writes the other
//! plan's settings into the copy. Those PCs also have power modes (`MODES`): one for when the
//! PC is plugged in and one for battery, the same setting as in Windows' Settings.

use serde::{Deserialize, Serialize};

use crate::changes::Change;
use crate::error::{AppError, AppResult};

/// A plan as kept in the change history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanRef {
    /// The plan's GUID, lowercase without braces.
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerPlan {
    pub id: String,
    pub name: String,
    pub description: String,
    pub active: bool,
    /// False for a plan Windows ships that this PC doesn't list; it can be added.
    pub added: bool,
}

/// A plan Windows ships, and the id Sift gives its copy.
pub struct Template {
    source: u128,
    copy: u128,
    name: &'static str,
    description: &'static str,
}

pub const TEMPLATES: [Template; 3] = [
    Template {
        source: 0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c,
        copy: 0x51f70001_7c1e_4b0e_9d3a_5e1f7a2c0001,
        name: "High performance",
        description: "Favors speed over saving energy. The PC may use more power, run warmer and drain a battery sooner.",
    },
    Template {
        source: 0xe9a42b02_d5df_448d_aa00_03f14749eb61,
        copy: 0x51f70002_7c1e_4b0e_9d3a_5e1f7a2c0002,
        name: "Ultimate Performance",
        description: "High performance with the last power-saving pauses removed. Meant for workstations; most PCs gain little, and laptops lose battery life.",
    },
    Template {
        source: 0xa1841308_3541_4fab_bc81_f71556f20b4a,
        copy: 0x51f70003_7c1e_4b0e_9d3a_5e1f7a2c0003,
        name: "Power saver",
        description: "Saves energy by slowing the PC down where it can.",
    },
];

/// A power mode Windows supports (GUID_POWER_MODE_* in winnt.h).
pub struct Mode {
    id: u128,
    name: &'static str,
    description: &'static str,
}

pub const MODES: [Mode; 3] = [
    Mode {
        id: 0x961cc777_2547_4f9d_8174_7d86181b8a7a,
        name: "Best power efficiency",
        description: "Saves energy by slowing the PC down where it can. Quieter, cooler and longer on battery.",
    },
    Mode { id: 0, name: "Balanced", description: "Speeds up when there's work to do and saves energy the rest of the time." },
    Mode {
        id: 0xded574b5_45a0_4f42_8737_46345c09c238,
        name: "Best performance",
        description: "Favors speed over saving energy. The PC may run warmer and louder, and drain a battery sooner.",
    },
];

/// A power mode and when it's in use.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerMode {
    pub id: String,
    pub name: String,
    pub description: String,
    pub plugged_in: bool,
    pub on_battery: bool,
}

pub fn mode_name(id: &str) -> &str {
    MODES.iter().find(|m| guid_text(m.id) == id).map_or("Another mode", |m| m.name)
}

/// A GUID in its usual text form, lowercase without braces.
pub fn guid_text(id: u128) -> String {
    let h = format!("{id:032x}");
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

pub fn parse_guid(text: &str) -> Option<u128> {
    let id = u128::from_str_radix(&text.replace('-', ""), 16).ok()?;
    (guid_text(id) == text.to_ascii_lowercase()).then_some(id)
}

fn bad_id(id: &str) -> AppError {
    AppError::InvalidInput(format!("There's no power plan with the id {id}."))
}

/// The plans on the PC, followed by the ones Windows ships that it doesn't list.
pub fn with_templates(mut plans: Vec<PowerPlan>) -> Vec<PowerPlan> {
    for t in &TEMPLATES {
        let listed = plans.iter().any(|p| p.id == guid_text(t.source) || p.id == guid_text(t.copy));
        if !listed {
            plans.push(PowerPlan {
                id: guid_text(t.source),
                name: t.name.into(),
                description: t.description.into(),
                active: false,
                added: false,
            });
        }
    }
    plans
}

#[cfg(windows)]
mod win {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Power::{
        ACCESS_INDIVIDUAL_SETTING, ACCESS_SCHEME, ACCESS_SUBGROUP, GetPwrCapabilities, PowerDeleteScheme, PowerDuplicateScheme, PowerEnumerate, PowerGetActiveScheme, PowerReadDescription,
        PowerReadACValueIndex, PowerReadDCValueIndex, PowerReadFriendlyName, PowerSetActiveScheme, PowerWriteACValueIndex,
        PowerWriteDCValueIndex, PowerWriteDescription, PowerWriteFriendlyName, SYSTEM_POWER_CAPABILITIES,
    };
    use windows_sys::core::GUID;

    use super::*;

    fn to_u128(g: &GUID) -> u128 {
        ((g.data1 as u128) << 96) | ((g.data2 as u128) << 80) | ((g.data3 as u128) << 64) | u64::from_be_bytes(g.data4) as u128
    }

    fn failed(what: &str, code: u32) -> AppError {
        match code {
            ERROR_ACCESS_DENIED if !crate::platform::is_elevated() => {
                AppError::NeedsAdmin(format!("Windows didn't let Sift {what}. Sift isn't running as administrator."))
            }
            ERROR_ACCESS_DENIED => {
                AppError::InvalidInput(format!("Windows didn't let Sift {what}. Your organization may manage power plans on this PC."))
            }
            ERROR_FILE_NOT_FOUND => AppError::InvalidInput(format!("Windows couldn't {what}: the plan isn't on this PC anymore.")),
            c => AppError::Internal(format!("Windows couldn't {what} (error {c}).")),
        }
    }

    /// Read a text Windows returns as bytes, asking for its size first.
    fn text(read: impl Fn(*mut u8, *mut u32) -> u32) -> Option<String> {
        let mut size = 0u32;
        let rc = read(null_mut(), &mut size);
        if (rc != ERROR_SUCCESS && rc != ERROR_MORE_DATA) || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        if read(buf.as_mut_ptr().cast(), &mut size) != ERROR_SUCCESS {
            return None;
        }
        let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end])).filter(|s| !s.is_empty())
    }

    fn name(id: u128) -> Option<String> {
        let g = GUID::from_u128(id);
        // SAFETY: the buffer is null with size 0, or valid for `size` bytes.
        text(|buf, size| unsafe { PowerReadFriendlyName(null_mut(), &g, null(), null(), buf, size) })
    }

    fn description(id: u128) -> Option<String> {
        let g = GUID::from_u128(id);
        // SAFETY: as above.
        text(|buf, size| unsafe { PowerReadDescription(null_mut(), &g, null(), null(), buf, size) })
    }

    fn active() -> AppResult<u128> {
        let mut p: *mut GUID = null_mut();
        // SAFETY: a valid out pointer; Windows allocates the GUID, freed below.
        let rc = unsafe { PowerGetActiveScheme(null_mut(), &mut p) };
        if rc != ERROR_SUCCESS || p.is_null() {
            return Err(failed("say which power plan is in use", rc));
        }
        // SAFETY: Windows returned a valid GUID.
        let id = to_u128(unsafe { &*p });
        // SAFETY: allocated by PowerGetActiveScheme with LocalAlloc.
        unsafe { LocalFree(p.cast()) };
        Ok(id)
    }

    /// Whether the PC sleeps with Modern Standby (S0 low power idle). False if Windows won't say.
    fn modern_standby() -> bool {
        // SAFETY: a plain struct of integers and flags, for which all zeros is valid.
        let mut caps: SYSTEM_POWER_CAPABILITIES = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer.
        let ok = unsafe { GetPwrCapabilities(&mut caps) };
        ok && caps.AoAc
    }

    const BALANCED: u128 = 0x381b4222_f694_41f0_9685_ff5bb260df2e;
    /// Holds a template's settings while they are read; never left behind.
    const SCRATCH: u128 = 0x51f700ff_7c1e_4b0e_9d3a_5e1f7a2c00ff;
    /// The settings that belong to no group.
    const NO_SUBGROUP: u128 = 0xfea3413e_7e05_4911_9a71_700331f1c294;
    /// Not copied: the kind of plan, which Windows hides the copy for, and whether waking the
    /// PC asks for a password.
    const NOT_COPIED: [u128; 2] = [0x245d8541_3943_4422_b025_13a784f679b7, 0x0e796bdb_100d_47d6_a2d5_f7d2daa51f51];

    /// Delete a copy only Sift uses. Best effort: there may be none.
    fn delete_copy(id: u128) {
        let g = GUID::from_u128(id);
        // SAFETY: a valid GUID.
        unsafe { PowerDeleteScheme(null_mut(), &g) };
    }

    fn duplicate(source: u128, copy: u128) -> u32 {
        let source = GUID::from_u128(source);
        let mut copy = GUID::from_u128(copy);
        let mut dest: *mut GUID = &mut copy;
        // SAFETY: both point to valid GUIDs. A non-null destination is used as the new id.
        unsafe { PowerDuplicateScheme(null_mut(), &source, &mut dest) }
    }

    /// Every setting Balanced has, as (group, setting).
    fn settings() -> Vec<(u128, u128)> {
        let scheme = GUID::from_u128(BALANCED);
        let each = |group: Option<u128>| {
            let group = group.map(GUID::from_u128);
            let access = if group.is_some() { ACCESS_INDIVIDUAL_SETTING } else { ACCESS_SUBGROUP };
            let mut out = Vec::new();
            for index in 0..1024 {
                let mut g = GUID::from_u128(0);
                let mut size = size_of::<GUID>() as u32;
                let group = group.as_ref().map_or(null(), |g| g as *const GUID);
                // SAFETY: the buffer is a GUID of the size passed; `group` is null or valid.
                if unsafe { PowerEnumerate(null_mut(), &scheme, group, access, index, (&raw mut g).cast(), &mut size) } != ERROR_SUCCESS {
                    break;
                }
                out.push(to_u128(&g));
            }
            out
        };
        let mut groups = each(None);
        if !groups.contains(&NO_SUBGROUP) {
            groups.push(NO_SUBGROUP);
        }
        groups.into_iter().flat_map(|group| each(Some(group)).into_iter().map(move |s| (group, s))).collect()
    }

    /// A setting's values when plugged in and on battery. None if the plan doesn't have it.
    pub(super) fn values(plan: u128, (group, setting): (u128, u128)) -> Option<(u32, u32)> {
        let (p, g, s) = (GUID::from_u128(plan), GUID::from_u128(group), GUID::from_u128(setting));
        let (mut ac, mut dc) = (0, 0);
        // SAFETY: valid GUIDs and out pointers.
        let ok = unsafe {
            PowerReadACValueIndex(null_mut(), &p, &g, &s, &mut ac) == ERROR_SUCCESS && PowerReadDCValueIndex(null_mut(), &p, &g, &s, &mut dc) == ERROR_SUCCESS
        };
        ok.then_some((ac, dc))
    }

    /// The settings a plan has different from Balanced.
    pub(super) fn differences(plan: u128) -> Vec<((u128, u128), (u32, u32))> {
        settings()
            .into_iter()
            .filter(|(_, s)| !NOT_COPIED.contains(s))
            .filter_map(|at| Some((at, values(plan, at)?)))
            .filter(|&(at, v)| values(BALANCED, at) != Some(v))
            .collect()
    }

    fn write_values(plan: u128, (group, setting): (u128, u128), (ac, dc): (u32, u32)) -> u32 {
        let (p, g, s) = (GUID::from_u128(plan), GUID::from_u128(group), GUID::from_u128(setting));
        // SAFETY: valid GUIDs.
        unsafe {
            match PowerWriteACValueIndex(null_mut(), &p, &g, &s, ac) {
                ERROR_SUCCESS => PowerWriteDCValueIndex(null_mut(), &p, &g, &s, dc),
                code => code,
            }
        }
    }

    /// Modern Standby: make `t.copy` a copy of Balanced with the template's settings.
    fn build_on_balanced(t: &Template) -> AppResult<()> {
        let missing = || AppError::InvalidInput(format!("This edition of Windows doesn't come with {}.", t.name));
        delete_copy(SCRATCH);
        let rc = duplicate(t.source, SCRATCH);
        let (changes, label) = (differences(SCRATCH), name(SCRATCH));
        delete_copy(SCRATCH);
        match rc {
            ERROR_SUCCESS if changes.is_empty() => return Err(missing()),
            ERROR_SUCCESS => {}
            ERROR_FILE_NOT_FOUND => return Err(missing()),
            code => return Err(failed("add the power plan", code)),
        }
        let build = || {
            let mut rc = duplicate(BALANCED, t.copy);
            for (at, v) in &changes {
                if rc == ERROR_SUCCESS {
                    rc = write_values(t.copy, *at, *v);
                }
            }
            let g = GUID::from_u128(t.copy);
            let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
            let (label, about) = (wide(label.as_deref().unwrap_or(t.name)), wide(t.description));
            if rc == ERROR_SUCCESS {
                // SAFETY: null-terminated text, with its size in bytes.
                rc = unsafe { PowerWriteFriendlyName(null_mut(), &g, null(), null(), label.as_ptr().cast(), (label.len() * 2) as u32) };
            }
            if rc == ERROR_SUCCESS {
                // SAFETY: as above.
                rc = unsafe { PowerWriteDescription(null_mut(), &g, null(), null(), about.as_ptr().cast(), (about.len() * 2) as u32) };
            }
            rc
        };
        match build() {
            ERROR_SUCCESS => Ok(()),
            code => {
                delete_copy(t.copy);
                Err(failed("add the power plan", code))
            }
        }
    }

    type GetMode = unsafe extern "system" fn(*mut GUID) -> u32;
    type SetMode = unsafe extern "system" fn(*const GUID) -> u32;

    /// Looked up when needed: older versions of Windows don't have the power mode functions,
    /// and linking to them would stop Sift from starting there.
    fn mode_function(name: &std::ffi::CStr) -> Option<unsafe extern "system" fn() -> isize> {
        let dll: Vec<u16> = "powrprof.dll".encode_utf16().chain([0]).collect();
        // SAFETY: both names end in a null; powrprof.dll is loaded (PowerEnumerate comes from it).
        unsafe {
            let module = GetModuleHandleW(dll.as_ptr());
            if module.is_null() { None } else { GetProcAddress(module, name.as_ptr().cast()) }
        }
    }

    fn no_modes() -> AppError {
        AppError::InvalidInput("This version of Windows doesn't let Sift change the power mode.".into())
    }

    /// The mode chosen for battery, or for when the PC is plugged in.
    pub fn mode(battery: bool) -> AppResult<String> {
        let name = if battery { c"PowerGetUserConfiguredDCPowerMode" } else { c"PowerGetUserConfiguredACPowerMode" };
        let f = mode_function(name).ok_or_else(no_modes)?;
        // SAFETY: the documented signature of both functions (powrprof.h).
        let get = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, GetMode>(f) };
        let mut g = GUID::from_u128(0);
        // SAFETY: a valid out pointer.
        match unsafe { get(&mut g) } {
            ERROR_SUCCESS => Ok(guid_text(to_u128(&g))),
            code => Err(failed("read the power mode", code)),
        }
    }

    /// Choose a mode, without recording it.
    pub fn write_mode(battery: bool, id: &str) -> AppResult<()> {
        let g = GUID::from_u128(parse_guid(id).ok_or_else(|| bad_id(id))?);
        let name = if battery { c"PowerSetUserConfiguredDCPowerMode" } else { c"PowerSetUserConfiguredACPowerMode" };
        let f = mode_function(name).ok_or_else(no_modes)?;
        // SAFETY: the documented signature of both functions (powrprof.h).
        let set = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, SetMode>(f) };
        // SAFETY: a valid GUID.
        let rc = unsafe { set(&g) };
        if rc != ERROR_SUCCESS {
            return Err(failed("change the power mode", rc));
        }
        // A policy can refuse without an error.
        if mode(battery)? != id.to_ascii_lowercase() {
            return Err(AppError::InvalidInput("Windows kept the power mode it was using. Your organization may manage it on this PC.".into()));
        }
        Ok(())
    }

    /// The power modes, or None on a PC that uses power plans (or a Windows without modes).
    pub fn modes() -> AppResult<Option<Vec<PowerMode>>> {
        if !modern_standby() || mode_function(c"PowerSetUserConfiguredACPowerMode").is_none() {
            return Ok(None);
        }
        let (ac, dc) = (mode(false)?, mode(true)?);
        Ok(Some(
            MODES
                .iter()
                .map(|m| {
                    let id = guid_text(m.id);
                    PowerMode { plugged_in: id == ac, on_battery: id == dc, id, name: m.name.into(), description: m.description.into() }
                })
                .collect(),
        ))
    }

    /// Use a mode when plugged in, on battery, or both. Returns what changed.
    pub fn set_mode(id: &str, plugged_in: bool, on_battery: bool) -> AppResult<Vec<Change>> {
        let id = MODES.iter().map(|m| guid_text(m.id)).find(|m| m == id).ok_or_else(|| AppError::InvalidInput("There's no such power mode.".into()))?;
        let mut done: Vec<Change> = Vec::new();
        for battery in [(false, plugged_in), (true, on_battery)].into_iter().filter(|(_, wanted)| *wanted).map(|(battery, _)| battery) {
            let result = mode(battery).and_then(|before| {
                if before == id {
                    return Ok(None);
                }
                write_mode(battery, &id)?;
                Ok(Some(Change::PowerMode { battery, before, after: id.clone() }))
            });
            match result {
                Ok(change) => done.extend(change),
                Err(e) => {
                    // Both or neither: put back the one already changed.
                    for c in &done {
                        if let Change::PowerMode { battery, before, .. } = c {
                            let _ = write_mode(*battery, before);
                        }
                    }
                    return Err(e);
                }
            }
        }
        if !done.is_empty() {
            tracing::info!(mode = mode_name(&id), plugged_in, on_battery, "power mode changed");
        }
        Ok(done)
    }

    fn ids() -> AppResult<Vec<u128>> {
        let mut out = Vec::new();
        // The limit only guards against an API that never says it's done.
        for index in 0..256 {
            let mut g = GUID::from_u128(0);
            let mut size = size_of::<GUID>() as u32;
            // SAFETY: the buffer is a GUID of the size passed.
            let rc = unsafe { PowerEnumerate(null_mut(), null(), null(), ACCESS_SCHEME, index, (&raw mut g).cast(), &mut size) };
            match rc {
                ERROR_SUCCESS => out.push(to_u128(&g)),
                // ERROR_NO_MORE_ITEMS
                259 => break,
                code => return Err(failed("list the power plans", code)),
            }
        }
        Ok(out)
    }

    fn plan_ref(id: u128) -> PlanRef {
        PlanRef { id: guid_text(id), name: name(id).unwrap_or_else(|| "Unnamed plan".into()) }
    }

    pub fn list() -> AppResult<Vec<PowerPlan>> {
        let current = active()?;
        let plans = ids()?
            .into_iter()
            .map(|id| PowerPlan {
                id: guid_text(id),
                name: name(id).unwrap_or_else(|| "Unnamed plan".into()),
                description: description(id).unwrap_or_default(),
                active: id == current,
                added: true,
            })
            .collect();
        Ok(with_templates(plans))
    }

    pub fn active_id() -> AppResult<String> {
        active().map(guid_text)
    }

    pub fn exists(id: &str) -> AppResult<bool> {
        let id = parse_guid(id).ok_or_else(|| bad_id(id))?;
        Ok(ids()?.contains(&id))
    }

    /// Use a plan. Returns the change, or None if it was already in use.
    pub fn activate(id: &str) -> AppResult<Option<Change>> {
        let want = parse_guid(id).ok_or_else(|| bad_id(id))?;
        if !ids()?.contains(&want) {
            return Err(AppError::InvalidInput("That power plan isn't on this PC anymore.".into()));
        }
        let current = active()?;
        if current == want {
            return Ok(None);
        }
        let g = GUID::from_u128(want);
        // SAFETY: a valid GUID.
        let rc = unsafe { PowerSetActiveScheme(null_mut(), &g) };
        if rc != ERROR_SUCCESS {
            return Err(failed("switch the power plan", rc));
        }
        // A policy can refuse without an error.
        if active()? != want {
            return Err(AppError::InvalidInput("Windows kept the power plan it was using. Your organization may manage it on this PC.".into()));
        }
        tracing::info!(plan = id, "power plan switched");
        Ok(Some(Change::PowerPlan { before: plan_ref(current), after: plan_ref(want) }))
    }

    /// Add one of the plans Windows ships (`TEMPLATES`, by its own id).
    pub fn add(id: &str) -> AppResult<Change> {
        let t = parse_guid(id).and_then(|id| TEMPLATES.iter().find(|t| t.source == id)).ok_or_else(|| bad_id(id))?;
        if ids()?.iter().any(|&p| p == t.source || p == t.copy) {
            return Err(AppError::InvalidInput(format!("{} is already on this PC.", t.name)));
        }
        // Clears a hidden one an earlier version of Sift left, which would make adding fail.
        delete_copy(t.copy);
        if modern_standby() {
            build_on_balanced(t)?;
        } else {
            match duplicate(t.source, t.copy) {
                ERROR_SUCCESS => {}
                ERROR_FILE_NOT_FOUND => return Err(AppError::InvalidInput(format!("This edition of Windows doesn't come with {}.", t.name))),
                code => return Err(failed("add the power plan", code)),
            }
        }
        if !ids()?.contains(&t.copy) {
            delete_copy(t.copy);
            return Err(AppError::InvalidInput(format!("Windows didn't keep {}. This PC may only support Balanced.", t.name)));
        }
        tracing::info!(plan = t.name, "power plan added");
        Ok(Change::PowerPlanAdded { plan: plan_ref(t.copy), template: guid_text(t.source) })
    }

    /// Undo of `add`: delete the copy. Only Sift's own copies can be deleted.
    pub fn remove_added(id: &str) -> AppResult<()> {
        let id = parse_guid(id).filter(|id| TEMPLATES.iter().any(|t| t.copy == *id)).ok_or_else(|| bad_id(id))?;
        if !ids()?.contains(&id) {
            return Ok(());
        }
        if active()? == id {
            return Err(AppError::InvalidInput("This power plan is in use. Switch to another plan first, then undo.".into()));
        }
        let g = GUID::from_u128(id);
        // SAFETY: a valid GUID.
        let rc = unsafe { PowerDeleteScheme(null_mut(), &g) };
        if rc != ERROR_SUCCESS {
            return Err(failed("remove the power plan", rc));
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use win::{activate, active_id, add, exists, list, mode, modes, remove_added, set_mode, write_mode};

#[cfg(not(windows))]
mod other {
    use super::*;

    fn only_windows<T>() -> AppResult<T> {
        Err(AppError::InvalidInput("Power plans exist only on Windows.".into()))
    }
    pub fn list() -> AppResult<Vec<PowerPlan>> {
        only_windows()
    }
    pub fn activate(_: &str) -> AppResult<Option<Change>> {
        only_windows()
    }
    pub fn add(_: &str) -> AppResult<Change> {
        only_windows()
    }
    pub fn modes() -> AppResult<Option<Vec<PowerMode>>> {
        only_windows()
    }
    pub fn set_mode(_: &str, _: bool, _: bool) -> AppResult<Vec<Change>> {
        only_windows()
    }
}

#[cfg(not(windows))]
pub use other::{activate, add, list, modes, set_mode};

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(id: u128) -> PowerPlan {
        PowerPlan { id: guid_text(id), name: "x".into(), description: String::new(), active: false, added: true }
    }

    #[test]
    fn guids_as_text() {
        let text = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
        assert_eq!(guid_text(TEMPLATES[0].source), text);
        assert_eq!(parse_guid(text), Some(TEMPLATES[0].source));
        assert_eq!(parse_guid(&text.to_uppercase()), Some(TEMPLATES[0].source));
        for bad in ["", "8c5e7fda", "8c5e7fdae8bf4a969a85a6e23a8c635c", "{8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c}", "+c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"] {
            assert_eq!(parse_guid(bad), None, "{bad}");
        }
    }

    #[test]
    fn offers_only_missing_plans() {
        // Windows' own High performance and Sift's copy of Power saver are there.
        let all = with_templates(vec![plan(TEMPLATES[0].source), plan(TEMPLATES[2].copy)]);
        let missing: Vec<_> = all.iter().filter(|p| !p.added).map(|p| p.name.as_str()).collect();
        assert_eq!(missing, ["Ultimate Performance"]);
    }

    #[cfg(windows)]
    #[test]
    fn reads_this_pcs_modes() {
        if let Some(modes) = modes().unwrap() {
            assert_eq!(modes.len(), 3);
            assert!(modes.iter().filter(|m| m.plugged_in).count() <= 1);
            // Choosing the mode already in use changes nothing.
            if let Some(m) = modes.iter().find(|m| m.plugged_in) {
                assert!(set_mode(&m.id, true, false).unwrap().is_empty());
            }
        }
        assert!(set_mode("381b4222-f694-41f0-9685-ff5bb260df2e", true, true).is_err());
    }

    /// Changes the PC's power mode for a moment: cargo test switches_modes -- --ignored
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn switches_modes_and_back() {
        let start = (mode(false).unwrap(), mode(true).unwrap());
        let mut results = Vec::new();
        for m in &MODES {
            let id = guid_text(m.id);
            let set = set_mode(&id, true, true);
            results.push((m.name, set.is_ok(), mode(false).unwrap() == id, mode(true).unwrap() == id));
        }
        write_mode(false, &start.0).unwrap();
        write_mode(true, &start.1).unwrap();
        println!("{results:?}");
        assert!(results.iter().all(|r| r.1 && r.2 && r.3), "{results:?}");
        assert_eq!((mode(false).unwrap(), mode(true).unwrap()), start);
    }

    /// Adds, uses and removes each missing plan: cargo test uses_every_plan -- --ignored
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn uses_every_plan_and_goes_back() {
        let (start, before) = (active_id().unwrap(), list().unwrap().len());
        let mut results = Vec::new();
        for t in &TEMPLATES {
            if exists(&guid_text(t.copy)).unwrap() || exists(&guid_text(t.source)).unwrap() {
                continue;
            }
            let id = guid_text(t.copy);
            let added = add(&guid_text(t.source)).map(|_| ()).map_err(|e| format!("{e:?}"));
            let settings = win::differences(t.copy).len();
            let used = activate(&id).map(|_| active_id().unwrap() == id).map_err(|e| format!("{e:?}"));
            let modes = (mode(false), mode(true));
            activate(&start).unwrap();
            let removed = remove_added(&id).is_ok() && !exists(&id).unwrap();
            println!("{}: added {added:?}, {settings} settings, used {used:?}, modes {modes:?}, removed {removed}", t.name);
            results.push(added.is_ok() && settings > 0 && used == Ok(true) && removed);
        }
        assert_eq!((active_id().unwrap(), list().unwrap().len()), (start, before));
        assert!(results.iter().all(|r| *r));
    }

    #[cfg(windows)]
    #[test]
    fn reads_this_pcs_plans() {
        let plans = list().unwrap();
        assert_eq!(plans.iter().filter(|p| p.active).count(), 1, "{plans:?}");
        assert!(plans.iter().all(|p| !p.name.is_empty()));
        assert!(activate("not a plan").is_err());
        assert!(add(&active_id().unwrap()).is_err());
        // Undo can never delete a plan Sift didn't add.
        assert!(remove_added(&active_id().unwrap()).is_err());
    }
}
