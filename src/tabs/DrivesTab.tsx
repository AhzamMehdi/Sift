// Drives: the overview. A summary group box and a "This PC"-style list of drives.

import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { formatAgo, formatBytes, formatCount } from "../lib/format";
import { measureJunk, openContextMenu, refreshDrives, scanAllDrives, setState, setTab, startScan, stopScan, useApp, setSelection } from "../lib/store";
import { breakdown } from "../lib/categories";
import type { DriveInfo, Entry, ScanSummary, SystemDetails } from "../lib/types";
import { SegmentBar, typeParts } from "../win/Charts";
import { ToolButton, ToolSep } from "../win/Controls";
import { G, ShellIcon } from "../win/Glyph";
import { ListView, type Column } from "../win/ListView";
import { MenuButton } from "../win/Menu";
import { TabStatus, TabToolbar, properties, reveal } from "./shared";
import { driveLabel, scanTargets } from "./scanMenu";

const TYPE_LABEL: Record<DriveInfo["driveType"], string> = {
  fixed: "Local disk",
  removable: "Removable disk",
  phone: "Phone",
  network: "Network drive",
  optical: "CD/DVD drive",
  ramDisk: "RAM disk",
  unknown: "Unknown",
};

function lastScanOf(scans: ScanSummary[], root: string) {
  return scans.find((s) => s.rootPath.toLowerCase() === root.toLowerCase() && s.status !== "running") ?? null;
}

