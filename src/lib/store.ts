// Global app state. Components subscribe with a selector and re-render only when that
// slice changes, so scan progress (5 Hz) never re-renders the list views or treemap.

import { useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, errorCode, errorMessage } from "./api";
import { setDecimalUnits } from "./format";
import type {
  ChangeArea,
  CloseAction,
  DriveInfo,
  InstalledApp,
  JunkReport,
  RemovalMode,
  ScanEvent,
  ScanProgress,
  ScanSummary,
  ScheduledTask,
  ServiceItem,
  TweakApplies,
  TweakChoice,
  TweakItem,
  UpdateItem,
  DriverList,
  AppsReport,
  BloatItem,
  DnsAdapter,
  DnsChoice,
  DnsInfo,
  PanelItem,
  FeatureItem,
  UpdateMode,
  UpdateSettings,
  RepairItem,
  RepairReport,
  PowerInfo,
  PowerMode,
  PowerPlan,
  StartupItem,
  SystemInfo,
  UninstallEvent,
  RecordedInstall,
  VorpUser,
} from "./types";
import type { MenuItem } from "../win/Menu";

export type TabId = "drives" | "analyzer" | "junk" | "apps" | "startup" | "tweaks" | "system" | "setup" | "large" | "duplicates" | "empty" | "insights";

/** Every page. The window shows them in groups (GROUPS). */
export const TABS: { id: TabId; label: string }[] = [
  { id: "drives", label: "Drives" },
  { id: "analyzer", label: "Disk Analyzer" },
  { id: "large", label: "Large Files" },
  { id: "duplicates", label: "Duplicates" },
  { id: "empty", label: "Empty Folders" },
  { id: "insights", label: "Insights" },
  { id: "junk", label: "Junk Cleaner" },
  { id: "apps", label: "Installed Apps" },
  { id: "startup", label: "Startup" },
  { id: "tweaks", label: "Tweaks" },
  { id: "system", label: "System" },
  { id: "setup", label: "PC Setup" },
];

/** The top row of tabs. Disk holds several pages; Startup, System and PC Setup hold several
 *  views of one page. Those show as sub tabs in a second row. */
export interface TabGroup {
  label: string;
  /** With its menu access key. */
  menuLabel: string;
  tabs: TabId[];
}

export const GROUPS: TabGroup[] = [
  { label: "Disk", menuLabel: "&Disk", tabs: ["drives", "analyzer", "large", "duplicates", "empty", "insights"] },
  { label: "Junk Cleaner", menuLabel: "&Junk Cleaner", tabs: ["junk"] },
  { label: "Installed Apps", menuLabel: "Installed &Apps", tabs: ["apps"] },
  { label: "Startup", menuLabel: "Sta&rtup", tabs: ["startup"] },
  { label: "Tweaks", menuLabel: "T&weaks", tabs: ["tweaks"] },
  { label: "System", menuLabel: "S&ystem", tabs: ["system"] },
  { label: "PC Setup", menuLabel: "PC Set&up", tabs: ["setup"] },
];

export const groupOf = (tab: TabId) => GROUPS.find((g) => g.tabs.includes(tab)) ?? GROUPS[0];

export type ThemePref = "system" | "light" | "dark";

export interface Settings {
  theme: ThemePref;
  useWindowsAccent: boolean;
  decimalUnits: boolean;
  /** 0 = automatic */
  scanThreads: number;
  startTab: TabId | "last";
  lastTab: TabId;
  /** The Disk sub tab to go back to. */
  diskTab: TabId;
  showStatusBar: boolean;
  showDetails: boolean;
  treemapColors: "type" | "safety";
  treemapLabels: boolean;
  includeProtected: boolean;
  analyzerSplit: number;
  detailsWidth: number;
  columns: Record<string, number[]>;
  /** What the Startup tab shows. */
  startupView: StartupView;
  /** What the System tab shows. */
  systemView: SystemView;
  /** What the PC Setup tab shows. */
  setupView: SetupView;
  /** Look for drivers and Windows updates when Sift opens, at most once a day. Off unless
   *  the user turns it on, because it goes online. */
  checkOnStart: boolean;
  /** When that last happened (0: never). */
  lastAutoCheck: number;
  /** What the window's close button does. */
  closeAction: CloseAction;
}

export type StartupView = "apps" | "tasks" | "services";
export type SystemView = "power" | "modes" | "dns" | "updates" | "features" | "repairs" | "tools";
export type SetupView = "all" | "drivers" | "updates" | "apps" | "bloat" | "optimize";

const DEFAULTS: Settings = {
  theme: "dark",
  useWindowsAccent: false,
  decimalUnits: false,
  scanThreads: 0,
  startTab: "drives",
  lastTab: "drives",
  diskTab: "drives",
  showStatusBar: true,
  showDetails: true,
  treemapColors: "type",
  treemapLabels: true,
  includeProtected: false,
  analyzerSplit: 0.55,
  detailsWidth: 300,
  columns: {},
  startupView: "apps",
  systemView: "power",
  setupView: "all",
  checkOnStart: false,
  lastAutoCheck: 0,
  closeAction: "ask",
};

