// Typed wrappers around the Rust commands. All filesystem, registry and shell access
// happens in Rust. The UI asks for data and read-only shell actions; the only changes go
// through removeEntries, cleanJunk, setStartupEnabled and uninstallApp, which re-check
// everything in Rust from ids (entry ids, junk category ids, startup and app ids), never
// from paths or commands.

import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  AppError,
  Changed,
  ChangeSetInfo,
  LeftoverRemoval,
  LeftoverScan,
  UninstalledApp,
  TrackResult,
  RecordedInstall,
  CloseAction,
  RestorePoint,
  UndoOutcome,
  TweakApplyReport,
  TweakChoice,
  TweakItem,
  DnsChoice,
  DnsInfo,
  PanelItem,
  FeatureItem,
  UpdateMode,
  UpdateSettings,
  UpdateItem,
  DriverList,
  DriverBackup,
  AppsReport,
  BloatItem,
  RepairItem,
  RepairReport,
  PowerInfo,
  PowerMode,
  PowerPlan,
  TrayAction,
  Category,
  CleanProgress,
  CleanReport,
  ChildrenPage,
  DriveInfo,
  DuplicateCandidates,
  EntryDetails,
  HitList,
  IconRequest,
  InstalledApp,
  Insights,
  JunkReport,
  KindFilter,
  RemovalLogEntry,
  RemovalMode,
  RemovalPlan,
  RemovalReport,
  RuleInfo,
  ScanEvent,
  ScanProgress,
  ScanSummary,
  SearchResult,
  SortKey,
  StartupItem,
  ScheduledTask,
  ServiceItem,
  SystemDetails,
  SystemInfo,
  TreeNode,
  UninstallStarted,
  Verification,
  VorpUser,
  SignInOutcome,
} from "./types";

/** The error's code from Rust (see src-tauri/src/error.rs), e.g. "needs_admin". */
export function errorCode(e: unknown): string | null {
  if (e && typeof e === "object" && "code" in e) return String((e as AppError).code);
  return null;
}

export function errorMessage(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as AppError).message);
  return String(e);
}

function percentChannel(onProgress: (percent: number) => void) {
  const channel = new Channel<{ percent: number }>();
  channel.onmessage = (p) => onProgress(p.percent);
  return channel;
}

