// PC Setup: what there is to set up on this PC, what is ticked, and running it.
//
// Every item, whatever it is, becomes a SetupItem with a tick and a result. Running goes
// through the same Rust commands as the other tabs, one item at a time, so each is checked
// there again and has a result of its own, and one failing doesn't stop the rest.

import { api, errorMessage } from "./api";
import { formatBytes, formatDay } from "./format";
import { deviceGlyph, tweakGlyph } from "../win/glyphMaps";
import { G } from "../win/Glyph";
import { LOGOS, type Logo } from "./logos";
import {
  APPLIES_NOTE,
  applyTweaks,
  getState,
  loadApps,
  loadInto,
  loadTweaks,
  measureJunk,
  notify,
  setState,
  setTab,
  updateSettings,
  type AppState,
  type SetupResult,
  type SetupView,
} from "./store";
import type { InstalledApp, InstalledDriver, SetupAppGroup, UpdateItem } from "./types";

export type SetupGroup = "drivers" | "updates" | "apps" | "appUpdates" | "bloat" | "shell" | "optimize";

/** The app's own icon if it's on this PC, else its logo, else a glyph. */
export interface SetupIcon {
  glyph: string;
  app?: InstalledApp;
  logo?: Logo;
}

export interface SetupItem {
  key: string;
  group: SetupGroup;
  name: string;
  about: string;
  icon: SetupIcon;
  /** Short facts for the list, such as versions and sizes. */
  note: string;
  recommended: boolean;
  /** What to know before going on; needs a confirmation. */
  caution: string | null;
  /** Nothing to do: installed, or on already. */
  done: boolean;
  /** More facts for the details pane. */
  facts: [string, string][];
  /** The tweak's id. Tweaks are applied together, as one entry in the change history. */
  tweak?: string;
  run?: (onProgress: (percent: number) => void) => Promise<{ restart: boolean }>;
}

/** Tweaks PC Setup ticks to begin with. All are rated Generally safe. */
const RECOMMENDED_TWEAKS = new Set([
  "show-extensions",
  "hide-task-view",
  "end-task",
  "no-web-search",
  "start-no-recommendations",
  "advertising-id-off",
  "tailored-experiences-off",
  "tips-off",
  "no-suggested-apps",
  "lock-screen-tips-off",
  "no-feedback-requests",
  "faster-menus",
]);

export const APP_GROUPS: Record<SetupAppGroup, string> = {
  runtime: "Needed by games and apps",
  browser: "Browsers",
  everyday: "Everyday",
  chat: "Meetings and chat",
  media: "Photos, video and sound",
  gaming: "Games",
  developer: "For developers",
};

const APP_GLYPHS: Record<SetupAppGroup, string> = {
  runtime: G.package,
  browser: G.globe,
  everyday: G.apps,
  chat: G.message,
  media: G.media,
  gaming: G.game,
  developer: G.code,
};

/** The installed app a name from Sift's list stands for: "7-Zip" is "7-Zip 24.08 (x64)", and
 *  "Git" isn't "GitHub Desktop". Only used to show its icon. */
export function findApp(apps: InstalledApp[], name: string): InstalledApp | undefined {
  const plain = (s: string) => s.toLowerCase().replace(/^microsoft /, "").trim();
  const want = plain(name.replace(/ \([^)]*\)$/, ""));
  return apps.find((a) => {
    const has = plain(a.name);
    return has.startsWith(want) && !/^[\p{L}\p{N}]/u.test(has.slice(want.length)) && !!(a.packageFullName || a.displayIcon || a.foundIcon);
  });
}

/** The same for a name winget gave, which can be cut short with "…". */
const findListed = (apps: InstalledApp[], name: string) =>
  name.endsWith("…") ? apps.find((a) => a.name.startsWith(name.slice(0, -1))) : (apps.find((a) => sameText(a.name, name)) ?? findApp(apps, name));

const FIRMWARE =
  "This is firmware (such as the BIOS) for the PC or a device. Keep the PC plugged in and don't turn it off until it has restarted by itself. Firmware can't be undone with a restore point.";
const UPGRADE = "This installs a new version of Windows. It can take an hour or more and several restarts. Back up your files first.";

const sameText = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

/** The driver a device uses now, for an update to it. */
export function currentDriver(u: UpdateItem, drivers: InstalledDriver[]): InstalledDriver | null {
  const d = u.driver;
  if (!d) return null;
  return (
    drivers.find((x) => d.hardwareId !== "" && sameText(x.hardwareId, d.hardwareId)) ?? drivers.find((x) => d.model !== "" && sameText(x.name, d.model)) ?? null
  );
}

