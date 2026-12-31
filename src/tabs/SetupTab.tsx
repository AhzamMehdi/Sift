// PC Setup: drivers, Windows updates, apps, bloatware and settings, ticked in one list and
// done in one go. "Set up this PC" shows everything; the other sub tabs show one part each,
// and act on that part only (lib/setup.ts).
//
// Nothing goes online until the user clicks Check, and nothing changes until the dialog
// that lists what will happen is confirmed.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import { api, errorMessage } from "../lib/api";
import { appIcon, useShellIcon } from "../lib/icons";
import { formatCount, formatDay } from "../lib/format";
import { cantRun, check, isOpen, isTicked, loadLocal, runSetup, setupItems, tick, tickRecommended, toggleGroup, type SetupGroup, type SetupIcon, type SetupItem } from "../lib/setup";
import { notify, openContextMenu, runJob, setState, updateSettings, useApp, type AppState, type SetupView } from "../lib/store";
import type { InstalledDriver, ProblemDevice } from "../lib/types";
import { Dialog, InfoBar, PropRow, Splitter, ToolButton, ToolSep, usePaneWidth } from "../win/Controls";
import { G, Glyph, RowGlyph, StatusDot } from "../win/Glyph";
import { deviceGlyph } from "../win/glyphMaps";
import { ListView, type Column } from "../win/ListView";
import { JobBar } from "./JobBar";
import { DetailsFrame, openFolder, TabStatus, TabToolbar } from "./shared";
import { plural } from "./startupShared";

const GROUPS: Record<SetupGroup, { label: string; glyph: string; about: string; none: string; source: "windowsUpdates" | "setupApps" | "bloat" | "tweaks" }> = {
  drivers: {
    label: "Driver updates",
    glyph: G.chip,
    about: "New drivers from Windows Update, where Microsoft and the hardware's makers publish the ones that fit this PC. Graphics drivers can appear on the maker's own site earlier.",
    none: "Up to date",
    source: "windowsUpdates",
  },
  updates: { label: "Windows updates", glyph: G.sync, about: "Security and other updates for Windows and Microsoft programs.", none: "Up to date", source: "windowsUpdates" },
  apps: { label: "Apps to install", glyph: G.download, about: "Common apps, downloaded from their makers by winget, Windows' package manager.", none: "None", source: "setupApps" },
  appUpdates: {
    label: "App updates",
    glyph: G.refresh,
    about: "New versions of apps you have. None is ticked for you: a new major version can work differently, so tick the ones you want.",
    none: "Up to date",
    source: "setupApps",
  },
  bloat: {
    label: "Bloatware",
    glyph: G.delete,
    about: "Microsoft Store apps that came with Windows or the PC and that many people never open. Removing one deletes its data for your account. You can get it again from the Store.",
    none: "None found",
    source: "bloat",
  },
  shell: { label: "Taskbar, Start and File Explorer", glyph: G.taskbar, about: "Settings from the Tweaks tab that tidy up the taskbar, Start and File Explorer.", none: "Nothing to change", source: "tweaks" },
  optimize: {
    label: "Privacy, speed and clean-up",
    glyph: G.speedHigh,
    about: "Turns off ads, tips and suggestions, makes menus open faster, and cleans junk files. Apps that start with Windows are in the Startup tab: turning some off there helps a slow PC most.",
    none: "Nothing to change",
    source: "tweaks",
  },
};

const VIEWS: Record<SetupView, { groups: SetupGroup[]; action: string; check: string; online: boolean }> = {
  all: { groups: ["drivers", "updates", "apps", "bloat", "shell", "optimize", "appUpdates"], action: "Set up this PC", check: "Check this PC", online: true },
  drivers: { groups: ["drivers"], action: "Install", check: "Check for drivers", online: true },
  updates: { groups: ["updates"], action: "Install", check: "Check for updates", online: true },
  apps: { groups: ["apps", "appUpdates"], action: "Install", check: "Check apps", online: true },
  bloat: { groups: ["bloat"], action: "Remove", check: "Look again", online: false },
  optimize: { groups: ["shell", "optimize"], action: "Apply", check: "Look again", online: false },
};

