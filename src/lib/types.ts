// Mirrors the Rust DTOs (src-tauri/src/model.rs, apps.rs, startup.rs, junk.rs, tools.rs, dupes.rs).

export type EntryKind = "file" | "directory" | "link";
export type AccessStatus = "ok" | "denied" | "error";
export type ScanState = "scanned" | "notFollowed" | "notScanned";
export type ScanStatus = "running" | "completed" | "cancelled" | "failed";
export type ScanPhase = "enumerating" | "finalizing";
export type DriveType = "fixed" | "removable" | "phone" | "network" | "optical" | "ramDisk" | "unknown";
export type SafetyLevel = "safe" | "review" | "protected";

export type Category =
  | "folder"
  | "video"
  | "audio"
  | "image"
  | "document"
  | "archive"
  | "executable"
  | "code"
  | "data"
  | "system"
  | "other";

export type SortKey = "size" | "name" | "type" | "modified" | "files";
export type KindFilter = "all" | "files" | "folders";

export interface Safety {
  level: SafetyLevel;
  rule: string;
  reason: string;
}

export interface Entry {
  id: number;
  parentId: number | null;
  name: string;
  kind: EntryKind;
  extension: string | null;
  category: Category;
  size: number;
  fileCount: number;
  dirCount: number;
  childCount: number;
  modifiedMs: number | null;
  createdMs: number | null;
  attributes: number;
  hidden: boolean;
  system: boolean;
  readOnly: boolean;
  scanState: ScanState;
  access: AccessStatus;
  /** Folders: bytes beneath them per file type, in BYTES_ORDER (lib/categories.ts); the
   *  rest of `size` is "other". Zero for files and for scans made before this existed. */
  categoryBytes: number[];
  /** Hard links: bytes left out of `size` because the same file is counted at another of
   *  its names. Folders: the sum below them. */
  linkedBytes: number;
  /** Set on every name of a file that has several; the same for each. */
  linkGroup: number | null;
  safety: Safety | null;
}

/** The signed-in VORP account. */
export interface VorpUser {
  userId: string;
  username: string;
  email: string;
}

export type SignInOutcome = { status: "signedIn"; user: VorpUser } | { status: "needs2fa"; pendingToken: string };

export interface ScanSummary {
  id: number;
  rootPath: string;
  rootEntryId: number | null;
  status: ScanStatus;
  startedAtMs: number;
  finishedAtMs: number | null;
  fileCount: number;
  dirCount: number;
  totalSize: number;
  errorCount: number;
  elevated: boolean;
  message: string | null;
}

export interface PartialItem {
  name: string;
  size: number;
  isDir: boolean;
}

export interface ScanProgress {
  scanId: number;
  rootPath: string;
  phase: ScanPhase;
  files: number;
  dirs: number;
  bytes: number;
  errors: number;
  currentPath: string;
  elapsedMs: number;
  topLevel: PartialItem[];
}

export type ScanEvent = ({ type: "progress" } & ScanProgress) | ({ type: "finished" } & ScanSummary);

export interface TreeNode {
  entry: Entry;
  children: TreeNode[];
  others: { count: number; size: number } | null;
}

export interface Crumb {
  id: number;
  name: string;
}

export interface ChildrenPage {
  items: Entry[];
  total: number;
  offset: number;
}

export interface LiveInfo {
  exists: boolean;
  size: number | null;
  allocatedSize: number | null;
  modifiedMs: number | null;
  changedSinceScan: boolean;
}

export interface EntryDetails {
  entry: Entry;
  path: string;
  parentPath: string | null;
  ancestors: Crumb[];
  live: LiveInfo;
  /** Other names of this file in the scan, the counted one first (at most 20). */
  otherNames: { entryId: number; path: string }[];
}

export interface Hit {
  entry: Entry;
  path: string;
}

export interface SearchResult {
  hits: Hit[];
  truncated: boolean;
}

export interface HitList {
  hits: Hit[];
  truncated: boolean;
  hiddenProtected: number;
}

export interface DriveInfo {
  root: string;
  letter: string;
  label: string | null;
  filesystem: string | null;
  driveType: DriveType;
  totalBytes: number | null;
  freeBytes: number | null;
  usedBytes: number | null;
  available: boolean;
  error: string | null;
}

export interface SystemInfo {
  elevated: boolean;
  databasePath: string;
  version: string;
  /** Built with VORP sign-in and in-app updates (the Rust `vorp` feature). */
  vorp: boolean;
}

