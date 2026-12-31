// Development only: lets the UI run in a normal browser (pnpm dev, no Tauri) with sample
// data, so the look can be worked on and shown on localhost. Loaded from main.tsx only
// when import.meta.env.DEV and there is no Tauri runtime. Never part of a build.

import type { Category, Entry, InstalledApp, JunkReport, ScheduledTask, ServiceItem, StartupItem, TreeNode } from "../lib/types";

const GB = 1024 ** 3;
const MB = 1024 ** 2;
const now = Date.now();
const day = 86_400_000;

let nextId = 1;
const entries = new Map<number, Entry & { children: number[] }>();
const BYTES_ORDER: Category[] = ["video", "audio", "image", "document", "archive", "executable", "code", "data", "system"];

function file(name: string, size: number, category: Category, ext: string | null): number {
  const id = nextId++;
  entries.set(id, {
    id, parentId: null, name, kind: "file", extension: ext, category, size, fileCount: 0, dirCount: 0, childCount: 0,
    modifiedMs: now - Math.floor(Math.random() * 400) * day, createdMs: now - 500 * day, attributes: 0, hidden: false,
    system: false, readOnly: false, scanState: "scanned", access: "ok", categoryBytes: [], linkedBytes: 0, linkGroup: null, safety: null, children: [],
  });
  return id;
}

function dir(name: string, kids: number[]): number {
  const id = nextId++;
  const cb = BYTES_ORDER.map(() => 0);
  let size = 0, linked = 0, files = 0, dirs = 0;
  for (const k of kids) {
    const e = entries.get(k)!;
    e.parentId = id;
    size += e.size;
    linked += e.linkedBytes;
    if (e.kind === "file") {
      files++;
      const i = BYTES_ORDER.indexOf(e.category);
      if (i >= 0) cb[i] += e.size;
    } else {
      files += e.fileCount;
      dirs += e.dirCount + 1;
      e.categoryBytes.forEach((b, i) => (cb[i] += b));
    }
  }
  entries.set(id, {
    id, parentId: null, name, kind: "directory", extension: null, category: "folder", size, fileCount: files, dirCount: dirs,
    childCount: kids.length, modifiedMs: now - 3 * day, createdMs: now - 600 * day, attributes: 16, hidden: false, system: false,
    readOnly: false, scanState: "scanned", access: "ok", categoryBytes: cb, linkedBytes: linked, linkGroup: null, safety: null, children: kids,
  });
  return id;
}

const many = (prefix: string, n: number, size: number, cat: Category, ext: string) =>
  Array.from({ length: n }, (_, i) => file(`${prefix}${i + 1}.${ext}`, Math.round(size * (0.4 + Math.random())), cat, ext));

// Hard links: these System32 files also have a name in WinSxS, which counts as 0.
const sys = many("sys-", 50, 30 * MB, "system", "dll");
const linkNames = sys.slice(0, 12).map((id) => {
  const e = entries.get(id)!;
  const link = file(e.name, 0, "system", "dll");
  Object.assign(entries.get(link)!, { linkedBytes: e.size, linkGroup: id });
  e.linkGroup = id;
  return link;
});

const root = dir("C:\\", [
  dir("Users", [
    dir("Aditya", [
      dir("Videos", [...many("trip-", 6, 2.1 * GB, "video", "mp4"), file("birthday.mov", 4.8 * GB, "video", "mov")]),
      dir("Pictures", [dir("Camera Roll", many("IMG_", 40, 6 * MB, "image", "jpg")), ...many("screenshot-", 25, 1.5 * MB, "image", "png")]),
      dir("Documents", [...many("report-", 14, 2 * MB, "document", "pdf"), ...many("notes-", 10, 120_000, "document", "docx")]),
      dir("Downloads", [file("game-setup.exe", 3.2 * GB, "executable", "exe"), file("photos-2025.zip", 5.6 * GB, "archive", "zip"), ...many("song-", 30, 8 * MB, "audio", "mp3")]),
      dir("Projects", [dir("vorp", [...many("module-", 40, 40_000, "code", "ts"), dir("node_modules", many("pkg-", 60, 4 * MB, "code", "js"))])]),
    ]),
  ]),
  dir("Program Files", [dir("Steam", many("game-data-", 8, 3.5 * GB, "data", "pak")), dir("Adobe", many("lib-", 20, 90 * MB, "executable", "dll"))]),
  dir("Windows", [dir("System32", sys), dir("WinSxS", [...many("pkg-", 40, 60 * MB, "system", "dll"), dir("backup", linkNames)])]),
  file("pagefile.sys", 12 * GB, "system", "sys"),
  file("hiberfil.sys", 6.4 * GB, "system", "sys"),
]);

const plain = (id: number): Entry => {
  const { children: _c, ...e } = entries.get(id)!;
  return e;
};
const pathOf = (id: number): string => {
  const e = entries.get(id)!;
  if (e.parentId == null) return e.name;
  const p = pathOf(e.parentId);
  return p.endsWith("\\") ? p + e.name : `${p}\\${e.name}`;
};
const tree = (id: number, depth: number, limit: number): TreeNode => {
  const e = entries.get(id)!;
  const kids = [...e.children].sort((a, b) => entries.get(b)!.size - entries.get(a)!.size);
  const shown = depth > 0 ? kids.slice(0, limit) : [];
  const rest = kids.slice(shown.length);
  return {
    entry: plain(id),
    children: shown.map((k) => tree(k, depth - 1, limit)),
    others: rest.length ? { count: rest.length, size: rest.reduce((a, k) => a + entries.get(k)!.size, 0) } : null,
  };
};
const rootEntry = entries.get(root)!;
const scan = {
  id: 1, rootPath: "C:\\", rootEntryId: root, status: "completed", startedAtMs: now - 2 * 3_600_000, finishedAtMs: now - 2 * 3_600_000 + 9_000,
  fileCount: rootEntry.fileCount, dirCount: rootEntry.dirCount, totalSize: rootEntry.size, errorCount: 0, elevated: true, message: null,
};

