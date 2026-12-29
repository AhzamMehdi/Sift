// Installed Apps: what Windows lists under Installed apps (desktop apps and Microsoft Store
// and other packaged apps), plus sizes measured by scans or, for packages, when listed.
// Uninstall starts the app's own uninstaller, or for a package asks Windows to remove it
// (src-tauri/src/uninstall.rs): Protected apps are never uninstalled and Review first apps
// need a confirmation.

import { useEffect, useMemo, useState } from "react";
import { formatBytes, formatDay } from "../lib/format";
import { copyText, loadApps, openContextMenu, openInAnalyzer, openLeftovers, setState, uninstallApp, useApp, setSelection } from "../lib/store";
import type { AppSource, IconRequest, InstalledApp } from "../lib/types";
import { Dialog, EmptyState, InfoBar, PropRow, SearchField, Splitter, ToolButton, ToolSep, usePaneWidth } from "../win/Controls";
import { G, Glyph, SafetyIndicator, SafetyNote, ShellIcon } from "../win/Glyph";
import { ListView, type Column, SizeCell } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar, openFolder, reveal } from "./shared";

const isPackage = (a: InstalledApp) => a.packageFullName != null;

/** Prefer the size a scan actually measured; the registry estimate comes from the vendor and can
 *  be wrong. Packages are measured directly: their files plus the current user's data. */
export function appSize(a: InstalledApp) {
  if (isPackage(a)) return a.measuredSize == null && a.dataSize == null ? null : (a.measuredSize ?? 0) + (a.dataSize ?? 0);
  return a.measuredSize ?? a.estimatedSize ?? null;
}

function sizeTip(a: InstalledApp) {
  if (isPackage(a)) return `App files ${formatBytes(a.measuredSize)}, your data ${formatBytes(a.dataSize ?? 0)}, measured just now`;
  if (a.measuredSize != null) return "Measured from the install folder in your last scan";
  if (a.estimatedSize != null) return "Estimate reported by the app's installer";
  return undefined;
}

const SOURCE_LABELS: Record<AppSource, string> = {
  desktop: "Desktop app",
  store: "Microsoft Store",
  windows: "Windows",
  package: "App package",
};

const SOURCE_TIPS: Record<AppSource, string> = {
  desktop: "Installed with its own setup program",
  store: "A package from the Microsoft Store",
  windows: "A package that is part of Windows",
  package: "A package installed from outside the Microsoft Store",
};

function appIcon(a: InstalledApp, large = false): IconRequest | null {
  if (a.packageFullName) return { kind: "package", value: a.packageFullName, large };
  return a.displayIcon ? { kind: "location", value: a.displayIcon, large } : null;
}

/** Package folders sit in WindowsApps, which can't be listed: open them rather than select them. */
function openInstallFolder(a: InstalledApp) {
  if (!a.installLocation) return;
  if (isPackage(a)) openFolder(a.installLocation);
  else reveal(a.installLocation);
}

type SortKey = "name" | "publisher" | "source" | "installed" | "size" | "version" | "safety";
type Show = "all" | "desktop" | "packages";

/** Why Uninstall can't be used on this app, if it can't. */
function cantUninstall(a: InstalledApp): string | null {
  if (a.safety.level === "protected") return `Sift doesn't uninstall this app. ${a.safety.reason}`;
  if (isPackage(a) || a.uninstallerMissing) return null;
  if (!a.uninstallCommand && !a.windowsInstaller) return "No uninstaller is registered for this app, so it can't be uninstalled cleanly.";
  return null;
}