export interface SystemDetails {
  version: string;
  elevated: boolean;
  osName: string;
  osBuild: string;
  computerName: string;
  webviewVersion: string;
  databasePath: string;
  databaseBytes: number;
  logDir: string | null;
}

export interface AppSafety {
  level: SafetyLevel;
  reason: string;
}

export interface InstalledApp {
  id: string;
  name: string;
  publisher: string | null;
  version: string | null;
  installedMs: number | null;
  installedFromKeyTime: boolean;
  estimatedSize: number | null;
  measuredSize: number | null;
  measuredEntryId: number | null;
  measuredScanId: number | null;
  installLocation: string | null;
  uninstallCommand: string | null;
  /** Its uninstaller is missing: Sift offers to remove what's left of it instead. */
  uninstallerMissing: boolean;
  modifyAvailable: boolean;
  windowsInstaller: boolean;
  scope: "allUsers" | "currentUser";
  architecture: string;
  registryKey: string | null;
  displayIcon: string | null;
  /** An icon found elsewhere when displayIcon is null (src-tauri/src/app_icons.rs). */
  foundIcon: string | null;
  helpLink: string | null;
  aboutUrl: string | null;
  comments: string | null;
  hiddenReason: string | null;
  safety: AppSafety;
  source: AppSource;
  /** Packages only (Microsoft Store and other packaged apps). */
  packageFullName: string | null;
  packageFamilyName: string | null;
  /** Packages only: the current user's data folder for the app, and its size. */
  dataLocation: string | null;
  dataSize: number | null;
}

/** desktop: own installer (Uninstall registry keys); store: Microsoft Store package;
 *  windows: package that is part of Windows; package: package from outside the Store. */
export type AppSource = "desktop" | "store" | "windows" | "package";

export interface StartupItem {
  id: string;
  name: string;
  entryName: string;
  command: string;
  targetPath: string | null;
  targetExists: boolean;
  publisher: string | null;
  enabled: boolean | null;
  scope: "allUsers" | "currentUser";
  source: string;
  location: string;
  safety: AppSafety;
}

export interface JunkLocation {
  label: string;
  path: string;
  files: number;
  bytes: number;
  status: "ok" | "partial" | "denied";
  level: SafetyLevel;
  reason: string;
}

export interface JunkCategory {
  id: string;
  name: string;
  description: string;
  unit: "files" | "items";
  files: number;
  bytes: number;
  level: SafetyLevel;
  locations: JunkLocation[];
}

export interface JunkReport {
  categories: JunkCategory[];
  measuredAtMs: number;
  elapsedMs: number;
}

// Uninstall (src-tauri/src/uninstall.rs).

export interface UninstallStarted {
  name: string;
  /** The command Sift started, or the package Windows is removing. */
  command: string;
  /** true when Windows removes a package rather than the app's own uninstaller running. */
  package: boolean;
}

export interface UninstallEvent {
  id: string;
  name: string;
  /** exited: the uninstaller's process ended; removed: the app is gone; stillInstalled: the watch ended without removal. */
  phase: "exited" | "removed" | "stillInstalled";
  /** Why the app is still installed, when Windows said (packages). */
  message: string | null;
  /** Sift can look for what the uninstaller left behind. */
  leftovers: boolean;
}

// Junk cleaning (src-tauri/src/clean.rs).

export interface CleanedLocation {
  categoryId: string;
  label: string;
  /** Empty for the Recycle Bin. */
  path: string;
  outcome: Outcome;
  filesRemoved: number;
  bytesFreed: number;
  message: string | null;
}

export interface CleanReport {
  locations: CleanedLocation[];
  filesRemoved: number;
  bytesFreed: number;
  cancelled: boolean;
}

export interface CleanProgress {
  label: string;
  filesRemoved: number;
  bytesFreed: number;
}

export interface DuplicateGroup {
  size: number;
  sameName: boolean;
  potentialSavings: number;
  files: Hit[];
}

export interface DuplicateCandidates {
  groups: DuplicateGroup[];
  hiddenProtected: number;
}

export interface Verification {
  identical: number[][];
  hardLinks: number[][];
  unique: number[];
  skipped: { entryId: number; reason: string }[];
  bytesRead: number;
  cancelled: boolean;
}

export interface Bucket {
  label: string;
  files: number;
  bytes: number;
}