/** The version a driver update's title mentions. Windows Update has no field for it. */
export const titleVersion = (title: string) => title.match(/\d+(?:\.\d+){2,3}/g)?.pop() ?? null;

function driverItem(u: UpdateItem, drivers: InstalledDriver[]): SetupItem {
  const now = currentDriver(u, drivers);
  const d = u.driver;
  const to = titleVersion(u.title) ?? (d?.dateMs ? formatDay(d.dateMs) : "New");
  const older = now?.dateMs != null && d?.dateMs != null && d.dateMs < now.dateMs;
  const cautions = [
    u.firmware && FIRMWARE,
    older && `This driver is dated ${formatDay(d?.dateMs)}, older than the one this PC uses (${formatDay(now?.dateMs)}). Windows Update offers it anyway; keep yours unless the device has problems.`,
  ].filter((c): c is string => !!c);
  const facts: [string, string][] = [];
  if (d?.model) facts.push(["Device", d.model]);
  facts.push(["Installed now", now ? `${now.version}${now.dateMs ? `, ${formatDay(now.dateMs)}` : ""}` : "No driver of the maker's own"]);
  facts.push(["New driver", `${titleVersion(u.title) ?? "Version not given"}${d?.dateMs ? `, ${formatDay(d.dateMs)}` : ""}`]);
  if (d?.manufacturer) facts.push(["Made by", d.manufacturer]);
  if (u.size) facts.push(["Download", `Up to ${formatBytes(u.size)}`]);
  return {
    key: `wu:${u.id}`,
    group: "drivers",
    name: d?.model || u.title,
    icon: { glyph: u.firmware ? G.chip : deviceGlyph(d?.class ?? "") },
    about: u.title,
    note: now ? `${now.version} → ${to}` : to,
    recommended: cautions.length === 0,
    caution: cautions.join(" ") || null,
    done: false,
    facts,
    run: (p) => api.installWindowsUpdate(u.id, p),
  };
}

function updateItem(u: UpdateItem): SetupItem {
  const facts: [string, string][] = [["Kind", u.kind === "upgrade" ? "New version of Windows" : u.optional ? "Optional update" : "Update"]];
  if (u.articles.length) facts.push(["Article", u.articles.join(", ")]);
  return {
    key: `wu:${u.id}`,
    group: "updates",
    name: u.title,
    icon: { glyph: u.kind === "upgrade" ? G.pc : /\.NET/.test(u.title) ? G.code : /security|defender/i.test(u.title) ? G.shield : G.sync },
    about: u.description,
    note: u.kind === "upgrade" ? "New Windows version" : u.optional ? "Optional" : "",
    recommended: u.kind === "update" && !u.optional,
    caution: u.kind === "upgrade" ? UPGRADE : null,
    done: false,
    facts,
    run: (p) => api.installWindowsUpdate(u.id, p),
  };
}