function loadSettings(): Settings {
  try {
    const raw = localStorage.getItem("sift.settings");
    if (raw) return { ...DEFAULTS, ...(JSON.parse(raw) as Partial<Settings>) };
  } catch {
    /* storage unavailable or corrupt: use defaults */
  }
  return { ...DEFAULTS };
}

export type DialogId =
  | "options"
  | "about"
  | "shortcuts"
  | "clearHistory"
  | "signIn"
  | "remove"
  | "removalLog"
  | "closeToTray"
  | "changes"
  | "restorePoint"
  | "leftovers"
  | "trackInstall"
  | null;

/** A button in the notice bar, such as Undo. */
export interface NoticeAction {
  label: string;
  run: () => void;
}

/** The current tab's selected item. `entryId` is set for items from a saved scan. */
export interface Selection {
  name: string;
  path: string;
  entryId?: number;
}

export interface Loadable<T> {
  data: T | null;
  loading: boolean;
  error: string | null;
}

/** Optional VORP sign-in. Sift works the same either way. */
export type Account = { status: "checking" } | { status: "signedOut" } | { status: "signedIn"; user: VorpUser };

/** How one PC Setup item went. "restart": done once the PC restarts. */
export interface SetupResult {
  status: "waiting" | "running" | "done" | "restart" | "failed";
  message?: string;
}

export interface AppState {
  account: Account;
  tab: TabId;
  settings: Settings;
  effectiveTheme: "light" | "dark";
  system: SystemInfo | null;
  drives: DriveInfo[] | null;
  scans: ScanSummary[];
  progress: ScanProgress | null;
  runningScanId: number | null;
  runningRoot: string | null;
  /** Roots still to scan after the current one ("Scan all drives"). */
  queue: string[];
  queueTotal: number;
  /** Scan shown in the Disk Analyzer and the scan-based tools. */
  scanId: number | null;
  dataVersion: number;
  /** Ask the Disk Analyzer to select an entry. */
  revealRequest: { scanId: number; entryId: number; nonce: number } | null;
  apps: Loadable<InstalledApp[]>;
  startup: Loadable<StartupItem[]>;
  tasks: Loadable<ScheduledTask[]>;
  services: Loadable<ServiceItem[]>;
  tweaks: Loadable<TweakItem[]>;
  power: Loadable<PowerInfo>;
  dns: Loadable<DnsInfo>;
  panels: Loadable<PanelItem[]>;
  updates: Loadable<UpdateSettings>;
  features: Loadable<FeatureItem[]>;
  repairs: Loadable<RepairItem[]>;
  /** What Windows Update offers, drivers included. Null until the user checks. */
  windowsUpdates: Loadable<UpdateItem[]>;
  drivers: Loadable<DriverList>;
  /** Apps to install and app updates, from winget. Null until the user checks. */
  setupApps: Loadable<AppsReport>;
  bloat: Loadable<BloatItem[]>;
  /** Ticks the user changed in PC Setup, by item key; other items follow the recommendation. */
  setupMarks: Record<string, boolean>;
  /** How each item of the last PC Setup runs went, by item key (lib/setup.ts). */
  setupResults: Record<string, SetupResult>;
  /** The Windows tool running now (one at a time). It goes on when another tab is shown.
   *  `stop` is there for PC Setup, which can stop between items. */
  job: { id: string; label: string; percent: number | null; stop?: () => void; stopping?: boolean } | null;
  /** Features Windows finishes changing after a restart: id → on. */
  featuresPending: Record<string, boolean>;
  repairSelected: string | null;
  /** The last result of each repair, until Sift closes. */
  repairResults: Record<string, { atMs: number; report: RepairReport }>;
  junk: Loadable<JunkReport>;
  dialog: DialogId;
  notice: { kind: "error" | "info"; text: string; action?: NoticeAction } | null;
  contextMenu: { x: number; y: number; items: MenuItem[] } | null;
  /** The item selected in the current tab, for Edit and Tools menu commands. */
  selection: Selection | null;
  /** A newer Sift found by the (signed-in only) update check. */
  update: { version: string; notes: string; installing: boolean } | null;
  /** Entries the Delete dialog is asking about. */
  removal: { entryIds: number[]; mode: RemovalMode } | null;
  /** Apps whose uninstaller Sift started and is still watching. */
  uninstalling: string[];
  /** Apps whose install Sift recorded, by app id. */
  recordedInstalls: Record<string, RecordedInstall>;
  /** App whose leftovers the Leftovers dialog shows; null shows recent uninstalls. */
  leftoversFor: string | null;
}

