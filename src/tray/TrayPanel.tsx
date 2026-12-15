// The quick panel that opens when the tray icon is left-clicked: free space on each drive,
// a running scan, and shortcuts to the tools. It is a second, small window running this
// page (src-tauri/src/tray.rs creates it); every button asks the main window to act, so
// nothing here changes anything by itself.

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../lib/api";
import { formatBytes, formatCount } from "../lib/format";
import { reloadSettings, useApp } from "../lib/store";
import type { DriveInfo, ScanProgress, TrayAction } from "../lib/types";
import { driveLabel } from "../tabs/scanMenu";
import { ProgressBar } from "../win/Controls";
import { Face } from "../win/Face";
import { G, Glyph, ShellIcon } from "../win/Glyph";

/** Local drives with a size, as the tray menu lists them. */
const listed = (d: DriveInfo) => d.available && d.totalBytes != null && (d.driveType === "fixed" || d.driveType === "removable");

const act = (action: TrayAction) => void api.trayAction(action).catch(() => undefined);

export default function TrayPanel() {
  useApp((s) => s.dataVersion); // sizes follow the units setting
  const [drives, setDrives] = useState<DriveInfo[] | null>(null);
  const [scan, setScan] = useState<ScanProgress | null>(null);
  const [junk, setJunk] = useState<number | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const ready = useRef(false);

  const load = useCallback(() => {
    api
      .listDrives()
      .then((d) => setDrives(d.filter(listed)))
      .catch(() => setDrives([]));
    api.activeScan().then(setScan).catch(() => undefined);
    api
      .junkReport()
      .then((r) => setJunk(r ? r.categories.reduce((a, c) => a + c.bytes, 0) : null))
      .catch(() => undefined);
  }, []);

  // Theme, accent and units follow the main window's settings, also when they change.
  useEffect(() => {
    reloadSettings();
    const onStorage = (e: StorageEvent) => e.key === "sift.settings" && reloadSettings();
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  // Fresh data each time the panel opens; scan progress every second while it is open.
  useEffect(() => {
    let timer: number | undefined;
    load();
    const unlisten = [
      listen("tray-panel-shown", () => {
        load();
        window.clearInterval(timer);
        timer = window.setInterval(() => api.activeScan().then(setScan).catch(() => undefined), 1000);
        root.current?.focus();
      }),
      listen("tray-panel-hidden", () => window.clearInterval(timer)),
    ];
    return () => {
      window.clearInterval(timer);
      unlisten.forEach((p) => p.then((f) => f()).catch(() => undefined));
    };
  }, [load]);

  // The window takes the content's height. Once the drives are in, it may open.
  const loaded = drives != null;
  useLayoutEffect(() => {
    const el = root.current;
    if (!el || !loaded) return;
    const report = () => api.trayPanelSize(Math.ceil(el.getBoundingClientRect().height)).catch(() => undefined);
    const observer = new ResizeObserver(() => void report());
    observer.observe(el);
    if (!ready.current) {
      ready.current = true;
      void report().then(() => api.trayPanelReady().catch(() => undefined));
    }
    return () => observer.disconnect();
  }, [loaded]);

  // Escape closes it; browser keys and the page's right-click menu do nothing here.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const k = e.key.toLowerCase();
      if (k === "escape") void api.trayPanelHide().catch(() => undefined);
      else if (!(k === "f5" || k === "f7" || (e.ctrlKey && ["r", "p", "f", "g", "j", "u", "s"].includes(k)))) return;
      e.preventDefault();
    };
    const onContext = (e: MouseEvent) => e.preventDefault();
    window.addEventListener("keydown", onKey);
    window.addEventListener("contextmenu", onContext);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("contextmenu", onContext);
    };
  }, []);

  const scanning = scan != null;
  return (
    <div ref={root} className="tray-panel" tabIndex={-1} aria-label="Sift">
      <header className="tray-head">
        <span className="brand">
          <Face seed="sift" size={26} bob={false} />
          Sift
        </span>
        <button type="button" className="btn small default ml-auto" onClick={() => act({ kind: "open" })}>
          Open Sift
        </button>
      </header>

      {scan && (
        <section className="tray-card" aria-label="Scan in progress">
          <div className="flex items-center gap-[8px]">
            <span className="tray-strong min-w-0 flex-1 truncate">Scanning {scan.rootPath}</span>
            <button type="button" className="btn small" onClick={() => act({ kind: "stopScan" })}>
              <Glyph g={G.stop} size={12} />
              Stop
            </button>
          </div>
          <ProgressBar label="Scanning" />
          <span className="tray-sub">
            {formatCount(scan.files)} files, {formatBytes(scan.bytes)} so far
          </span>
        </section>
      )}

      <section className="tray-card" aria-label="Drives">
        <span className="tray-label">Drives</span>
        {drives == null ? (
          <span className="tray-sub">Reading drives…</span>
        ) : drives.length === 0 ? (
          <span className="tray-sub">No local drives found.</span>
        ) : (
          drives.map((d) => <DriveRow key={d.root} d={d} busy={scanning} />)
        )}
      </section>

      <section className="tray-tiles" aria-label="Tools">
        <Tile glyph={G.broom} label="Clean junk" sub={junk == null ? "Find junk files" : junk > 0 ? `${formatBytes(junk)} found` : "Nothing found"} tab="junk" />
        <Tile glyph={G.treemap} label="Disk Analyzer" sub="What uses space" tab="analyzer" />
        <Tile glyph={G.apps} label="Installed apps" sub="Uninstall apps" tab="apps" />
        <Tile glyph={G.startup} label="Startup" sub="Runs with Windows" tab="startup" />
        <Tile glyph={G.page} label="Large files" sub="Biggest files first" tab="large" />
        <Tile glyph={G.duplicates} label="Duplicates" sub="Copies of a file" tab="duplicates" />
      </section>

      <footer className="tray-foot">
        <button type="button" className="btn small" disabled={scanning} title={scanning ? "A scan is already running" : undefined} onClick={() => act({ kind: "scanAll" })}>
          <Glyph g={G.pc} size={12} />
          Scan all drives
        </button>
        <button type="button" className="btn small" title="Close Sift completely" onClick={() => void api.quit()}>
          <Glyph g={G.power} size={12} />
          Exit Sift
        </button>
      </footer>
    </div>
  );
}