export function AppsTab() {
  const apps = useApp((s) => s.apps);
  const [query, setQuery] = useState("");
  const [showSystem, setShowSystem] = useState(false);
  const [show, setShow] = useState<Show>("all");
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "name", desc: false });
  const [selected, setSelected] = useState<string | null>(null);
  const [width, dragWidth] = usePaneWidth(320);
  const uninstalling = useApp((s) => s.uninstalling);
  const [confirm, setConfirm] = useState<InstalledApp | null>(null);
  /** Uninstall, or for an app whose uninstaller is missing, remove what's left of it. */
  const askUninstall = (a: InstalledApp) => {
    if (cantUninstall(a)) return;
    if (a.uninstallerMissing) openLeftovers(a.id);
    else setConfirm(a);
  };
  const uninstallLabel = (a: InstalledApp | null) => (a?.uninstallerMissing ? "Remove what's left…" : "Uninstall…");

  useEffect(() => {
    if (!apps.data && !apps.loading) void loadApps();
  }, [apps.data, apps.loading]);
  useEffect(() => {
    const onRefresh = () => void loadApps();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);

  const shown = (a: InstalledApp) => show === "all" || (show === "packages") === isPackage(a);
  const hiddenCount = (apps.data ?? []).filter((a) => a.hiddenReason && shown(a)).length;
  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = (apps.data ?? []).filter(
      (a) =>
        (showSystem || !a.hiddenReason) &&
        (show === "all" || (show === "packages") === isPackage(a)) &&
        (!q || a.name.toLowerCase().includes(q) || (a.publisher ?? "").toLowerCase().includes(q)),
    );
    const rank = { safe: 0, review: 1, protected: 2 };
    const val = (a: InstalledApp): string | number => {
      switch (sort.key) {
        case "publisher":
          return (a.publisher ?? "").toLowerCase();
        case "source":
          return SOURCE_LABELS[a.source];
        case "installed":
          return a.installedMs ?? 0;
        case "size":
          return appSize(a) ?? -1;
        case "version":
          return a.version ?? "";
        case "safety":
          return rank[a.safety.level];
        default:
          return a.name.toLowerCase();
      }
    };
    return [...list].sort((x, y) => {
      const a = val(x);
      const b = val(y);
      const c = typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b), undefined, { numeric: true });
      return sort.desc ? -c : c;
    });
  }, [apps.data, query, showSystem, show, sort]);

  const sel = rows.find((a) => a.id === selected) ?? null;
  useEffect(() => {
    setSelection(sel?.installLocation ? { name: sel.name, path: sel.installLocation } : null);
  }, [sel]);

  const menu = (a: InstalledApp) => [
    {
      label: a.uninstallerMissing ? "&Remove what's left…" : "&Uninstall…",
      shortcut: "Del",
      disabled: !!cantUninstall(a),
      title: cantUninstall(a) ?? undefined,
      onClick: () => askUninstall(a),
    },
    { separator: true as const },
    { label: "Open install &folder", disabled: !a.installLocation, onClick: () => openInstallFolder(a) },
    ...(isPackage(a)
      ? [{ label: "Open &data folder", disabled: !a.dataLocation, onClick: () => a.dataLocation && openFolder(a.dataLocation) }]
      : [
          {
            label: "Show in Disk &Analyzer",
            disabled: a.measuredEntryId == null,
            onClick: () => a.measuredScanId != null && a.measuredEntryId != null && openInAnalyzer(a.measuredScanId, a.measuredEntryId),
          },
        ]),
    { separator: true as const },
    { label: "Copy &name", onClick: () => void copyText(a.name) },
    isPackage(a)
      ? { label: "Copy &package name", onClick: () => a.packageFullName && void copyText(a.packageFullName) }
      : { label: "Copy uninstall &command", disabled: !a.uninstallCommand, onClick: () => a.uninstallCommand && void copyText(a.uninstallCommand) },
  ];

  const biggest = rows.reduce((m, a) => Math.max(m, appSize(a) ?? 0), 0);
  const columns: Column<InstalledApp>[] = [
    {
      key: "name",
      title: "Name",
      width: 280,
      render: (a) => (
        <>
          <ShellIcon req={appIcon(a)} fallback={G.apps} />
          <span className="truncate">{a.name}</span>
        </>
      ),
      tip: (a) => a.name,
    },
    { key: "publisher", title: "Publisher", width: 160, render: (a) => <span className="truncate">{a.publisher ?? ""}</span> },
    { key: "source", title: "Source", width: 120, render: (a) => <span className="truncate">{SOURCE_LABELS[a.source]}</span>, tip: (a) => SOURCE_TIPS[a.source] },
    { key: "installed", title: "Installed on", width: 100, render: (a) => formatDay(a.installedMs), tip: (a) => (a.installedFromKeyTime ? "Estimated from the registry entry's date" : undefined) },
    {
      key: "size",
      title: "Size",
      width: 150,
      align: "right",
      render: (a) => <SizeCell bytes={appSize(a)} max={biggest} />,
      tip: sizeTip,
    },
    { key: "version", title: "Version", width: 110, render: (a) => <span className="truncate">{a.version ?? ""}</span> },
    { key: "safety", title: "Safety", width: 110, render: (a) => <SafetyIndicator level={a.safety.level} reason={a.safety.reason} /> },
  ];

  const total = rows.reduce((s, a) => s + (appSize(a) ?? 0), 0);

  return (
    <>
      <TabToolbar>
        <span title={sel ? (cantUninstall(sel) ?? "") : ""} className="inline-flex">
          <ToolButton glyph={G.delete} label={uninstallLabel(sel)} onClick={() => sel && askUninstall(sel)} disabled={!sel || !!cantUninstall(sel)} />
        </span>
        <ToolButton glyph={G.broom} label="Leftovers…" onClick={() => openLeftovers(null)} title="Look for what uninstalled apps left behind" />
        <ToolButton
          glyph={G.play}
          label="Track an install…"
          onClick={() => setState({ dialog: "trackInstall" })}
          title="Record what an app's installer adds, so uninstalling it later leaves nothing behind"
        />
        <ToolSep />
        <ToolButton glyph={G.reveal} label="Open install folder" onClick={() => sel && openInstallFolder(sel)} disabled={!sel?.installLocation} />
        <ToolButton
          glyph={G.treemap}
          label="Show in Disk Analyzer"
          onClick={() => sel?.measuredScanId != null && sel.measuredEntryId != null && openInAnalyzer(sel.measuredScanId, sel.measuredEntryId)}
          disabled={sel?.measuredEntryId == null}
        />
        <ToolSep />
        <span className="tb-label">Show:</span>
        <select className="combo" value={show} onChange={(e) => setShow(e.target.value as Show)} aria-label="Show">
          <option value="all">All apps</option>
          <option value="desktop">Desktop apps</option>
          <option value="packages">Store and packaged apps</option>
        </select>
        <label className="flex items-center gap-[6px] whitespace-nowrap px-1">
          <input type="checkbox" checked={showSystem} onChange={(e) => setShowSystem(e.target.checked)} />
          Show system components and updates
        </label>
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void loadApps()} title="Refresh (F5)" />
        <span className="flex-1" />
        <SearchField value={query} onChange={setQuery} placeholder="Search apps (Ctrl+F)" />
      </TabToolbar>
      {apps.error && <InfoBar>{apps.error}</InfoBar>}
      {!apps.data ? (
        <EmptyState glyph={G.apps} title={apps.loading ? "Reading installed apps…" : "Installed apps could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="apps"
            ariaLabel="Installed apps"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(a) => a.id}
            selected={selected}
            onSelect={(a) => setSelected(a.id)}
            sort={sort}
            onSort={(key, desc) => setSort({ key: key as SortKey, desc })}
            onContextMenu={(a, e) => a && openContextMenu(e, menu(a))}
            onActivate={openInstallFolder}
            onKeyDown={(e, a) => {
              if (e.key !== "Delete" || !a) return false;
              askUninstall(a);
              return true;
            }}
            empty={query ? "No apps match your search." : "No apps found."}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>{sel ? <AppDetails app={sel} running={uninstalling.includes(sel.id)} /> : <div className="p-3" style={{ color: "var(--text-2)" }}>Select an app to see its details.</div>}</DetailsFrame>
        </div>
      )}
      {confirm && <UninstallDialog app={confirm} onClose={() => setConfirm(null)} />}

      <TabStatus>
        <div>
          {rows.length === 1 ? "1 app" : `${rows.length} apps`}
          {!showSystem && hiddenCount > 0 ? `, ${hiddenCount} hidden` : ""}
        </div>
        <div className="min-w-0 flex-1">{formatBytes(total)} in total</div>
      </TabStatus>
    </>
  );
}

