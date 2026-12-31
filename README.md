<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/sift-lockup-dark.svg">
    <img alt="Sift" src="docs/brand/sift-lockup.svg" height="64">
  </picture>
</h1>

Filesystem intelligence and storage analysis for Windows 10/11.
Built with Rust + Tauri 2 + React + TypeScript + d3-hierarchy.

**Sift changes nothing unless you ask.** It reads file information, the registry and the
shell. It changes things only when you ask: deleting files and folders you pick from a scan
(safe removal), cleaning junk (Junk Cleaner), turning a startup app or scheduled task on or
off and making a service start automatically or manually (Startup), uninstalling an app
(Installed Apps: the app's own uninstaller, or Windows' package manager for Microsoft Store
apps), changing Windows settings (Tweaks and System), and setting up the PC (PC Setup:
drivers, Windows updates, apps, bloatware and the settings above).

**Sift goes online only for PC Setup,** when you click Check or install something, or once a
day when it opens if you turn that on. It asks Windows Update and winget, Windows' own
services, and sends nothing itself.

**Sift runs as administrator.** Windows asks for permission each time Sift starts
(`src-tauri/windows/app.manifest`), so every scan reads protected folders, and tasks,
services, apps that start for all users and leftovers in Program Files or HKLM can be
changed without a restart. Declining the prompt leaves Sift closed.

## VORP account (off for now)

Sift is part of the VORP family. **Release builds don't include VORP yet:** they have no
sign-in and no in-app updates. The code
stays in the repo behind the Rust `vorp` feature, ready for when VORP's server answers
Sift's routes (`/api/sift/update/...` and `/api/sift/usage`).

To build or run with VORP, add the VORP config, which turns on the feature and the updater:

```sh
pnpm tauri dev --config src-tauri/tauri.vorp.conf.json
pnpm tauri build --config src-tauri/tauri.vorp.conf.json   # also needs the updater signing key, see Updates
```

With VORP, signing in is optional: Sift works fully without an account, and File > Sign in
to VORP links it to one (password, with the 2FA step if it's on, or a one-time code by
email). The session token is kept encrypted with Windows DPAPI in the app data folder;
File > Sign out deletes it.

What Sift sends to VORP, only while signed in: the sign-in itself, and after each completed scan a small
summary — app version, number of scans kept, total bytes of the latest scan of each
location and when the last scan finished. File names, paths, scan contents and the list of
installed apps never leave the PC. All requests are made from Rust (`src-tauri/src/vorp.rs`); the UI's CSP
still allows IPC only. Set `SIFT_VORP_API` to point at a local VORP API for development.

## Interface

A traditional Windows desktop layout, following Microsoft's Win32 guidelines (Segoe UI 9pt,
23px controls, 22px list rows, 11px dialog margins), styled like current Windows 11 apps:

- Native title bar that follows the Windows theme, a **menu bar** with access keys (Alt),
  a per-tab **toolbar**, **tabs with sub tabs** and a paned **status bar**.
- Details-view list views like File Explorer: sortable and resizable columns, keyboard
  navigation, right-click menus, virtualised rows, real Windows file/app/drive icons and
  type names.
- Tools > Options is a property sheet (General, Appearance, Safety and privacy) with
  OK/Cancel/Apply; Help has keyboard shortcuts and About.
- Light, dark or system theme; optional Windows accent colour; binary or decimal units.
- **Scan with Sift** in File Explorer's right-click menu for folders, the empty space in
  a folder, and drives (on Windows 11, under "Show more options"). The installer adds it
  and the uninstaller removes it (`src-tauri/windows/hooks.nsh`). It starts Sift with
  `--scan <folder>`; if Sift is already open, that window scans the folder instead.
- **Notification area (tray) icon** (`src-tauri/src/tray.rs`):
  - **Left-click** opens a quick panel next to the icon: free space on each local drive
    with a Scan button, a running scan with Stop, and shortcuts to Clean junk, Disk
    Analyzer, Installed apps, Startup, Large files and Duplicates.
  - **Right-click** opens a menu: Open Sift, free space per drive, Scan (a drive, a folder
    or all local drives), Stop scan, Clean junk files, Startup apps, Uninstall apps, Go to
    any tab, Keep running here when closed, and Exit Sift.
  - **Double-click** opens Sift. While a scan runs, the icon's tooltip shows its progress.
  - Closing the window can keep Sift running there. The first close asks, and Tools >
    Options > Closing the window changes it later; File > Exit always quits.
  - Scans started from the tray run with the window hidden. Everything else opens the
    window at the right place, so nothing is removed or changed without its usual
    confirmation.

### Tabs

Seven tabs. Disk, Startup, System and PC Setup have sub tabs in a second row, and each remembers the
one used last (`GROUPS` and `subTabs` in `src/lib/store.ts`). Ctrl+1 to Ctrl+7 pick a tab,
Ctrl+Page Down and Ctrl+Page Up a sub tab.