export interface Insights {
  totalFiles: number;
  totalBytes: number;
  byCategory: [Category, Bucket][];
  topExtensions: Bucket[];
  byAge: Bucket[];
  largestDirect: { hit: Hit; directBytes: number; directFiles: number }[];
  hiddenBytes: number;
  systemBytes: number;
  links: number;
  unreadableFolders: number;
}

export interface RuleInfo {
  rule: string;
  level: SafetyLevel;
  reason: string;
}

export interface AppError {
  /** e.g. "needs_admin": Windows refused because Sift isn't running as administrator. */
  code: string;
  message: string;
}

/** A scheduled task (src-tauri/src/tasks.rs). */
export interface ScheduledTask {
  /** Full path in Task Scheduler, e.g. `\Vendor\Updater`. */
  id: string;
  name: string;
  folder: string;
  description: string | null;
  publisher: string | null;
  enabled: boolean;
  running: boolean;
  /** When it runs, e.g. "At sign-in". Empty: only when started by hand or by an app. */
  triggers: string[];
  command: string | null;
  actionNote: string | null;
  targetPath: string | null;
  targetExists: boolean;
  runAs: string | null;
  highestPrivileges: boolean;
  hidden: boolean;
  /** Local time, "YYYY-MM-DDTHH:MM:SS". */
  lastRun: string | null;
  nextRun: string | null;
  lastResult: number | null;
  /** One of Windows' own tasks. */
  windows: boolean;
  safety: AppSafety;
}

export type ServiceStart = "automatic" | "delayed" | "manual" | "disabled" | "other";

/** A Windows service (src-tauri/src/services.rs). */
export interface ServiceItem {
  /** The service's key name. */
  id: string;
  name: string;
  description: string | null;
  publisher: string | null;
  start: ServiceStart;
  triggered: boolean;
  running: boolean;
  processId: number | null;
  command: string;
  targetPath: string | null;
  targetExists: boolean;
  account: string | null;
  sharedProcess: boolean;
  /** One of Windows' own services. */
  windows: boolean;
  safety: AppSafety;
}

export type IconRequest =
  | { kind: "extension"; value: string; large?: boolean }
  | { kind: "folder"; value?: string; large?: boolean }
  | { kind: "drive"; value: string; large?: boolean }
  | { kind: "file"; value: string; large?: boolean }
  | { kind: "location"; value: string; large?: boolean }
  | { kind: "package"; value: string; large?: boolean };

// Safe removal (src-tauri/src/removal.rs).

export type RemovalMode = "recycle" | "permanent";
/** ready: will be removed; review: needs confirmation; blocked: never; gone: already deleted. */
export type Verdict = "ready" | "review" | "blocked" | "gone";

export interface PlannedItem {
  entryId: number;
  name: string;
  path: string;
  kind: EntryKind;
  /** Bytes its removal frees. */
  size: number;
  /** Bytes in it that stay on disk under another name (hard links). */
  keptBytes: number;
  fileCount: number;
  safety: Safety;
  verdict: Verdict;
  reason: string | null;
}

export interface RemovalPlan {
  scanId: number;
  items: PlannedItem[];
  /** Bytes in ready and review items. */
  bytes: number;
  /** There is no Recycle Bin here (a phone). */
  permanentOnly: boolean;
}

export type Outcome = "removed" | "partial" | "skipped" | "failed";

export interface ItemResult {
  entryId: number;
  name: string;
  path: string;
  outcome: Outcome;
  bytesFreed: number;
  message: string | null;
}

export interface RemovalReport {
  mode: RemovalMode;
  results: ItemResult[];
  bytesFreed: number;
}

export interface RemovalLogEntry {
  atMs: number;
  path: string;
  kind: EntryKind;
  bytes: number;
  /** "uninstall": an app removed by its own uninstaller. */
  mode: RemovalMode | "uninstall";
  outcome: Outcome;
  message: string | null;
}

/** What the window's close button does (src-tauri/src/tray.rs). */
export type CloseAction = "ask" | "tray" | "exit";

/** Something the tray menu or the tray's quick panel asks the main window to do. */
export type TrayAction =
  | { kind: "open" }
  | { kind: "tab"; tab: string }
  | { kind: "scan"; root: string }
  | { kind: "scanAll" }
  | { kind: "scanFolder" }
  | { kind: "stopScan" };

/** Something as Windows reports it after a change, and the change's id in File > Change
 *  history (null when nothing needed changing). */
export interface Changed<T> {
  item: T;
  changeId: number | null;
}