const safe = (reason: string) => ({ level: "safe" as const, reason });
const review = (reason: string) => ({ level: "review" as const, reason });
const loc = (label: string, path: string, files: number, bytes: number, level: "safe" | "review" = "safe") => ({
  label, path, files, bytes, status: "ok" as const, level, reason: level === "safe" ? "Rebuilt automatically when needed." : "Check nothing here is still needed.",
});
const junk: JunkReport = {
  measuredAtMs: now - 60_000,
  elapsedMs: 1400,
  categories: [
    { id: "temp", name: "Temporary files", description: "Files apps create for short-term use and normally leave behind.", unit: "files", files: 4210, bytes: 3.4 * GB, level: "safe", locations: [loc("Your temporary files", "C:\\Users\\Aditya\\AppData\\Local\\Temp", 4100, 3.1 * GB), loc("Windows temporary files", "C:\\Windows\\Temp", 110, 0.3 * GB)] },
    { id: "browserCache", name: "Browser cache", description: "Copies of web pages and scripts kept by your browsers.", unit: "files", files: 18800, bytes: 2.2 * GB, level: "safe", locations: [loc("Google Chrome (Default): Cache", "C:\\…\\Chrome\\User Data\\Default\\Cache", 12000, 1.5 * GB), loc("Microsoft Edge (Default): Cache", "C:\\…\\Edge\\User Data\\Default\\Cache", 6800, 0.7 * GB)] },
    { id: "windowsCache", name: "Windows cache", description: "Windows Update downloads and the Delivery Optimization cache.", unit: "files", files: 320, bytes: 1.9 * GB, level: "safe", locations: [loc("Windows Update downloads", "C:\\Windows\\SoftwareDistribution\\Download", 320, 1.9 * GB)] },
    { id: "recycleBin", name: "Recycle Bin", description: "Items you deleted that can still be restored.", unit: "items", files: 58, bytes: 860 * MB, level: "review", locations: [loc("Recycle Bin (all drives)", "", 58, 860 * MB, "review")] },
    { id: "thumbnails", name: "Thumbnail cache", description: "Preview images File Explorer keeps.", unit: "files", files: 12, bytes: 240 * MB, level: "safe", locations: [loc("Explorer thumbnail and icon cache", "C:\\…\\Explorer", 12, 240 * MB)] },
    { id: "logs", name: "Log files and crash reports", description: "Logs, error reports and memory dumps.", unit: "files", files: 900, bytes: 410 * MB, level: "safe", locations: [loc("App crash dumps", "C:\\…\\CrashDumps", 40, 300 * MB), loc("Windows logs", "C:\\Windows\\Logs", 860, 110 * MB)] },
  ],
};

const app = (name: string, publisher: string, size: number, level: "safe" | "review" = "safe"): InstalledApp => ({
  id: name, name, publisher, version: "1.0", installedMs: now - Math.floor(Math.random() * 300) * day, installedFromKeyTime: false,
  estimatedSize: size, measuredSize: null, measuredEntryId: null, measuredScanId: null, installLocation: `C:\\Program Files\\${name}`,
  uninstallCommand: `"C:\\Program Files\\${name}\\uninstall.exe"`, uninstallerMissing: false, modifyAvailable: false, windowsInstaller: false, scope: "allUsers",
  architecture: "64-bit", registryKey: "", displayIcon: null, foundIcon: null, helpLink: null, aboutUrl: null, comments: null, hiddenReason: null,
  safety: level === "safe" ? safe("A standard app with its own uninstaller.") : review("Shared runtime. Other programs may need it."),
  source: "desktop", packageFullName: null, packageFamilyName: null, dataLocation: null, dataSize: null,
});
const storeApp = (name: string, publisher: string, files: number, data: number): InstalledApp => {
  const full = `Contoso.${name.replace(/\W/g, "")}_1.0.0.0_x64__8wekyb3d8bbwe`;
  return {
    ...app(name, publisher, 0),
    id: `MSIX|${full}`, estimatedSize: null, measuredSize: files, installLocation: `C:\\Program Files\\WindowsApps\\${full}`,
    uninstallCommand: null, scope: "currentUser", architecture: "x64", registryKey: null, source: "store",
    packageFullName: full, packageFamilyName: full.replace("_1.0.0.0_x64_", ""), dataLocation: `C:\\Users\\Aditya\\AppData\\Local\\Packages\\${name}`, dataSize: data,
    safety: safe("A Microsoft Store app. Uninstalling it removes it and its data for your account; you can get it again from the Store."),
  };
};
const apps = [{ ...app("Old Game Launcher", "Gamey Ltd", 210 * MB), uninstallerMissing: true }, app("Steam", "Valve", 28 * GB), app("Adobe Photoshop", "Adobe", 4.1 * GB), app("Spotify", "Spotify AB", 480 * MB), app("Discord", "Discord Inc.", 390 * MB), app("Visual Studio Code", "Microsoft", 380 * MB), app("Microsoft Visual C++ 2022 Redistributable", "Microsoft", 25 * MB, "review"), app("VORP", "VORP", 120 * MB), app("Zoom", "Zoom Video", 290 * MB), storeApp("WhatsApp", "WhatsApp Inc.", 310 * MB, 1.2 * GB), storeApp("Windows Calculator", "Microsoft Corporation", 28 * MB, 2 * MB)];

const start = (name: string, publisher: string, enabled: boolean, level: "safe" | "review" | "protected" = "safe"): StartupItem => ({
  id: name, name, entryName: name, command: `"C:\\Program Files\\${name}\\${name}.exe" --background`, targetPath: null, targetExists: false,
  publisher, enabled, scope: "currentUser", source: "Registry", location: "HKCU\\…\\Run",
  safety: level === "protected" ? { level, reason: "Security software. Keep it starting with Windows." } : level === "review" ? review("A hardware utility.") : safe("Disabling a startup app is reversible."),
});
let startup = [start("Spotify", "Spotify AB", true), start("Discord", "Discord Inc.", true), start("Steam", "Valve", true), start("Microsoft Teams", "Microsoft", false), start("Windows Security", "Microsoft", true, "protected"), start("Realtek Audio Console", "Realtek", true, "review"), start("VORP", "VORP", true)];

const protectedTask = { level: "protected" as const, reason: "One of Windows' own tasks. Windows uses it for maintenance, updates or security, so Sift doesn't change it." };
const task = (id: string, publisher: string | null, triggers: string[], enabled: boolean, safety: ScheduledTask["safety"], last: string | null, next: string | null): ScheduledTask => ({
  id, name: id.split("\\").pop() ?? id, folder: id.slice(0, id.lastIndexOf("\\")) || "\\", description: null, publisher, enabled, running: false, triggers,
  command: `"C:\\Program Files\\${publisher ?? "Windows"}\\task.exe" /run`, actionNote: null, targetPath: null, targetExists: false,
  runAs: "Users", highestPrivileges: false, hidden: false, lastRun: last, nextRun: next, lastResult: 0, windows: id.startsWith("\\Microsoft\\Windows\\"), safety,
});
/** The change history (src-tauri/src/changes.rs), in memory. */
type MockChange = { id: number; atMs: number; area: string; title: string; restorePoint: null; undoneAtMs: number | null; lines: string[]; undo: () => void };
const changeSets: MockChange[] = [];
function mockChange(area: string, title: string, line: string, undo: () => void): number {
  const id = changeSets.length + 1;
  changeSets.unshift({ id, atMs: Date.now(), area, title, restorePoint: null, undoneAtMs: null, lines: [line], undo });
  return id;
}