function AppDetails({ app: a, running }: { app: InstalledApp; running: boolean }) {
  return (
    <div className="flex h-full flex-col overflow-y-auto p-3">
      {running && (
        <div className="mb-3 flex gap-[7px]" style={{ color: "var(--text-2)" }}>
          <Glyph g={G.info} size={14} />
          <span>{isPackage(a) ? "Windows is removing this app. This list updates when it's gone." : "Its uninstaller is running. Follow its steps; this list updates when the app is gone."}</span>
        </div>
      )}
      {a.uninstallerMissing && !running && (
        <div className="mb-3 flex gap-[7px]" style={{ color: "var(--text-2)" }}>
          <Glyph g={G.info} size={14} />
          <span>
            Its uninstaller is missing, so it can't be uninstalled the usual way.{" "}
            <button type="button" className="link" onClick={() => openLeftovers(a.id)}>
              Remove what's left…
            </button>
          </span>
        </div>
      )}
      <div className="flex items-center gap-3">
        <ShellIcon req={appIcon(a, true)} size={32} fallback={G.apps} />
        <div className="min-w-0">
          <div className="selectable break-words text-[13px] font-semibold">{a.name}</div>
          <div style={{ color: "var(--text-2)" }}>{a.publisher ?? "Unknown publisher"}</div>
        </div>
      </div>
      {isPackage(a) ? <PackageProps app={a} /> : <DesktopProps app={a} />}
      <div className="mt-3">
        <SafetyNote level={a.safety.level} reason={a.safety.reason} />
      </div>
    </div>
  );
}

