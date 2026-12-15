//! Scheduled tasks, read through Task Scheduler's COM API, with the enabled state Task
//! Scheduler shows.
//!
//! `set_enabled` changes only the task's Enabled flag, as Task Scheduler's Enable and
//! Disable do: the task, its triggers and its program are untouched, so a change is always
//! reversible here or in Task Scheduler.
//!
//! Leftover cleanup (`leftovers.rs`) also deletes tasks an uninstalled app left behind:
//! `delete` returns the task's XML first, and `import` registers it again for Undo. Tasks
//! that keep a saved password are never deleted, since they couldn't be put back.

use std::path::Path;

use serde::Serialize;

use crate::apps::AppSafety;
use crate::changes::Change;
use crate::error::{AppError, AppResult};
use crate::safety::SafetyLevel;
use crate::startup::{is_hardware, is_security, is_updater};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTask {
    /// Full path in Task Scheduler, e.g. `\Vendor\Updater`.
    pub id: String,
    pub name: String,
    /// Its folder in Task Scheduler: `\` or `\Vendor`.
    pub folder: String,
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub enabled: bool,
    pub running: bool,
    /// When it runs, e.g. "At sign-in" or "Daily". Empty: only when started by hand or by an app.
    pub triggers: Vec<String>,
    /// The first program it runs, with its arguments.
    pub command: Option<String>,
    /// What it does when it isn't running a program, e.g. "Runs a Windows component".
    pub action_note: Option<String>,
    pub target_path: Option<String>,
    pub target_exists: bool,
    pub run_as: Option<String>,
    pub highest_privileges: bool,
    pub hidden: bool,
    /// Local time, `YYYY-MM-DDTHH:MM:SS`.
    pub last_run: Option<String>,
    pub next_run: Option<String>,
    /// Task Scheduler's result code for the last run (0 = succeeded).
    pub last_result: Option<i32>,
    /// One of Windows' own tasks (in `\Microsoft\Windows\`).
    pub windows: bool,
    pub safety: AppSafety,
    /// It runs with a saved password, which Sift can't read back: never deleted.
    #[serde(skip)]
    pub stored_password: bool,
}

/// Task Scheduler's "has not run yet" result.
const SCHED_S_TASK_HAS_NOT_RUN: i32 = 0x0004_1303;

/// Is this one of Windows' own tasks?
pub fn is_windows_task(path: &str) -> bool {
    path.to_lowercase().starts_with(r"\microsoft\windows\")
}

/// The folder part of a task path: `\A\B\Task` → `\A\B`, `\Task` → `\`.
pub fn folder_of(path: &str) -> String {
    match path.rfind('\\') {
        Some(0) | None => "\\".to_string(),
        Some(i) => path[..i].to_string(),
    }
}

/// An OLE Automation date (days since 1899-12-30, local time) as local `YYYY-MM-DDTHH:MM:SS`.
/// Dates before 2000 mean "never": Task Scheduler reports 1999-11-30 for tasks that never ran.
pub fn ole_date_to_local(date: f64) -> Option<String> {
    if !date.is_finite() || date < 36_526.0 {
        return None;
    }
    let total = (date * 86_400.0).round() as i64;
    let (days, secs) = (total.div_euclid(86_400), total.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days - 25_569);
    Some(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60))
}

/// Days since 1970-01-01 to (year, month, day) in the proleptic Gregorian calendar.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Plain words for a trigger type (TASK_TRIGGER_TYPE2).
pub fn trigger_label(kind: i32) -> &'static str {
    match kind {
        0 => "On an event",
        1 => "One time",
        2 => "Daily",
        3 => "Weekly",
        4 | 5 => "Monthly",
        6 => "When idle",
        7 => "When created or changed",
        8 => "At startup",
        9 => "At sign-in",
        11 => "On lock, unlock or connect",
        _ => "Other",
    }
}