export function DrivesTab() {
  const drives = useApp((s) => s.drives);
  const scans = useApp((s) => s.scans);
  const runningScanId = useApp((s) => s.runningScanId);
  const apps = useApp((s) => s.apps);
  const junk = useApp((s) => s.junk);
  const [selected, setSelected] = useState<string | null>(null);
  const [details, setDetails] = useState<SystemDetails | null>(null);

  useEffect(() => {
    api.systemDetails().then(setDetails).catch(() => undefined);
  }, []);
  useEffect(() => {
    const onRefresh = () => void refreshDrives();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);

  const list = drives ?? [];
  const available = list.filter((d) => d.available && d.totalBytes != null && d.driveType !== "phone");
  const total = available.reduce((a, d) => a + (d.totalBytes ?? 0), 0);
  const used = available.reduce((a, d) => a + (d.usedBytes ?? 0), 0);
  const visibleApps = apps.data?.filter((a) => !a.hiddenReason).length;
  const junkTotal = junk.data?.categories.reduce((a, c) => a + c.bytes, 0);
  const junkSafe = junk.data?.categories.filter((c) => c.level === "safe").reduce((a, c) => a + c.bytes, 0);
  const last = scans.find((s) => s.status !== "running") ?? null;
  const sel = list.find((d) => d.root === selected) ?? null;

  const open = (d: DriveInfo) => {
    const s = lastScanOf(scans, d.root);
    if (s && s.status !== "failed") {
      setState({ scanId: s.id });
      setTab("analyzer");
    } else if (d.available && runningScanId == null) {
      void startScan(d.root);
      setTab("analyzer");
    }
  };

  const menu = (d: DriveInfo) => {
    const s = lastScanOf(scans, d.root);
    return [
      { label: "&Open in Disk Analyzer", shortcut: "Enter", disabled: !s || s.status === "failed", onClick: () => open(d) },
      { label: s ? "&Rescan" : "&Scan", disabled: !d.available || runningScanId != null, onClick: () => void startScan(d.root).then(() => setTab("analyzer")) },
      { separator: true as const },
      { label: "Show in File &Explorer", disabled: !d.available || d.driveType === "phone", onClick: () => reveal(d.root) },
      { label: "P&roperties", shortcut: "Alt+Enter", disabled: !d.available || d.driveType === "phone", onClick: () => properties(d.root) },
    ];
  };

  const columns: Column<DriveInfo>[] = [
    {
      key: "name",
      title: "Name",
      width: 220,
      render: (d) => (
        <>
          <ShellIcon req={d.available && d.driveType !== "phone" ? { kind: "drive", value: d.root } : null} fallback={d.driveType === "phone" ? G.phone : G.drive} />
          <span className="truncate">{driveLabel(d)}</span>
        </>
      ),
    },
    { key: "type", title: "Type", width: 110, render: (d) => TYPE_LABEL[d.driveType] },
    { key: "fs", title: "File system", width: 80, render: (d) => d.filesystem ?? "" },
    { key: "total", title: "Total size", width: 90, align: "right", render: (d) => formatBytes(d.totalBytes) },
    { key: "free", title: "Free space", width: 90, align: "right", render: (d) => formatBytes(d.freeBytes) },
    {
      key: "usage",
      title: "Used",
      width: 260,
      render: (d) => {
        if (!d.available || !d.totalBytes) return <span className="truncate" title={d.error ?? undefined} style={{ color: "var(--text-2)" }}>{d.driveType === "phone" ? d.error : d.error ? "Not available" : ""}</span>;
        const frac = (d.usedBytes ?? 0) / d.totalBytes;
        const low = frac >= 0.9;
        return (
          <>
            <UsedBar drive={d} scan={lastScanOf(scans, d.root)} low={low} />
            <span className="num">{Math.round(frac * 100)}%</span>
            {low && <span style={{ color: "var(--text-2)" }}>Low space</span>}
          </>
        );
      },
    },
    {
      key: "scan",
      title: "Last scan",
      width: 200,
      render: (d) => {
        const s = lastScanOf(scans, d.root);
        if (!s) return <span style={{ color: "var(--text-3)" }}>Not scanned</span>;
        return (
          <span className="truncate">
            {s.status === "completed" ? formatAgo(s.finishedAtMs) : s.status === "cancelled" ? `Partial, ${formatAgo(s.finishedAtMs)}` : "Failed"}
            {s.status !== "failed" && `: ${formatBytes(s.totalSize)}`}
          </span>
        );
      },
    },
  ];

  return (
    <>
      <TabToolbar>
        <MenuButton glyph={G.scan} label="Scan" items={scanTargets()} disabled={runningScanId != null} />
        <ToolButton glyph={G.pc} label="Scan all drives" onClick={() => void scanAllDrives().then(() => setTab("analyzer"))} disabled={runningScanId != null} />
        <ToolButton glyph={G.stop} label="Stop" onClick={() => void stopScan()} disabled={runningScanId == null} />
        <ToolSep />
        <ToolButton glyph={G.treemap} label="Open in Disk Analyzer" onClick={() => sel && open(sel)} disabled={!sel || !lastScanOf(scans, sel.root)} />
        <ToolButton glyph={G.reveal} label="Show in Explorer" showLabel={false} onClick={() => sel && reveal(sel.root)} disabled={!sel?.available || sel.driveType === "phone"} />
        <ToolSep />
        <ToolButton glyph={G.broom} label="Measure junk" onClick={() => void measureJunk()} disabled={junk.loading} />
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void refreshDrives()} title="Refresh (F5)" />
      </TabToolbar>

      <div className="flex min-h-0 flex-1 flex-col" style={{ background: "var(--pane)" }}>
        <div className="grid gap-[11px] p-[11px]" style={{ gridTemplateColumns: "minmax(0,1fr) minmax(0,1fr)" }}>
          <fieldset className="group">
            <legend>This PC</legend>
            <Facts
              rows={[
                ["Computer", details?.computerName ?? ""],
                ["Windows", details ? `${details.osName} (build ${details.osBuild})` : ""],
                ["Permissions", details ? (details.elevated ? "Administrator" : "Standard user") : ""],
                ["Installed apps", apps.loading && visibleApps == null ? "Counting…" : visibleApps != null ? formatCount(visibleApps) : ""],
              ]}
            />
          </fieldset>
          <fieldset className="group">
            <legend>Storage</legend>
            <Facts
              rows={[
                ["Capacity", `${formatBytes(total)} on ${available.length} ${available.length === 1 ? "drive" : "drives"}`],
                ["Used", total ? `${formatBytes(used)} (${Math.round((used / total) * 100)}%)` : ""],
                ["Free", formatBytes(total - used)],
                [
                  "Junk found",
                  junk.loading && !junk.data ? (
                    "Measuring…"
                  ) : junk.data ? (
                    <>
                      {formatBytes(junkTotal ?? 0)}, of which {formatBytes(junkSafe ?? 0)} is generally safe.{" "}
                      <button type="button" className="link" onClick={() => setTab("junk")}>
                        Review
                      </button>
                    </>
                  ) : (
                    ""
                  ),
                ],
                ["Last scan", last ? `${last.rootPath}, ${formatAgo(last.finishedAtMs ?? last.startedAtMs)}` : "Never"],
              ]}
            />
          </fieldset>
        </div>
        <div className="px-[11px] pb-[4px]" style={{ color: "var(--text-2)" }}>
          Drives
        </div>
        <ListView
          id="drives"
          ariaLabel="Drives"
          className="min-h-0 flex-1"
          columns={columns}
          rows={list}
          rowKey={(d) => d.root}
          selected={selected}
          onSelect={(d) => {
            setSelected(d.root);
            setSelection(d.available ? { name: driveLabel(d), path: d.root } : null);
          }}
          onActivate={open}
          onContextMenu={(d, e) => d && openContextMenu(e, menu(d))}
          empty={drives == null ? "Detecting drives…" : "No drives found."}
        />
      </div>

      <TabStatus>
        <div>
          {list.length} {list.length === 1 ? "drive" : "drives"}
        </div>
        {sel && (
          <div className="min-w-0 flex-1">
            {driveLabel(sel)}: {sel.available ? `${formatBytes(sel.freeBytes)} free of ${formatBytes(sel.totalBytes)}` : (sel.error ?? "Not available")}
          </div>
        )}
      </TabStatus>
    </>
  );
}

