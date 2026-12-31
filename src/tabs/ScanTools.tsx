// Tools that analyse a saved scan: Large Files, Duplicates, Empty Folders and Insights.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import { api, errorMessage } from "../lib/api";
import { CATEGORY_LABELS, CATEGORY_VARS, FILE_CATEGORIES } from "../lib/categories";
import { formatBytes, formatCount, formatDate, percent } from "../lib/format";
import { iconForEntry, useTypeName } from "../lib/icons";
import { openContextMenu, openInAnalyzer, setTab, updateSettings, useApp, setSelection } from "../lib/store";
import type { Category, DuplicateCandidates, Hit, HitList, Insights, Verification } from "../lib/types";
import { EmptyState, InfoBar, Splitter, ToolButton, ToolSep, usePaneWidth } from "../win/Controls";
import { G, SafetyIndicator, ShellIcon } from "../win/Glyph";
import { Columns, SegmentBar, typeParts } from "../win/Charts";
import { ListView, ProportionBar, type Column, SizeCell } from "../win/ListView";
import { DetailsFrame, EntryDetailsPane, ScanPicker, TabStatus, TabToolbar, entryMenu, reveal, useCurrentScan } from "./shared";

const folderOf = (p: string) => p.slice(0, Math.max(3, p.lastIndexOf("\\")));

function NoScan({ toolbar }: { toolbar: ReactNode }) {
  return (
    <>
      {toolbar}
      <EmptyState glyph={G.treemap} title="This tool needs a saved scan">
        Scan a drive first.{" "}
        <button type="button" className="link" onClick={() => setTab("drives")}>
          Go to Drives
        </button>
      </EmptyState>
    </>
  );
}

function ProtectedToggle() {
  const include = useApp((s) => s.settings.includeProtected);
  return (
    <label className="flex items-center gap-[6px] whitespace-nowrap px-1" title="Protected items are Windows, boot and security files that should never be removed">
      <input type="checkbox" checked={include} onChange={(e) => updateSettings({ includeProtected: e.target.checked })} />
      Show protected items
    </label>
  );
}