/** Everything PC Setup can do here, from what has been read so far. */
export function setupItems(s: Pick<AppState, "windowsUpdates" | "drivers" | "setupApps" | "bloat" | "tweaks" | "junk" | "apps">): SetupItem[] {
  const installed = s.drivers.data?.drivers ?? [];
  const apps = s.apps.data ?? [];
  const items: SetupItem[] = (s.windowsUpdates.data ?? []).map((u) => (u.kind === "driver" ? driverItem(u, installed) : updateItem(u)));

  for (const a of s.setupApps.data?.apps ?? [])
    items.push({
      key: `app:${a.id}`,
      group: "apps",
      name: a.name,
      icon: { glyph: APP_GLYPHS[a.group], logo: LOGOS[a.id], app: a.installed ? findApp(apps, a.name) : undefined },
      about: a.description,
      note: APP_GROUPS[a.group],
      recommended: a.recommended,
      caution: null,
      done: a.installed,
      facts: [["winget id", a.id]],
      run: (p) => api.installApp(a.id, p),
    });
  for (const u of s.setupApps.data?.updates ?? [])
    items.push({
      key: `up:${u.id}`,
      group: "appUpdates",
      name: u.name,
      icon: { glyph: G.apps, logo: LOGOS[u.id], app: findListed(apps, u.name) },
      about: "",
      note: `${u.installed} → ${u.available}`,
      // Never by itself: a new major version can change how an app or a project works.
      recommended: false,
      caution: null,
      done: false,
      facts: [["Installed now", u.installed], ["New version", u.available], ["winget id", u.id]],
      run: (p) => api.updateApp(u.id, p),
    });

  for (const b of s.bloat.data ?? []) {
    const facts: [string, string][] = [];
    if (b.publisher) facts.push(["Made by", b.publisher]);
    if (b.size != null) facts.push(["Size", formatBytes(b.size)]);
    if (b.dataSize != null) facts.push(["Your data in it", formatBytes(b.dataSize)]);
    items.push({
      key: `bloat:${b.id}`,
      group: "bloat",
      name: b.name,
      icon: { glyph: G.apps, app: apps.find((a) => a.id === b.id) },
      about: b.description,
      note: formatBytes((b.size ?? 0) + (b.dataSize ?? 0)),
      recommended: b.recommended,
      caution: null,
      done: false,
      facts,
      run: async () => {
        await api.removeBloat(b.id);
        return { restart: false };
      },
    });
  }

  for (const t of s.tweaks.data ?? []) {
    // Review first tweaks stay in the Tweaks tab, with their explanations.
    if (t.safety.level !== "safe" || t.unavailable || !["taskbar", "explorer", "privacy", "performance"].includes(t.group)) continue;
    items.push({
      key: `tweak:${t.id}`,
      group: t.group === "taskbar" || t.group === "explorer" ? "shell" : "optimize",
      name: t.name,
      icon: { glyph: tweakGlyph(t) },
      about: t.description,
      note: t.group === "taskbar" ? "Taskbar and Start" : t.group === "explorer" ? "File Explorer" : t.group === "privacy" ? "Privacy" : "Performance",
      recommended: RECOMMENDED_TWEAKS.has(t.id),
      caution: null,
      done: t.state === "on",
      facts: [["Takes effect", { now: "Right away", explorer: "When Explorer restarts", signOut: "After signing out", restart: "After a restart" }[t.applies]]],
      tweak: t.id,
    });
  }

  const junk = junkToClean(s.junk.data);
  if (junk.bytes > 0)
    items.push({
      key: "junk",
      group: "optimize",
      name: "Clean junk files",
      icon: { glyph: G.broom },
      about: `Permanently deletes ${junk.names.join(", ").toLowerCase()}. Windows and apps make what they need again. The Recycle Bin is left alone.`,
      note: formatBytes(junk.bytes),
      recommended: true,
      caution: null,
      done: false,
      facts: [["Frees about", formatBytes(junk.bytes)]],
      run: async () => {
        const r = await api.cleanJunk(junk.ids, false, () => undefined);
        if (r.cancelled) throw { code: "cancelled", message: `Stopped after freeing ${formatBytes(r.bytesFreed)}.` };
        return { restart: false };
      },
    });
  return items;
}

/** Junk rated Generally safe, without the Recycle Bin: what's in it can still be wanted. */
function junkToClean(report: AppState["junk"]["data"]) {
  const safe = (report?.categories ?? []).filter((c) => c.level === "safe" && c.id !== "recycleBin" && c.bytes > 0);
  return { ids: safe.map((c) => c.id), names: safe.map((c) => c.name), bytes: safe.reduce((n, c) => n + c.bytes, 0) };
}

const finished = (r: SetupResult | undefined) => r?.status === "done" || r?.status === "restart";

/** Can it still be ticked? */
export const isOpen = (i: SetupItem, results: AppState["setupResults"]) => !i.done && !finished(results[i.key]);

export const isTicked = (i: SetupItem, marks: AppState["setupMarks"], results: AppState["setupResults"]) =>
  isOpen(i, results) && (marks[i.key] ?? i.recommended);

export function tick(items: SetupItem[], on: boolean) {
  setState({ setupMarks: { ...getState().setupMarks, ...Object.fromEntries(items.map((i) => [i.key, on])) } });
}

/** Tick or untick a whole group. Items with a caution are only ever ticked one by one. */
export function toggleGroup(items: SetupItem[]) {
  const { setupMarks, setupResults } = getState();
  const open = items.filter((i) => isOpen(i, setupResults));
  const plain = open.filter((i) => !i.caution);
  if (plain.some((i) => !isTicked(i, setupMarks, setupResults))) tick(plain, true);
  else tick(open, false);
}