type Row =
  | { kind: "group"; group: SetupGroup; items: SetupItem[] }
  | { kind: "heading"; id: string; label: string; count: number; about: string }
  | { kind: "item"; item: SetupItem }
  | { kind: "problem"; device: ProblemDevice }
  | { kind: "driver"; driver: InstalledDriver; index: number };

const rowKey = (r: Row) =>
  r.kind === "group" ? `group:${r.group}` : r.kind === "heading" ? `heading:${r.id}` : r.kind === "item" ? r.item.key : r.kind === "problem" ? `problem:${r.device.id}` : `driver:${r.index}`;

const CLASSES: Record<string, string> = {
  AUDIOPROCESSINGOBJECT: "Sound",
  BATTERY: "Battery",
  BIOMETRIC: "Fingerprint and face",
  BLUETOOTH: "Bluetooth",
  CAMERA: "Camera",
  DISPLAY: "Graphics",
  FIRMWARE: "Firmware",
  HDC: "Storage",
  HIDCLASS: "Input",
  IMAGE: "Camera",
  KEYBOARD: "Keyboard",
  MEDIA: "Sound",
  MONITOR: "Monitor",
  MOUSE: "Mouse and touchpad",
  MTD: "Card reader",
  NET: "Network",
  PRINTER: "Printer",
  SCSIADAPTER: "Storage",
  SOFTWARECOMPONENT: "Driver software",
  SYSTEM: "System",
  USB: "USB",
};
const className = (c: string) => CLASSES[c.toUpperCase()] ?? c;

/** An item's icon: the app's own, its logo, or a glyph. */
function ItemIcon({ icon, large = false }: { icon: SetupIcon; large?: boolean }) {
  const src = useShellIcon(icon.app ? appIcon(icon.app, large) : null);
  const size = large ? 32 : 16;
  if (src) return <img src={src} width={size} height={size} alt="" draggable={false} style={{ flexShrink: 0, objectFit: "contain" }} />;
  if (icon.logo) {
    // Mixed with the text colour, so dark logos show on dark and light ones on light.
    const color = icon.logo.color ? `color-mix(in srgb, ${icon.logo.color} 75%, var(--text))` : "var(--text)";
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden style={{ flexShrink: 0, padding: large ? 3 : 1 }}>
        <path d={icon.logo.path} fill={color} />
      </svg>
    );
  }
  return large ? <Glyph g={icon.glyph} size={24} style={{ width: 32, flexShrink: 0, textAlign: "center", color: "var(--text-2)" }} /> : <RowGlyph g={icon.glyph} />;
}

/** A tick box in a list row. Like Switch, not a tab stop: Space does the same. */
function Tick({ on, some, label, disabled, onToggle }: { on: boolean; some?: boolean; label: string; disabled?: boolean; onToggle: () => void }) {
  return (
    <input
      type="checkbox"
      tabIndex={-1}
      aria-label={label}
      checked={on}
      ref={(el) => {
        if (el) el.indeterminate = !on && !!some;
      }}
      disabled={disabled}
      onChange={onToggle}
      onDoubleClick={(e) => e.stopPropagation()}
    />
  );
}

export function SetupTab() {
  const view = useApp((s) => s.settings.setupView);
  return <SetupList key={view} view={view} />;
}