let tasks = [
  task("\\GoogleUpdateTaskMachineUA", "Google LLC", ["Daily", "At sign-in"], true, review("Keeps an app up to date. Disabling it stops the app's automatic updates, including security fixes."), "2026-12-15T08:12:00", "2026-12-15T20:12:00"),
  task("\\OneDrive Reporting Task", "Microsoft Corporation", ["Daily"], true, safe("Disabling a scheduled task is reversible."), "2026-12-14T21:00:00", "2026-12-15T21:00:00"),
  task("\\Spotify\\Spotify Helper", "Spotify AB", ["At sign-in"], false, safe("Disabling a scheduled task is reversible."), null, null),
  task("\\Microsoft\\Windows\\Defrag\\ScheduledDefrag", "Microsoft Corporation", ["Weekly"], true, protectedTask, "2026-12-10T03:00:00", "2026-12-17T03:00:00"),
];
const service = (id: string, name: string, publisher: string, start: ServiceItem["start"], running: boolean, safety: ServiceItem["safety"], windows = false): ServiceItem => ({
  id, name, description: null, publisher, start, triggered: false, running, processId: running ? 4242 : null, command: `"C:\\Program Files\\${publisher}\\${id}.exe"`,
  targetPath: null, targetExists: false, account: "LocalSystem", sharedProcess: false, windows, safety,
});
let services = [
  service("edgeupdate", "Microsoft Edge Update Service (edgeupdate)", "Microsoft Corporation", "delayed", false, review("Keeps an app up to date. Starting it manually can delay the app's updates, including security fixes.")),
  service("SteamClient", "Steam Client Service", "Valve", "manual", false, review("Most apps start their service when they need it, but some expect it to be running already.")),
  service("NVDisplay.ContainerLocalSystem", "NVIDIA Display Container LS", "NVIDIA Corporation", "automatic", true, review("A hardware service.")),
  service("Dnscache", "DNS Client", "Microsoft Corporation", "automatic", true, { level: "protected", reason: "One of Windows' own services." }, true),
];

const recorded: { appId: string; atMs: number; items: number }[] = [{ appId: "Steam", atMs: now - 120 * day, items: 14 }];