| Tab | What it shows | Data source |
| --- | --- | --- |
| Disk > Drives | Capacity, free space, apps and junk at a glance | Win32 volume APIs; Windows Portable Devices for phones |
| Disk > Disk Analyzer | Tree list over a treemap, address bar, details pane, search | Scan database |
| Disk > Large Files | Largest files by size and type | Scan database |
| Disk > Duplicates | Same-size candidates, verified byte for byte on request | Scan database + read-only file comparison |
| Disk > Empty Folders | Topmost folders with no files or links anywhere inside | Scan database |
| Disk > Insights | Space by type, by age, top extensions, where data lives | Scan database |
| Junk Cleaner | Temp files, Windows/browser/app caches, thumbnails, logs, Recycle Bin; Clean deletes them | Walk of known locations, `SHQueryRecycleBin`, `SHEmptyRecycleBin` |
| Installed Apps | Desktop and Microsoft Store apps: name, publisher, source, install date, size, version, safety; Uninstall | Uninstall registry keys (+ measured folder size from scans); Windows' package manager for Store and other packaged apps |
| Startup | Sub tabs: startup apps with the enabled state Task Manager uses; scheduled tasks; services. Enable/Disable, or Automatic/Manual for services | Run keys, Startup folders, `StartupApproved`; Task Scheduler (COM); Service Control Manager |
| Tweaks | Windows settings in groups (File Explorer, taskbar, privacy and more): on, off or partly on; switch, then Apply | Registry values the Settings app and Group Policy use |
| System | Sub tabs: power plans; DNS servers per network adapter; when Windows installs updates; Windows features; repairs; Windows' own settings windows and tools | Power management API; IP Helper API; WMI and DISM; sfc, DISM, netsh and ipconfig; a fixed list of Windows programs |
| PC Setup | Drivers, Windows updates, apps, bloatware, and taskbar, privacy and speed settings, ticked in one list and done in one go; a sub tab for each | Windows Update Agent (COM); WMI; winget; package manager; Tweaks and Junk Cleaner |

## Safety guidance

Every file, folder, app and startup entry gets a rule-based rating: **Generally safe**,
**Review first** or **Protected**, with the reason. Rules match known Windows locations
only (e.g. `%TEMP%`, browser cache folders, `C:\Windows`, `pagefile.sys`); names alone are
never trusted, and anything unrecognised is "Review first". Red, yellow and green are
reserved for these ratings and are not used for anything else.

## Safe removal

Delete (Del) or Delete permanently (Shift+Del) on any item from a scan opens a dialog that
shows, item by item, what will happen and why. `src-tauri/src/removal.rs` is the only code
that changes files, and it re-plans every request from the scan database:

- **Protected** items are never removed. **Review first** items are removed only after you
  tick a confirmation. Links and junctions, the scanned folder itself, and anything the
  scan could not fully read are left alone.
- Each item is checked again just before removal. A file must have the same size and
  modified time as in the scan. A folder is walked again (links inside are never followed)
  and must hold the same bytes, files and folders, with nothing created or modified since
  the scan finished. Anything that changed is skipped: rescan and try again.
- The Recycle Bin is the default. If Windows can't recycle an item (too large, or no
  Recycle Bin on that drive), Windows asks before deleting it permanently.
- The scan is updated in place: removed rows go, and every parent folder's size, counts
  and per-type bytes shrink, so the treemap and lists update without a rescan.
- Every attempt and its outcome is kept in File > Removal history, which clearing scan
  history does not erase.

## USB drives and phones

USB sticks, memory cards and external disks have a drive letter, so Sift scans them and
deletes from them like any other drive. "Scan all drives" includes them. The Drives list
updates by itself when one is plugged in or removed (`src-tauri/src/plugged.rs`). Many of
these drives have no Recycle Bin; Windows then asks before deleting permanently.

Phones, tablets and cameras have no drive letter. `src-tauri/src/phone.rs` reads them through
Windows Portable Devices (MTP), as File Explorer does. Unlock the phone and allow file
transfer, and each of its storages appears in the Drives list.

- A scan never changes the phone, and saves the same data as any other scan, so Disk
  Analyzer, Large Files, Empty Folders and Insights all work.
- Windows' driver asks a phone about files one at a time. Where the phone supports it, Sift
  asks for whole folders instead (MTP GetObjectPropList, `src-tauri/src/phone/mtp.rs`): on
  a OnePlus 13R, 62,000 files took about 4 minutes instead of 8. Windows allows that request
  only on a connection that could also make changes, so `phone.rs` itself refuses to delete
  unless the connection was opened for a confirmed deletion. Other devices, and folders that
  refuse the request, are read the slower way.
- If the phone is unplugged or locked halfway, the scan fails and the last good
  one is kept.