const media = window.matchMedia("(prefers-color-scheme: dark)");
const initialSettings = loadSettings();
setDecimalUnits(initialSettings.decimalUnits);

let state: AppState = {
  account: { status: "checking" },
  tab: initialSettings.startTab === "last" ? initialSettings.lastTab : initialSettings.startTab,
  settings: initialSettings,
  effectiveTheme: "light",
  system: null,
  drives: null,
  scans: [],
  progress: null,
  runningScanId: null,
  runningRoot: null,
  queue: [],
  queueTotal: 0,
  scanId: null,
  dataVersion: 0,
  revealRequest: null,
  apps: { data: null, loading: false, error: null },
  startup: { data: null, loading: false, error: null },
  tasks: { data: null, loading: false, error: null },
  services: { data: null, loading: false, error: null },
  tweaks: { data: null, loading: false, error: null },
  power: { data: null, loading: false, error: null },
  dns: { data: null, loading: false, error: null },
  panels: { data: null, loading: false, error: null },
  updates: { data: null, loading: false, error: null },
  features: { data: null, loading: false, error: null },
  repairs: { data: null, loading: false, error: null },
  windowsUpdates: { data: null, loading: false, error: null },
  drivers: { data: null, loading: false, error: null },
  setupApps: { data: null, loading: false, error: null },
  bloat: { data: null, loading: false, error: null },
  setupMarks: {},
  setupResults: {},
  job: null,
  featuresPending: {},
  repairResults: {},
  repairSelected: null,
  junk: { data: null, loading: false, error: null },
  dialog: null,
  notice: null,
  contextMenu: null,
  selection: null,
  update: null,
  removal: null,
  uninstalling: [],
  leftoversFor: null,
  recordedInstalls: {},
};

const listeners = new Set<() => void>();

export function getState() {
  return state;
}

export function setState(patch: Partial<AppState>) {
  state = { ...state, ...patch };
  listeners.forEach((l) => l());
}

export function useApp<T>(selector: (s: AppState) => T): T {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => selector(state),
  );
}

/** Publish the current tab's selection; no-op when nothing changed (avoids render loops). */
export function setSelection(sel: Selection | null) {
  const cur = state.selection;
  if (cur === sel || (cur && sel && cur.name === sel.name && cur.path === sel.path && cur.entryId === sel.entryId)) return;
  setState({ selection: sel });
}

// ---------------------------------------------------------------- safe removal

/** Open the Delete dialog for entries of a saved scan. Nothing is removed until it is confirmed. */
export function requestRemoval(entryIds: number[], mode: RemovalMode = "recycle") {
  if (entryIds.length === 0) return;
  if (state.runningScanId != null) {
    notify("info", "Wait for the scan to finish, then delete.");
    return;
  }
  setState({ removal: { entryIds, mode }, dialog: "remove", contextMenu: null });
}

/** After a removal: reload scan totals and every view built on the scan. */
export async function afterRemoval() {
  await refreshScans();
  setState({ dataVersion: state.dataVersion + 1, selection: null });
}

export function notify(kind: "error" | "info", text: string, action?: NoticeAction) {
  setState({ notice: { kind, text, action } });
}

// ---------------------------------------------------------------- settings & theme

export function updateSettings(patch: Partial<Settings>) {
  const settings = { ...state.settings, ...patch };
  try {
    localStorage.setItem("sift.settings", JSON.stringify(settings));
  } catch {
    /* not persisted; still applied for this session */
  }
  if (patch.decimalUnits !== undefined) setDecimalUnits(settings.decimalUnits);
  setState({ settings });
  if (patch.theme !== undefined) applyTheme();
  if (patch.useWindowsAccent !== undefined) void applyAccent();
  if (patch.decimalUnits !== undefined) setState({ dataVersion: state.dataVersion + 1 });
  if (patch.closeAction !== undefined || patch.decimalUnits !== undefined) syncTray();
}

/** The tray (src-tauri/src/tray.rs) follows what closing does and the size units. */
function syncTray() {
  api.setTraySettings(state.settings.closeAction, state.settings.decimalUnits).catch(() => undefined);
}

/** Re-read settings another Sift window saved: the tray panel follows the main window's. */
export function reloadSettings() {
  const settings = loadSettings();
  setDecimalUnits(settings.decimalUnits);
  setState({ settings, dataVersion: state.dataVersion + 1 });
  applyTheme();
  void applyAccent();
}

export function setTab(tab: TabId) {
  setState({ tab, selection: null });
  if (state.settings.lastTab !== tab) updateSettings({ lastTab: tab });
  if (groupOf(tab) === GROUPS[0] && state.settings.diskTab !== tab) updateSettings({ diskTab: tab });
}

/** Go to a top tab, at the sub tab used there last. */
export function openGroup(group: TabGroup) {
  if (groupOf(state.tab) !== group) setTab(group === GROUPS[0] ? state.settings.diskTab : group.tabs[0]);
}