/** Tweaks (src-tauri/src/tweaks/catalog.rs), a sample. */
type MockTweak = { id: string; group: string; name: string; description: string; state: "on" | "off" | "partly"; safety: { level: "safe" | "review"; reason: string }; applies: string; forAllUsers: boolean; unavailable: string | null; settings: { key: string; name: string; now: string; on: string; off: string }[] };
const ADV = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const tweak = (id: string, group: string, name: string, description: string, state: MockTweak["state"], applies: string, key: string, value: string, on: string, off: string, extra: Partial<MockTweak> = {}): MockTweak => {
  const all = key.startsWith("HKLM");
  return {
    id, group, name, description, state, applies, forAllUsers: all, unavailable: null,
    safety: { level: "safe", reason: all ? "A setting for every account on this PC, with no known downside. Turning it off puts back Windows' default." : "A setting for your account only. Turning it off puts back Windows' default." },
    settings: [{ key, name: value, now: state === "on" ? on : off, on, off }],
    ...extra,
  };
};
const POLICY = "A policy for every account on this PC. Settings will say that some settings are managed by your organization.";
let tweaks: MockTweak[] = [
  tweak("show-extensions", "explorer", "Show file name extensions", "File Explorer shows the end of every file name, such as .exe or .pdf, so you can tell what a file really is.", "off", "explorer", ADV, "HideFileExt", "0", "1"),
  tweak("show-hidden", "explorer", "Show hidden files and folders", "File Explorer shows files and folders marked as hidden. Windows' protected system files stay hidden.", "on", "explorer", ADV, "Hidden", "1", "2"),
  tweak("full-context-menu", "explorer", "Full right-click menu", "Right-clicking a file or folder shows the full menu straight away, without Show more options.", "off", "explorer", "HKCU\\Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32", "(Default)", "\"\"", "key removed"),
  tweak("taskbar-left", "taskbar", "Taskbar icons on the left", "The Start button and taskbar icons sit on the left, as in Windows 10, instead of in the middle.", "off", "explorer", ADV, "TaskbarAl", "0", "not set"),
  tweak("end-task", "taskbar", "End task on the taskbar", "Right-clicking an app on the taskbar offers End task, to close an app that has stopped responding.", "off", "explorer", ADV + "\\TaskbarDeveloperSettings", "TaskbarEndTask", "1", "not set"),
  tweak("widgets-off", "taskbar", "Turn off Widgets", "Removes Widgets (news, weather and more) from the taskbar and turns off Windows+W, for every account on this PC.", "off", "signOut", "HKLM\\SOFTWARE\\Policies\\Microsoft\\Dsh", "AllowNewsAndInterests", "0", "not set", { safety: { level: "review", reason: POLICY } }),
  tweak("dark-mode", "appearance", "Dark mode", "Windows, and apps that follow its colours, use dark colours.", "partly", "now", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme", "0", "1"),
  tweak("no-mouse-acceleration", "input", "Turn off mouse acceleration", "The pointer moves the same distance for the same hand movement, however fast you move the mouse (Enhance pointer precision off). Many players prefer it.", "off", "signOut", "HKCU\\Control Panel\\Mouse", "MouseSpeed", "\"0\"", "\"1\""),
  tweak("tips-off", "privacy", "Turn off tips and suggestions", "Windows stops showing suggested content in Settings, suggestions in Start, and tips while you use Windows.", "partly", "signOut", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager", "SubscribedContent-338389Enabled", "0", "1"),
  tweak("location-off", "privacy", "Turn off location", "Windows and apps can't find out where this PC is, for every account on this PC.", "off", "restart", "HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location", "Value", "\"Deny\"", "\"Allow\"", { safety: { level: "review", reason: "Automatic time zone, Find my device, weather and maps stop knowing where you are." } }),
  tweak("recall-snapshots-off", "privacy", "Turn off Recall snapshots", "On Copilot+ PCs, Windows stops saving snapshots of your screen for Recall. Other PCs don't have Recall.", "off", "restart", "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsAI", "DisableAIDataAnalysis", "1", "not set", { safety: { level: "review", reason: POLICY }, unavailable: "Needs a newer Windows 11 (build 26100 or later)." }),
  tweak("faster-menus", "performance", "Open menus faster", "Menus that open when you point at them, such as Send to, open after a shorter wait.", "off", "signOut", "HKCU\\Control Panel\\Desktop", "MenuShowDelay", "\"100\"", "\"400\""),
  tweak("long-paths", "system", "Allow long file paths", "Programs that support it can use file paths longer than 260 characters. Programs that don't are unaffected.", "on", "restart", "HKLM\\SYSTEM\\CurrentControlSet\\Control\\FileSystem", "LongPathsEnabled", "1", "0"),
];

/** System tab (src-tauri/src/power.rs, dns.rs), a sample. */
let plans = [
  { id: "381b4222-f694-41f0-9685-ff5bb260df2e", name: "Balanced", description: "Automatically balances performance with energy consumption on capable hardware.", active: true, added: true },
  { id: "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c", name: "High performance", description: "Favors speed over saving energy. The PC may use more power, run warmer and drain a battery sooner.", active: false, added: false },
  { id: "e9a42b02-d5df-448d-aa00-03f14749eb61", name: "Ultimate Performance", description: "High performance with the last power-saving pauses removed.", active: false, added: false },
];
let powerModes = [
  { id: "961cc777-2547-4f9d-8174-7d86181b8a7a", name: "Best power efficiency", description: "Saves energy by slowing the PC down where it can. Quieter, cooler and longer on battery.", pluggedIn: false, onBattery: false },
  { id: "00000000-0000-0000-0000-000000000000", name: "Balanced", description: "Speeds up when there's work to do and saves energy the rest of the time.", pluggedIn: false, onBattery: true },
  { id: "ded574b5-45a0-4f42-8737-46345c09c238", name: "Best performance", description: "Favors speed over saving energy. The PC may run warmer and louder, and drain a battery sooner.", pluggedIn: true, onBattery: false },
];
const dnsPresets = [
  { id: "cloudflare", name: "Cloudflare", description: "A fast public DNS service. No filtering.", servers: ["1.1.1.1", "1.0.0.1", "2606:4700:4700::1111", "2606:4700:4700::1001"] },
  { id: "quad9", name: "Quad9", description: "A non-profit DNS service that blocks known malicious sites.", servers: ["9.9.9.9", "149.112.112.112", "2620:fe::fe", "2620:fe::9"] },
];
let adapters: { id: string; name: string; device: string; connected: boolean; inUse: string[]; own: string[]; choice: string }[] = [
  { id: "{1}", name: "Wi-Fi", device: "Intel(R) Wi-Fi 6E AX211 160MHz", connected: true, inUse: ["192.168.1.1"], own: [], choice: "automatic" },
  { id: "{2}", name: "Ethernet", device: "Intel(R) Ethernet Connection I219-V", connected: false, inUse: ["8.8.8.8"], own: ["8.8.8.8"], choice: "custom" },
];

let updateSettings = {
  mode: "custom", featureDays: 365, qualityDays: 4, unavailable: null as string | null,
  delays: [{ key: "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsUpdate", name: "DeferQualityUpdatesPeriodInDays", value: "14" }],
  others: [{ key: "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsUpdate\\AU", name: "NoAutoUpdate", value: "1" }],
  pausedUntil: new Date(now + 5 * day).toISOString() as string | null,
};
let features = [
  { id: "Containers-DisposableClientVM", name: "Windows Sandbox", description: "A throwaway copy of Windows in a window, for trying programs safely.", on: false, onWarning: "It turns on Windows' hypervisor.", offWarning: null },
  { id: "NetFx3", name: ".NET Framework 3.5", description: "Runs older apps made for .NET 2.0, 3.0 and 3.5.", on: false, onWarning: null, offWarning: "Apps made for .NET 2.0 to 3.5 stop starting." },
  { id: "TelnetClient", name: "Telnet Client", description: "The telnet command, for testing connections and old devices.", on: true, onWarning: "Telnet sends everything without encryption.", offWarning: null },
];
// PC Setup.
const wuDriver = (n: number, title: string, cls: string, model: string, maker: string, dateMs: number, size: number, firmware = false) => ({
  id: `00000000-0000-0000-0000-00000000000${n}|1`, kind: "driver", title, description: `${maker} driver update`, optional: true, firmware, size, articles: [],
  driver: { class: cls, model, manufacturer: maker, hardwareId: `PCI\\VEN_${n}`, dateMs },
});
const wuUpdate = (n: number, title: string, description: string, extra: object = {}) => ({
  id: `00000000-0000-0000-0000-0000000001${n}0|2`, kind: "update", title, description, optional: false, firmware: false, size: null, articles: ["KB5072033"], driver: null, ...extra,
});
let windowsUpdates = [
  wuDriver(1, "NVIDIA - Display - 32.0.16.2147", "Display", "NVIDIA GeForce RTX 4060 Laptop GPU", "NVIDIA", Date.UTC(2026, 10, 28), 890 * MB),
  wuDriver(2, "Intel - net - 24.70.0.3", "Net", "Intel(R) Wi-Fi 6E AX211 160MHz", "Intel", Date.UTC(2026, 6, 29), 41 * MB),
  wuDriver(3, "Realtek - MEDIA - 6.0.9500.1", "Media", "Realtek High Definition Audio", "Realtek", Date.UTC(2025, 1, 3), 120 * MB),
  wuDriver(4, "Lenovo Ltd. - Firmware - 1.68.0.0", "Firmware", "System Firmware 1.68", "Lenovo Ltd.", Date.UTC(2026, 1, 26), 32 * MB, true),
  wuUpdate(1, "2026-12 Cumulative Update for Windows 11 Version 25H2 for x64-based Systems (KB5072033)", "Install this update to resolve issues in Windows."),
  wuUpdate(2, "2026-12 Cumulative Update Preview for .NET Framework 3.5 and 4.8.1 (KB5071999)", "A preview of next month's update.", { optional: true }),
  wuUpdate(3, "Windows 11, version 26H2", "A new version of Windows.", { kind: "upgrade", articles: [] }),
];
const installedDriver = (n: number, name: string, cls: string, provider: string, version: string, dateMs: number | null) => ({ name, class: cls, provider, version, dateMs, hardwareId: `PCI\\VEN_${n}`, inf: `oem${n}.inf` });
const driverList = {
  drivers: [
    installedDriver(5, "Intel(R) Wireless Bluetooth(R)", "BLUETOOTH", "Intel Corporation", "24.70.0.4", Date.UTC(2026, 6, 31)),
    installedDriver(1, "NVIDIA GeForce RTX 4060 Laptop GPU", "DISPLAY", "NVIDIA", "32.0.15.8142", Date.UTC(2026, 4, 2)),
    installedDriver(3, "Realtek High Definition Audio", "MEDIA", "Realtek", "6.0.10007.1", Date.UTC(2026, 5, 23)),
    installedDriver(2, "Intel(R) Wi-Fi 6E AX211 160MHz", "NET", "Intel", "24.40.0.4", Date.UTC(2026, 0, 12)),
    installedDriver(6, "Intel(R) Host Bridge/DRAM Registers - 4641", "SYSTEM", "INTEL", "10.1.45.9", null),
  ],
  problems: [{ id: "ACPI\\VEN_LEN&DEV_0268", name: "Unknown device", code: 28, reason: "It has no driver installed." }],
};
const setupApp = (id: string, name: string, group: string, description: string, recommended = false, installed = false) => ({ id, name, group, description, recommended, installed });
let setupApps = {
  apps: [
    setupApp("Microsoft.VCRedist.2015+.x64", "Visual C++ runtime (64-bit)", "runtime", "Most apps and games made with Visual C++ need it to start.", true, true),
    setupApp("Microsoft.DirectX", "DirectX runtime", "runtime", "Parts of DirectX 9 to 11 that older games need and Windows doesn't include.", true),
    setupApp("Google.Chrome", "Google Chrome", "browser", "Google's web browser."),
    setupApp("Mozilla.Firefox", "Mozilla Firefox", "browser", "Mozilla's web browser."),
    setupApp("7zip.7zip", "7-Zip", "everyday", "Opens and makes ZIP, 7z, RAR and other archives.", true),
    setupApp("VideoLAN.VLC", "VLC media player", "media", "Plays almost any video or music file.", true),
    setupApp("ArtCraft.CraftLauncher", "ArtCraft Launcher", "media", "Installs and updates the Craft apps, such as PhotoCraft and FilmCraft."),
    setupApp("Valve.Steam", "Steam", "gaming", "Valve's game store and library.", false, true),
    setupApp("Git.Git", "Git", "developer", "Version control for code."),
  ],
  updates: [
    { id: "Notepad++.Notepad++", name: "Notepad++ (64-bit x64)", installed: "8.8.8", available: "8.9.9.1" },
    { id: "OpenJS.NodeJS", name: "Node.js", installed: "25.5.0", available: "26.12.1" },
  ],
};
let bloat = [
  { id: "MSIX|Microsoft.BingNews_1", name: "Microsoft News", publisher: "Microsoft Corporation", description: "News headlines from MSN.", recommended: true, size: 31 * MB, dataSize: 2 * MB },
  { id: "MSIX|king.com.CandyCrushSaga_1", name: "Candy Crush Saga", publisher: "king.com", description: "A game that comes with some PCs, such as Candy Crush.", recommended: true, size: 420 * MB, dataSize: 5 * MB },
  { id: "MSIX|Microsoft.YourPhone_1", name: "Phone Link", publisher: "Microsoft Corporation", description: "Phone Link: your phone's messages, calls and photos on the PC.", recommended: false, size: 2 * MB, dataSize: 1 * MB },
];
/** Send 0 to 100% over about a second through a Channel argument. */
async function mockProgress(channel: any) {
  const id = Number(String(channel?.id ?? channel).replace(/\D/g, ""));
  for (let i = 0; i <= 4; i++) {
    await new Promise((r) => setTimeout(r, 250));
    callbacks.get(id)?.({ index: i, message: { percent: i * 25 } } as any);
  }
}

const handlers: Record<string, (a: any) => unknown> = {
  vorp_session: () => ({ userId: "u1", username: "file_goblin", email: "goblin@example.com" }),
  vorp_report_usage: () => null,
  check_update: () => null,
  get_system_info: () => ({ elevated: true, databasePath: "C:\\…\\sift.sqlite", version: "0.4.0", vorp: false }),
  get_system_details: () => ({ version: "0.4.0", elevated: true, osName: "Windows 11 Home", osBuild: "26200", computerName: "ADITYA-PC", webviewVersion: "131", databasePath: "", databaseBytes: 0, logDir: null }),
  list_drives: () => [
    { root: "C:\\", letter: "C", label: "Windows", filesystem: "NTFS", driveType: "fixed", totalBytes: 512 * GB, freeBytes: 118 * GB, usedBytes: 394 * GB, available: true, error: null },
    { root: "D:\\", letter: "D", label: "Games", filesystem: "NTFS", driveType: "fixed", totalBytes: 1024 * GB, freeBytes: 410 * GB, usedBytes: 614 * GB, available: true, error: null },
    { root: "E:\\", letter: "E", label: "USB", filesystem: "exFAT", driveType: "removable", totalBytes: 64 * GB, freeBytes: 51 * GB, usedBytes: 13 * GB, available: true, error: null },
  ],
  list_phones: () => [
    { root: "Phone:\\Pixel 8 #1a2b3c4d\\Internal shared storage", letter: "", label: "Pixel 8: Internal shared storage", filesystem: null, driveType: "phone", totalBytes: 128 * GB, freeBytes: 31 * GB, usedBytes: 97 * GB, available: true, error: null },
    { root: "Phone:\\Galaxy A54 #5e6f7a8b", letter: "", label: "Galaxy A54", filesystem: null, driveType: "phone", totalBytes: null, freeBytes: null, usedBytes: null, available: false, error: "Unlock it and allow file transfer" },
  ],
  // Open the page with ?phone to see the Delete dialog as it is for a phone.
  plan_removal: (a) => {
    const items = a.entryIds.map((id: number) => {
      const e = plain(id);
      return { entryId: id, name: e.name, path: pathOf(id), kind: e.kind, size: e.size, keptBytes: 0, fileCount: Math.max(1, e.fileCount), safety: { level: "review", rule: "phone-files", reason: "Files on your phone. It has no Recycle Bin, so make sure you have a copy of anything you want to keep." }, verdict: "review", reason: null };
    });
    return { scanId: 1, items, bytes: items.reduce((s: number, i: { size: number }) => s + i.size, 0), permanentOnly: location.search.includes("phone") };
  },
  list_scans: () => [scan],
  get_active_scan: () => null,
  get_tree: (a) => tree(a.entryId, a.depth ?? 2, a.topLimit ?? 250),
  get_children: (a) => {
    const kids = [...entries.get(a.parentId)!.children].map(plain).sort((x, y) => (a.descending ? y.size - x.size : x.size - y.size));
    return { items: kids.slice(a.offset, a.offset + a.limit), total: kids.length, offset: a.offset };
  },
  get_entry_details: (a) => {
    const ancestors = [];
    for (let p = entries.get(a.entryId)!.parentId; p != null; p = entries.get(p)!.parentId) ancestors.unshift({ id: p, name: entries.get(p)!.name });
    return { entry: plain(a.entryId), path: pathOf(a.entryId), parentPath: null, ancestors, live: { exists: true, size: entries.get(a.entryId)!.size, allocatedSize: null, modifiedMs: null, changedSinceScan: false }, otherNames: [...entries.values()].filter((x) => x.linkGroup != null && x.linkGroup === entries.get(a.entryId)!.linkGroup && x.id !== a.entryId).map((x) => ({ entryId: x.id, path: pathOf(x.id) })) };
  },
  get_insights: () => {
    const files = [...entries.values()].filter((e) => e.kind === "file");
    const sum = (list: Entry[]) => ({ label: "", files: list.length, bytes: list.reduce((n, e) => n + e.size, 0) });
    const group = <K,>(key: (e: Entry) => K) => [...new Set(files.map(key))].map((k) => [k, sum(files.filter((e) => key(e) === k))] as const).sort((x, y) => y[1].bytes - x[1].bytes);
    const age = (e: Entry) => (now - e.modifiedMs!) / day;
    const ages: [string, number, number][] = [["Last 30 days", -1, 30], ["1 to 6 months", 30, 182], ["6 to 12 months", 182, 365], ["1 to 3 years", 365, 1095], ["Over 3 years", 1095, 1e9]];
    return {
      totalFiles: files.length, totalBytes: rootEntry.size, byCategory: group((e) => e.category),
      topExtensions: group((e) => `.${e.extension}`).map(([label, b]) => ({ ...b, label })),
      byAge: ages.map(([label, from, to]) => ({ ...sum(files.filter((e) => age(e) > from && age(e) <= to)), label })),
      largestDirect: group((e) => e.parentId!).slice(0, 10).map(([id, b]) => ({ hit: { entry: plain(id), path: pathOf(id) }, directBytes: b.bytes, directFiles: b.files })),
      hiddenBytes: 18.6 * GB, systemBytes: 22 * GB, links: 14, unreadableFolders: 3,
    };
  },
  search_entries: () => ({ hits: [], truncated: false }),
  get_icons: (a) => a.requests.map(() => null),
  get_type_names: (a) => a.extensions.map((e: string) => ({ extension: e, name: `${e.toUpperCase()} File` })),
  get_accent_palette: () => null,
  get_junk_report: () => junk,
  measure_junk: () => junk,
  clean_junk: () => ({ locations: [], filesRemoved: 0, bytesFreed: 0, cancelled: false }),
  list_installed_apps: () => apps,
  list_startup_items: () => startup,
  list_scheduled_tasks: () => tasks,
  list_services: () => services,
  set_task_enabled: (a) => {
    const before = tasks.find((t) => t.id === a.id)!;
    tasks = tasks.map((t) => (t.id === a.id ? { ...t, enabled: a.enabled } : t));
    const line = `Scheduled task ${before.id}: ${before.enabled ? "Enabled" : "Disabled"} → ${a.enabled ? "Enabled" : "Disabled"}`;
    const changeId = mockChange("tasks", `${a.enabled ? "Enabled" : "Disabled"} scheduled task ${before.name}`, line, () => {
      tasks = tasks.map((t) => (t.id === a.id ? before : t));
    });
    return { item: tasks.find((t) => t.id === a.id), changeId };
  },
  set_service_automatic: (a) => {
    const before = services.find((s) => s.id === a.id)!;
    services = services.map((s) => (s.id === a.id ? { ...s, start: a.automatic ? "automatic" : "manual" } : s));
    const line = `Service ${before.id}: ${before.start} → ${a.automatic ? "automatic" : "manual"}`;
    const changeId = mockChange("services", `Set ${before.name} to start ${a.automatic ? "automatically" : "manually"}`, line, () => {
      services = services.map((s) => (s.id === a.id ? before : s));
    });
    return { item: services.find((s) => s.id === a.id), changeId };
  },
  set_startup_enabled: (a) => {
    const before = startup.find((s) => s.id === a.id)!;
    startup = startup.map((s) => (s.id === a.id ? { ...s, enabled: a.enabled } : s));
    const line = `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run\\${before.name}: not set → 12 bytes`;
    const changeId = mockChange("startup", `${a.enabled ? "Enabled" : "Disabled"} ${before.name} at startup`, line, () => {
      startup = startup.map((s) => (s.id === a.id ? before : s));
    });
    return { item: startup.find((s) => s.id === a.id), changeId };
  },
  recent_uninstalls: () => [
    { id: "HKLM|64|Figma", name: "Figma", publisher: "Figma, Inc.", atMs: now - 2 * 3600_000, outside: false },
    { id: "HKLM|64|Zoom", name: "Zoom Workplace", publisher: "Zoom Communications", atMs: now - 3 * day, outside: false },
    { id: "HKLM|64|Blender", name: "Blender", publisher: "Blender Foundation", atMs: now - 40 * day, outside: true },
  ],
  find_leftovers: async (a) => {
    await new Promise((r) => setTimeout(r, 900));
    const name: string = a.id.includes("|") ? a.id.split("|")[2] : a.id;
    const item = (id: number, kind: string, location: string, level: string, reason: string, size: number | null = null, needsAdmin = false) => ({ id, kind, location, level, reason, size, needsAdmin });
    return {
      appId: a.id,
      name,
      forced: a.id === "Old Game Launcher",
      items: [
        item(1, "folder", `C:\\Program Files\\${name}`, "safe", "The app's own folder, as Windows recorded it. Its uninstaller left it behind.", 84 * MB, true),
        item(2, "folder", `C:\\Users\\Aditya\\AppData\\Roaming\\${name}`, "review", "Named after the app. Check that nothing else you use keeps files here; settings and saved data go with it.", 312 * MB),
        item(3, "folder", `C:\\Users\\Aditya\\AppData\\Local\\${name}\\Cache`, "review", "Named after the app, in its publisher's folder. Settings and saved data go with it.", 1.2 * GB),
        item(4, "shortcut", `C:\\Users\\Aditya\\Desktop\\${name}.lnk`, "safe", "Opens a program in the app's folder.", 2048),
        item(5, "registryKey", `HKCU\\Software\\${name}\\${name}`, "safe", "The app's settings, in its publisher's key."),
        item(6, "registryKey", `HKLM\\Software\\Classes\\${name.replace(/\W/g, "")}.File`, "safe", "A file type or link handler that opens the app's program.", null, true),
        item(7, "registryValue", `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\${name}`, "safe", "Starts a program from the app's folder when you sign in."),
        item(8, "service", `${name} Update Service (${name.replace(/\W/g, "")}Svc)`, "safe", "A service that runs a program from the app's folder. It's stopped.", null, true),
        item(9, "task", `\\${name} Daily Check`, "safe", "A scheduled task that runs a program from the app's folder."),
        item(10, "folder", `C:\\Users\\Aditya\\AppData\\Local\\SquirrelTemp`, "review", "Added while it was being installed (Sift recorded the install), but it isn't named after the app: check that nothing else added it.", 12 * MB),
      ],
    };
  },
  remove_leftovers: async (a) => {
    await new Promise((r) => setTimeout(r, 700));
    const ids: number[] = a.ids;
    const id = mockChange("uninstall", "Removed what the app left behind", "Removed HKCU\\Software\\… (3 values, 0 subkeys; saved for Undo)", () => undefined);
    return {
      results: ids.map((i) => (i === 1 ? { id: i, outcome: "failed", message: "Windows doesn't allow removing it." } : { id: i, outcome: "removed", message: null })),
      changeId: id,
      restorePoint: null,
      recycledBytes: 314 * MB,
      alsoRemoved: [],
    };
  },
  start_tracking: async () => {
    await new Promise((r) => setTimeout(r, 600));
  },
  finish_tracking: async () => {
    await new Promise((r) => setTimeout(r, 600));
    const added = { ...app("Krita", "Krita Foundation", 420 * MB), id: "HKLM|64|Krita" };
    if (!apps.some((a) => a.id === added.id)) apps.unshift(added);
    recorded.push({ appId: added.id, atMs: Date.now(), items: 6 });
    return {
      saved: true,
      apps: [{ id: added.id, name: added.name }],
      items: [
        { kind: "folder", location: "C:\\Program Files\\Krita (x64)" },
        { kind: "folder", location: "C:\\Users\\Aditya\\AppData\\Roaming\\krita" },
        { kind: "shortcut", location: "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Krita (x64).lnk" },
        { kind: "registryKey", location: "HKLM\\Software\\Krita" },
        { kind: "registryKey", location: "HKLM\\Software\\Classes\\Krita.Document" },
        { kind: "task", location: "\\Krita Updater" },
      ],
    };
  },
  cancel_tracking: () => undefined,
  recorded_installs: () => recorded,
  list_tweaks: () => tweaks,
  apply_tweaks: async (a: { choices: { id: string; on: boolean }[]; acknowledgeReview: boolean; restorePoint: boolean }) => {
    await new Promise((r) => setTimeout(r, a.restorePoint ? 1500 : 300));
    const before = tweaks;
    const order = ["now", "explorer", "signOut", "restart"];
    let applies: string | null = null;
    const results = a.choices.map((c) => {
      const t = tweaks.find((x) => x.id === c.id)!;
      if (c.on && t.safety.level === "review" && !a.acknowledgeReview) throw { code: "invalid_input", message: "Some of these tweaks are marked Review first. Confirm them, then apply again. Nothing was changed." };
      if (t.id === "faster-menus") return { id: c.id, ok: false, message: "Windows refused the change (error 1)." };
      if (!applies || order.indexOf(t.applies) > order.indexOf(applies)) applies = t.applies;
      return { id: c.id, ok: true, message: null };
    });
    const ok = new Set(results.filter((r) => r.ok).map((r) => r.id));
    tweaks = tweaks.map((t) => {
      const c = a.choices.find((x) => x.id === t.id);
      return c && ok.has(t.id) ? { ...t, state: c.on ? "on" : "off", settings: t.settings.map((s) => ({ ...s, now: c.on ? s.on : s.off })) } : t;
    });
    const changed = a.choices.filter((c) => ok.has(c.id));
    const title = changed.length === 1 ? `Tweak turned ${changed[0].on ? "on" : "off"}: ${before.find((t) => t.id === changed[0].id)!.name}` : `Changed ${changed.length} tweaks`;
    const changeId = changed.length ? mockChange("tweaks", title, `${changed.length} registry values changed`, () => (tweaks = before)) : null;
    return { results, changeId, restorePoint: a.restorePoint ? 215 : null, applies, tweaks };
  },
  list_power_plans: () => plans,
  set_power_plan: (a) => {
    const before = plans;
    const was = plans.find((p) => p.active)!;
    plans = plans.map((p) => ({ ...p, active: p.id === a.id }));
    const to = plans.find((p) => p.active)!;
    return mockChange("system", `Power plan: ${to.name}`, `Power plan: ${was.name} → ${to.name}`, () => (plans = before));
  },
  // Set `powerModes` to null to see the plans of a PC without Modern Standby.
  list_power_modes: () => powerModes,
  set_power_mode: (a) => {
    const before = powerModes;
    const to = powerModes.find((m) => m.id === a.id)!;
    powerModes = powerModes.map((m) => ({ ...m, pluggedIn: a.pluggedIn ? m.id === a.id : m.pluggedIn, onBattery: a.onBattery ? m.id === a.id : m.onBattery }));
    return mockChange("system", `Power mode: ${to.name}`, `Power mode → ${to.name}`, () => (powerModes = before));
  },
  add_power_plan: (a) => {
    const before = plans;
    const p = plans.find((x) => x.id === a.id)!;
    plans = plans.map((x) => (x.id === a.id ? { ...x, added: true } : x));
    return mockChange("system", `Added power plan ${p.name}`, `Added power plan ${p.name}`, () => (plans = before));
  },
  list_dns: () => ({ adapters, presets: dnsPresets }),
  set_dns: async (a) => {
    await new Promise((r) => setTimeout(r, 400));
    const before = adapters;
    const c = a.choice;
    if (c.kind === "custom" && !/^[\d.,: a-f]+$/i.test(c.servers[0])) throw { code: "invalid_input", message: `${c.servers[0]} isn't an IP address. Enter addresses such as 1.1.1.1.` };
    const own: string[] = c.kind === "automatic" ? [] : c.kind === "custom" ? c.servers[0].split(/[, ]+/) : dnsPresets.find((p) => p.id === c.id)!.servers;
    adapters = adapters.map((x) => (x.id === a.id ? { ...x, own, inUse: own.length ? own : ["192.168.1.1"], choice: c.kind === "preset" ? c.id : c.kind } : x));
    const name = before.find((x) => x.id === a.id)!.name;
    return mockChange("system", `DNS servers for ${name}`, `${name}, IPv4 DNS servers: from the network → ${own.join(", ") || "from the network"}`, () => (adapters = before));
  },
  get_update_settings: () => updateSettings,
  set_update_mode: (a) => {
    const before = updateSettings;
    const key = "HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsUpdate";
    updateSettings = { ...before, mode: a.mode, delays: a.mode === "delayed" ? [{ key, name: "DeferFeatureUpdatesPeriodInDays", value: "365" }, { key, name: "DeferQualityUpdatesPeriodInDays", value: "4" }] : [] };
    return mockChange("system", a.mode === "delayed" ? "Windows updates: delayed" : "Windows updates: Windows' default", `${key}\\DeferQualityUpdatesPeriodInDays: not set → 4`, () => (updateSettings = before));
  },
  list_features: () => features,
  set_feature: async (a) => {
    await mockProgress(a.onProgress);
    if (a.id === "NetFx3") throw { code: "invalid_input", message: "Windows didn't change .NET Framework 3.5. The source files could not be found." };
    const restart = a.id !== "TelnetClient";
    if (!restart) features = features.map((f) => (f.id === a.id ? { ...f, on: a.on } : f));
    return { restart };
  },
  list_repairs: () => [
    { id: "check-image", name: "Check the Windows image", description: "Asks Windows whether it has already noticed damage to the copy of its files it repairs itself from. Changes nothing.", time: "Seconds", warning: null },
    { id: "check-files", name: "Check system files", description: "Compares Windows' protected files with their originals. Changes nothing.", time: "5 to 20 minutes", warning: null },
    { id: "reset-network", name: "Reset network settings", description: "Puts Windows' network connections (Winsock and TCP/IP) back to how they were when Windows was installed.", time: "Seconds, then a restart", warning: "Fixed IP addresses and DNS servers set on this PC are lost, so note them down first." },
  ],
  run_repair: async (a) => {
    await mockProgress(a.onProgress);
    return { ok: true, restart: a.id === "reset-network", lines: a.id === "check-files" ? ["Windows Resource Protection did not find any integrity violations."] : ["The operation completed successfully."] };
  },
  list_panels: () => [
    { id: "control-panel", group: "controlPanel", name: "Control Panel", description: "All of the classic settings.", path: "C:\\Windows\\System32\\control.exe" },
    { id: "network", group: "controlPanel", name: "Network Connections", description: "Network adapters: turn them on or off and change their settings.", path: "C:\\Windows\\System32\\ncpa.cpl" },
    { id: "device-manager", group: "tools", name: "Device Manager", description: "Devices and their drivers.", path: "C:\\Windows\\System32\\devmgmt.msc" },
    { id: "event-viewer", group: "tools", name: "Event Viewer", description: "Windows' logs of errors, warnings and events.", path: "C:\\Windows\\System32\\eventvwr.msc" },
  ],
  check_updates: async () => {
    await new Promise((r) => setTimeout(r, 1200));
    return windowsUpdates;
  },
  install_windows_update: async (a) => {
    await mockProgress(a.onProgress);
    if (a.id.startsWith("00000000-0000-0000-0000-000000000002")) throw { code: "invalid_input", message: "Windows Update couldn't be reached. Check the internet connection, then try again (error 0x8024402c)." };
    windowsUpdates = windowsUpdates.filter((u) => u.id !== a.id);
    return { restart: a.id.includes("00000000001|") };
  },
  cancel_windows_update: () => undefined,
  list_drivers: () => driverList,
  backup_drivers: async (a) => {
    await mockProgress(a.onProgress);
    return { folder: "C:\\Users\\Aditya\\Documents\\Sift driver backup", drivers: 41 };
  },
  check_apps: async () => {
    await new Promise((r) => setTimeout(r, 900));
    return setupApps;
  },
  install_app: async (a) => {
    await mockProgress(a.onProgress);
    setupApps = { ...setupApps, apps: setupApps.apps.map((x) => (x.id === a.id ? { ...x, installed: true } : x)) };
    return { restart: false };
  },
  update_app: async (a) => {
    await mockProgress(a.onProgress);
    setupApps = { ...setupApps, updates: setupApps.updates.filter((x) => x.id !== a.id) };
    return { restart: false };
  },
  list_bloat: () => bloat,
  remove_bloat: async (a) => {
    await new Promise((r) => setTimeout(r, 500));
    bloat = bloat.filter((b) => b.id !== a.id);
  },
  list_changes: () => changeSets.map(({ undo: _, ...c }) => c),
  undo_change: (a) => {
    const c = changeSets.find((x) => x.id === a.id);
    if (!c || c.undoneAtMs) throw { code: "invalid_input", message: "This change has already been undone." };
    c.undo();
    c.undoneAtMs = Date.now();
    return { status: "done", area: c.area, title: c.title };
  },
  create_restore_point: async () => {
    await new Promise((r) => setTimeout(r, 1500));
    return { status: "created", sequence: 214 };
  },
  open_system_protection: () => undefined,
  find_large_files: () => ({ hits: [...entries.keys()].filter((k) => entries.get(k)!.kind === "file").map((k) => ({ entry: plain(k), path: pathOf(k) })).sort((x, y) => y.entry.size - x.entry.size).slice(0, 100), truncated: false, hiddenProtected: 2 }),
  find_empty_folders: () => ({ hits: [], truncated: false, hiddenProtected: 0 }),
  find_duplicates: () => ({ groups: [], hiddenProtected: 0 }),
  list_safety_rules: () => [],
  locate_path: () => null,
};

// Events: listen() hands over a callback id; emit() calls every listener of an event.
let cb = 1;
const callbacks = new Map<number, (e: any) => void>();
const listeners = new Map<string, number[]>();
function emit(event: string, payload: unknown) {
  for (const id of listeners.get(event) ?? []) callbacks.get(id)?.({ event, id, payload });
}
Object.assign(handlers, {
  "plugin:event|listen": (a: any) => {
    listeners.set(a.event, [...(listeners.get(a.event) ?? []), a.handler]);
    return a.handler;
  },
  "plugin:event|unlisten": () => undefined,
  uninstall_app: (a: any) => {
    const app = apps.find((x) => x.id === a.id);
    if (!app) throw { code: "not_found", message: "That app is no longer installed." };
    // The uninstaller "runs" for a moment, then the app is gone.
    setTimeout(() => {
      apps.splice(apps.indexOf(app), 1);
      emit("app-uninstall", { id: app.id, name: app.name, phase: "removed", message: null, leftovers: app.source === "desktop" });
    }, 1500);
    return { name: app.name, command: app.uninstallCommand ?? app.packageFullName ?? "", package: app.source !== "desktop" };
  },
});

(window as any).__TAURI_INTERNALS__ = {
  transformCallback: (f: (e: any) => void) => {
    const id = cb++;
    callbacks.set(id, f);
    return id;
  },
  invoke: async (cmd: string, args: any) => {
    const h = handlers[cmd];
    if (!h) return null; // window/shell commands: nothing to do in a browser
    return structuredClone(await h(args ?? {}));
  },
  metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
};