/** Which part of Sift made a change (src-tauri/src/changes.rs). */
export type ChangeArea = "startup" | "tasks" | "services" | "uninstall" | "tweaks" | "system";

export interface ChangeSetInfo {
  id: number;
  atMs: number;
  area: ChangeArea | null;
  title: string;
  /** Windows restore point made before the change, if any. */
  restorePoint: number | null;
  undoneAtMs: number | null;
  /** What changed, one line each. */
  lines: string[];
}

/** "changedSince": something else changed the settings after Sift did; nothing was undone. */
export type UndoOutcome = { status: "done"; area: ChangeArea | null; title: string } | { status: "changedSince"; lines: string[] };

export type RestorePoint = { status: "created"; sequence: number } | { status: "off" };

// ---------------------------------------------------------------- tweaks (src-tauri/src/tweaks.rs)

export type TweakGroup = "explorer" | "taskbar" | "appearance" | "input" | "privacy" | "performance" | "system";
export type TweakState = "on" | "off" | "partly";
/** When a change takes effect, from soonest to latest. */
export type TweakApplies = "now" | "explorer" | "signOut" | "restart";

/** One registry setting a tweak changes, as text for the details pane. */
export interface TweakSetting {
  key: string;
  name: string;
  now: string;
  on: string;
  off: string;
}

export interface TweakItem {
  id: string;
  group: TweakGroup;
  name: string;
  description: string;
  state: TweakState;
  safety: AppSafety;
  applies: TweakApplies;
  forAllUsers: boolean;
  /** Why it can't be changed here, if it can't. */
  unavailable: string | null;
  settings: TweakSetting[];
}

export interface TweakChoice {
  id: string;
  on: boolean;
}

export interface TweakApplyReport {
  results: { id: string; ok: boolean; message: string | null }[];
  changeId: number | null;
  restorePoint: number | null;
  applies: TweakApplies | null;
  tweaks: TweakItem[];
}

// ---------------------------------------------------------------- System tab

/** A power plan (src-tauri/src/power.rs). */
export interface PowerPlan {
  id: string;
  name: string;
  description: string;
  active: boolean;
  /** False for a plan Windows ships that this PC doesn't list; it can be added. */
  added: boolean;
}

/** A power mode, on PCs that have them instead of several plans (src-tauri/src/power.rs). */
export interface PowerMode {
  id: string;
  name: string;
  description: string;
  /** Used when the PC is plugged in. */
  pluggedIn: boolean;
  onBattery: boolean;
}

export interface PowerInfo {
  plans: PowerPlan[];
  /** Null on a PC that uses power plans. */
  modes: PowerMode[] | null;
}

/** A network adapter's DNS servers (src-tauri/src/dns.rs). */
export interface DnsAdapter {
  id: string;
  name: string;
  device: string;
  connected: boolean;
  /** The servers Windows uses now, wherever they come from. */
  inUse: string[];
  /** The adapter's own servers; empty when it uses the network's. */
  own: string[];
  /** "automatic", a preset's id, or "custom". */
  choice: string;
}

export interface DnsPreset {
  id: string;
  name: string;
  description: string;
  servers: string[];
}

export interface DnsInfo {
  adapters: DnsAdapter[];
  presets: DnsPreset[];
}

export type DnsChoice = { kind: "automatic" } | { kind: "preset"; id: string } | { kind: "custom"; servers: string[] };

/** One of Windows' own settings windows or tools (src-tauri/src/panels.rs). */
export interface PanelItem {
  id: string;
  group: "controlPanel" | "tools";
  name: string;
  description: string;
  path: string;
}

/** When Windows installs updates (src-tauri/src/updates.rs). "custom": other delays than Sift's. */
export type UpdateMode = "default" | "delayed" | "custom";

export interface PolicyValue {
  key: string;
  name: string;
  value: string;
}

export interface UpdateSettings {
  mode: UpdateMode;
  featureDays: number;
  qualityDays: number;
  /** The delay values set now. */
  delays: PolicyValue[];
  /** Other update policies on this PC, which Sift leaves alone. */
  others: PolicyValue[];
  /** When a pause made in Windows Update ends; may be in the past. */
  pausedUntil: string | null;
  /** Why updates can't be delayed here, if they can't. */
  unavailable: string | null;
}

/** An optional Windows feature (src-tauri/src/features.rs). */
export interface FeatureItem {
  id: string;
  name: string;
  description: string;
  on: boolean;
  /** What to know before turning it on or off; needs a confirmation. */
  onWarning: string | null;
  offWarning: string | null;
}