export interface SubTab {
  key: string;
  label: string;
  current: boolean;
  open: () => void;
}

const STARTUP_VIEWS: [StartupView, string][] = [
  ["apps", "Startup apps"],
  ["tasks", "Scheduled tasks"],
  ["services", "Services"],
];
const SYSTEM_VIEWS: [SystemView, string][] = [
  ["power", "Power plans"],
  ["modes", "Power modes"],
  ["dns", "DNS servers"],
  ["updates", "Update timing"],
  ["features", "Windows features"],
  ["repairs", "Repairs"],
  ["tools", "Windows tools"],
];

const SETUP_VIEWS: [SetupView, string][] = [
  ["all", "Set up this PC"],
  ["drivers", "Drivers"],
  ["updates", "Windows updates"],
  ["apps", "Apps"],
  ["bloat", "Bloatware"],
  ["optimize", "Optimize"],
];

/** A group's sub tabs; none if it has only one page. */
export function subTabs(group: TabGroup, tab: TabId, settings: Settings): SubTab[] {
  const views = <V extends string>(list: [V, string][], now: V, save: (view: V) => void) =>
    list.map<SubTab>(([key, label]) => ({
      key,
      label,
      current: tab === group.tabs[0] && now === key,
      open: () => {
        save(key);
        setTab(group.tabs[0]);
      },
    }));
  if (group.tabs[0] === "startup") return views(STARTUP_VIEWS, settings.startupView, (startupView) => updateSettings({ startupView }));
  if (group.tabs[0] === "system") return views(SYSTEM_VIEWS, settings.systemView, (systemView) => updateSettings({ systemView }));
  if (group.tabs[0] === "setup") return views(SETUP_VIEWS, settings.setupView, (setupView) => updateSettings({ setupView }));
  if (group.tabs.length < 2) return [];
  return TABS.filter((t) => group.tabs.includes(t.id)).map((t) => ({ key: t.id, label: t.label, current: t.id === tab, open: () => setTab(t.id) }));
}

function applyTheme() {
  const pref = state.settings.theme;
  const effective = pref === "system" ? (media.matches ? "dark" : "light") : pref;
  document.documentElement.dataset.theme = effective;
  if (effective !== state.effectiveTheme) setState({ effectiveTheme: effective });
  api.setWindowTheme(pref).catch(() => undefined);
}

async function applyAccent() {
  const root = document.documentElement.style;
  if (!state.settings.useWindowsAccent) {
    root.removeProperty("--accent-light");
    root.removeProperty("--accent-dark");
    return;
  }
  try {
    const p = await api.accentPalette();
    // Palette order: Light3, Light2, Light1, Base, Dark1, Dark2, Dark3. Windows uses
    // Dark1 for accents on light surfaces and Light2 on dark ones.
    if (p && p.length >= 7) {
      root.setProperty("--accent-light", p[4]);
      root.setProperty("--accent-dark", p[1]);
    }
  } catch {
    /* keep defaults */
  }
}

media.addEventListener("change", () => {
  if (state.settings.theme === "system") applyTheme();
});
window.addEventListener("focus", () => void applyAccent());

// ---------------------------------------------------------------- data loading

export async function refreshDrives() {
  try {
    const drives = await api.listDrives();
    setState({ drives: [...drives, ...(state.drives ?? []).filter((d) => d.driveType === "phone")] });
  } catch (e) {
    notify("error", `Could not list drives. ${errorMessage(e)}`);
  }
  void refreshPhones();
}

let phonesLoading = false;

/** Phones can take seconds to answer, so they join the list when they do. */
async function refreshPhones() {
  // A phone answers one request at a time: leave it alone while it is being scanned.
  if (phonesLoading || (state.runningRoot && isPhonePath(state.runningRoot))) return;
  phonesLoading = true;
  try {
    const phones = await api.listPhones();
    setState({ drives: [...(state.drives ?? []).filter((d) => d.driveType !== "phone"), ...phones] });
  } catch {
    // The drives are listed either way.
  } finally {
    phonesLoading = false;
  }
}

/** Files on a phone have no path File Explorer or Windows programs can open (src-tauri/src/phone.rs). */
export function isPhonePath(path: string) {
  return /^phone:\\/i.test(path);
}

export async function refreshScans() {
  try {
    const scans = await api.listScans();
    setState({ scans });
    if (state.scanId == null || !scans.some((s) => s.id === state.scanId)) {
      const browsable = scans.find((s) => s.status === "completed" || s.status === "cancelled");
      setState({ scanId: browsable?.id ?? null });
    }
  } catch (e) {
    notify("error", `Could not load saved scans. ${errorMessage(e)}`);
  }
}