- **A phone has no Recycle Bin.** Deleting is always permanent, and always needs the "I've
  checked" tick. The same checks run first: anything that changed since the scan is skipped.
- The `Android` folder and its `data`, `obb` and `media` folders are Protected. Items the
  phone doesn't allow to be deleted, and items that share a name in one folder, are left
  alone.
- An item only counts as deleted if the phone still answers and no longer has it, so
  unplugging it halfway isn't mistaken for a deletion.
- iPhones show Windows only their photos and videos, and may refuse deletion.
- Not available for phones: Show in File Explorer, Properties, comparing duplicates.

## Junk cleaning

Junk Cleaner > Clean lists every location it will empty, with its rating, before anything
is deleted. `src-tauri/src/clean.rs` takes category ids only and works out the locations
again from the same list the measurement uses:

- **Protected** locations are never cleaned. **Review first** locations (Windows Update
  downloads, Windows logs, developer package caches, the Recycle Bin) are cleaned only if
  you tick "Also clean" in the dialog.
- Only what is inside a location is deleted, never the folder itself. A location whose path
  looks wrong (a drive root, a profile or Windows folder, or a `TEMP` variable that doesn't
  point at a temp folder) is left alone.
- Links and junctions are left alone and never followed. Files in use are skipped.
  Temporary files created or changed in the last 24 hours are kept, because running apps
  may still need them.
- Junk is deleted permanently, not moved to the Recycle Bin, where it would still take the
  same space. The Recycle Bin itself is emptied through Windows (`SHEmptyRecycleBin`).
- Every location's outcome goes into File > Removal history. Saved scans are not updated;
  rescan to see the freed space in Disk Analyzer.

## Startup apps

Enable and Disable on the Startup tab change the same `StartupApproved` value Task Manager
writes (`02` enabled; `03` plus the time when disabled). The Run key, shortcut and program
are never touched, so every change can be undone here or in Task Manager. Protected apps
(Windows components, security software) are never disabled; Review first apps (hardware
utilities, apps whose program is missing) need a confirmation. Apps that start for all
users are registered under HKLM, which only an administrator can change.
RunOnce entries have no enabled state and can't be changed.

### Scheduled tasks

Startup > Scheduled tasks lists Task Scheduler's tasks, hidden ones included, through its COM
API (`src-tauri/src/tasks.rs`): when each runs, its last and next run, the program it
starts, the account it runs as and its folder. Windows' own tasks (`\Microsoft\Windows\`)
are hidden unless "Show Windows tasks" is ticked.

Enable and Disable change only the task's Enabled flag, as Task Scheduler does; the task,
its triggers and its program are untouched. (Deleting a task an uninstalled app left behind
is part of Leftovers, below.) Protected tasks (Windows' own, security
software) are never disabled; Review first tasks (updaters, hardware makers' tasks, tasks
whose program is missing) need a confirmation. Tasks that run as another account or with
administrator rights can only be changed by an administrator.

### Services

Startup > Services lists Windows services, not drivers, from the Service Control Manager
(`src-tauri/src/services.rs`): how each starts, whether it's running, its program and the
account it runs as. Services whose program is in the Windows folder are Windows' own; they
are hidden unless "Show Windows services" is ticked.

On this tab, the one change offered is how a service starts: **Automatic** (with Windows) or
**Manual** (when an app or Windows needs it), as the Services console does. (Deleting a
stopped service an uninstalled app left behind is part of Leftovers, below.) Sift never sets a service
to Disabled, never starts or stops one, and never changes Windows' own services or
security software (Protected). Every other service is Review first, because some apps
expect their service to be running already, so taking one off Automatic needs a
confirmation. Changing how a service starts always needs administrator rights.

## Tweaks

The Tweaks tab turns Windows settings on and off: 35 of them, in seven groups (File
Explorer, Taskbar and Start, Appearance, Keyboard and mouse, Privacy, Performance, System).
Each tweak is a list of registry values (`src-tauri/src/tweaks/catalog.rs`); the tab reads
them and shows each tweak as **On**, **Off** or **Partly on** (some of its values set, not
all). The details pane lists every value with what it is now, what turning on writes and
what turning off writes, and says when the change takes effect: right away, when File
Explorer restarts, after signing out, or after a restart.

- A tweak's switch only marks a change. Nothing changes until **Apply**, which lists
  the changes, can make a restore point first (ticked by default), and records everything in
  one entry in File > Change history, so **Undo** puts back exactly what was there before.
- Turning a tweak off puts back Windows' default: the value Windows ships with, or no value
  at all where Windows has none. Values already as wanted are left alone.
- Generally safe tweaks are settings for your account, or settings for the whole PC with no
  known downside. Review first tweaks are policies (Settings then says some settings are
  managed by your organization) or turn off something people may rely on (location, fast
  startup); turning one on needs a confirmation in the Apply dialog.