const ARCHITECTURES: Record<string, string> = { x86: "32-bit", x64: "64-bit", arm: "ARM", arm64: "ARM64", neutral: "Any" };
const mono = { fontFamily: "var(--mono)", fontSize: 11 } as const;

function PackageProps({ app: a }: { app: InstalledApp }) {
  return (
    <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
      <PropRow label="Version">{a.version ?? "Not reported"}</PropRow>
      <PropRow label="Source">{SOURCE_TIPS[a.source]}</PropRow>
      <PropRow label="Installed on">{formatDay(a.installedMs)}</PropRow>
      <PropRow label="App files">{a.measuredSize != null ? formatBytes(a.measuredSize) : "Not measured"}</PropRow>
      <PropRow label="Your data">
        {a.dataSize != null ? formatBytes(a.dataSize) : "None"}
        {a.dataLocation && (
          <>
            {" "}
            <button type="button" className="link" onClick={() => a.dataLocation && openFolder(a.dataLocation)}>
              Open
            </button>
          </>
        )}
      </PropRow>
      <PropRow label="Location">{a.installLocation ?? "Not reported"}</PropRow>
      <PropRow label="Installed for">Your account</PropRow>
      <PropRow label="Architecture">{ARCHITECTURES[a.architecture] ?? "Not reported"}</PropRow>
      {a.hiddenReason && <PropRow label="Hidden">{a.hiddenReason}</PropRow>}
      {a.comments && <PropRow label="Description">{a.comments}</PropRow>}
      <PropRow label="Package">
        <span className="break-all" style={mono}>
          {a.packageFullName}
        </span>
      </PropRow>
    </div>
  );
}