export async function loadInto<K extends "apps" | "startup" | "tasks" | "services" | "tweaks" | "power" | "dns" | "panels" | "updates" | "features" | "repairs" | "junk" | "windowsUpdates" | "drivers" | "setupApps" | "bloat">(key: K, fn: () => Promise<NonNullable<AppState[K]["data"]>>) {
  setState({ [key]: { ...state[key], loading: true, error: null } } as Partial<AppState>);
  try {
    const data = await fn();
    setState({ [key]: { data, loading: false, error: null } } as Partial<AppState>);
  } catch (e) {
    setState({ [key]: { ...state[key], loading: false, error: errorMessage(e) } } as Partial<AppState>);
  }
}

export const loadApps = () => {
  void loadRecordedInstalls();
  return loadInto("apps", api.installedApps);
};

/** Which apps' installs Sift recorded (shown in the app's details). */
export async function loadRecordedInstalls() {
  try {
    const list = await api.recordedInstalls();
    setState({ recordedInstalls: Object.fromEntries(list.map((r) => [r.appId, r])) });
  } catch {
    // Not essential: the details just don't mention it.
  }
}
export const loadStartup = () => loadInto("startup", api.startupItems);
export const loadTasks = () => loadInto("tasks", api.scheduledTasks);
export const loadServices = () => loadInto("services", api.services);

/** Start an app's own uninstaller. Returns false (and shows why) if it didn't start. */
export async function uninstallApp(app: InstalledApp, acknowledgeReview = false) {
  try {
    const started = await api.uninstallApp(app.id, acknowledgeReview);
    if (!state.uninstalling.includes(app.id)) setState({ uninstalling: [...state.uninstalling, app.id] });
    notify(
      "info",
      started.package
        ? `Windows is removing ${started.name}. Sift updates the list when it's done.`
        : `${started.name}'s uninstaller is running. Follow its steps; Sift updates the list when it's done.`,
    );
    return true;
  } catch (e) {
    notify("error", errorMessage(e));
    return false;
  }
}

let uninstallListening = false;

/** Events from the watcher in src-tauri/src/uninstall.rs. */
function listenForUninstalls() {
  if (uninstallListening) return;
  uninstallListening = true;
  listen<UninstallEvent>("app-uninstall", (e) => {
    const { id, name, phase, message, leftovers } = e.payload;
    void loadApps();
    if (phase === "exited") return;
    setState({ uninstalling: state.uninstalling.filter((x) => x !== id) });
    if (phase === "removed")
      notify("info", `${name} was uninstalled.`, leftovers ? { label: "Look for leftovers", run: () => openLeftovers(id) } : undefined);
    else if (message) notify("error", `${name} wasn't uninstalled. ${message}`);
  }).catch(() => {
    uninstallListening = false;
  });
}

/** Turn a startup app on or off. Returns false (and shows why) if Windows or Sift refused. */
export async function setStartupEnabled(item: StartupItem, enabled: boolean, acknowledgeReview = false) {
  try {
    const { item: updated, changeId } = await api.setStartupEnabled(item.id, enabled, acknowledgeReview);
    const data = state.startup.data?.map((i) => (i.id === updated.id ? updated : i)) ?? null;
    setState({ startup: { ...state.startup, data } });
    notify(
      "info",
      enabled ? `${updated.name} will start with Windows.` : `${updated.name} won't start with Windows anymore. You can enable it again here or in Task Manager.`,
      undoAction(changeId),
    );
    return true;
  } catch (e) {
    notify("error", errorMessage(e));
    return false;
  }
}
/** How a change to a task or service went. "needsAdmin": Windows wants administrator rights. */
export type ChangeOutcome = "done" | "needsAdmin" | "failed";

/** Turn a scheduled task on or off. */
export async function setTaskEnabled(task: ScheduledTask, enabled: boolean, acknowledgeReview = false): Promise<ChangeOutcome> {
  try {
    const { item: updated, changeId } = await api.setTaskEnabled(task.id, enabled, acknowledgeReview);
    const data = state.tasks.data?.map((t) => (t.id === updated.id ? updated : t)) ?? null;
    setState({ tasks: { ...state.tasks, data } });
    notify(
      "info",
      enabled ? `${updated.name} will run on its schedule again.` : `${updated.name} won't run anymore. You can enable it again here or in Task Scheduler.`,
      undoAction(changeId),
    );
    return "done";
  } catch (e) {
    if (errorCode(e) === "needs_admin") return "needsAdmin";
    notify("error", errorMessage(e));
    return "failed";
  }
}