- Tweaks for one Windows version are dimmed elsewhere, with the reason ("Only on Windows 11.",
  "Needs a newer Windows 11 (build … or later).").
- Settings for one account are written to the account Sift runs as. If an administrator's
  password was typed into the UAC prompt, that is another account, so Sift doesn't offer
  these tweaks and says why, rather than change the wrong account's settings.
- Only registry settings: tweaks never disable Windows' services or scheduled tasks
  (Protected), or install or remove anything.
- After applying, Sift tells running apps that settings changed (`WM_SETTINGCHANGE`), as the
  Settings app does, so some changes show without signing out.

To see what every tweak reads on this PC, without changing anything:

```
cargo test tweaks::tests::this_pc -- --ignored --nocapture
```

## System

The System tab has seven sub tabs:

- **Power plans** (`src-tauri/src/power.rs`): the plans on this PC and the one in use, with
  **Use this plan** to switch. High performance, Ultimate Performance and Power saver are
  shown as "Not added" when the PC doesn't list them; **Add this plan** copies Windows' own
  definition. Undo of a switch goes back to the plan used before. Undo of an addition deletes
  the copy (Sift never deletes any other plan), unless it's in use. On PCs with Modern Standby
  Windows hides such copies, so there Sift copies Balanced and writes the plan's settings into it.
- **Power modes** (`src-tauri/src/power.rs`): on PCs with Modern Standby, Windows' Best power
  efficiency, Balanced and Best performance, set for plugged in, battery or both, with Undo.
- **DNS servers** (`src-tauri/src/dns.rs`): for each Ethernet and Wi-Fi adapter, the servers in
  use and whether they come from the network or are set on the adapter. **Change DNS** picks
  a public service (Cloudflare, Google, Quad9, OpenDNS, AdGuard), your own addresses, or the
  network's servers again, for IPv4 and IPv6 together: if one can't be set, the other is put
  back. Needs Windows 10 version 2004 or later. Sift only stores the setting; it never
  contacts a DNS server itself.
- **Update timing** (`src-tauri/src/updates.rs`): Windows' default, or **Delay updates**, which
  waits 365 days for new versions of Windows and 4 days for monthly updates. Monthly updates
  include security fixes, so those wait 4 days too, and turning it on needs a confirmation.
  It sets four of Microsoft's documented policies under
  `HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate`, with Undo. Windows Home doesn't
  support them, so Sift says so there. Other update policies (an organization's, or another
  program's) are shown and left alone. Sift has no way to turn updates off.
- **Windows features** (`src-tauri/src/features.rs`): 15 optional parts of Windows people look
  for (Windows Sandbox, WSL, Hyper-V, .NET Framework 3.5, SMB 1.0 and others), those this
  edition has, with whether each is on (read through WMI). Turning one on or off runs
  Windows' `Dism.exe`; Windows may download the feature from Windows Update and may need a
  restart to finish. Changes other programs would notice need a confirmation first. These
  aren't in the change history: turn the feature back here instead.
- **Repairs** (`src-tauri/src/repair.rs`): check or repair system files (`sfc`), check or repair
  the Windows image (DISM), clear the DNS cache, and reset network settings (`netsh`). The
  checks change nothing. Repairs that do need a confirmation and can't be undone. Results are
  shown in the tool's own words. There's no Windows Update reset, because that means stopping
  Windows' services.
- Features and repairs run one at a time (`src-tauri/src/jobs.rs`), from fixed lists: the UI
  sends an id, never a command. They go on when another tab is shown, and scans still work.
- **Windows tools** (`src-tauri/src/panels.rs`): Control Panel pages and tools such as Device
  Manager, opened from a fixed list. Tools this edition of Windows doesn't have aren't shown.

To see the network adapters Sift reads on this PC, without changing anything:

```
cargo test dns::tests::this_pc -- --ignored --nocapture
```

## PC Setup

One list of what a PC needs, with the sensible items ticked. **Check this PC** looks for
what's available and changes nothing; **Set up this PC** shows the ticked items once more,
offers a restore point, then does them one after another and shows how each went. One
failing doesn't stop the rest, and **Stop** ends the run after the current item (a Windows
Update download stops right away). The other sub tabs do the same for one part.

- **Drivers** (`wu.rs`, `drivers.rs`): updates from Windows Update, next to the version and
  date of the driver the device uses now. Also lists devices without a working driver and
  the drivers installed, and copies them to a folder in Documents (`pnputil`).
- **Windows updates** (`wu.rs`): security and other updates, optional ones and new versions
  of Windows.
- **Apps** (`winget.rs`): a fixed list of common apps, and updates to apps already on the PC.
- **Bloatware** (`bloat.rs`): Microsoft Store apps from a fixed list that came with Windows
  or the PC. Removed for the current account, with their data.