function DriveRow({ d, busy }: { d: DriveInfo; busy: boolean }) {
  const total = d.totalBytes ?? 0;
  const used = total ? (d.usedBytes ?? 0) / total : 0;
  const low = used >= 0.9;
  const label = driveLabel(d);
  return (
    <div className="tray-drive">
      <ShellIcon req={{ kind: "drive", value: d.root }} size={20} fallback={G.drive} />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-[8px]">
          <span className="tray-strong truncate">{label}</span>
          <span className="tray-sub ml-auto whitespace-nowrap">
            {formatBytes(d.freeBytes)} free of {formatBytes(total)}
          </span>
        </div>
        <div className="tray-bar" role="img" aria-label={`${Math.round(used * 100)}% used${low ? ", low on space" : ""}`}>
          <span style={{ width: `${used * 100}%`, background: low ? "var(--protected)" : "var(--accent)" }} />
        </div>
      </div>
      <button type="button" className="btn small" disabled={busy} title={busy ? "A scan is already running" : `Scan ${label}`} onClick={() => act({ kind: "scan", root: d.root })}>
        Scan
      </button>
    </div>
  );
}

function Tile({ glyph, label, sub, tab }: { glyph: string; label: string; sub: string; tab: string }) {
  return (
    <button type="button" className="tray-tile" onClick={() => act({ kind: "tab", tab })}>
      <Glyph g={glyph} size={18} className="tray-tile-icon" />
      <span className="tray-strong truncate">{label}</span>
      <span className="tray-sub truncate">{sub}</span>
    </button>
  );
}