/// The account a task runs as, with well-known accounts named.
pub fn run_as_label(user: &str, group: &str) -> Option<String> {
    let who = if user.trim().is_empty() { group.trim() } else { user.trim() };
    if who.is_empty() {
        return None;
    }
    let named = match who.to_uppercase().as_str() {
        "S-1-5-18" | "SYSTEM" | r"NT AUTHORITY\SYSTEM" => "SYSTEM",
        "S-1-5-19" | "LOCAL SERVICE" | r"NT AUTHORITY\LOCAL SERVICE" | r"NT AUTHORITY\LOCALSERVICE" => "Local Service",
        "S-1-5-20" | "NETWORK SERVICE" | r"NT AUTHORITY\NETWORK SERVICE" | r"NT AUTHORITY\NETWORKSERVICE" => "Network Service",
        "S-1-5-32-545" | "USERS" | r"BUILTIN\USERS" => "Users",
        "S-1-5-32-544" | "ADMINISTRATORS" | r"BUILTIN\ADMINISTRATORS" => "Administrators",
        "S-1-5-4" | "INTERACTIVE" | r"NT AUTHORITY\INTERACTIVE" => "Signed-in users",
        _ => who,
    };
    Some(named.to_string())
}

/// The program an exec action runs, with variables expanded and quotes removed. A bare
/// name such as `cmd.exe` is looked up in System32.
fn resolve_program(raw: &str) -> String {
    #[cfg(windows)]
    let p = crate::winreg::expand_env(raw.trim());
    #[cfg(not(windows))]
    let p = raw.trim().to_string();
    let p = p.trim_matches('"').to_string();
    if !p.contains('\\') && !p.contains('/') {
        let windows = std::env::var("SystemRoot").unwrap_or_default();
        let candidate = Path::new(&windows).join("System32").join(&p);
        if !windows.is_empty() && candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    p
}

fn classify(t: &ScheduledTask) -> AppSafety {
    let s = |level, reason: &str| AppSafety { level, reason: reason.to_string() };
    if t.windows {
        return s(SafetyLevel::Protected, "One of Windows' own tasks. Windows uses it for maintenance, updates or security, so Sift doesn't change it.");
    }
    let n = t.name.to_lowercase();
    let p = t.publisher.as_deref().unwrap_or("").to_lowercase();
    let target = t.target_path.as_deref().unwrap_or("").to_lowercase();
    let path = t.id.to_lowercase();
    if is_security(&[&n, &p, &target, &path]) {
        return s(SafetyLevel::Protected, "Security software. Keep its tasks on so protection stays up to date.");
    }
    // Before the updater and hardware rules: a leftover's program is gone whatever it was.
    if t.target_path.is_some() && !t.target_exists {
        return s(SafetyLevel::Review, "The program it runs was not found. It may be left over from an app that was uninstalled.");
    }
    if is_updater(&[&n, &target]) {
        return s(SafetyLevel::Review, "Keeps an app up to date. Disabling it stops the app's automatic updates, including security fixes.");
    }
    if is_hardware(&p) {
        return s(SafetyLevel::Review, "A hardware maker's task. Disabling it can turn off device features or driver updates.");
    }
    s(SafetyLevel::Safe, "Disabling a scheduled task is reversible. The app stays installed; the task just won't run until you enable it again.")
}

#[cfg(windows)]
mod com {
    use windows::Win32::Foundation::{E_ACCESSDENIED, VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::TaskScheduler::{
        IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_ACTION_COM_HANDLER, TASK_ACTION_EXEC, TASK_ACTION_TYPE, TASK_CREATE,
        TASK_ENUM_HIDDEN, TASK_LOGON_PASSWORD, TASK_LOGON_TYPE, TASK_RUNLEVEL_HIGHEST, TASK_RUNLEVEL_TYPE, TASK_STATE_RUNNING,
        TASK_TRIGGER_TYPE2, TaskScheduler,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    use windows::core::{BSTR, Interface};

    use super::*;

    /// COM for this thread, released when dropped. Declare it before any COM object so
    /// those are released first.
    struct Com(bool);

    impl Com {
        fn init() -> Self {
            // SAFETY: plain call; a thread already in another apartment just keeps it.
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
        }
    }

    fn failed(e: windows::core::Error) -> AppError {
        AppError::Internal(format!("Task Scheduler: {}", e.message()))
    }

    /// A 1-based collection index as a VARIANT (VT_I4).
    fn index(i: i32) -> VARIANT {
        let mut v = VARIANT::default();
        // SAFETY: fills in a zeroed VARIANT as VT_I4; there is nothing to free.
        unsafe {
            let inner = &mut *v.Anonymous.Anonymous;
            inner.vt = VT_I4;
            inner.Anonymous.lVal = i;
        }
        v
    }

    fn connect() -> AppResult<ITaskService> {
        // SAFETY: COM is initialised on this thread by the caller (Com::init).
        unsafe {
            let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(failed)?;
            let empty = VARIANT::default();
            service.Connect(&empty, &empty, &empty, &empty).map_err(failed)?;
            Ok(service)
        }
    }

    fn root(service: &ITaskService) -> AppResult<ITaskFolder> {
        // SAFETY: valid service and path.
        unsafe { service.GetFolder(&BSTR::from("\\")) }.map_err(failed)
    }

    /// Every task this account can see, hidden ones included. Folders it can't open are skipped.
    fn walk(folder: &ITaskFolder, out: &mut Vec<IRegisteredTask>) {
        // SAFETY: COM calls on live interfaces; indexes are within Count.
        unsafe {
            if let Ok(tasks) = folder.GetTasks(TASK_ENUM_HIDDEN.0) {
                for i in 1..=tasks.Count().unwrap_or(0) {
                    if let Ok(t) = tasks.get_Item(&index(i)) {
                        out.push(t);
                    }
                }
            }
            if let Ok(folders) = folder.GetFolders(0) {
                for i in 1..=folders.Count().unwrap_or(0) {
                    if let Ok(f) = folders.get_Item(&index(i)) {
                        walk(&f, out);
                    }
                }
            }
        }
    }

    fn text(read: impl FnOnce(*mut BSTR) -> windows::core::Result<()>) -> Option<String> {
        let mut b = BSTR::new();
        read(&mut b).ok()?;
        let s = b.to_string().trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    fn flag(v: VARIANT_BOOL) -> bool {
        v.0 != 0
    }

    /// Everything Sift shows about one task. None if even its path can't be read.
    pub fn read(t: &IRegisteredTask) -> Option<ScheduledTask> {
        // SAFETY: COM calls on a live IRegisteredTask and the interfaces it returns.
        unsafe {
            let id = t.Path().ok()?.to_string();
            let mut task = ScheduledTask {
                name: t.Name().map(|b| b.to_string()).unwrap_or_default(),
                folder: folder_of(&id),
                windows: is_windows_task(&id),
                description: None,
                publisher: None,
                enabled: t.Enabled().map(flag).unwrap_or(false),
                running: t.State().is_ok_and(|s| s == TASK_STATE_RUNNING),
                triggers: Vec::new(),
                command: None,
                action_note: None,
                target_path: None,
                target_exists: false,
                run_as: None,
                highest_privileges: false,
                hidden: false,
                last_result: t.LastTaskResult().ok(),
                last_run: None,
                next_run: t.NextRunTime().ok().and_then(ole_date_to_local),
                safety: AppSafety { level: SafetyLevel::Safe, reason: String::new() },
                stored_password: false,
                id,
            };
            if task.last_result != Some(SCHED_S_TASK_HAS_NOT_RUN) {
                task.last_run = t.LastRunTime().ok().and_then(ole_date_to_local);
            }
            let mut author = None;
            if let Ok(def) = t.Definition() {
                if let Ok(info) = def.RegistrationInfo() {
                    task.description = text(|b| info.Description(b)).map(|d| crate::services::clean_text(&d)).filter(|d| !d.is_empty() && !d.starts_with("$("));
                    author = text(|b| info.Author(b)).filter(|a| !a.starts_with("$("));
                }
                if let Ok(triggers) = def.Triggers() {
                    let mut n = 0;
                    let _ = triggers.Count(&mut n);
                    for i in 1..=n {
                        let Ok(trigger) = triggers.get_Item(i) else { continue };
                        let mut on = VARIANT_BOOL(-1);
                        let _ = trigger.Enabled(&mut on);
                        let mut kind = TASK_TRIGGER_TYPE2(-1);
                        if !flag(on) || trigger.Type(&mut kind).is_err() {
                            continue;
                        }
                        let label = trigger_label(kind.0).to_string();
                        if !task.triggers.contains(&label) {
                            task.triggers.push(label);
                        }
                    }
                }
                if let Ok(actions) = def.Actions() {
                    let mut n = 0;
                    let _ = actions.Count(&mut n);
                    for i in 1..=n {
                        let Ok(action) = actions.get_Item(i) else { continue };
                        let mut kind = TASK_ACTION_TYPE(-1);
                        let _ = action.Type(&mut kind);
                        if kind == TASK_ACTION_EXEC && task.command.is_none() {
                            let Ok(exec) = action.cast::<IExecAction>() else { continue };
                            let Some(raw) = text(|b| exec.Path(b)) else { continue };
                            let program = resolve_program(&raw);
                            let args = text(|b| exec.Arguments(b));
                            task.command = Some(format!("\"{program}\"{}", args.map(|a| format!(" {a}")).unwrap_or_default()));
                            task.target_exists = Path::new(&program).is_file();
                            task.target_path = Some(program);
                        } else if kind == TASK_ACTION_COM_HANDLER && task.action_note.is_none() {
                            task.action_note = Some("Runs a component built into Windows or an app (a COM handler).".into());
                        }
                    }
                }
                if let Ok(principal) = def.Principal() {
                    let user = text(|b| principal.UserId(b)).unwrap_or_default();
                    let group = text(|b| principal.GroupId(b)).unwrap_or_default();
                    task.run_as = run_as_label(&user, &group);
                    let mut level = TASK_RUNLEVEL_TYPE(0);
                    task.highest_privileges = principal.RunLevel(&mut level).is_ok() && level == TASK_RUNLEVEL_HIGHEST;
                    let mut logon = TASK_LOGON_TYPE(0);
                    task.stored_password = principal.LogonType(&mut logon).is_ok() && logon == TASK_LOGON_PASSWORD;
                }
                if let Ok(settings) = def.Settings() {
                    let mut hidden = VARIANT_BOOL(0);
                    task.hidden = settings.Hidden(&mut hidden).is_ok() && flag(hidden);
                }
            }
            let company = task.target_path.as_deref().filter(|_| task.target_exists).and_then(|p| crate::startup::version_strings(Path::new(p)).0);
            task.publisher = company.or(author);
            task.safety = classify(&task);
            Some(task)
        }
    }

    pub fn list() -> AppResult<Vec<ScheduledTask>> {
        let _com = Com::init();
        let service = connect()?;
        let mut found = Vec::new();
        walk(&root(&service)?, &mut found);
        let mut tasks: Vec<ScheduledTask> = found.iter().filter_map(read).collect();
        tasks.sort_by_key(|t| t.name.to_lowercase());
        Ok(tasks)
    }

    fn open(folder: &ITaskFolder, id: &str) -> AppResult<IRegisteredTask> {
        // SAFETY: valid folder and path.
        unsafe { folder.GetTask(&BSTR::from(id)) }
            .map_err(|_| AppError::InvalidInput("This task is no longer registered. Refresh the list, then try again.".into()))
    }

    /// One task as Task Scheduler reports it now.
    pub fn get(id: &str) -> AppResult<ScheduledTask> {
        let _com = Com::init();
        let service = connect()?;
        let folder = root(&service)?;
        read(&open(&folder, id)?).ok_or_else(|| AppError::Internal("Task Scheduler didn't describe this task.".into()))
    }

    /// Turn a task on or off, as Task Scheduler does. Returns the task as Windows now reports
    /// it, and the change for the change history (None if nothing changed).
    pub fn set_enabled(id: &str, enabled: bool, acknowledge_review: bool) -> AppResult<(ScheduledTask, Option<Change>)> {
        let (task, before) = change(id, enabled, Some(acknowledge_review))?;
        let change = (before != task.enabled).then(|| Change::TaskEnabled { id: task.id.clone(), before, after: task.enabled });
        Ok((task, change))
    }

    /// Undo: put a task back as it was, whatever its rating.
    pub fn restore_enabled(id: &str, enabled: bool) -> AppResult<ScheduledTask> {
        change(id, enabled, None).map(|(task, _)| task)
    }

    /// Every task's path, without reading the tasks (install tracking compares these).
    pub fn paths() -> AppResult<Vec<String>> {
        let _com = Com::init();
        let service = connect()?;
        let mut found = Vec::new();
        walk(&root(&service)?, &mut found);
        // SAFETY: live IRegisteredTask objects.
        Ok(found.iter().filter_map(|t| unsafe { t.Path() }.ok().map(|p| p.to_string())).collect())
    }

    /// Task Scheduler's XML for a task, or None if it isn't registered.
    pub fn xml(id: &str) -> AppResult<Option<String>> {
        let _com = Com::init();
        let service = connect()?;
        let folder = root(&service)?;
        // SAFETY: valid folder and path; a missing task is an error, read as None.
        let Ok(task) = (unsafe { folder.GetTask(&BSTR::from(id)) }) else { return Ok(None) };
        // SAFETY: live IRegisteredTask.
        Ok(Some(unsafe { task.Xml() }.map_err(failed)?.to_string()))
    }

    /// Windows refused: say whether administrator rights would help.
    fn refused(e: windows::core::Error, what: &str) -> AppError {
        if e.code() != E_ACCESSDENIED {
            return failed(e);
        }
        if crate::platform::is_elevated() {
            AppError::InvalidInput(format!("Windows doesn't let Sift {what}, even as administrator."))
        } else {
            AppError::NeedsAdmin(format!(
                "Windows only lets an administrator {what}: it runs for another account or with administrator rights. Choose File > Restart as administrator, then try again."
            ))
        }
    }

    /// Delete a task. Returns its XML, so `import` can put it back.
    pub fn delete(id: &str) -> AppResult<String> {
        let _com = Com::init();
        let service = connect()?;
        let registered = open(&root(&service)?, id)?;
        let task = read(&registered).ok_or_else(|| AppError::Internal("Task Scheduler didn't describe this task.".into()))?;
        if task.windows {
            return Err(AppError::InvalidInput("Sift doesn't delete Windows' own tasks.".into()));
        }
        if task.stored_password {
            return Err(AppError::InvalidInput("This task runs with a saved password, which Sift couldn't put back, so it doesn't delete it.".into()));
        }
        // SAFETY: live IRegisteredTask.
        let xml = unsafe { registered.Xml() }.map_err(failed)?.to_string();
        // SAFETY: valid service and folder path.
        let folder = unsafe { service.GetFolder(&BSTR::from(folder_of(id))) }.map_err(failed)?;
        // SAFETY: valid folder; the task's own name.
        unsafe { folder.DeleteTask(&BSTR::from(task.name.as_str()), 0) }.map_err(|e| refused(e, &format!("delete the task {}", task.name)))?;
        tracing::info!(id, "scheduled task deleted");
        Ok(xml)
    }

    /// Register a task again from its XML (Undo of `delete`), with the account and logon
    /// type the XML names.
    pub fn import(id: &str, xml: &str) -> AppResult<()> {
        let _com = Com::init();
        let service = connect()?;
        let parent = folder_of(id);
        let name = id.rsplit('\\').next().unwrap_or(id);
        // SAFETY: valid service, paths and XML; empty VARIANTs mean "from the definition".
        unsafe {
            let folder = match service.GetFolder(&BSTR::from(parent.as_str())) {
                Ok(f) => f,
                Err(_) => root(&service)?.CreateFolder(&BSTR::from(parent.as_str()), &VARIANT::default()).map_err(|e| refused(e, "create the task's folder"))?,
            };
            let def = service.NewTask(0).map_err(failed)?;
            def.SetXmlText(&BSTR::from(xml)).map_err(failed)?;
            let mut logon = TASK_LOGON_TYPE(0);
            if let Ok(p) = def.Principal() {
                let _ = p.LogonType(&mut logon);
            }
            let empty = VARIANT::default();
            folder
                .RegisterTaskDefinition(&BSTR::from(name), &def, TASK_CREATE.0, &empty, &empty, logon, &empty)
                .map_err(|e| refused(e, &format!("put back the task {name}")))?;
        }
        tracing::info!(id, "scheduled task registered again");
        Ok(())
    }

    /// Set the Enabled flag. `check` is the review acknowledgement, or None to skip the
    /// rating checks (undo). Returns the task now and whether it was enabled before.
    fn change(id: &str, enabled: bool, check: Option<bool>) -> AppResult<(ScheduledTask, bool)> {
        let _com = Com::init();
        let service = connect()?;
        let folder = root(&service)?;
        let registered = open(&folder, id)?;
        let task = read(&registered).ok_or_else(|| AppError::Internal("Task Scheduler didn't describe this task.".into()))?;
        if task.enabled == enabled {
            return Ok((task, enabled));
        }
        if let (false, Some(acknowledge_review)) = (enabled, check) {
            match task.safety.level {
                SafetyLevel::Protected => return Err(AppError::InvalidInput(format!("Sift doesn't disable this task. {}", task.safety.reason))),
                SafetyLevel::Review if !acknowledge_review => {
                    return Err(AppError::InvalidInput("Confirm that you've checked this task before disabling it.".into()));
                }
                _ => {}
            }
        }
        // SAFETY: live IRegisteredTask.
        if let Err(e) = unsafe { registered.SetEnabled(if enabled { VARIANT_TRUE } else { VARIANT_FALSE }) } {
            return Err(if e.code() == E_ACCESSDENIED {
                if crate::platform::is_elevated() {
                    AppError::InvalidInput("Windows doesn't let Sift change this task, even as administrator.".into())
                } else {
                    AppError::NeedsAdmin(format!(
                        "{} runs for another account or with administrator rights, so Windows only lets an administrator change it. Choose File > Restart as administrator, then try again.",
                        task.name
                    ))
                }
            } else {
                failed(e)
            });
        }
        let updated = read(&open(&folder, id)?).ok_or_else(|| AppError::Internal("Task Scheduler didn't describe this task.".into()))?;
        if updated.enabled != enabled {
            return Err(AppError::Internal("Windows accepted the change, but the task still shows its old state.".into()));
        }
        tracing::info!(id, enabled, "scheduled task changed");
        Ok((updated, task.enabled))
    }
}

#[cfg(windows)]
pub use com::{delete, get, import, list, paths, restore_enabled, set_enabled, xml};

#[cfg(not(windows))]
pub fn paths() -> AppResult<Vec<String>> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub fn xml(_: &str) -> AppResult<Option<String>> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn delete(_: &str) -> AppResult<String> {
    Err(AppError::InvalidInput("Scheduled tasks can only be changed on Windows.".into()))
}

#[cfg(not(windows))]
pub fn import(_: &str, _: &str) -> AppResult<()> {
    Err(AppError::InvalidInput("Scheduled tasks can only be changed on Windows.".into()))
}

#[cfg(not(windows))]
pub fn list() -> AppResult<Vec<ScheduledTask>> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub fn set_enabled(_: &str, _: bool, _: bool) -> AppResult<(ScheduledTask, Option<Change>)> {
    Err(AppError::InvalidInput("Scheduled tasks can only be changed on Windows.".into()))
}

#[cfg(not(windows))]
pub fn get(_: &str) -> AppResult<ScheduledTask> {
    Err(AppError::InvalidInput("Scheduled tasks exist only on Windows.".into()))
}

#[cfg(not(windows))]
pub fn restore_enabled(_: &str, _: bool) -> AppResult<ScheduledTask> {
    Err(AppError::InvalidInput("Scheduled tasks can only be changed on Windows.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ole_dates_become_local_times() {
        assert_eq!(ole_date_to_local(36_526.5).as_deref(), Some("2000-01-01T12:00:00"));
        assert_eq!(ole_date_to_local(45_658.75).as_deref(), Some("2025-01-01T18:00:00"));
        assert_eq!(ole_date_to_local(45_351.0).as_deref(), Some("2024-02-29T00:00:00"));
        // A second before midnight doesn't round into the next day's date wrongly.
        assert_eq!(ole_date_to_local(45_658.0 - 1.0 / 86_400.0).as_deref(), Some("2024-12-31T23:59:59"));
        // Task Scheduler's "never" (1999-11-30) and empty dates.
        assert_eq!(ole_date_to_local(36_494.0), None);
        assert_eq!(ole_date_to_local(0.0), None);
        assert_eq!(ole_date_to_local(f64::NAN), None);
    }

    #[test]
    fn task_paths() {
        assert_eq!(folder_of(r"\Updater"), r"\");
        assert_eq!(folder_of(r"\Vendor\Sub\Updater"), r"\Vendor\Sub");
        assert!(is_windows_task(r"\Microsoft\Windows\Defrag\ScheduledDefrag"));
        assert!(!is_windows_task(r"\Microsoft\Office\OfficeTelemetryAgentLogOn"));
        assert!(!is_windows_task(r"\MicrosoftEdgeUpdateTaskMachineCore"));
    }

    #[test]
    fn labels() {
        assert_eq!(trigger_label(9), "At sign-in");
        assert_eq!(trigger_label(8), "At startup");
        assert_eq!(trigger_label(5), "Monthly");
        assert_eq!(trigger_label(12), "Other");
        assert_eq!(run_as_label("S-1-5-18", "").as_deref(), Some("SYSTEM"));
        assert_eq!(run_as_label("", "S-1-5-32-545").as_deref(), Some("Users"));
        assert_eq!(run_as_label(r"PC\ahzam", "").as_deref(), Some(r"PC\ahzam"));
        assert_eq!(run_as_label(" ", ""), None);
    }

    fn task(id: &str, name: &str, publisher: Option<&str>, target: Option<&str>, exists: bool) -> ScheduledTask {
        ScheduledTask {
            id: id.into(),
            name: name.into(),
            folder: folder_of(id),
            description: None,
            publisher: publisher.map(Into::into),
            enabled: true,
            running: false,
            triggers: vec![],
            command: None,
            action_note: None,
            target_path: target.map(Into::into),
            target_exists: exists,
            run_as: None,
            highest_privileges: false,
            hidden: false,
            last_run: None,
            next_run: None,
            last_result: None,
            windows: is_windows_task(id),
            safety: AppSafety { level: SafetyLevel::Safe, reason: String::new() },
            stored_password: false,
        }
    }

    #[test]
    fn safety_ratings() {
        let level = |t: ScheduledTask| classify(&t).level;
        assert_eq!(level(task(r"\Microsoft\Windows\Defrag\ScheduledDefrag", "ScheduledDefrag", None, None, false)), SafetyLevel::Protected);
        assert_eq!(level(task(r"\Avast\Scan", "Avast Emergency Update", None, None, false)), SafetyLevel::Protected);
        assert_eq!(level(task(r"\GoogleUpdateTaskMachineUA", "GoogleUpdateTaskMachineUA", Some("Google LLC"), Some(r"C:\x\GoogleUpdate.exe"), true)), SafetyLevel::Review);
        assert_eq!(level(task(r"\NvTmRep", "NvTmRep", Some("NVIDIA Corporation"), Some(r"C:\x\nv.exe"), true)), SafetyLevel::Review);
        assert_eq!(level(task(r"\Leftover", "Leftover", None, Some(r"C:\gone\app.exe"), false)), SafetyLevel::Review);
        // A leftover updater is described as a leftover.
        let gone = classify(&task(r"\Opera scheduled Autoupdate", "Opera scheduled Autoupdate", None, Some(r"C:\gone\opera_autoupdate.exe"), false));
        assert!(gone.reason.contains("not found"), "{}", gone.reason);
        assert_eq!(level(task(r"\Spotify\Helper", "Spotify helper", Some("Spotify AB"), Some(r"C:\x\spotify.exe"), true)), SafetyLevel::Safe);
    }

    #[cfg(windows)]
    #[test]
    fn lists_without_panicking() {
        let tasks = list().expect("Task Scheduler should answer");
        assert!(tasks.iter().all(|t| t.id.starts_with('\\') && !t.name.is_empty()));
        // Every Windows install has some of its own tasks.
        assert!(tasks.iter().any(|t| t.windows));
    }
}