function SetupList({ view }: { view: SetupView }) {
  const { groups, action, check: checkLabel, online } = VIEWS[view];
  const windowsUpdates = useApp((s) => s.windowsUpdates);
  const drivers = useApp((s) => s.drivers);
  const setupApps = useApp((s) => s.setupApps);
  const bloat = useApp((s) => s.bloat);
  const tweaks = useApp((s) => s.tweaks);
  const junk = useApp((s) => s.junk);
  const apps = useApp((s) => s.apps);
  const marks = useApp((s) => s.setupMarks);
  const results = useApp((s) => s.setupResults);
  const job = useApp((s) => s.job);
  const runningScanId = useApp((s) => s.runningScanId);
  const auto = useApp((s) => s.settings.checkOnStart);
  const [selected, setSelected] = useState<string | null>(null);
  const [asking, setAsking] = useState<SetupItem[] | null>(null);
  const [width, dragWidth] = usePaneWidth(320);

  useEffect(() => {
    // A run that is going on keeps its results; it reads things again when it's done.
    if (job?.id !== "setup" && !hasLocal(view, { drivers, bloat, tweaks })) loadLocal(view);
    const onRefresh = () => loadLocal(view);
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const items = useMemo(
    () => setupItems({ windowsUpdates, drivers, setupApps, bloat, tweaks, junk, apps }).filter((i) => groups.includes(i.group)),
    [windowsUpdates, drivers, setupApps, bloat, tweaks, junk, apps, groups],
  );
  const rows = useMemo(() => {
    const out: Row[] = [];
    for (const group of groups) {
      // "Set up this PC" leaves out what's done already; the sub tabs show it.
      const its = items.filter((i) => i.group === group && (view !== "all" || !i.done || results[i.key]));
      out.push({ kind: "group", group, items: its });
      for (const item of its) out.push({ kind: "item", item });
    }
    if ((view === "drivers" || view === "all") && drivers.data?.problems.length) {
      const at = view === "drivers" ? out.length : out.findIndex((r) => r.kind === "group" && r.group === "updates");
      out.splice(
        at,
        0,
        { kind: "heading", id: "problems", label: "Devices without a working driver", count: drivers.data.problems.length, about: "Devices Windows reports a problem with. If Windows Update has a driver for one, it's under Driver updates; otherwise look on the PC's or device's maker's website." },
        ...drivers.data.problems.map<Row>((device) => ({ kind: "problem", device })),
      );
    }
    if (view === "drivers" && drivers.data) {
      out.push({ kind: "heading", id: "installed", label: "Installed drivers", count: drivers.data.drivers.length, about: "The drivers added to this PC. Windows' own aren't listed; they're updated with Windows." });
      drivers.data.drivers.forEach((driver, index) => out.push({ kind: "driver", driver, index }));
    }
    return out;
  }, [groups, items, view, results, drivers.data]);

  const ticked = items.filter((i) => isTicked(i, marks, results));
  const open = items.filter((i) => isOpen(i, results));
  const running = job?.id === "setup";
  const cant = cantRun({ job, runningScanId });
  const sel = rows.find((r) => rowKey(r) === selected) ?? null;

  const sources = { windowsUpdates, setupApps, bloat, tweaks };
  const loading = groups.some((g) => sources[GROUPS[g].source].loading);
  const errors = [...new Set(groups.map((g) => sources[GROUPS[g].source].error).concat(view === "drivers" ? drivers.error : null))].filter((e): e is string => !!e);

  const toggle = (r: Row) => {
    if (running) return;
    if (r.kind === "item" && isOpen(r.item, results)) tick([r.item], !isTicked(r.item, marks, results));
    if (r.kind === "group") toggleGroup(r.items);
  };

  const groupStatus = (r: Row & { kind: "group" }): ReactNode => {
    const src = sources[GROUPS[r.group].source];
    if (src.loading && !src.data) return "Checking…";
    if (src.error && !src.data) return "Couldn't check";
    if (!src.data) return "Not checked yet";
    const can = r.items.filter((i) => isOpen(i, results));
    if (can.length === 0) return r.items.length ? "All done" : GROUPS[r.group].none;
    return `${can.filter((i) => isTicked(i, marks, results)).length} of ${can.length} ticked`;
  };

  const columns: Column<Row>[] = [
    {
      key: "name",
      title: view === "drivers" ? "Device" : "Name",
      width: 330,
      render: (r) => {
        switch (r.kind) {
          case "group": {
            const can = r.items.filter((i) => isOpen(i, results));
            const on = can.filter((i) => isTicked(i, marks, results)).length;
            return (
              <>
                <Tick on={can.length > 0 && on === can.length} some={on > 0} label={`All of ${GROUPS[r.group].label}`} disabled={can.length === 0 || running} onToggle={() => toggle(r)} />
                <RowGlyph g={GROUPS[r.group].glyph} />
                <span className="truncate">{GROUPS[r.group].label}</span>
              </>
            );
          }
          case "heading":
            return (
              <>
                <RowGlyph g={r.id === "problems" ? G.warning : G.chip} />
                <span className="truncate">{r.label}</span>
              </>
            );
          case "item":
            return (
              <>
                <span className="w-[10px] shrink-0" />
                <Tick on={r.item.done || isTicked(r.item, marks, results) || !isOpen(r.item, results)} label={r.item.name} disabled={!isOpen(r.item, results) || running} onToggle={() => toggle(r)} />
                <ItemIcon icon={r.item.icon} />
                <span className="truncate">{r.item.name}</span>
                {r.item.caution && <Glyph g={G.warning} size={12} style={{ color: "var(--review)", flexShrink: 0 }} />}
              </>
            );
          case "problem":
            return (
              <>
                <span className="w-[10px] shrink-0" />
                <Glyph g={G.warning} size={14} style={{ color: "var(--review)", flexShrink: 0 }} />
                <span className="truncate">{r.device.name}</span>
              </>
            );
          case "driver":
            return (
              <>
                <span className="w-[10px] shrink-0" />
                <RowGlyph g={deviceGlyph(r.driver.class)} />
                <span className="truncate">{r.driver.name}</span>
              </>
            );
        }
      },
      tip: (r) => (r.kind === "item" ? (r.item.caution ?? r.item.name) : r.kind === "driver" ? r.driver.name : undefined),
    },
    {
      key: "note",
      title: view === "drivers" ? "Version" : "Details",
      width: 230,
      render: (r) => <span className="truncate">{r.kind === "item" ? r.item.note : r.kind === "driver" ? r.driver.version : ""}</span>,
      tip: (r) => (r.kind === "item" ? r.item.note : undefined),
    },
    {
      key: "status",
      title: "Status",
      width: 160,
      render: (r) => {
        if (r.kind === "group") return <span style={{ color: "var(--text-2)" }}>{groupStatus(r)}</span>;
        if (r.kind === "heading") return <span style={{ color: "var(--text-2)" }}>{formatCount(r.count)}</span>;
        if (r.kind === "problem") return "Needs a driver";
        if (r.kind === "driver") return formatDay(r.driver.dateMs);
        return <ItemStatus item={r.item} result={results[r.item.key]} />;
      },
    },
    {
      key: "about",
      title: view === "drivers" ? "Kind and maker" : "What it does",
      width: 420,
      render: (r) => (
        <span className="truncate" style={r.kind === "item" ? undefined : { color: "var(--text-2)" }}>
          {r.kind === "item" ? r.item.about : r.kind === "problem" ? r.device.reason : r.kind === "driver" ? `${className(r.driver.class)}, ${r.driver.provider}` : ""}
        </span>
      ),
      tip: (r) => (r.kind === "item" ? r.item.about : r.kind === "problem" ? r.device.reason : undefined),
    },
  ];

  const backUp = async () => {
    const r = await runJob("backup", "Copying this PC's drivers", api.backupDrivers);
    if (r) notify("info", `Copied ${plural(r.drivers, "driver")} to ${r.folder}.`, { label: "Open folder", run: () => openFolder(r.folder) });
  };

  return (
    <>
      <TabToolbar>
        <ToolButton glyph={online ? G.search : G.refresh} label={checkLabel} onClick={() => check(view)} disabled={loading || running} title={online ? "Goes online. Changes nothing." : "Look again. Changes nothing."} />
        <ToolButton
          glyph={view === "bloat" ? G.delete : G.play}
          label={ticked.length ? `${action} (${ticked.length})…` : `${action}…`}
          onClick={() => setAsking(ticked)}
          disabled={ticked.length === 0 || !!cant}
          title={cant ?? (ticked.length ? "See what will happen, then start" : "Tick something first")}
        />
        <ToolSep />
        <ToolButton glyph={G.check} label="Tick recommended" onClick={() => tickRecommended(items)} disabled={open.length === 0 || running} />
        <ToolButton glyph={G.clear} label="Untick all" onClick={() => tick(open, false)} disabled={ticked.length === 0 || running} />
        {view === "drivers" && (
          <>
            <ToolSep />
            <ToolButton glyph={G.copy} label="Back up drivers" onClick={() => void backUp()} disabled={!!job} title="Copy the drivers added to this PC into a new folder in Documents" />
          </>
        )}
        {(view === "drivers" || view === "updates") && (
          <ToolButton
            glyph={G.calendar}
            label="Check daily"
            pressed={auto}
            onClick={() => updateSettings({ checkOnStart: !auto })}
            title="When Sift opens, look for drivers and Windows updates once a day and say if there are any. Installs nothing by itself."
          />
        )}
        <ToolSep />
        <ToolButton glyph={G.history} label="Change history" showLabel={false} onClick={() => setState({ dialog: "changes" })} />
        {online && <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => loadLocal(view)} disabled={running} title="Refresh what's on this PC, without going online (F5)" />}
      </TabToolbar>
      <JobBar />
      {errors.map((e) => (
        <InfoBar key={e}>{e}</InfoBar>
      ))}
      <div className="flex min-h-0 flex-1">
        <ListView
          id={`setup-${view}`}
          ariaLabel="PC Setup"
          className="min-h-0 min-w-0 flex-1"
          columns={columns}
          rows={rows}
          rowKey={rowKey}
          selected={selected}
          onSelect={(r) => setSelected(rowKey(r))}
          onActivate={toggle}
          onKeyDown={(e, r) => {
            if (e.key !== " " || !r) return false;
            toggle(r);
            return true;
          }}
          onContextMenu={(r, e) =>
            r?.kind === "item" &&
            openContextMenu(e, [
              { label: isTicked(r.item, marks, results) ? "&Untick" : "&Tick", disabled: !isOpen(r.item, results) || running, onClick: () => toggle(r) },
              { label: `${action === "Set up this PC" ? "Do" : action} only &this…`, disabled: !isOpen(r.item, results) || !!cant, title: cant ?? undefined, onClick: () => setAsking([r.item]) },
            ])
          }
          rowClass={(r) => (r.kind === "group" || r.kind === "heading" ? "lv-group" : r.kind === "item" && !isOpen(r.item, results) ? "dim" : "")}
        />
        <Splitter direction="vertical" onDrag={dragWidth} />
        <DetailsFrame width={width}>
          <Details row={sel} view={view} results={results} />
        </DetailsFrame>
      </div>
      {asking && <RunDialog items={asking} action={action} view={view} onClose={() => setAsking(null)} />}
      <TabStatus>
        <div className="min-w-0 flex-1">{running ? "Setting up…" : loading ? "Checking…" : `${plural(open.length, "item")}, ${ticked.length} ticked`}</div>
      </TabStatus>
    </>
  );
}

function hasLocal(view: SetupView, s: Pick<AppState, "drivers" | "bloat" | "tweaks">) {
  if (view === "drivers") return !!s.drivers.data;
  if (view === "bloat") return !!s.bloat.data;
  if (view === "optimize") return !!s.tweaks.data;
  if (view === "all") return !!s.drivers.data && !!s.bloat.data && !!s.tweaks.data;
  return true;
}

function ItemStatus({ item, result }: { item: SetupItem; result: AppState["setupResults"][string] | undefined }) {
  switch (result?.status) {
    case "waiting":
      return <span style={{ color: "var(--text-2)" }}>Waiting</span>;
    case "running":
      return <span style={{ color: "var(--accent)" }}>Working…</span>;
    case "done":
      return <StatusDot on>Done</StatusDot>;
    case "restart":
      return <StatusDot on>Restart to finish</StatusDot>;
    case "failed":
      return (
        <span className="truncate" style={{ color: "var(--protected)" }} title={result.message}>
          Failed
        </span>
      );
  }
  if (item.done) return <StatusDot on>{item.tweak ? "On" : "Installed"}</StatusDot>;
  return item.recommended ? "Recommended" : null;
}

function Details({ row, view, results }: { row: Row | null; view: SetupView; results: AppState["setupResults"] }) {
  const box = "flex h-full flex-col overflow-y-auto p-3";
  const title = (t: string, icon: SetupIcon) => (
    <div className="flex items-center gap-3">
      <ItemIcon icon={icon} large />
      <div className="selectable min-w-0 break-words text-[13px] font-semibold">{t}</div>
    </div>
  );
  const line = "mt-3 border-t pt-2";
  if (!row)
    return (
      <div className={box} style={{ color: "var(--text-2)" }}>
        {view === "all" ? (
          <>
            <div>Sets up a new PC, or tidies up this one, in one go:</div>
            <ol className="mt-2 list-decimal pl-5">
              <li>
                <b>Check this PC</b> looks for drivers, updates and apps. It goes online and changes nothing.
              </li>
              <li>Tick what you want. The recommended items are ticked already.</li>
              <li>
                <b>Set up this PC</b> shows the list once more, can make a restore point, and does the rest by itself.
              </li>
            </ol>
          </>
        ) : view === "drivers" || view === "updates" || view === "apps" ? (
          `Click ${VIEWS[view].check} to look online. It changes nothing. Then tick what you want.`
        ) : (
          "Tick what you want. Nothing changes until you confirm it."
        )}
      </div>
    );
  if (row.kind === "group" || row.kind === "heading")
    return (
      <div className={box}>
        {title(row.kind === "group" ? GROUPS[row.group].label : row.label, { glyph: row.kind === "group" ? GROUPS[row.group].glyph : row.id === "problems" ? G.warning : G.chip })}
        <p className="mt-2">{row.kind === "group" ? GROUPS[row.group].about : row.about}</p>
      </div>
    );
  if (row.kind === "problem")
    return (
      <div className={box}>
        {title(row.device.name, { glyph: G.warning })}
        <p className="mt-2">{row.device.reason}</p>
        <div className={line} style={{ borderColor: "var(--line)" }}>
          <PropRow label="Problem code">{row.device.code}</PropRow>
          <PropRow label="Device id">
            <span className="break-all">{row.device.id}</span>
          </PropRow>
        </div>
        <button type="button" className="btn mt-3 self-start" onClick={() => void api.openPanel("device-manager").catch((e) => notify("error", errorMessage(e)))}>
          Open Device Manager
        </button>
      </div>
    );
  if (row.kind === "driver") {
    const d = row.driver;
    return (
      <div className={box}>
        {title(d.name, { glyph: deviceGlyph(d.class) })}
        <div className={line} style={{ borderColor: "var(--line)" }}>
          <PropRow label="Version">{d.version}</PropRow>
          <PropRow label="Date">{d.dateMs ? formatDay(d.dateMs) : "Not given by its maker"}</PropRow>
          <PropRow label="Kind">{className(d.class)}</PropRow>
          <PropRow label="Made by">{d.provider}</PropRow>
          <PropRow label="Driver file">{d.inf}</PropRow>
          {d.hardwareId && (
            <PropRow label="Hardware id">
              <span className="break-all">{d.hardwareId}</span>
            </PropRow>
          )}
        </div>
        <div className="mt-3" style={{ color: "var(--text-2)" }}>
          To go back to the driver before this one, open the device in Device Manager, then Driver &gt; Roll Back Driver.
        </div>
      </div>
    );
  }
  const i = row.item;
  const r = results[i.key];
  return (
    <div className={box}>
      {title(i.name, i.icon)}
      {i.about && <p className="mt-2">{i.about}</p>}
      {r?.status === "failed" && (
        <div className="mt-2 flex gap-[7px]">
          <Glyph g={G.error} size={14} style={{ marginTop: 2, color: "var(--protected)" }} />
          <span className="selectable min-w-0 break-words">{r.message}</span>
        </div>
      )}
      {i.caution && (
        <div className="mt-2 flex gap-[7px]">
          <Glyph g={G.warning} size={14} style={{ marginTop: 2, color: "var(--review)" }} />
          <span>{i.caution}</span>
        </div>
      )}
      <div className={line} style={{ borderColor: "var(--line)" }}>
        {i.facts.map(([label, value]) => (
          <PropRow key={label} label={label}>
            {value}
          </PropRow>
        ))}
      </div>
      <div className="mt-3" style={{ color: "var(--text-2)" }}>
        {i.tweak
          ? "Undo is in File > Change history."
          : i.group === "drivers"
            ? "To go back afterwards, use Roll Back Driver in Device Manager, or the restore point."
            : i.group === "apps" || i.group === "appUpdates"
              ? "Uninstall it any time in Installed Apps."
              : i.group === "bloat"
                ? "Removed for your account, with its data. Get it again from the Microsoft Store."
                : null}
      </div>
    </div>
  );
}

/** What is about to happen, item by item, and the last chance to say no. */
function RunDialog({ items, action, view, onClose }: { items: SetupItem[]; action: string; view: SetupView; onClose: () => void }) {
  const elevated = useApp((s) => s.system?.elevated ?? false);
  const hasDrivers = items.some((i) => i.group === "drivers");
  const [restore, setRestore] = useState(elevated);
  const [backup, setBackup] = useState(false);
  const [ack, setAck] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const careful = items.filter((i) => i.caution);
  const has = (...g: SetupGroup[]) => items.some((i) => g.includes(i.group));
  const groups = VIEWS.all.groups.filter((g) => has(g));

  const start = async () => {
    setError(null);
    if (restore) {
      setBusy(true);
      try {
        const r = await api.createRestorePoint();
        if (r.status === "off") {
          setError('System Protection is off, so Windows can\'t make a restore point. Untick "Create a restore point first" to go on without one. Nothing was changed.');
          return setBusy(false);
        }
      } catch (e) {
        setError(`${errorMessage(e)} Nothing was changed.`);
        return setBusy(false);
      }
    }
    onClose();
    void runSetup(items, hasDrivers && backup);
  };

  return (
    <Dialog
      title={view === "all" ? "Set up this PC" : `${action} ${plural(items.length, "item")}`}
      onClose={busy ? () => undefined : onClose}
      width={520}
      buttons={
        <>
          <button type="button" className="btn default" onClick={() => void start()} disabled={busy || (careful.length > 0 && !ack)}>
            {view === "all" ? "Start" : action}
          </button>
          <button type="button" className="btn" onClick={onClose} disabled={busy}>
            Cancel
          </button>
        </>
      }
    >
      <div className="max-h-[230px] overflow-y-auto rounded border px-[9px] py-[5px]" style={{ borderColor: "var(--line)" }} tabIndex={0}>
        {groups.map((g) => {
          const its = items.filter((i) => i.group === g);
          return (
            <div key={g} className="py-[4px]">
              <div className="flex items-center gap-[7px]">
                <RowGlyph g={GROUPS[g].glyph} />
                <b>{GROUPS[g].label}</b>
                <span style={{ color: "var(--text-2)" }}>{its.length}</span>
              </div>
              {its.map((i) => (
                <div key={i.key} className="flex items-center gap-[7px] py-[1px] pl-[23px]">
                  <ItemIcon icon={i.icon} />
                  <span className="min-w-0 flex-1 truncate" title={i.name}>
                    {i.name}
                  </span>
                  <span className="max-w-[200px] truncate" style={{ color: "var(--text-2)" }}>
                    {i.note}
                  </span>
                </div>
              ))}
            </div>
          );
        })}
      </div>
      {careful.length > 0 && (
        <div className="mt-[11px]">
          {careful.map((i) => (
            <div key={i.key} className="mt-1 flex gap-[9px]">
              <Glyph g={G.warning} size={14} style={{ color: "var(--review)", marginTop: 2 }} />
              <span>
                <b>{i.name}:</b> {i.caution}
              </span>
            </div>
          ))}
          <label className="mt-2 flex items-center gap-[7px]">
            <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} disabled={busy} />
            I've read this and want to go on
          </label>
        </div>
      )}
      <label className="mt-[11px] flex items-center gap-[7px]" title={elevated ? undefined : "Making a restore point needs administrator rights."}>
        <input type="checkbox" checked={restore} onChange={(e) => setRestore(e.target.checked)} disabled={busy || !elevated} />
        Create a restore point first
      </label>
      {hasDrivers && (
        <label className="mt-[5px] flex items-center gap-[7px]" title={elevated ? undefined : "Copying drivers needs administrator rights."}>
          <input type="checkbox" checked={backup} onChange={(e) => setBackup(e.target.checked)} disabled={busy || !elevated} />
          Copy this PC's drivers to Documents first (can take a few GB)
        </label>
      )}
      <div className="mt-[9px]" style={{ color: "var(--text-2)" }}>
        {busy ? (
          "Making a restore point. This can take a minute…"
        ) : (
          <>
            {has("bloat") && <div>Removing an app also deletes what you keep in it, for your account.</div>}
            {items.some((i) => i.key === "junk") && <div>Junk files are deleted permanently.</div>}
            {has("apps", "appUpdates", "updates", "drivers") && <div>Installing accepts the licence terms of each app and update. Close open apps first, and keep the PC plugged in.</div>}
            {has("drivers") && <div>The screen, sound or network can go off for a moment while its driver is replaced.</div>}
          </>
        )}
      </div>
      {error && (
        <p className="mt-[7px]" style={{ color: "var(--protected)" }}>
          {error}
        </p>
      )}
    </Dialog>
  );
}