/** Re-run `load` when the scan, data or its own inputs change; refresh on F5. */
function useScanQuery<T>(scanId: number | null, load: (id: number) => Promise<T>, deps: unknown[]) {
  const dataVersion = useApp((s) => s.dataVersion);
  const [data, setData] = useState<T | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);
  useEffect(() => {
    if (scanId == null) return;
    let stale = false;
    setLoading(true);
    setError(null);
    load(scanId)
      .then((d) => !stale && setData(d))
      .catch((e) => !stale && setError(errorMessage(e)))
      .finally(() => !stale && setLoading(false));
    return () => {
      stale = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scanId, dataVersion, nonce, ...deps]);
  useEffect(() => {
    const onRefresh = () => setNonce((n) => n + 1);
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);
  return { data, loading, error, reload: () => setNonce((n) => n + 1) };
}

function TypeCell({ hit }: { hit: Hit }) {
  const name = useTypeName(hit.entry.kind === "file" ? hit.entry.extension : null);
  return <span className="truncate">{hit.entry.kind === "directory" ? "File folder" : (name ?? "")}</span>;
}

function hitColumns(extra: Column<Hit>[] = []): Column<Hit>[] {
  return [
    {
      key: "name",
      title: "Name",
      width: 260,
      render: (h) => (
        <>
          <ShellIcon req={iconForEntry(h.entry)} />
          <span className="truncate">{h.entry.name}</span>
        </>
      ),
      tip: (h) => h.path,
    },
    ...extra,
    { key: "folder", title: "Folder", width: 320, render: (h) => <span className="truncate">{folderOf(h.path)}</span>, tip: (h) => folderOf(h.path) },
    { key: "modified", title: "Date modified", width: 140, render: (h) => formatDate(h.entry.modifiedMs) },
    { key: "safety", title: "Safety", width: 110, render: (h) => (h.entry.safety ? <SafetyIndicator level={h.entry.safety.level} reason={h.entry.safety.reason} /> : null) },
  ];
}

function useSelection(hits: Hit[] | undefined) {
  const [selected, setSelected] = useState<number | null>(null);
  const sel = hits?.find((h) => h.entry.id === selected) ?? null;
  useEffect(() => {
    setSelection(sel ? { name: sel.entry.name, path: sel.path, entryId: sel.entry.id } : null);
  }, [sel]);
  return [selected, setSelected, sel] as const;
}

function HitsWithDetails({ id, hits, scanId, columns, empty, selected, onSelect }: {
  id: string;
  hits: Hit[];
  scanId: number;
  columns: Column<Hit>[];
  empty: string;
  selected: number | null;
  onSelect: (id: number) => void;
}) {
  const showDetails = useApp((s) => s.settings.showDetails);
  const [width, dragWidth] = usePaneWidth(300);
  return (
    <div className="flex min-h-0 flex-1">
      <ListView
        id={id}
        ariaLabel="Results"
        className="min-h-0 min-w-0 flex-1"
        columns={columns}
        rows={hits}
        rowKey={(h) => h.entry.id}
        selected={selected}
        onSelect={(h) => onSelect(h.entry.id)}
        onActivate={(h) => openInAnalyzer(scanId, h.entry.id)}
        onContextMenu={(h, e) => h && openContextMenu(e, entryMenu(h.entry, h.path, { scanId }))}
        empty={empty}
      />
      {showDetails && (
        <>
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            <EntryDetailsPane entryId={selected} scanId={scanId} />
          </DetailsFrame>
        </>
      )}
    </div>
  );
}

// ------------------------------------------------------------------ Large Files

const SIZE_STEPS = [
  [10 << 20, "10 MB"],
  [100 << 20, "100 MB"],
  [500 << 20, "500 MB"],
  [1 << 30, "1 GB"],
] as const;

export function LargeFilesTab() {
  const scan = useCurrentScan();
  const include = useApp((s) => s.settings.includeProtected);
  const [minSize, setMinSize] = useState<number>(100 << 20);
  const [category, setCategory] = useState<Category | null>(null);
  const q = useScanQuery<HitList>(scan?.id ?? null, (id) => api.largeFiles(id, minSize, category, 500, include), [minSize, category, include]);
  const [selected, setSelected, sel] = useSelection(q.data?.hits);
  const toolbar = (
    <TabToolbar>
      <span className="tb-label">Scan:</span>
      <ScanPicker />
      <ToolSep />
      <span className="tb-label">At least:</span>
      <select className="combo" value={minSize} onChange={(e) => setMinSize(Number(e.target.value))} aria-label="Minimum size">
        {SIZE_STEPS.map(([v, l]) => (
          <option key={v} value={v}>
            {l}
          </option>
        ))}
      </select>
      <span className="tb-label">Type:</span>
      <select className="combo" value={category ?? ""} onChange={(e) => setCategory((e.target.value || null) as Category | null)} aria-label="File type">
        <option value="">All types</option>
        {FILE_CATEGORIES.map((c) => (
          <option key={c} value={c}>
            {CATEGORY_LABELS[c]}
          </option>
        ))}
      </select>
      <ProtectedToggle />
      <ToolSep />
      <ToolButton glyph={G.reveal} label="Show in Explorer" disabled={!sel} onClick={() => sel && reveal(sel.path)} />
      <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={q.reload} title="Refresh (F5)" />
    </TabToolbar>
  );
  if (!scan) return <NoScan toolbar={toolbar} />;
  const hits = q.data?.hits ?? [];
  const total = hits.reduce((a, h) => a + h.entry.size, 0);
  const biggest = hits.reduce((m, h) => Math.max(m, h.entry.size), 0);
  return (
    <>
      {toolbar}
      {q.error && <InfoBar>{q.error}</InfoBar>}
      <HitsWithDetails
        id="large"
        hits={hits}
        scanId={scan.id}
        selected={selected}
        onSelect={setSelected}
        columns={hitColumns([
          { key: "size", title: "Size", width: 150, align: "right", render: (h) => <SizeCell bytes={h.entry.size} max={biggest} color={`var(${CATEGORY_VARS[h.entry.category]})`} /> },
          { key: "type", title: "Type", width: 150, render: (h) => <TypeCell hit={h} /> },
        ])}
        empty={q.loading ? "Searching…" : `No files of at least ${SIZE_STEPS.find(([v]) => v === minSize)?.[1]} in this scan.`}
      />
      <TabStatus>
        <div>
          {q.loading ? "Searching…" : `${formatCount(hits.length)} files${q.data?.truncated ? " (largest shown)" : ""}`}
        </div>
        <div>{formatBytes(total)} in total</div>
        {q.data && q.data.hiddenProtected > 0 && <div className="min-w-0 flex-1">{formatCount(q.data.hiddenProtected)} protected files hidden</div>}
      </TabStatus>
    </>
  );
}

// ------------------------------------------------------------------ Empty Folders

export function EmptyFoldersTab() {
  const scan = useCurrentScan();
  const include = useApp((s) => s.settings.includeProtected);
  const q = useScanQuery<HitList>(scan?.id ?? null, (id) => api.emptyFolders(id, 5000, include), [include]);
  const [selected, setSelected] = useSelection(q.data?.hits);
  const toolbar = (
    <TabToolbar>
      <span className="tb-label">Scan:</span>
      <ScanPicker />
      <ToolSep />
      <ProtectedToggle />
      <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={q.reload} title="Refresh (F5)" />
    </TabToolbar>
  );
  if (!scan) return <NoScan toolbar={toolbar} />;
  const hits = q.data?.hits ?? [];
  return (
    <>
      {toolbar}
      <InfoBar kind="info">
        These folders contain no files at any depth. Some apps create empty folders on purpose and expect them to exist, so check the safety column before removing any.
      </InfoBar>
      {q.error && <InfoBar>{q.error}</InfoBar>}
      <HitsWithDetails
        id="empty"
        hits={hits}
        scanId={scan.id}
        selected={selected}
        onSelect={setSelected}
        columns={hitColumns([{ key: "sub", title: "Subfolders", width: 80, align: "right", render: (h) => formatCount(h.entry.dirCount) }])}
        empty={q.loading ? "Searching…" : "No empty folders found."}
      />
      <TabStatus>
        <div>{q.loading ? "Searching…" : `${formatCount(hits.length)} empty folders${q.data?.truncated ? " (first 5,000 shown)" : ""}`}</div>
        {q.data && q.data.hiddenProtected > 0 && <div className="min-w-0 flex-1">{formatCount(q.data.hiddenProtected)} in protected locations hidden</div>}
      </TabStatus>
    </>
  );
}

// ------------------------------------------------------------------ Duplicates

type DupRow =
  | { type: "group"; key: string; index: number; size: number; count: number; savings: number; sameName: boolean }
  | { type: "file"; key: string; index: number; hit: Hit };

type GroupState = { verifying?: boolean; progress?: number; result?: Verification; error?: string };

export function DuplicatesTab() {
  const scan = useCurrentScan();
  const include = useApp((s) => s.settings.includeProtected);
  const [minSize, setMinSize] = useState<number>(10 << 20);
  const q = useScanQuery<DuplicateCandidates>(scan?.id ?? null, (id) => api.duplicates(id, minSize, 200, include), [minSize, include]);
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [states, setStates] = useState<Record<number, GroupState>>({});
  const [selected, setSelected] = useState<string | null>(null);
  const [width, dragWidth] = usePaneWidth(300);
  const showDetails = useApp((s) => s.settings.showDetails);

  useEffect(() => {
    setStates({});
    setExpanded(new Set());
  }, [q.data]);

  const groups = q.data?.groups ?? [];
  const rows = useMemo(() => {
    const out: DupRow[] = [];
    groups.forEach((g, index) => {
      out.push({ type: "group", key: `g${index}`, index, size: g.size, count: g.files.length, savings: g.potentialSavings, sameName: g.sameName });
      if (expanded.has(index)) g.files.forEach((hit) => out.push({ type: "file", key: `f${hit.entry.id}`, index, hit }));
    });
    return out;
  }, [groups, expanded]);
  const sel = rows.find((r) => r.key === selected) ?? null;
  const selGroup = sel ? sel.index : null;
  const busy = Object.values(states).some((s) => s.verifying);

  useEffect(() => {
    setSelection(sel?.type === "file" ? { name: sel.hit.entry.name, path: sel.hit.path, entryId: sel.hit.entry.id } : null);
  }, [sel]);

  const toggle = (i: number) => {
    const next = new Set(expanded);
    if (next.has(i)) next.delete(i);
    else next.add(i);
    setExpanded(next);
  };

  const verify = async (i: number) => {
    if (!scan) return;
    const g = groups[i];
    setStates((s) => ({ ...s, [i]: { verifying: true, progress: 0 } }));
    setExpanded((e) => new Set(e).add(i));
    try {
      const result = await api.verifyDuplicates(
        scan.id,
        g.files.map((f) => f.entry.id),
        (done, total) => setStates((s) => ({ ...s, [i]: { ...s[i], verifying: true, progress: total ? done / total : 0 } })),
      );
      setStates((s) => ({ ...s, [i]: { result } }));
    } catch (e) {
      setStates((s) => ({ ...s, [i]: { error: errorMessage(e) } }));
    }
  };

  const groupStatus = (i: number): string => {
    const st = states[i];
    if (!st) return "Same size, not compared";
    if (st.verifying) return `Comparing… ${Math.round((st.progress ?? 0) * 100)}%`;
    if (st.error) return st.error;
    const r = st.result!;
    if (r.cancelled) return "Comparison stopped";
    const sets = r.identical.length;
    if (sets === 0 && r.hardLinks.length > 0) return "Hard links to one file (no space to gain)";
    if (sets === 0) return "Contents differ";
    const copies = r.identical.reduce((a, s) => a + s.length, 0);
    return sets === 1 ? `${copies} identical copies` : `${sets} sets of identical copies`;
  };

  const fileStatus = (i: number, id: number): string => {
    const r = states[i]?.result;
    if (!r) return "";
    const skipped = r.skipped.find((s) => s.entryId === id);
    if (skipped) return skipped.reason;
    if (r.hardLinks.some((s) => s.includes(id) && s[0] !== id)) return "Hard link (same physical file)";
    const set = r.identical.findIndex((s) => s.includes(id));
    if (set >= 0) return r.identical.length > 1 ? `Identical (set ${set + 1})` : "Identical";
    if (r.unique.includes(id)) return "Different contents";
    return "";
  };

  const columns: Column<DupRow>[] = [
    {
      key: "name",
      title: "Name",
      width: 300,
      render: (r) =>
        r.type === "group" ? (
          <>
            <span
              className="expander"
              onMouseDown={(e) => {
                e.stopPropagation();
                toggle(r.index);
              }}
            >
              <span className="glyph" style={{ fontSize: 8 }}>{expanded.has(r.index) ? G.chevronDownSmall : G.chevronRightSmall}</span>
            </span>
            <span className="truncate">
              {r.count} files of {formatBytes(r.size)}
              {r.sameName ? `: ${groups[r.index].files[0].entry.name}` : ""}
            </span>
          </>
        ) : (
          <>
            <span style={{ width: 22, flexShrink: 0 }} />
            <ShellIcon req={iconForEntry(r.hit.entry)} />
            <span className="truncate">{r.hit.entry.name}</span>
          </>
        ),
      tip: (r) => (r.type === "file" ? r.hit.path : undefined),
    },
    {
      key: "save",
      title: "Could free",
      width: 90,
      align: "right",
      render: (r) => {
        if (r.type !== "group") return null;
        const res = states[r.index]?.result;
        // After a comparison, count only the copies proven identical.
        if (res && !res.cancelled) return formatBytes(res.identical.reduce((a, set) => a + (set.length - 1) * r.size, 0));
        return formatBytes(r.savings);
      },
      tip: (r) => (r.type === "group" ? (states[r.index]?.result ? "Verified by comparing contents" : "If every file in the group turns out identical") : undefined),
    },
    {
      key: "status",
      title: "Status",
      width: 220,
      render: (r) => <span className="truncate">{r.type === "group" ? groupStatus(r.index) : fileStatus(r.index, r.hit.entry.id)}</span>,
    },
    { key: "folder", title: "Folder", width: 300, render: (r) => (r.type === "file" ? <span className="truncate">{folderOf(r.hit.path)}</span> : null) },
    { key: "modified", title: "Date modified", width: 140, render: (r) => (r.type === "file" ? formatDate(r.hit.entry.modifiedMs) : null) },
    {
      key: "safety",
      title: "Safety",
      width: 110,
      render: (r) => (r.type === "file" && r.hit.entry.safety ? <SafetyIndicator level={r.hit.entry.safety.level} reason={r.hit.entry.safety.reason} /> : null),
    },
  ];

  const toolbar = (
    <TabToolbar>
      <span className="tb-label">Scan:</span>
      <ScanPicker />
      <ToolSep />
      <span className="tb-label">At least:</span>
      <select className="combo" value={minSize} onChange={(e) => setMinSize(Number(e.target.value))} aria-label="Minimum size">
        {[
          [1 << 20, "1 MB"],
          [10 << 20, "10 MB"],
          [100 << 20, "100 MB"],
          [1 << 30, "1 GB"],
        ].map(([v, l]) => (
          <option key={v} value={v}>
            {l}
          </option>
        ))}
      </select>
      <ProtectedToggle />
      <ToolSep />
      <ToolButton glyph={G.completed} label="Compare contents" onClick={() => selGroup != null && void verify(selGroup)} disabled={selGroup == null || busy} title="Compare the selected group byte for byte" />
      <ToolButton glyph={G.stop} label="Stop" onClick={() => void api.cancelVerification()} disabled={!busy} />
      <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={q.reload} title="Refresh (F5)" />
    </TabToolbar>
  );
  if (!scan) return <NoScan toolbar={toolbar} />;
  const savings = groups.reduce((a, g) => a + g.potentialSavings, 0);
  return (
    <>
      {toolbar}
      <InfoBar kind="info">Files are grouped by identical size. Select a group and choose Compare contents to check them byte for byte. Online-only OneDrive files are never downloaded.</InfoBar>
      {q.error && <InfoBar>{q.error}</InfoBar>}
      <div className="flex min-h-0 flex-1">
        <ListView
          id="duplicates"
          ariaLabel="Duplicate candidates"
          className="min-h-0 min-w-0 flex-1"
          columns={columns}
          rows={rows}
          rowKey={(r) => r.key}
          selected={selected}
          onSelect={(r) => setSelected(r.key)}
          onActivate={(r) => (r.type === "group" ? toggle(r.index) : openInAnalyzer(scan.id, r.hit.entry.id))}
          onKeyDown={(e, r) => {
            if (r?.type === "group" && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
              const open = expanded.has(r.index);
              if ((e.key === "ArrowRight") !== open) toggle(r.index);
              return true;
            }
            return false;
          }}
          onContextMenu={(r, e) =>
            r &&
            openContextMenu(
              e,
              r.type === "group"
                ? [
                    { label: "&Compare contents", disabled: busy, onClick: () => void verify(r.index) },
                    { label: expanded.has(r.index) ? "C&ollapse" : "E&xpand", onClick: () => toggle(r.index) },
                  ]
                : entryMenu(r.hit.entry, r.hit.path, { scanId: scan.id }),
            )
          }
          empty={q.loading ? "Looking for files with identical sizes…" : "No candidates found at this size."}
        />
        {showDetails && (
          <>
            <Splitter direction="vertical" onDrag={dragWidth} />
            <DetailsFrame width={width}>
              <EntryDetailsPane entryId={sel?.type === "file" ? sel.hit.entry.id : null} scanId={scan.id} />
            </DetailsFrame>
          </>
        )}
      </div>
      <TabStatus>
        <div>{q.loading ? "Searching…" : `${formatCount(groups.length)} groups`}</div>
        <div className="min-w-0 flex-1">Up to {formatBytes(savings)} if every group turned out identical</div>
      </TabStatus>
    </>
  );
}

// ------------------------------------------------------------------ Insights

export function InsightsTab() {
  const scan = useCurrentScan();
  const q = useScanQuery<Insights>(scan?.id ?? null, (id) => api.insights(id), []);
  const toolbar = (
    <TabToolbar>
      <span className="tb-label">Scan:</span>
      <ScanPicker />
      <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={q.reload} title="Refresh (F5)" />
    </TabToolbar>
  );
  if (!scan) return <NoScan toolbar={toolbar} />;
  const d = q.data;
  return (
    <>
      {toolbar}
      {q.error && <InfoBar>{q.error}</InfoBar>}
      {!d ? (
        <EmptyState glyph={G.chart} title={q.loading ? "Analyzing the scan…" : "No insights yet"} />
      ) : (
        <div className="min-h-0 flex-1 overflow-y-auto p-[11px]" style={{ background: "var(--pane)", opacity: q.loading ? 0.6 : 1 }}>
          <div className="grid items-start gap-[11px]" style={{ gridTemplateColumns: "repeat(auto-fit, minmax(420px, 1fr))" }}>
            <fieldset className="group">
              <legend>Space by file type</legend>
              <div className="mb-[9px] flex">
                <SegmentBar label="Space by file type" parts={typeParts(d.byCategory.map(([category, b]) => ({ category, bytes: b.bytes })))} total={d.totalBytes} height={14} />
              </div>
              <BarTable
                rows={d.byCategory.map(([c, b]) => ({ label: CATEGORY_LABELS[c], bytes: b.bytes, files: b.files, color: `var(${CATEGORY_VARS[c]})` }))}
                total={d.totalBytes}
              />
            </fieldset>
            <div className="flex flex-col gap-[11px]">
              <fieldset className="group">
                <legend>Space by age (date modified)</legend>
                <Columns
                  rows={d.byAge.map((b) => ({ label: b.label, bytes: b.bytes, tip: `${b.label}: ${formatBytes(b.bytes)} in ${formatCount(b.files)} files (${percent(b.bytes, d.totalBytes)})` }))}
                />
              </fieldset>
              <fieldset className="group">
                <legend>Scan health</legend>
                <div className="grid grid-cols-[180px_1fr] gap-y-[5px]">
                  <span style={{ color: "var(--text-2)" }}>Files</span>
                  <span className="num">{formatCount(d.totalFiles)}, {formatBytes(d.totalBytes)}</span>
                  <span style={{ color: "var(--text-2)" }}>Hidden files</span>
                  <span className="num">{formatBytes(d.hiddenBytes)}</span>
                  <span style={{ color: "var(--text-2)" }}>System files</span>
                  <span className="num">{formatBytes(d.systemBytes)}</span>
                  <span style={{ color: "var(--text-2)" }}>Links not followed</span>
                  <span className="num">{formatCount(d.links)}</span>
                  <span style={{ color: "var(--text-2)" }}>Unreadable folders</span>
                  <span className="num">{formatCount(d.unreadableFolders)}</span>
                </div>
              </fieldset>
            </div>
            <fieldset className="group">
              <legend>Largest file types</legend>
              <BarTable rows={d.topExtensions.map((b) => ({ label: b.label, bytes: b.bytes, files: b.files }))} total={d.totalBytes} />
            </fieldset>
          </div>
          <fieldset className="group" style={{ marginTop: 11 }}>
            <legend>Folders holding the most data directly</legend>
            <div style={{ color: "var(--text-2)", marginBottom: 6 }}>Counts only the files directly inside each folder, so you see where large files actually live.</div>
            <div className="flex flex-col">
              {d.largestDirect.map((f) => (
                <div
                  key={f.hit.entry.id}
                  className="lv-row relative grid items-center"
                  style={{ position: "relative", gridTemplateColumns: "minmax(0,1.5fr) minmax(60px,1fr) 80px 90px 160px", height: 22 }}
                  onDoubleClick={() => openInAnalyzer(scan.id, f.hit.entry.id)}
                  onContextMenu={(e) => openContextMenu(e, entryMenu(f.hit.entry, f.hit.path, { scanId: scan.id }))}
                  title={f.hit.path}
                >
                  <div className="lv-cell">
                    <ShellIcon req={{ kind: "folder" }} />
                    <span className="truncate">{f.hit.path}</span>
                  </div>
                  <div className="lv-cell">
                    <ProportionBar fraction={f.directBytes / (d.largestDirect[0]?.directBytes || 1)} />
                  </div>
                  <div className="lv-cell right num">{formatBytes(f.directBytes)}</div>
                  <div className="lv-cell right num">{formatCount(f.directFiles)} files</div>
                  <div className="lv-cell">
                    <button type="button" className="link" onClick={() => openInAnalyzer(scan.id, f.hit.entry.id)}>
                      Show in Disk Analyzer
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </fieldset>
        </div>
      )}
      <TabStatus>
        <div>{scan.rootPath}</div>
        <div className="min-w-0 flex-1">{d ? `${formatCount(d.totalFiles)} files analyzed` : ""}</div>
      </TabStatus>
    </>
  );
}

/** Ranked single-hue bars with the numbers beside them (one series: no legend needed). */
/** Rows may carry a colour: the file-type rows use the treemap's, so a type looks the same everywhere. */
function BarTable({
  rows,
  total,
}: {
  rows: { label: string; bytes: number; files: number; color?: string }[];
  total: number;
}) {
  const list = [...rows].sort((a, b) => b.bytes - a.bytes);
  const max = Math.max(1, ...list.map((r) => r.bytes));
  return (
    <div className="grid items-center gap-x-2 gap-y-[5px]" style={{ gridTemplateColumns: "150px minmax(60px,1fr) 80px 52px" }}>
      {list.map((r) => (
        <div key={r.label} className="contents" title={`${r.label}: ${formatBytes(r.bytes)} in ${formatCount(r.files)} files`}>
          <span className="flex min-w-0 items-center gap-[6px]">
            {r.color && <span className="legend-swatch" style={{ background: r.color }} />}
            <span className="truncate">{r.label}</span>
          </span>
          <ProportionBar fraction={r.bytes / max} color={r.color} />
          <span className="num text-right">{formatBytes(r.bytes)}</span>
          <span className="num text-right" style={{ color: "var(--text-2)" }}>
            {percent(r.bytes, total)}
          </span>
        </div>
      ))}
    </div>
  );
}