/** Back to the recommended ticks. */
export function tickRecommended(items: SetupItem[]) {
  const marks = { ...getState().setupMarks };
  for (const i of items) delete marks[i.key];
  setState({ setupMarks: marks });
}

// ---------------------------------------------------------------- reading

/** Reading again clears results, and a run goes by them. It reads what it changed itself. */
const running = () => getState().job?.id === "setup";

/** Forget the results of items about to be read again. */
function forget(...prefixes: string[]) {
  setState({ setupResults: Object.fromEntries(Object.entries(getState().setupResults).filter(([k]) => !prefixes.some((p) => k.startsWith(p)))) });
}

export const loadDrivers = () => loadInto("drivers", api.drivers);

export const loadBloat = () => {
  forget("bloat:");
  return loadInto("bloat", api.bloat);
};

/** Ask Windows Update. Goes online. */
export async function checkUpdates() {
  if (running() || getState().windowsUpdates.loading) return;
  forget("wu:");
  await Promise.all([loadInto("windowsUpdates", api.checkUpdates), loadDrivers()]);
}

/** Ask winget. Goes online. */
export async function checkApps() {
  if (running() || getState().setupApps.loading) return;
  forget("app:", "up:");
  await loadInto("setupApps", api.checkApps);
}

/** What a view is made of that can be read without going online. */
export function loadLocal(view: SetupView) {
  if (running()) return;
  const all = view === "all";
  if (all || view === "drivers") void loadDrivers();
  if (all || view === "bloat") void loadBloat();
  if (all || view === "optimize") {
    forget("tweak:", "junk");
    void loadTweaks();
    void measureJunk();
  }
}

/** Everything a view shows, online parts included. */
export function check(view: SetupView) {
  if (view === "all" || view === "drivers" || view === "updates") void checkUpdates();
  if (view === "all" || view === "apps") void checkApps();
  if (view === "all" || view === "bloat") void loadBloat();
  if (view === "all" || view === "optimize") loadLocal("optimize");
}

export function openSetup(view: SetupView) {
  updateSettings({ setupView: view });
  setTab("setup");
}

const DAY = 86_400_000;

/** When Sift opens, if the user turned it on: look for drivers and updates once a day, and
 *  say so if there are any. Installs nothing. */
export async function checkOnStart() {
  const { settings } = getState();
  if (!settings.checkOnStart || Date.now() - settings.lastAutoCheck < DAY) return;
  await checkUpdates();
  const s = getState();
  // Offline, for example: try again next time, without a message nobody asked for.
  if (s.windowsUpdates.error) return;
  updateSettings({ lastAutoCheck: Date.now() });
  const found = setupItems(s).filter((i) => (i.group === "drivers" || i.group === "updates") && i.recommended);
  if (found.length === 0) return;
  const drivers = found.filter((i) => i.group === "drivers").length;
  const updates = found.length - drivers;
  const parts = [drivers && `${drivers} driver update${drivers === 1 ? "" : "s"}`, updates && `${updates} Windows update${updates === 1 ? "" : "s"}`].filter(Boolean);
  notify("info", `Windows Update has ${parts.join(" and ")} for this PC.`, { label: "Show", run: () => openSetup(drivers ? "drivers" : "updates") });
}

// ---------------------------------------------------------------- running

/** Settings first, then removals, then downloads. Drivers come last, because a new network
 *  or graphics driver can cut the connection or the picture for a moment. */
const ORDER: SetupGroup[] = ["shell", "optimize", "bloat", "apps", "appUpdates", "updates", "drivers"];

const VERB: Record<SetupGroup, string> = {
  shell: "Applying",
  optimize: "Doing",
  bloat: "Removing",
  apps: "Installing",
  appUpdates: "Updating",
  updates: "Installing",
  drivers: "Installing",
};

function setResult(keys: string[], result: SetupResult | null) {
  const next = { ...getState().setupResults };
  for (const k of keys) {
    if (result) next[k] = result;
    else delete next[k];
  }
  setState({ setupResults: next });
}

/** Why a run can't start now, if it can't. */
export function cantRun(s: Pick<AppState, "job" | "runningScanId">): string | null {
  if (s.job) return "Wait for what's running to finish.";
  if (s.runningScanId != null) return "Wait for the scan to finish.";
  return null;
}