function DesktopProps({ app: a }: { app: InstalledApp }) {
  const recorded = useApp((s) => s.recordedInstalls[a.id]);
  return (
    <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
      <PropRow label="Version">{a.version ?? "Not reported"}</PropRow>
      {recorded && (
        <PropRow label="Install recorded">
          {formatDay(recorded.atMs)} ({recorded.items === 1 ? "1 thing" : `${recorded.items} things`} added)
        </PropRow>
      )}
      <PropRow label="Installed on">
        {formatDay(a.installedMs)}
        {a.installedFromKeyTime && <span style={{ color: "var(--text-2)" }}> (estimated)</span>}
      </PropRow>
      <PropRow label="Reported size">{a.estimatedSize != null ? formatBytes(a.estimatedSize) : "Not reported"}</PropRow>
      <PropRow label="Measured size">
        {a.measuredSize != null ? (
          <>
            {formatBytes(a.measuredSize)}{" "}
            <button type="button" className="link" onClick={() => a.measuredScanId != null && a.measuredEntryId != null && openInAnalyzer(a.measuredScanId, a.measuredEntryId)}>
              Show
            </button>
          </>
        ) : (
          "Not in a saved scan"
        )}
      </PropRow>
      <PropRow label="Location">{a.installLocation ?? "Not reported"}</PropRow>
      <PropRow label="Installed for">{a.scope === "allUsers" ? "All users" : "Current user"}</PropRow>
      <PropRow label="Architecture">{ARCHITECTURES[a.architecture] ?? "Not reported"}</PropRow>
      <PropRow label="Installer">{a.windowsInstaller ? "Windows Installer (MSI)" : "Program's own setup"}</PropRow>
      {a.hiddenReason && <PropRow label="Hidden">{a.hiddenReason}</PropRow>}
      <PropRow label="Uninstall">
        <span className="break-all" style={mono}>
          {a.uninstallCommand ?? "No uninstaller registered"}
        </span>
      </PropRow>
      <PropRow label="Registry">
        <span className="break-all" style={mono}>
          {a.registryKey}
        </span>
      </PropRow>
      {(a.aboutUrl || a.helpLink) && <PropRow label="Web">{a.aboutUrl ?? a.helpLink}</PropRow>}
    </div>
  );
}

/** Confirm an uninstall. The app's own uninstaller, or Windows for a package, does the work. */
function UninstallDialog({ app: a, onClose }: { app: InstalledApp; onClose: () => void }) {
  const [ack, setAck] = useState(false);
  const [busy, setBusy] = useState(false);
  const review = a.safety.level === "review";
  const run = async () => {
    setBusy(true);
    await uninstallApp(a, ack);
    onClose();
  };
  return (
    <Dialog
      title="Uninstall"
      onClose={busy ? () => undefined : onClose}
      width={480}
      buttons={
        <>
          <button type="button" className="btn" onClick={() => void run()} disabled={busy || (review && !ack)}>
            {busy ? "Starting…" : "Uninstall"}
          </button>
          <button type="button" className="btn default" onClick={onClose} disabled={busy}>
            Cancel
          </button>
        </>
      }
    >
      <div className="flex gap-[11px]">
        <ShellIcon req={appIcon(a, true)} size={32} fallback={G.apps} />
        <div className="min-w-0">
          <div>
            Uninstall <b>{a.name}</b>?
          </div>
          <div style={{ color: "var(--text-2)" }}>
            {isPackage(a) ? (
              <>
                Windows removes the app for your account, as Settings does, with its data on this PC
                {a.dataSize ? ` (${formatBytes(a.dataSize)})` : ""}. This can't be undone{a.source === "store" ? ", but you can get the app again from the Microsoft Store" : ""}.
              </>
            ) : (
              <>
                Sift starts the app's own {a.windowsInstaller ? "Windows Installer uninstall" : "uninstaller"}. Follow its steps to finish, or cancel there.
                {a.scope === "allUsers" && " Windows may ask for administrator permission."}
              </>
            )}
          </div>
        </div>
      </div>
      <div className="mt-[11px]">
        <PropRow label="Publisher">{a.publisher ?? "Unknown"}</PropRow>
        <PropRow label="Source">{SOURCE_LABELS[a.source]}</PropRow>
        <PropRow label="Version">{a.version ?? "Not reported"}</PropRow>
        <PropRow label="Size">{appSize(a) != null ? formatBytes(appSize(a)) : "Not reported"}</PropRow>
      </div>
      <div className="mt-[11px]">
        <SafetyNote level={a.safety.level} reason={a.safety.reason} />
      </div>
      {review && (
        <label className="mt-[11px] flex items-center gap-[7px]">
          <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} disabled={busy} />
          I've checked this app and want to uninstall it
        </label>
      )}
    </Dialog>
  );
}