/** How full a drive is; once it has been scanned, coloured by what fills it. */
function UsedBar({ drive: d, scan, low }: { drive: DriveInfo; scan: ScanSummary | null; low: boolean }) {
  const [root, setRoot] = useState<Entry | null>(null);
  const rootId = scan && scan.status !== "failed" ? scan.rootEntryId : null;
  useEffect(() => {
    let live = true;
    setRoot(null);
    if (rootId != null) api.details(rootId).then((x) => live && setRoot(x.entry)).catch(() => undefined);
    return () => {
      live = false;
    };
  }, [rootId, scan?.totalSize]);

  const used = d.usedBytes ?? 0;
  // The scan can differ from the drive's own figure: files change, some can't be read, and
  // compressed files take less than their size. Shares are fitted to the space really used.
  let parts = root ? typeParts(breakdown(root)) : [];
  const counted = parts.reduce((a, p) => a + p.bytes, 0);
  if (counted > used) parts = parts.map((p) => ({ ...p, bytes: (p.bytes / counted) * used }));
  else if (parts.length > 0) parts.push({ key: "rest", label: "Not in the scan", bytes: used - counted, color: "var(--text-3)" });
  if (parts.length === 0) parts = [{ key: "used", label: "Used", bytes: used, color: low ? "var(--protected)" : "var(--accent)" }];
  return <SegmentBar label="Used space" parts={parts} total={d.totalBytes ?? 0} />;
}

function Facts({ rows }: { rows: [string, React.ReactNode][] }) {
  return (
    <div className="grid grid-cols-[110px_1fr] gap-x-2 gap-y-[5px]">
      {rows.map(([k, v]) => (
        <div key={k} className="contents">
          <div style={{ color: "var(--text-2)" }}>{k}</div>
          <div className="selectable min-w-0 truncate">{v}</div>
        </div>
      ))}
    </div>
  );
}