/** Make a service start automatically (with Windows) or manually (when something needs it). */
export async function setServiceAutomatic(service: ServiceItem, automatic: boolean, acknowledgeReview = false): Promise<ChangeOutcome> {
  try {
    const { item: updated, changeId } = await api.setServiceAutomatic(service.id, automatic, acknowledgeReview);
    const data = state.services.data?.map((s) => (s.id === updated.id ? updated : s)) ?? null;
    setState({ services: { ...state.services, data } });
    notify(
      "info",
      automatic
        ? `${updated.name} will start with Windows.`
        : `${updated.name} won't start with Windows anymore; it starts when something needs it. You can change it back here or in Services.`,
      undoAction(changeId),
    );
    return "done";
  } catch (e) {
    if (errorCode(e) === "needs_admin") return "needsAdmin";
    notify("error", errorMessage(e));
    return "failed";
  }
}

// ---------------------------------------------------------------- change history

function undoAction(changeId: number | null): NoticeAction | undefined {
  return changeId == null ? undefined : { label: "Undo", run: () => void undoFromNotice(changeId) };
}

/** Undo from the notice bar. If something else changed the setting since, send the user to
 *  File > Change history, which shows what and can undo anyway. */
async function undoFromNotice(id: number) {
  try {
    const r = await api.undoChange(id, false);
    if (r.status === "done") {
      afterUndo(r.area);
      notify("info", `Undone: ${r.title}.`);
    } else {
      notify("info", "That setting has changed since. Open the change history to see what changed and undo anyway.", {
        label: "Change history",
        run: () => setState({ dialog: "changes" }),
      });
    }
  } catch (e) {
    notify("error", errorMessage(e));
  }
}

/** Open the Leftovers dialog for an app, or with null for the list of recent uninstalls. */
export function openLeftovers(appId: string | null) {
  setState({ dialog: "leftovers", leftoversFor: appId });
}

/** Refresh the list an undone change belongs to. */
export function afterUndo(area: ChangeArea | null) {
  if (area === "uninstall") void loadApps();
  if (area === "startup") void loadStartup();
  if (area === "tasks") void loadTasks();
  if (area === "services") void loadServices();
  if (area === "tweaks") void loadTweaks();
  if (area === "system") {
    void loadPower();
    void loadDns();
    void loadUpdates();
  }
}

// ---------------------------------------------------------------- System tab

export const loadPower = () => loadInto("power", api.power);
export const loadDns = () => loadInto("dns", api.dns);
export const loadPanels = () => loadInto("panels", api.panels);

export const loadUpdates = () => loadInto("updates", api.updateSettings);

export async function setUpdateMode(mode: UpdateMode, acknowledge: boolean) {
  try {
    const changeId = await api.setUpdateMode(mode, acknowledge);
    notify(
      "info",
      mode === "delayed" ? "Windows updates are delayed, starting the next time Windows checks for updates." : "Windows decides when updates are installed again.",
      undoAction(changeId),
    );
  } catch (e) {
    notify("error", errorMessage(e));
  }
  await loadUpdates();
}

export const loadFeatures = () => loadInto("features", api.features);
export const loadRepairs = () => loadInto("repairs", api.repairs);

/** Run a Windows tool as the current job. */
export async function runJob<T>(id: string, label: string, run: (onProgress: (percent: number) => void) => Promise<T>): Promise<T | null> {
  if (state.job) return null;
  setState({ job: { id, label, percent: null } });
  try {
    return await run((percent) => state.job && setState({ job: { ...state.job, percent } }));
  } catch (e) {
    notify("error", errorMessage(e));
    return null;
  } finally {
    setState({ job: null });
  }
}

export async function setFeature(f: FeatureItem, on: boolean, acknowledge: boolean) {
  const r = await runJob(f.id, `Turning ${on ? "on" : "off"} ${f.name}`, (p) => api.setFeature(f.id, on, acknowledge, p));
  if (r) {
    if (r.restart) setState({ featuresPending: { ...state.featuresPending, [f.id]: on } });
    notify("info", r.restart ? `${f.name} turns ${on ? "on" : "off"} when you restart the PC.` : `${f.name} is ${on ? "on" : "off"}.`);
  }
  // Also after an error: other features may have changed with it.
  await loadFeatures();
}

export async function runRepair(item: RepairItem, acknowledge: boolean) {
  const report = await runJob(item.id, item.name, (p) => api.runRepair(item.id, acknowledge, p));
  if (!report) return;
  setState({ repairResults: { ...state.repairResults, [item.id]: { atMs: Date.now(), report } } });
  const end = !report.ok ? " ended with something to look at." : report.restart ? " finished. Restart the PC to complete it." : " finished.";
  notify(report.ok ? "info" : "error", `${item.name}${end}`, {
    label: "Show result",
    run: () => {
      updateSettings({ systemView: "repairs" });
      setState({ repairSelected: item.id });
      setTab("system");
    },
  });
}

async function changePower(change: () => Promise<number | null>, done: string) {
  try {
    const changeId = await change();
    await loadPower();
    notify("info", done, undoAction(changeId));
    return "done";
  } catch (e) {
    if (errorCode(e) === "needs_admin") return "needsAdmin";
    notify("error", errorMessage(e));
    void loadPower();
    return "failed";
  }
}