/** One of Windows' own checks and repairs (src-tauri/src/repair.rs). */
export interface RepairItem {
  id: string;
  name: string;
  description: string;
  time: string;
  warning: string | null;
}

export interface RepairReport {
  ok: boolean;
  restart: boolean;
  /** What the Windows tools said. */
  lines: string[];
}

/** What an uninstalled app left behind (src-tauri/src/leftovers.rs). */
export type LeftoverKind = "folder" | "shortcut" | "registryKey" | "registryValue" | "task" | "service";

export interface Leftover {
  id: number;
  kind: LeftoverKind;
  location: string;
  /** Bytes, for folders and shortcuts. */
  size: number | null;
  /** "safe" or "review"; Protected items are never offered. */
  level: SafetyLevel;
  reason: string;
  /** Removing it needs administrator rights. */
  needsAdmin: boolean;
}

export interface LeftoverScan {
  appId: string;
  name: string;
  /** The app is still listed because its uninstaller is missing. */
  forced: boolean;
  items: Leftover[];
}

export interface LeftoverResult {
  id: number;
  outcome: "removed" | "skipped" | "failed";
  message: string | null;
}

export interface LeftoverRemoval {
  results: LeftoverResult[];
  /** Change history entry for the registry, service and task part, for Undo. */
  changeId: number | null;
  restorePoint: number | null;
  recycledBytes: number;
  /** Publisher folders and keys left empty and removed too. */
  alsoRemoved: string[];
}

export interface UninstalledApp {
  id: string;
  name: string;
  publisher: string | null;
  /** When Sift uninstalled it; for one uninstalled elsewhere, when its install was recorded. */
  atMs: number;
  /** Uninstalled outside Sift; known from a recorded install. */
  outside: boolean;
}

/** Install tracking (src-tauri/src/leftovers/tracking.rs). */
export interface TrackResult {
  /** Apps that appeared during the install; nothing is recorded without one. */
  apps: { id: string; name: string }[];
  /** What the install added. */
  items: { kind: LeftoverKind; location: string }[];
  saved: boolean;
}

export interface RecordedInstall {
  appId: string;
  atMs: number;
  /** How many things the install added. */
  items: number;
}

// ---------------------------------------------------------------- PC Setup (src-tauri/src/cmd_setup.rs)

/** Something Windows Update offers this PC (src-tauri/src/wu.rs). "upgrade": a new version of Windows. */
export interface UpdateItem {
  id: string;
  kind: "driver" | "update" | "upgrade";
  title: string;
  description: string;
  /** Windows Update lists it as optional. */
  optional: boolean;
  /** Firmware for the PC or a device. */
  firmware: boolean;
  /** Bytes; only for drivers. */
  size: number | null;
  /** Knowledge base articles, e.g. "KB5072033". */
  articles: string[];
  driver: { class: string; model: string; manufacturer: string; hardwareId: string; dateMs: number | null } | null;
}

/** A driver on this PC, other than Windows' own (src-tauri/src/drivers.rs). */
export interface InstalledDriver {
  name: string;
  class: string;
  provider: string;
  version: string;
  /** Null when the maker gave a placeholder. */
  dateMs: number | null;
  hardwareId: string;
  inf: string;
}

/** A device without a working driver. */
export interface ProblemDevice {
  id: string;
  name: string;
  code: number;
  reason: string;
}

export interface DriverList {
  drivers: InstalledDriver[];
  problems: ProblemDevice[];
}

export interface DriverBackup {
  folder: string;
  drivers: number;
}

export type SetupAppGroup = "runtime" | "browser" | "everyday" | "chat" | "media" | "gaming" | "developer";

/** An app Sift can install through winget (src-tauri/src/winget.rs). */
export interface SetupApp {
  id: string;
  name: string;
  group: SetupAppGroup;
  description: string;
  recommended: boolean;
  installed: boolean;
}

export interface AppUpdate {
  id: string;
  name: string;
  installed: string;
  available: string;
}

export interface AppsReport {
  apps: SetupApp[];
  updates: AppUpdate[];
}

/** A preinstalled app many people don't use (src-tauri/src/bloat.rs). */
export interface BloatItem {
  id: string;
  name: string;
  publisher: string;
  description: string;
  recommended: boolean;
  size: number | null;
  dataSize: number | null;
}