- **Optimize**: tweaks rated Generally safe (Undo is in Change history) and junk rated
  Generally safe, without the Recycle Bin. Review first tweaks stay in the Tweaks tab.

Never ticked for you: firmware such as the BIOS, a driver older than the one in use,
optional updates, a new version of Windows, and updates to apps you have. Firmware, older
drivers and new Windows versions also need a separate confirmation.

**Check daily** (or Tools > Options) looks for drivers and Windows updates when Sift opens,
at most once a day, and tells you. Nothing is installed without you.

The UI sends ids, never commands or addresses (`cmd_setup.rs`), one item at a time; the list
and its order are in `src/lib/setup.ts`. To see what this PC is offered, changing nothing:

```
cargo test wu::tests::this_pc -- --ignored --nocapture
cargo test winget::tests::this_pc -- --ignored --nocapture
```

## Change history and restore points

Every change Sift makes to a Windows setting (a startup app, a scheduled task, a service, a
tweak, a power plan, DNS servers, update delays, registry entries, services and tasks an uninstalled app left behind) is recorded with what it replaced (`src-tauri/src/changes.rs`), so it can be undone:

- **Undo** appears in the message after each change, and **File > Change history** lists
  every change, newest first, each with Undo.
- Undo puts back exactly what was there before: registry values with their original type
  and bytes (or removes a value that didn't exist), a task's Enabled flag, a service's start
  type including "Automatic (delayed)" and Disabled. The safety rules are for making changes;
  undo only restores, so it isn't blocked by them.
- Before undoing, Sift checks that each setting is still as it left it. If something else has
  changed it since, nothing is changed until you choose **Undo anyway**.
- The history is kept in Sift's database, separately from scans: clearing scan history
  doesn't remove it. Older versions of Sift open the same database and ignore it.
- Whole registry keys can be saved, deleted and put back with all their values and subkeys
  (`winreg.rs`). Leftover cleanup after uninstalling uses this: a key is only deleted once
  all of it has been read.

**Tools > Create a restore point** asks Windows' System Restore for a restore point
(`src-tauri/src/restore.rs`). It needs administrator rights and System Protection turned
on for the system drive; if it's off, Sift says so and opens System Protection, where it
can be turned on. Windows makes at most one restore point a day: if one was made in the
last 24 hours, Windows keeps that one instead.

## Uninstalling apps

Uninstall on the Installed Apps tab (or Del) starts the app's own uninstaller, or for a
Microsoft Store or other packaged app asks Windows' package manager to remove it, as Settings >
Apps does; uninstalling never deletes an app's files or registry entries itself
(`src-tauri/src/uninstall.rs`). What the uninstaller leaves behind is a separate, reviewed
step: Leftovers, below.

- The UI sends the app's id; the app is read again from the registry before anything runs.
- **Protected** apps (system components, apps Windows marks non-removable, Edge and
  WebView2) are never uninstalled. **Review first** apps (shared runtimes, drivers,
  security software) need a confirmation. Sift doesn't uninstall itself while it runs.
- Windows Installer apps run `msiexec /x {product code}`. Others run their registered
  uninstall command; a bare program name in it (`MsiExec.exe`, `winget`) is looked up only
  in System32 and the app alias folder, never elsewhere on the search path. The quiet
  uninstall command is never used, so the uninstaller shows its steps and can be cancelled.
- Packaged apps (`src-tauri/src/packages.rs`) are removed for the current user only, with
  their data for that user, as Settings does; no administrator permission is needed. Packages
  that are part of Windows, frameworks other apps run on, the Microsoft Store, App Installer
  (winget) and Windows Security are Protected, as are packages that only give a desktop app
  its newer Windows features (Notepad++ or WinRAR's File Explorer menu, say): uninstall that
  desktop app instead. Runtimes, codecs, language packs, hardware utilities and anything not
  signed by the Store are Review first. If Windows refuses, its reason is shown and kept in
  File > Removal history.
- Windows asks for administrator permission when the uninstaller needs it.
- Sift then checks every 2 seconds, for up to an hour, whether the app's registry entry is
  gone (many uninstallers hand over to a copy of themselves and exit at once, so the first
  process ending proves nothing). The outcome goes into File > Removal history.

### Leftovers

Uninstallers often leave folders, shortcuts, registry entries, services and scheduled tasks
behind. When an app's uninstaller finishes, the message offers **Look for leftovers**;
**Leftovers…** on the Installed Apps toolbar lists the last 50 apps uninstalled with Sift,
plus apps whose install Sift recorded that were uninstalled some other way
(`src-tauri/src/leftovers.rs`). Sift keeps the app's name, publisher, folder and commands
when it uninstalls it, because after that Windows no longer has them.

What Sift looks for, and how it rates it:

- **Generally safe:** the app's own folder as Windows recorded it (its install folder, or the
  folder its uninstaller or icon was in); shortcuts that open a program in that folder; a
  Start menu folder holding only such shortcuts; `Software\<publisher>\<app>` registry keys;
  sign-in (Run) entries, App Paths entries, file types, link protocols and COM classes that
  start the app's program; for file types, only when they're named after the app or its program;
  scheduled tasks and stopped services that run a program from the app's folder.
- **Review first:** a folder in Program Files, AppData or ProgramData named after the app
  (settings and saved data go with it), `Software\<app>` keys, file types that start the app
  but aren't named after it, and shortcuts, tasks and services named after the app whose
  program is gone.
- Never offered: anything under Windows, Windows' own folders in AppData and ProgramData,
  shared folders (Common Files, Package Cache, Installer, WindowsApps…), folders another
  installed app was installed in or is named after, Protected locations, symbolic links and
  junctions, Windows' own file types and protocols (`http`, `xmlfile`, `ms-*`…), and any
  registry key outside the shapes above. Services that are running, run as a user account
  (whose password Sift couldn't put back) or are drivers are never offered, nor tasks that
  keep a saved password. Names too general to mean one app ("Update",
  "Tools", "CLI") are not used, and an app named after its publisher ("Microsoft") never
  matches the publisher's other folders.

Nothing is preselected that is rated Review first, and removing those needs a confirmation.
Folders and shortcuts go to the Recycle Bin. Registry keys and values are saved first and
recorded in File > Change history, so **Undo** puts them back. So are services (their
settings and whole registry key; Undo creates the service again, stopped) and scheduled tasks
(Task Scheduler's XML; Undo registers the task again). Services and tasks are removed before
folders, so nothing still points at a folder being removed. A publisher folder or key
left empty is removed too. Before removing, every item is checked again: it must still be
there, still match the rules, and the app must not have been installed again. Sift can
create a restore point first.

An app whose uninstaller is missing (its uninstall command points to a file that is gone)
shows **Remove what's left…** in place of Uninstall. That runs the same search, and also
offers the app's entry in the Uninstall registry key, so it leaves the list of installed
apps.

### Track an install

**Track an install…** on the Installed Apps toolbar records what an installer adds, so
uninstalling the app later leaves nothing behind (`src-tauri/src/leftovers/tracking.rs`).
Sift notes what's on the PC (reading only, in memory, about half a second), you install the
app, then click **Done installing** and Sift compares:

- What it notes: folders two levels deep in Program Files, ProgramData and AppData; Start
  menu folders and shortcuts, desktop shortcuts; `Software\<X>` and `Software\<X>\<Y>` keys,
  file types, COM classes, App Paths and Run values in both hives and views; services;
  scheduled tasks; installed apps. Windows' own and shared places, temporary folders and
  caches are left out.
- What's new is kept, outermost only (a new folder, not every folder inside it), with the
  apps that appeared. If no app appeared (an update, a portable app, a Store app), nothing
  is recorded. The app's details show "Install recorded".
- When that app is uninstalled, in Sift or elsewhere, the leftover search also offers what
  the install added and is still there, under the same rules as everything else: Generally
  safe if it's named after the app or belongs to its folders, otherwise Review first, since
  something else may have added it while the install ran.

Other installs and updates during tracking are recorded too, so install one app at a time.

Opt-in, read-only check that searches for every installed app's leftovers as if it had
just been uninstalled (nothing is removed; set `SIFT_DRY_RUN` to a name to look at one app):

```sh
cd src-tauri
cargo test leftovers::tests::dry_run -- --ignored --nocapture
# two snapshots a few seconds apart, with nothing installed: what changes by itself
cargo test tracking::tests::snapshot_noise -- --ignored --nocapture
```

### Microsoft Store apps

Store and other packaged (MSIX/AppX) apps come from Windows' package manager
(`PackageManager`), for the current user, the same source Settings > Apps uses; they have no
Uninstall registry entry. Packages that are part of Windows, frameworks and packages that
belong to a desktop app are hidden unless "Show system components and updates" is ticked.
A package's size is its files (cached for the session: a package's files never change
without a new version) plus the current user's data in `%LOCALAPPDATA%\Packages`, measured
when the list is read. Its icon is the logo the package declares.

Opt-in check that plans (never runs) an uninstall for every app on the PC:

```sh
cd src-tauri
cargo test real_apps_plan -- --ignored --nocapture
```

## Treemap colours

Every file type has its own traditional colour: programs red, video purple, pictures orange,
documents blue, code green, archives yellow, audio pink, data cyan, system files brown,
other grey (`--cat-*` in `src/index.css`, light and dark). Any two types can touch in a
treemap; every pair is at least 16.5 OKLab ΔE apart in normal vision, but nine hues cannot
all stay apart for colour-blind readers, so colour is never the only cue: tiles are labelled
with name, size, share and type, the tooltip lists a folder's bytes by type, and the legend
under the map isolates one type on click.

Folder tiles take the colour of their largest type, with a strip along the bottom edge
showing the full mix; the per-type bytes are tallied during the scan (schema v3). Scans
made before v3 show folders as "other" until rescanned. When a type is highlighted, each
folder fills from the bottom by its share of that type. The "Space by file type" insight
uses the same colours.

## Development

Prerequisites: Rust (MSVC toolchain), Node 20+, pnpm, VS 2022 Build Tools, WebView2.

```sh
pnpm install
pnpm tauri dev          # run the app
pnpm tauri build        # build the NSIS installer
cd src-tauri && cargo test
```

Release builds ask for administrator rights when they start (`src-tauri/build.rs` adds
`src-tauri/windows/app.manifest` only to release builds). `pnpm tauri dev` builds don't,
because Windows won't let the dev command start an app that requires them; run from a
normal terminal, a dev build says when Windows refuses something for lack of them.

> On machines low on memory, build with `CARGO_BUILD_JOBS=1` or `2`. Errors such as
> `memory allocation ... failed` or `invalid metadata files` mean the build ran out of memory.

The app icon and logo are drawn by `scripts/icons.py` (needs Python with Pillow and fontTools,
and Chrome or Edge). `python scripts/icons.py` rewrites `src-tauri/icons/` (including the
installer's header and sidebar bitmaps), the logo PNGs in `public/` and the files in
`docs/brand/`. GitHub has no API for the repository's social preview: upload
`docs/brand/social-preview.png` under Settings > General > Social preview.

Opt-in real-world scan check (read-only):

```sh
cd src-tauri
SIFT_SCAN_PATH='D:\some\folder' cargo test --release real_directory -- --ignored --nocapture
```

## Releasing

Releases are built by GitHub Actions (`.github/workflows/release.yml`) on Windows:

1. Set the same version in `package.json`, `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json`, and commit.
2. Tag and push: `git tag v0.1.0 && git push origin v0.1.0`.
3. The workflow checks the tag matches all three versions, runs the Rust tests, builds the
   NSIS installer and attaches it to a **draft** release with generated notes. 0.x and
   `-beta`-style tags are marked as pre-releases.
4. Review the draft on GitHub and publish it.

To rebuild an existing tag, run the workflow by hand (Actions > Release > Run workflow).
The installer is not code-signed yet, so SmartScreen warns on first run.

## Updates (signed-in VORP users, VORP builds only)

Release builds have no updater yet (see VORP account above): people download new versions
from the Releases page. In a VORP build, updates are for signed-in VORP users: Sift asks
`projectvorp.com/api/sift/update/...` with the user's VORP token (Help > Check for updates,
and quietly after sign-in). Signed-out copies keep working, they just don't update. Every
package is checked against the public key in `src-tauri/tauri.vorp.conf.json` before it is
installed.

To release version X.Y.Z through VORP:

1. Bump `version` in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`.
2. Build with the VORP config and the signing key (kept off the repo, e.g.
   `~/.tauri/sift-updater.key`; back it up, a lost key means installed copies can never
   update again):
   `TAURI_SIGNING_PRIVATE_KEY=~/.tauri/sift-updater.key TAURI_SIGNING_PRIVATE_KEY_PASSWORD= pnpm tauri build --config src-tauri/tauri.vorp.conf.json`
3. Upload `Sift_X.Y.Z_x64-setup.exe` to a release tagged `sift-vX.Y.Z` in
   Project-VORP/vorp-releases, published with `--latest=false` so it never becomes VORP's
   latest release.
4. Update `sift-latest.json` on that repo's `main` branch:
   `{ "version": "X.Y.Z", "notes": "...", "pub_date": "...", "platforms": { "windows-x86_64": { "url": "<exe download url>", "signature": "<contents of the .exe.sig file>" } } }`

## Website

`site/` is the product page: plain HTML, CSS and JavaScript with no build step. Preview it
with `python -m http.server -d site` and open http://localhost:8000.

- The example window in the hero copies the Disk Analyzer: `site/main.js` lays out and draws
  the treemap the way `src/win/Treemap.tsx` does (same tiles, colours, labels, tooltip and
  legend highlight), from an invented scan of a user folder. Keep the two in step.
- The Download buttons point at the newest published installer, found through the GitHub
  API; until there is one, or if the API can't be reached, they open the Releases page.
- `site/assets/` holds copies of the icon and social preview, written by `scripts/icons.py`.
- Nothing publishes the site automatically: upload the contents of `site/` to any static
  host. Once it has an address, add a canonical link and `og:url` / `og:image` tags to
  `site/index.html` (the image is `assets/social-preview.png`, 1280 x 640) so shared links
  show the preview, and set `twitter:card` back to `summary_large_image`.

## Architecture

```
src-tauri/src/
  scan/          parallel, cancellable walker; folder totals (size, counts, bytes per type),
                 hard-linked files counted once
  db.rs          SQLite schema (versioned), streaming writer, tree/children/search queries
  tools.rs       large files, duplicate candidates, empty folders, insights, path lookup
  dupes.rs       byte-for-byte duplicate verification (skips online-only and changed files)
  junk.rs        read-only measurement of known junk locations
  clean.rs       junk cleaning: re-derived locations, recent/in-use/link skips, Recycle Bin
  apps.rs        installed apps from the Uninstall registry keys, plus packages
  app_icons.rs   icons for apps that register none: Windows Installer, Start menu
  packages.rs    Microsoft Store and other packaged apps (package manager), package removal
  startup.rs     startup entries, .lnk parsing, version resources, enable/disable
  tasks.rs       scheduled tasks through Task Scheduler's COM API, enable/disable
  services.rs    services from the Service Control Manager, Automatic/Manual start
  tweaks.rs      tweaks: reading on/off state, availability, applying with change history
  tweaks/catalog.rs   the tweaks: each one's registry values, safety and when it applies
  power.rs       power plans: list, switch, add the ones Windows ships
  dns.rs         DNS servers per network adapter
  updates.rs     when Windows installs updates: delay policies, with undo
  features.rs    optional Windows features: state from WMI, on/off through DISM
  repair.rs      Windows' own checks and repairs, from a fixed list
  wu.rs          Windows Update: finds and installs drivers and updates
  drivers.rs     installed drivers, devices without one, driver backup
  winget.rs      installs and updates apps through winget, from a fixed list
  bloat.rs       preinstalled Store apps that can go, from a fixed list
  wmi.rs         WMI queries
  jobs.rs        runs a Windows command-line tool: progress, output, exit code
  panels.rs      Windows' own settings windows and tools, opened by id
  changes.rs     change history: what each change replaced, undo with a changed-since check
  restore.rs     Windows restore points (System Restore), System Protection settings
  closing.rs     lets the installer ask Sift to close
  uninstall.rs   starts an app's own uninstaller and watches for the app to disappear
  leftovers.rs   what uninstalled apps left behind: search, ratings, removal with undo
  leftovers/tracking.rs   install tracking: snapshots before and after an install, records
  safety.rs      rule-based safety guidance
  vorp.rs        VORP account sign-in, DPAPI-sealed session, usage summary (`vorp` feature)
  removal.rs     safe removal: re-checks, Recycle Bin or permanent, in-place scan update, log
  launch.rs      command line: --scan from File Explorer
  tray.rs        notification-area icon, its menu and quick panel, close to the tray
  shell.rs       shell icons/type names (COM worker thread), Explorer, Properties
  winreg.rs      registry: reads, exact value writes and deletes, whole-key save/restore
  update.rs      signed-in-only update check and install (`vorp` feature)
  cmd_*.rs, commands.rs   typed Tauri commands (no shell access for the UI)
src/
  win/           Win32-style controls: menus, list view, treemap, dialogs, splitters
  tabs/          one file per tab, plus shared panes and menus
  lib/           typed API, store, settings, formatting, icon cache
  tray/          the tray's quick panel (a second window) and the main window's side
```

## Known limitations

- Drivers come from Windows Update only. Graphics drivers often appear there later than on
  NVIDIA's, AMD's or Intel's own sites.
- PC Setup's Apps need winget (App Installer), which Windows 11 and current Windows 10 have.
- Files with several names (hard links, common in `C:\Windows\WinSxS`) are counted once on
  local NTFS drives (`src-tauri/src/scan/links.rs`). On other drives, network ones included,
  every name counts; the Duplicates tab still detects hard links when it compares contents.
  Names outside the scanned folder aren't known, so deleting a file that has one can free
  less than Sift says. Scans made by 0.2.0 or earlier count every name until you rescan.
- A few system folders deny even administrators (System Volume Information, for example);
  scans count them as unreadable.
- Sift runs as administrator and its installer doesn't, so the installer can't close Sift
  itself. It asks you, then signals Sift, which exits unless it is changing something
  (`src-tauri/src/closing.rs`, `src-tauri/windows/hooks.nsh`). Sift 0.2.0 and earlier can't
  hear the signal: when updating from those, the installer asks you to exit Sift and retry.
- Microsoft Store apps are listed for the Windows account Sift runs as; packages installed
  just for other accounts aren't shown.
- "Scan with Sift" is in the classic menu, so Windows 11 shows it under "Show more
  options". Like any start of Sift, it asks for administrator permission; if Sift is
  already open, the open window scans the folder.
- Scans made before schema v3 show folder tiles as grey "other" until the drive is rescanned.
- Directory enumeration is used rather than raw MFT reading, so very large NTFS volumes
  scan slower than MFT-based tools.