export const setPowerPlan = (p: PowerPlan) => changePower(() => api.setPowerPlan(p.id), `Now using the ${p.name} power plan.`);
export const setPowerMode = (m: PowerMode, pluggedIn: boolean, onBattery: boolean) =>
  changePower(() => api.setPowerMode(m.id, pluggedIn, onBattery), `Power mode${pluggedIn && onBattery ? "" : pluggedIn ? " when plugged in" : " on battery"}: ${m.name}.`);
export const addPowerPlan = (p: PowerPlan) => changePower(() => api.addPowerPlan(p.id), `Added the ${p.name} power plan. Select it and click Use this plan to switch to it.`);

/** Set an adapter's DNS servers. Throws when Windows or Sift refuses, for the dialog to show. */
export async function setDns(adapter: DnsAdapter, choice: DnsChoice) {
  const changeId = await api.setDns(adapter.id, choice);
  notify("info", choice.kind === "automatic" ? `${adapter.name} uses the network's DNS servers.` : `DNS servers changed for ${adapter.name}.`, undoAction(changeId));
  await loadDns();
}

export function loadTweaks() {
  return loadInto("tweaks", api.listTweaks);
}

/** Turn tweaks on or off. Returns the report, or null (with the error shown) if nothing ran. */
export async function applyTweaks(choices: TweakChoice[], acknowledgeReview: boolean, restorePoint: boolean) {
  const report = await api.applyTweaks(choices, acknowledgeReview, restorePoint);
  setState({ tweaks: { data: report.tweaks, loading: false, error: null } });
  const done = report.results.filter((r) => r.ok).length;
  if (done > 0) {
    const names = report.results.filter((r) => r.ok).map((r) => report.tweaks.find((t) => t.id === r.id)?.name ?? r.id);
    const one = report.results.find((r) => r.ok);
    const single =
      done === 1 && one ? `Tweak turned ${choices.find((c) => c.id === one.id)?.on ? "on" : "off"}: ${names[0]}.` : `Changed ${done} tweaks.`;
    notify("info", `${single}${APPLIES_NOTE[report.applies ?? "now"]}`, undoAction(report.changeId));
  }
  return report;
}

/** What to do for changes to take effect, after the latest one. */
export const APPLIES_NOTE: Record<TweakApplies, string> = {
  now: "",
  explorer: " Some changes show after File Explorer restarts: sign out and back in, or restart Windows Explorer in Task Manager.",
  signOut: " Some changes take effect after you sign out and back in.",
  restart: " Some changes take effect after you restart the PC.",
};

export function measureJunk() {
  if (state.junk.loading) return Promise.resolve();
  return loadInto("junk", api.measureJunk);
}

// ---------------------------------------------------------------- VORP account

/** Restore a saved VORP session, if any. Runs in the background at startup. */
export async function checkAccount() {
  const user = await api.vorpSession().catch(() => null);
  if (user) signedIn(user);
  else setState({ account: { status: "signedOut" } });
}

export function signedIn(user: VorpUser) {
  setState({ account: { status: "signedIn", user }, dialog: state.dialog === "signIn" ? null : state.dialog });
  void api.vorpReportUsage().catch(() => undefined);
  void checkForUpdates(false);
}

/** Updates are for signed-in VORP users. `manual` = the user asked (Help menu). */
export async function checkForUpdates(manual: boolean) {
  if (state.account.status !== "signedIn") {
    if (manual) {
      notify("info", "Sign in to VORP to get updates.");
      setState({ dialog: "signIn" });
    }
    return;
  }
  try {
    const u = await api.checkUpdate();
    if (u) setState({ update: { ...u, installing: false } });
    else if (manual) notify("info", "Sift is up to date.");
  } catch (e) {
    if (manual) notify("error", errorMessage(e));
  }
}

export async function installUpdate() {
  if (!state.update) return;
  setState({ update: { ...state.update, installing: true } });
  try {
    await api.installUpdate(); // restarts Sift when done
  } catch (e) {
    setState({ update: { ...state.update, installing: false } });
    notify("error", errorMessage(e));
  }
}

export async function signOut() {
  try {
    await api.vorpSignOut();
    setState({ account: { status: "signedOut" } });
  } catch (e) {
    notify("error", errorMessage(e));
  }
}