/** Run the items, one after another. The restore point is made before this, by the dialog. */
export async function runSetup(chosen: SetupItem[], backUpDrivers: boolean) {
  const s = getState();
  if (cantRun(s) || chosen.length === 0) return;
  const items = [...chosen].sort((a, b) => ORDER.indexOf(a.group) - ORDER.indexOf(b.group));
  const tweaks = items.filter((i) => i.tweak);
  // Tweaks are one step; everything else is a step each.
  const steps: SetupItem[][] = [...(tweaks.length ? [tweaks] : []), ...items.filter((i) => !i.tweak).map((i) => [i])];

  let stopped = false;
  const stop = () => {
    stopped = true;
    // What can be stopped halfway: a download, or cleaning. Installs are left to finish.
    api.cancelWindowsUpdate().catch(() => undefined);
    api.cancelJunkClean().catch(() => undefined);
    const { job } = getState();
    if (job) setState({ job: { ...job, stopping: true } });
  };
  const show = (label: string, percent: number | null) => setState({ job: { id: "setup", label, percent, stop, stopping: stopped } });

  setResult(items.map((i) => i.key), { status: "waiting" });
  show("Setting up", 0);
  let backup: string | null = null;
  let applies = "";
  try {
    if (backUpDrivers) {
      show("Copying this PC's drivers", null);
      try {
        backup = (await api.backupDrivers(() => undefined)).folder;
      } catch (e) {
        // The user wanted a copy first, so without one the drivers stay as they are.
        setResult(
          items.filter((i) => i.group === "drivers").map((i) => i.key),
          { status: "failed", message: `Not installed, because the drivers couldn't be copied first. ${errorMessage(e)}` },
        );
      }
    }
    for (const [n, step] of steps.entries()) {
      if (stopped) break;
      const [first] = step;
      const keys = step.map((i) => i.key);
      if (getState().setupResults[first.key]?.status !== "waiting") continue;
      const label = first.tweak ? `Applying ${step.length === 1 ? first.name : `${step.length} settings`}` : `${VERB[first.group]} ${first.name}`;
      const at = (percent: number) => ((n + percent / 100) / steps.length) * 100;
      const text = `${label} (${n + 1} of ${steps.length})`;
      setResult(keys, { status: "running" });
      show(text, at(0));
      try {
        if (first.tweak) {
          const report = await applyTweaks(step.map((i) => ({ id: i.tweak!, on: true })), false, false);
          applies = report.applies ? APPLIES_NOTE[report.applies].trim() : "";
          for (const i of step) {
            const r = report.results.find((x) => x.id === i.tweak);
            setResult([i.key], r?.ok ? { status: "done" } : { status: "failed", message: r?.message ?? "Not changed." });
          }
        } else {
          const { restart } = await first.run!((p) => show(text, at(p)));
          setResult(keys, { status: restart ? "restart" : "done" });
        }
      } catch (e) {
        // Stopped by the user halfway: not done, but nothing went wrong either.
        setResult(keys, stopped && (e as { code?: string } | null)?.code === "cancelled" ? null : { status: "failed", message: errorMessage(e) });
      }
    }
  } finally {
    // Not reached because of Stop.
    setResult(items.map((i) => i.key).filter((k) => getState().setupResults[k]?.status === "waiting"), null);
    setState({ job: null });
  }
  report(items, stopped, backup, applies);

  // Lists in other tabs that this changed.
  const did = (...groups: SetupGroup[]) => items.some((i) => groups.includes(i.group) && finished(getState().setupResults[i.key]));
  if (did("apps", "appUpdates", "bloat")) void loadApps();
  if (did("drivers", "updates")) void loadDrivers();
  if (items.some((i) => i.key === "junk")) void measureJunk();
}

function report(items: SetupItem[], stopped: boolean, backup: string | null, applies: string) {
  const results = items.map((i) => getState().setupResults[i.key]);
  const count = (...s: SetupResult["status"][]) => results.filter((r) => r && s.includes(r.status)).length;
  const done = count("done", "restart");
  const failed = count("failed");
  const parts = [
    stopped ? `Stopped. ${done} of ${items.length} done.` : failed ? `${done} of ${items.length} done, ${failed} failed. Select one to see why.` : items.length === 1 ? `Done: ${items[0].name}.` : `All ${done} done.`,
    // A restart covers whatever the settings are waiting for.
    count("restart") > 0 ? "Restart the PC to finish." : applies,
    backup && `The driver copy is in ${backup}.`,
  ].filter(Boolean);
  notify(failed ? "error" : "info", parts.join(" "), getState().tab === "setup" ? undefined : { label: "Show", run: () => setTab("setup") });
}
