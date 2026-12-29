//! Power plans (the System tab): the plans on this PC, which one is in use, switching, and
//! adding a plan Windows ships but the PC doesn't list.
//!
//! Many PCs list only Balanced. High performance, Power saver and Ultimate Performance can
//! be copied from Windows' own definitions (`PowerDuplicateScheme`). Sift gives each copy a
//! fixed id of its own, so it can tell later that the plan was added; plan names are
//! translated by Windows and can't be used for that. Both changes go in the change history:
//! undoing a switch goes back to the plan used before, undoing an addition deletes the copy.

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
    use windows_sys::Win32::System::Power::{
        ACCESS_SCHEME, PowerDeleteScheme, PowerDuplicateScheme, PowerEnumerate, PowerGetActiveScheme, PowerReadDescription,
        PowerReadFriendlyName, PowerSetActiveScheme,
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
        let source = GUID::from_u128(t.source);
        let mut copy = GUID::from_u128(t.copy);
        let mut dest: *mut GUID = &mut copy;
        // SAFETY: both point to valid GUIDs. A non-null destination is used as the new id.
        let rc = unsafe { PowerDuplicateScheme(null_mut(), &source, &mut dest) };
        if rc != ERROR_SUCCESS {
            return Err(match rc {
                ERROR_FILE_NOT_FOUND => AppError::InvalidInput(format!("This edition of Windows doesn't come with {}.", t.name)),
                code => failed("add the power plan", code),
            });
        }
        if !ids()?.contains(&t.copy) {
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
pub use win::{activate, active_id, add, exists, list, remove_added};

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
}

#[cfg(not(windows))]
pub use other::{activate, add, list};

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