export const api = {
  // VORP account (all network calls happen in Rust)
  vorpSession: () => invoke<VorpUser | null>("vorp_session"),
  vorpSignIn: (email: string, password: string) => invoke<SignInOutcome>("vorp_sign_in", { email, password }),
  vorpVerify2fa: (pendingToken: string, code: string) => invoke<SignInOutcome>("vorp_verify_2fa", { pendingToken, code }),
  vorpRequestCode: (email: string) => invoke<void>("vorp_request_code", { email }),
  vorpVerifyCode: (email: string, code: string) => invoke<SignInOutcome>("vorp_verify_code", { email, code }),
  vorpSignOut: () => invoke<void>("vorp_sign_out"),
  vorpReportUsage: () => invoke<void>("vorp_report_usage"),
  vorpOpenSite: () => invoke<void>("vorp_open_site"),
  checkUpdate: () => invoke<{ version: string; notes: string } | null>("check_update"),
  installUpdate: () => invoke<void>("install_update"),

  // Scanning and browsing
  systemInfo: () => invoke<SystemInfo>("get_system_info"),
  listDrives: () => invoke<DriveInfo[]>("list_drives"),
  listPhones: () => invoke<DriveInfo[]>("list_phones"),
  listScans: () => invoke<ScanSummary[]>("list_scans"),
  activeScan: () => invoke<ScanProgress | null>("get_active_scan"),
  cancelScan: (scanId: number) => invoke<boolean>("cancel_scan", { scanId }),
  startScan: (path: string, threads: number | null, onEvent: (e: ScanEvent) => void) => {
    const channel = new Channel<ScanEvent>();
    channel.onmessage = onEvent;
    return invoke<number>("start_scan", { path, threads, onEvent: channel });
  },
  tree: (entryId: number, depth = 2, topLimit = 250, nestedLimit = 40) =>
    invoke<TreeNode>("get_tree", { entryId, depth, topLimit, nestedLimit }),
  children: (parentId: number, sort: SortKey, descending: boolean, offset: number, limit: number) =>
    invoke<ChildrenPage>("get_children", { parentId, sort, descending, offset, limit }),
  details: (entryId: number) => invoke<EntryDetails>("get_entry_details", { entryId }),
  search: (scanId: number, query: string, kind: KindFilter, category: Category | null, limit = 300) =>
    invoke<SearchResult>("search_entries", { scanId, query, kind, category, limit }),

  // Shell (read-only)
  icons: (requests: IconRequest[]) => invoke<(string | null)[]>("get_icons", { requests }),
  typeNames: (extensions: string[]) => invoke<{ extension: string; name: string }[]>("get_type_names", { extensions }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  /** Opens the folder itself (for package folders, whose parent can't be listed). */
  openFolder: (path: string) => invoke<void>("open_folder", { path }),
  revealEntry: (entryId: number) => invoke<void>("reveal_entry", { entryId }),
  properties: (path: string) => invoke<void>("show_properties", { path }),
  entryProperties: (entryId: number) => invoke<void>("show_entry_properties", { entryId }),

  // Window and app
  setWindowTheme: (theme: "system" | "light" | "dark") => invoke<void>("set_window_theme", { theme }),
  appReady: () => invoke<void>("app_ready"),
  quit: () => invoke<void>("quit_app"),
  // Notification area (src-tauri/src/tray.rs).
  setTraySettings: (closeAction: CloseAction, decimalUnits: boolean) => invoke<void>("set_tray_settings", { closeAction, decimalUnits }),
  hideToTray: () => invoke<void>("hide_to_tray"),
  trayAction: (action: TrayAction) => invoke<void>("tray_action", { action }),
  trayPanelReady: () => invoke<void>("tray_panel_ready"),
  trayPanelHide: () => invoke<void>("tray_panel_hide"),
  trayPanelSize: (height: number) => invoke<void>("tray_panel_size", { height }),
  clearScanHistory: () => invoke<number>("clear_scan_history"),
  systemDetails: () => invoke<SystemDetails>("get_system_details"),
  accentPalette: () => invoke<string[] | null>("get_accent_palette"),
  /** The folder Sift was started with from File Explorer's "Scan with Sift", once. */
  takeLaunchScan: () => invoke<string | null>("take_launch_scan"),

  // Tools
  installedApps: () => invoke<InstalledApp[]>("list_installed_apps"),
  startupItems: () => invoke<StartupItem[]>("list_startup_items"),
  scheduledTasks: () => invoke<ScheduledTask[]>("list_scheduled_tasks"),
  services: () => invoke<ServiceItem[]>("list_services"),
  junkReport: () => invoke<JunkReport | null>("get_junk_report"),
  measureJunk: () => invoke<JunkReport>("measure_junk"),
  largeFiles: (scanId: number, minSize: number, category: Category | null, limit: number, includeProtected: boolean) =>
    invoke<HitList>("find_large_files", { scanId, minSize, category, limit, includeProtected }),
  duplicates: (scanId: number, minSize: number, limit: number, includeProtected: boolean) =>
    invoke<DuplicateCandidates>("find_duplicates", { scanId, minSize, limit, includeProtected }),
  verifyDuplicates: (scanId: number, entryIds: number[], onProgress: (done: number, total: number) => void) => {
    const channel = new Channel<{ bytesDone: number; bytesTotal: number }>();
    channel.onmessage = (p) => onProgress(p.bytesDone, p.bytesTotal);
    return invoke<Verification>("verify_duplicates", { scanId, entryIds, onProgress: channel });
  },
  cancelVerification: () => invoke<void>("cancel_duplicate_verification"),
  emptyFolders: (scanId: number, limit: number, includeProtected: boolean) =>
    invoke<HitList>("find_empty_folders", { scanId, limit, includeProtected }),
  insights: (scanId: number) => invoke<Insights>("get_insights", { scanId }),
  safetyRules: () => invoke<RuleInfo[]>("list_safety_rules"),
  locatePath: (path: string) => invoke<{ scanId: number; entryId: number } | null>("locate_path", { path }),

  // Safe removal
  planRemoval: (entryIds: number[]) => invoke<RemovalPlan>("plan_removal", { entryIds }),
  removeEntries: (entryIds: number[], mode: RemovalMode, acknowledgeReview: boolean) =>
    invoke<RemovalReport>("remove_entries", { entryIds, mode, acknowledgeReview }),
  removalLog: (limit = 500) => invoke<RemovalLogEntry[]>("get_removal_log", { limit }),

  // Junk cleaning and startup apps
  cleanJunk: (categoryIds: string[], acknowledgeReview: boolean, onProgress: (p: CleanProgress) => void) => {
    const channel = new Channel<CleanProgress>();
    channel.onmessage = onProgress;
    return invoke<CleanReport>("clean_junk", { categoryIds, acknowledgeReview, onProgress: channel });
  },
  cancelJunkClean: () => invoke<void>("cancel_junk_clean"),
  setStartupEnabled: (id: string, enabled: boolean, acknowledgeReview: boolean) =>
    invoke<Changed<StartupItem>>("set_startup_enabled", { id, enabled, acknowledgeReview }),
  setTaskEnabled: (id: string, enabled: boolean, acknowledgeReview: boolean) =>
    invoke<Changed<ScheduledTask>>("set_task_enabled", { id, enabled, acknowledgeReview }),
  setServiceAutomatic: (id: string, automatic: boolean, acknowledgeReview: boolean) =>
    invoke<Changed<ServiceItem>>("set_service_automatic", { id, automatic, acknowledgeReview }),
  // Change history and restore points (src-tauri/src/changes.rs, restore.rs).
  listTweaks: () => invoke<TweakItem[]>("list_tweaks"),
  applyTweaks: (choices: TweakChoice[], acknowledgeReview: boolean, restorePoint: boolean) =>
    invoke<TweakApplyReport>("apply_tweaks", { choices, acknowledgeReview, restorePoint }),
  // System tab. The changes return their change history id (null when nothing needed changing).
  power: async (): Promise<PowerInfo> => {
    const [plans, modes] = await Promise.all([invoke<PowerPlan[]>("list_power_plans"), invoke<PowerMode[] | null>("list_power_modes")]);
    return { plans, modes };
  },
  setPowerMode: (id: string, pluggedIn: boolean, onBattery: boolean) => invoke<number | null>("set_power_mode", { id, pluggedIn, onBattery }),
  setPowerPlan: (id: string) => invoke<number | null>("set_power_plan", { id }),
  addPowerPlan: (id: string) => invoke<number | null>("add_power_plan", { id }),
  dns: () => invoke<DnsInfo>("list_dns"),
  setDns: (id: string, choice: DnsChoice) => invoke<number | null>("set_dns", { id, choice }),
  updateSettings: () => invoke<UpdateSettings>("get_update_settings"),
  setUpdateMode: (mode: UpdateMode, acknowledge: boolean) => invoke<number | null>("set_update_mode", { mode, acknowledge }),
  features: () => invoke<FeatureItem[]>("list_features"),
  setFeature: (id: string, on: boolean, acknowledge: boolean, onProgress: (percent: number) => void) =>
    invoke<{ restart: boolean }>("set_feature", { id, on, acknowledge, onProgress: percentChannel(onProgress) }),
  repairs: () => invoke<RepairItem[]>("list_repairs"),
  runRepair: (id: string, acknowledge: boolean, onProgress: (percent: number) => void) =>
    invoke<RepairReport>("run_repair", { id, acknowledge, onProgress: percentChannel(onProgress) }),
  panels: () => invoke<PanelItem[]>("list_panels"),
  openPanel: (id: string) => invoke<void>("open_panel", { id }),
  // PC Setup (src-tauri/src/cmd_setup.rs). checkUpdates, checkApps and the installs go online.
  checkUpdates: () => invoke<UpdateItem[]>("check_updates"),
  installWindowsUpdate: (id: string, onProgress: (percent: number) => void) =>
    invoke<{ restart: boolean }>("install_windows_update", { id, onProgress: percentChannel(onProgress) }),
  cancelWindowsUpdate: () => invoke<void>("cancel_windows_update"),
  drivers: () => invoke<DriverList>("list_drivers"),
  backupDrivers: (onProgress: (percent: number) => void) => invoke<DriverBackup>("backup_drivers", { onProgress: percentChannel(onProgress) }),
  checkApps: () => invoke<AppsReport>("check_apps"),
  installApp: (id: string, onProgress: (percent: number) => void) =>
    invoke<{ restart: boolean }>("install_app", { id, onProgress: percentChannel(onProgress) }),
  updateApp: (id: string, onProgress: (percent: number) => void) =>
    invoke<{ restart: boolean }>("update_app", { id, onProgress: percentChannel(onProgress) }),
  bloat: () => invoke<BloatItem[]>("list_bloat"),
  removeBloat: (id: string) => invoke<void>("remove_bloat", { id }),
  listChanges: (limit = 300) => invoke<ChangeSetInfo[]>("list_changes", { limit }),
  undoChange: (id: number, force: boolean) => invoke<UndoOutcome>("undo_change", { id, force }),
  createRestorePoint: () => invoke<RestorePoint>("create_restore_point"),
  openSystemProtection: () => invoke<void>("open_system_protection"),
  // Leftovers after an uninstall (src-tauri/src/leftovers.rs). Removal names items by id only.
  recentUninstalls: () => invoke<UninstalledApp[]>("recent_uninstalls"),
  findLeftovers: (id: string) => invoke<LeftoverScan>("find_leftovers", { id }),
  removeLeftovers: (ids: number[], acknowledgeReview: boolean, restorePoint: boolean) =>
    invoke<LeftoverRemoval>("remove_leftovers", { ids, acknowledgeReview, restorePoint }),
  // Install tracking: a snapshot before, one after, and what changed.
  startTracking: () => invoke<void>("start_tracking"),
  finishTracking: () => invoke<TrackResult>("finish_tracking"),
  cancelTracking: () => invoke<void>("cancel_tracking"),
  recordedInstalls: () => invoke<RecordedInstall[]>("recorded_installs"),
  /** Starts the app's own uninstaller; progress arrives as "app-uninstall" events. */
  uninstallApp: (id: string, acknowledgeReview: boolean) => invoke<UninstallStarted>("uninstall_app", { id, acknowledgeReview }),
};