export async function initApp() {
  applyTheme();
  syncTray();
  await applyAccent();
  try {
    const [system, active] = await Promise.all([api.systemInfo(), api.activeScan()]);
    setState({ system });
    // VORP sign-in and updates exist only in builds with the `vorp` feature.
    if (system.vorp) void checkAccount();
    else setState({ account: { status: "signedOut" } });
    if (active) {
      setState({ progress: active, runningScanId: active.scanId, runningRoot: active.rootPath });
      pollActive();
    }
  } catch (e) {
    notify("error", errorMessage(e));
  }
  await Promise.all([refreshDrives(), refreshScans()]);
  listenForExplorerScans();
  listenForUninstalls();
  listen("devices-changed", () => void refreshDrives()).catch(() => undefined);
  api
    .takeLaunchScan()
    .then((path) => path && scanFromExplorer(path))
    .catch(() => undefined);
  // Read-only background inventory for the Drives tab.
  void loadApps();
  api
    .junkReport()
    .then((r) => (r ? setState({ junk: { data: r, loading: false, error: null } }) : measureJunk()))
    .catch(() => undefined);
}

// ---------------------------------------------------------------- scanning

/** "Scan with Sift" from File Explorer's right-click menu (src-tauri/src/launch.rs). */
function scanFromExplorer(path: string) {
  setTab("analyzer");
  if (state.runningScanId != null) {
    notify("info", `A scan is already running. Stop it or wait for it to finish, then scan ${path}.`);
    return;
  }
  void startScan(path);
}

let explorerListening = false;

/** Later "Scan with Sift" clicks while Sift is open arrive as an event. */
function listenForExplorerScans() {
  if (explorerListening) return;
  explorerListening = true;
  listen<string>("scan-request", (e) => scanFromExplorer(e.payload)).catch(() => {
    explorerListening = false;
  });
}

let pollTimer: number | undefined;

/** After a UI reload the progress channel is gone; poll until the scan ends. */
function pollActive() {
  window.clearInterval(pollTimer);
  pollTimer = window.setInterval(async () => {
    const p = await api.activeScan().catch(() => null);
    if (p) {
      setState({ progress: p });
    } else {
      window.clearInterval(pollTimer);
      setState({ progress: null, runningScanId: null, runningRoot: null });
      await refreshScans();
      setState({ dataVersion: state.dataVersion + 1 });
    }
  }, 500);
}

export async function startScan(root: string) {
  if (state.runningScanId != null) {
    notify("info", "A scan is already running. Stop it or wait for it to finish.");
    return;
  }
  const threads = state.settings.scanThreads || null;
  const onEvent = (ev: ScanEvent) => {
    if (ev.type === "progress") {
      const { type: _t, ...p } = ev;
      setState({ progress: p });
    } else {
      const { type: _t, ...summary } = ev;
      void scanFinished(summary);
    }
  };
  try {
    const id = await api.startScan(root, threads, onEvent);
    setState({ runningScanId: id, runningRoot: root, scanId: id, notice: null });
    await refreshScans();
  } catch (e) {
    notify("error", errorMessage(e));
    setState({ queue: [], queueTotal: 0 });
  }
}

async function scanFinished(summary: ScanSummary) {
  setState({ progress: null, runningScanId: null, runningRoot: null });
  await refreshScans();
  if (summary.status === "failed") notify("error", `The scan of ${summary.rootPath} failed. ${summary.message ?? ""}`);
  if (summary.status === "cancelled") {
    setState({ queue: [], queueTotal: 0 });
    notify("info", `The scan of ${summary.rootPath} was stopped. Results are partial.`);
  }
  setState({ scanId: summary.status === "failed" ? state.scanId : summary.id, dataVersion: state.dataVersion + 1 });
  // Installed-app sizes come from scans, so refresh them.
  void loadApps();
  if (summary.status === "completed" && state.account.status === "signedIn") void api.vorpReportUsage().catch(() => undefined);
  const [next, ...rest] = state.queue;
  if (next && summary.status !== "cancelled") {
    setState({ queue: rest });
    await startScan(next);
  } else if (!next) {
    setState({ queueTotal: 0 });
  }
}

/** Scan every available local drive, USB drives included, one after another. */
export async function scanAllDrives() {
  await refreshDrives();
  const roots = (state.drives ?? []).filter((d) => d.available && (d.driveType === "fixed" || d.driveType === "removable")).map((d) => d.root);
  if (roots.length === 0) {
    notify("info", "No local drives are available to scan.");
    return;
  }
  const [first, ...rest] = roots;
  setState({ queue: rest, queueTotal: roots.length });
  void measureJunk();
  await startScan(first);
}

export async function stopScan() {
  setState({ queue: [], queueTotal: 0 });
  if (state.runningScanId != null) await api.cancelScan(state.runningScanId).catch((e) => notify("error", errorMessage(e)));
}

export function openInAnalyzer(scanId: number, entryId: number) {
  setState({ scanId, tab: "analyzer", revealRequest: { scanId, entryId, nonce: Date.now() } });
}

export function openContextMenu(e: { clientX: number; clientY: number; preventDefault(): void }, items: MenuItem[]) {
  e.preventDefault();
  setState({ contextMenu: { x: e.clientX, y: e.clientY, items } });
}

export async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    notify("error", "Could not copy to the clipboard.");
  }
}

