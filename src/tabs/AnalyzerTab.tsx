// Disk Analyzer: WinDirStat-style tree list over a treemap, with an address bar and a
// details pane. The tree loads lazily; the treemap shows the selected folder.

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api, errorMessage } from "../lib/api";
import { breakdown, BYTES_ORDER, CATEGORY_LABELS, CATEGORY_VARS, SAFETY_LABELS, SAFETY_VARS } from "../lib/categories";
import { formatBytes, formatCount, formatDate, formatDuration, joinPath, percent } from "../lib/format";
import { iconForEntry } from "../lib/icons";
import { openContextMenu, restartAsAdmin, setState, startScan, stopScan, updateSettings, useApp, setSelection } from "../lib/store";
import type { Category, Crumb, Entry, Hit, SortKey, TreeNode } from "../lib/types";
import { EmptyState, InfoBar, ProgressBar, SearchField, Splitter, ToolButton, ToolSep } from "../win/Controls";
import { G, Glyph, SafetyIndicator, ShellIcon } from "../win/Glyph";
import { ListView, ProportionBar, type Column } from "../win/ListView";
import { MenuButton } from "../win/Menu";
import { Treemap } from "../win/Treemap";
import { DetailsFrame, EntryDetailsPane, ScanPicker, TabStatus, TabToolbar, entryMenu, useCurrentScan } from "./shared";
import { scanTargets } from "./scanMenu";

// ------------------------------------------------------------------ tree model

interface TNode {
  entry: Entry;
  path: string;
  depth: number;
  expanded: boolean;
  children: number[] | null;
  total: number;
  loading: boolean;
}

type Row =
  | { type: "entry"; key: string; node: TNode }
  | { type: "more"; key: string; parent: TNode; remaining: number; depth: number }
  | { type: "loading"; key: string; depth: number };

const PAGE = 500;

class TreeModel {
  nodes = new Map<number, TNode>();
  version = 0;
  private listeners = new Set<() => void>();
  constructor(
    public rootId: number,
    root: Entry,
    rootPath: string,
    public sort: { key: SortKey; desc: boolean },
  ) {
    this.nodes.set(rootId, { entry: root, path: rootPath, depth: 0, expanded: false, children: null, total: root.childCount, loading: false });
  }
  subscribe = (l: () => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };
  getVersion = () => this.version;
  private changed() {
    this.version++;
    this.listeners.forEach((l) => l());
  }
  async load(id: number, more = false, limit = PAGE) {
    const n = this.nodes.get(id);
    if (!n || n.loading) return;
    n.loading = true;
    this.changed();
    try {
      const offset = more && n.children ? n.children.length : 0;
      const page = await api.children(id, this.sort.key, this.sort.desc, offset, limit);
      const ids = page.items.map((e) => {
        const existing = this.nodes.get(e.id);
        this.nodes.set(e.id, {
          entry: e,
          path: joinPath(n.path, e.name),
          depth: n.depth + 1,
          expanded: existing?.expanded ?? false,
          children: existing?.children ?? null,
          total: e.childCount,
          loading: false,
        });
        return e.id;
      });
      n.children = more && n.children ? [...n.children, ...ids] : ids;
      n.total = page.total;
    } finally {
      n.loading = false;
      this.changed();
    }
  }
  async expand(id: number) {
    const n = this.nodes.get(id);
    if (!n || n.entry.kind !== "directory") return;
    n.expanded = true;
    this.changed();
    if (!n.children) await this.load(id);
  }
  collapse(id: number) {
    const n = this.nodes.get(id);
    if (n) {
      n.expanded = false;
      this.changed();
    }
  }
  async resort(sort: { key: SortKey; desc: boolean }) {
    this.sort = sort;
    const loaded = [...this.nodes.values()].filter((n) => n.expanded && n.children);
    await Promise.all(loaded.map((n) => this.load(n.entry.id, false, Math.max(PAGE, n.children!.length))));
  }
  /** Expand the ancestors of the last crumb so it is visible. */
  async reveal(crumbs: Crumb[]) {
    for (let i = 0; i < crumbs.length - 1; i++) {
      const id = crumbs[i].id;
      const next = crumbs[i + 1].id;
      await this.expand(id);
      let n = this.nodes.get(id);
      let guard = 0;
      while (n && n.children && !n.children.includes(next) && n.children.length < n.total && guard++ < 60) {
        await this.load(id, true);
        n = this.nodes.get(id);
      }
    }
  }
  rows(): Row[] {
    const out: Row[] = [];
    const walk = (id: number) => {
      const n = this.nodes.get(id);
      if (!n) return;
      out.push({ type: "entry", key: `e${id}`, node: n });
      if (!n.expanded) return;
      if (n.children) {
        n.children.forEach(walk);
        if (n.children.length < n.total) out.push({ type: "more", key: `m${id}`, parent: n, remaining: n.total - n.children.length, depth: n.depth + 1 });
      } else if (n.loading) out.push({ type: "loading", key: `l${id}`, depth: n.depth + 1 });
    };
    walk(this.rootId);
    return out;
  }
}

// ------------------------------------------------------------------ the tab

export function AnalyzerTab() {
  const scan = useCurrentScan();
  const runningScanId = useApp((s) => s.runningScanId);
  const settings = useApp((s) => s.settings);
  const theme = useApp((s) => s.effectiveTheme);
  const dataVersion = useApp((s) => s.dataVersion);
  const revealRequest = useApp((s) => s.revealRequest);
  const elevated = useApp((s) => s.system?.elevated ?? false);

  const [model, setModel] = useState<TreeModel | null>(null);
  const [selected, setSelected] = useState<{ id: number; path: string; entry: Entry } | null>(null);
  const [focus, setFocus] = useState<{ id: number; path: string } | null>(null);
  const [tree, setTree] = useState<TreeNode | null>(null);
  const [crumbs, setCrumbs] = useState<Crumb[]>([]);
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "size", desc: true });
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<Hit[] | null>(null);
  const [highlight, setHighlight] = useState<Category | null>(null);
  const [revealKey, setRevealKey] = useState<{ key: string; nonce: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [split, setSplit] = useState(settings.analyzerSplit);
  const [detailsW, setDetailsW] = useState(settings.detailsWidth);
  const mainRef = useRef<HTMLDivElement>(null);

  const scanning = scan != null && scan.id === runningScanId;
  const rootId = scan?.rootEntryId ?? null;

  // Build the tree model for the current scan.
  useEffect(() => {
    setModel(null);
    setSelected(null);
    setFocus(null);
    setTree(null);
    setHits(null);
    if (rootId == null || scanning) return;
    let stale = false;
    api
      .details(rootId)
      .then(async (d) => {
        if (stale) return;
        const m = new TreeModel(rootId, d.entry, d.path, sort);
        await m.expand(rootId);
        if (stale) return;
        setModel(m);
        setSelected({ id: rootId, path: d.path, entry: d.entry });
        setFocus({ id: rootId, path: d.path });
      })
      .catch((e) => !stale && setError(errorMessage(e)));
    return () => {
      stale = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rootId, scanning, dataVersion]);

  useSyncExternalStore(model?.subscribe ?? noopSubscribe, model?.getVersion ?? zero);
  const rows = model ? model.rows() : [];

  // Treemap + address bar for the focused folder (debounced for keyboard browsing).
  useEffect(() => {
    if (!focus) return;
    let stale = false;
    const t = window.setTimeout(() => {
      Promise.all([api.tree(focus.id), api.details(focus.id)])
        .then(([t2, d]) => {
          if (stale) return;
          setTree(t2);
          setCrumbs(d.ancestors);
        })
        .catch((e) => !stale && setError(errorMessage(e)));
    }, 120);
    return () => {
      stale = true;
      window.clearTimeout(t);
    };
  }, [focus?.id]);

  // Publish the selection for the Edit/Tools menus.
  useEffect(() => {
    setSelection(selected ? { name: selected.entry.name, path: selected.path, entryId: selected.entry.id } : null);
  }, [selected]);

  const select = useCallback((entry: Entry, path: string, fromTree: boolean) => {
    setSelected({ id: entry.id, path, entry });
    if (entry.kind === "directory") setFocus({ id: entry.id, path });
    else if (entry.parentId != null) setFocus({ id: entry.parentId, path: path.slice(0, Math.max(3, path.lastIndexOf("\\"))) });
    if (!fromTree) void revealInTree(entry.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [model]);

  const revealInTree = async (id: number) => {
    if (!model) return;
    const d = await api.details(id).catch(() => null);
    if (!d) return;
    await model.reveal(d.ancestors);
    setRevealKey({ key: `e${id}`, nonce: Date.now() });
  };

  // Requests from other tabs ("Show in Disk Analyzer").
  useEffect(() => {
    if (!revealRequest || !model || revealRequest.scanId !== scan?.id) return;
    api
      .details(revealRequest.entryId)
      .then((d) => {
        setQuery("");
        select(d.entry, d.path, false);
      })
      .catch((e) => setError(errorMessage(e)));
    setState({ revealRequest: null });
  }, [revealRequest, model, scan?.id, select]);

  // Search across the scan.
  useEffect(() => {
    if (!scan || !query.trim()) {
      setHits(null);
      return;
    }
    let stale = false;
    const t = window.setTimeout(() => {
      api
        .search(scan.id, query, "all", null)
        .then((r) => !stale && setHits(r.hits))
        .catch((e) => !stale && setError(errorMessage(e)));
    }, 250);
    return () => {
      stale = true;
      window.clearTimeout(t);
    };
  }, [query, scan?.id]);

  // F5 rescans the current root.
  useEffect(() => {
    const onRefresh = () => scan && runningScanId == null && void startScan(scan.rootPath);
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, [scan, runningScanId]);

  const changeSort = (key: string, desc: boolean) => {
    const s = { key: key as SortKey, desc };
    setSort(s);
    void model?.resort(s);
  };

  const goUp = () => {
    if (crumbs.length < 2) return;
    const parent = crumbs[crumbs.length - 2];
    api.details(parent.id).then((d) => select(d.entry, d.path, false)).catch(() => undefined);
  };

  const nodeMenu = (entry: Entry, path: string) =>
    entryMenu(entry, path, {
      inAnalyzer: true,
      onOpen: () => {
        select(entry, path, false);
        void model?.expand(entry.id);
      },
    });

  const parentSize = (n: TNode) => (n.entry.parentId != null ? (model?.nodes.get(n.entry.parentId)?.entry.size ?? 0) : n.entry.size);

  const columns: Column<Row>[] = useMemo(
    () => [
      {
        key: "name",
        title: "Name",
        width: 320,
        min: 120,
        render: (r) => {
          if (r.type !== "entry") {
            return (
              <span style={{ paddingLeft: r.depth * 16 + 16, color: "var(--text-2)" }}>
                {r.type === "loading" ? "Loading…" : <span className="link">Show {formatCount(r.remaining)} more items</span>}
              </span>
            );
          }
          const n = r.node;
          const dir = n.entry.kind === "directory";
          return (
            <>
              <span style={{ width: n.depth * 16, flexShrink: 0 }} />
              <span
                className="expander"
                onMouseDown={(e) => {
                  e.stopPropagation();
                  if (!dir || n.entry.childCount === 0) return;
                  if (n.expanded) model?.collapse(n.entry.id);
                  else void model?.expand(n.entry.id);
                }}
              >
                {dir && n.entry.childCount > 0 && <Glyph g={n.expanded ? G.chevronDownSmall : G.chevronRightSmall} size={8} />}
              </span>
              <ShellIcon req={iconForEntry(n.entry)} />
              <span className="truncate">{n.entry.name}</span>
              {n.entry.kind === "link" && <Glyph g={G.link} size={10} style={{ color: "var(--text-3)" }} />}
            </>
          );
        },
        tip: (r) => (r.type === "entry" ? r.node.path : undefined),
      },
      { key: "size", title: "Size", width: 90, align: "right", render: (r) => (r.type === "entry" ? formatBytes(r.node.entry.size) : null) },
      {
        key: "percent",
        title: "% of parent",
        width: 130,
        sortable: false,
        render: (r) =>
          r.type === "entry" ? (
            <>
              <ProportionBar fraction={r.node.entry.size / (parentSize(r.node) || 1)} />
              <span className="num w-[42px] text-right">{percent(r.node.entry.size, parentSize(r.node)) || "0.0%"}</span>
            </>
          ) : null,
      },
      { key: "files", title: "Files", width: 80, align: "right", render: (r) => (r.type === "entry" && r.node.entry.kind === "directory" ? formatCount(r.node.entry.fileCount) : null) },
      { key: "modified", title: "Date modified", width: 140, render: (r) => (r.type === "entry" ? formatDate(r.node.entry.modifiedMs) : null) },
      {
        key: "safety",
        title: "Safety",
        width: 110,
        sortable: false,
        render: (r) => (r.type === "entry" && r.node.entry.safety ? <SafetyIndicator level={r.node.entry.safety.level} reason={r.node.entry.safety.reason} /> : null),
      },
    ],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [model, model?.version],
  );

  const hitColumns: Column<Hit>[] = [
    {
      key: "name",
      title: "Name",
      width: 240,
      render: (h) => (
        <>
          <ShellIcon req={iconForEntry(h.entry)} />
          <span className="truncate">{h.entry.name}</span>
        </>
      ),
    },
    { key: "size", title: "Size", width: 90, align: "right", render: (h) => formatBytes(h.entry.size) },
    { key: "folder", title: "Folder", width: 320, render: (h) => <span className="truncate">{h.path.slice(0, h.path.lastIndexOf("\\"))}</span>, tip: (h) => h.path },
    { key: "modified", title: "Date modified", width: 140, render: (h) => formatDate(h.entry.modifiedMs) },
    { key: "safety", title: "Safety", width: 110, render: (h) => (h.entry.safety ? <SafetyIndicator level={h.entry.safety.level} reason={h.entry.safety.reason} /> : null) },
  ];

  const onTreeKey = (e: React.KeyboardEvent, r: Row | null) => {
    if (!r || r.type !== "entry" || !model) return false;
    const n = r.node;
    if (e.key === "ArrowRight" && n.entry.kind === "directory") {
      if (!n.expanded) void model.expand(n.entry.id);
      else if (n.children?.length) {
        const c = model.nodes.get(n.children[0]);
        if (c) select(c.entry, c.path, true);
      }
      return true;
    }
    if (e.key === "ArrowLeft") {
      if (n.expanded) model.collapse(n.entry.id);
      else if (n.entry.parentId != null) {
        const p = model.nodes.get(n.entry.parentId);
        if (p) select(p.entry, p.path, true);
      }
      return true;
    }
    if (e.key === "Backspace") {
      goUp();
      return true;
    }
    return false;
  };

  const dragSplit = (delta: number, done: boolean) => {
    const h = mainRef.current?.clientHeight ?? 600;
    const next = Math.min(0.85, Math.max(0.15, settings.analyzerSplit + delta / h));
    setSplit(next);
    if (done) updateSettings({ analyzerSplit: next });
  };
  const dragDetails = (delta: number, done: boolean) => {
    const next = Math.min(520, Math.max(220, settings.detailsWidth - delta));
    setDetailsW(next);
    if (done) updateSettings({ detailsWidth: next });
  };

  const toolbar = (
    <TabToolbar>
      <MenuButton glyph={G.scan} label="Scan" items={scanTargets()} disabled={runningScanId != null} />
      <ToolButton glyph={G.refresh} label="Rescan" onClick={() => scan && void startScan(scan.rootPath)} disabled={!scan || runningScanId != null} title="Rescan this drive or folder (F5)" />
      <ToolButton glyph={G.stop} label="Stop" onClick={() => void stopScan()} disabled={runningScanId == null} />
      <ToolSep />
      <ScanPicker />
      <ToolButton glyph={G.up} label="Up" showLabel={false} onClick={goUp} disabled={crumbs.length < 2} title="Up one level (Backspace)" />
      <ToolSep />
      <span className="tb-label">Colors:</span>
      <select className="combo" value={settings.treemapColors} onChange={(e) => updateSettings({ treemapColors: e.target.value as "type" | "safety" })} aria-label="Treemap colors">
        <option value="type">By file type</option>
        <option value="safety">By safety</option>
      </select>
      <ToolButton glyph={G.pane} label="Details" pressed={settings.showDetails} onClick={() => updateSettings({ showDetails: !settings.showDetails })} title="Show or hide the details pane" />
      <span className="flex-1" />
      <SearchField value={query} onChange={setQuery} placeholder="Search this scan (Ctrl+F)" />
    </TabToolbar>
  );

  if (!scan) {
    return (
      <>
        {toolbar}
        <EmptyState logo title="Nothing scanned yet">
          Choose <b>Scan</b> on the toolbar to analyze a drive or folder. Scanning only reads file information; nothing is changed.
        </EmptyState>
      </>
    );
  }

  if (scanning) return <>{toolbar}<ScanningView /></>;

  return (
    <>
      {toolbar}
      {scan.status === "cancelled" && <InfoBar>This scan was stopped before it finished. Sizes include only the folders it reached.</InfoBar>}
      {scan.errorCount > 0 && !elevated && (
        <InfoBar kind="info">
          {formatCount(scan.errorCount)} protected items could not be read and are not counted.{" "}
          <button type="button" className="link" onClick={() => void restartAsAdmin()}>
            Restart as administrator
          </button>{" "}
          to include them.
        </InfoBar>
      )}
      {error && <InfoBar onClose={() => setError(null)}>{error}</InfoBar>}

      <div className="flex items-center gap-[7px] px-[6px] py-[5px]" style={{ background: "var(--chrome)" }}>
        <AddressBar crumbs={crumbs} onNavigate={(id) => api.details(id).then((d) => select(d.entry, d.path, false))} />
      </div>

      <div className="flex min-h-0 flex-1" style={{ borderTop: "1px solid var(--line)" }}>
        <div ref={mainRef} className="flex min-h-0 min-w-0 flex-1 flex-col">
          <div style={{ height: `${split * 100}%` }} className="flex min-h-0 flex-col">
            {hits ? (
              <ListView
                id="analyzer-search"
                ariaLabel="Search results"
                className="min-h-0 flex-1"
                columns={hitColumns}
                rows={hits}
                rowKey={(h) => h.entry.id}
                selected={selected?.id}
                onSelect={(h) => select(h.entry, h.path, true)}
                onContextMenu={(h, e) => h && openContextMenu(e, entryMenu(h.entry, h.path, { inAnalyzer: true }))}
                empty="No names match your search."
              />
            ) : (
              <ListView
                id="analyzer-tree"
                ariaLabel="Folders and files"
                className="min-h-0 flex-1"
                columns={columns}
                rows={rows}
                rowKey={(r) => r.key}
                selected={selected ? `e${selected.id}` : null}
                reveal={revealKey}
                sort={sort}
                onSort={changeSort}
                onSelect={(r) => {
                  if (r.type === "entry") select(r.node.entry, r.node.path, true);
                  else if (r.type === "more") void model?.load(r.parent.entry.id, true);
                }}
                onActivate={(r) => {
                  if (r.type !== "entry" || r.node.entry.kind !== "directory") return;
                  if (r.node.expanded) model?.collapse(r.node.entry.id);
                  else void model?.expand(r.node.entry.id);
                }}
                onKeyDown={onTreeKey}
                onContextMenu={(r, e) => r && r.type === "entry" && openContextMenu(e, nodeMenu(r.node.entry, r.node.path))}
                rowClass={(r) => (r.type === "entry" && r.node.entry.hidden ? "dim" : "")}
                empty={model ? "This folder is empty." : "Loading…"}
              />
            )}
          </div>
          <Splitter direction="horizontal" onDrag={dragSplit} />
          <div className="flex min-h-0 flex-1 flex-col">
            <div className="min-h-0 flex-1">
              {tree && focus ? (
                <Treemap
                  tree={tree}
                  basePath={focus.path}
                  sort={sort.key}
                  theme={theme}
                  colorBy={settings.treemapColors}
                  labels={settings.treemapLabels}
                  highlight={highlight}
                  selectedId={selected?.id ?? null}
                  onSelect={(e, path) => select(e, path, false)}
                  onOpenFolder={(e, path) => select(e, path, false)}
                  onContextMenu={(e, path, ev) => openContextMenu(ev, nodeMenu(e, path))}
                />
              ) : (
                <div className="p-3 pane h-full" style={{ color: "var(--text-3)" }}>Loading…</div>
              )}
            </div>
            <Legend colorBy={settings.treemapColors} tree={tree} highlight={highlight} onHighlight={setHighlight} />
          </div>
        </div>
        {settings.showDetails && (
          <>
            <Splitter direction="vertical" onDrag={dragDetails} />
            <DetailsFrame width={detailsW}>
              <EntryDetailsPane entryId={selected?.id ?? null} scanId={scan.id} inAnalyzer />
            </DetailsFrame>
          </>
        )}
      </div>

      <TabStatus>
        <div>{hits ? `${formatCount(hits.length)} matches` : `${formatCount(scan.fileCount)} files, ${formatCount(scan.dirCount)} folders`}</div>
        <div>{formatBytes(scan.totalSize)} scanned on {formatDate(scan.finishedAtMs)}</div>
        {selected && (
          <div className="min-w-0 flex-1">
            {selected.entry.name}: {formatBytes(selected.entry.size)}
          </div>
        )}
      </TabStatus>
    </>
  );
}

const noopSubscribe = () => () => undefined;
const zero = () => 0;

function AddressBar({ crumbs, onNavigate }: { crumbs: Crumb[]; onNavigate: (id: number) => void }) {
  return (
    <nav className="address min-w-0 flex-1" aria-label="Location">
      <Glyph g={G.drive} size={13} style={{ color: "var(--text-2)", margin: "0 4px" }} />
      {crumbs.map((c, i) => (
        <span key={c.id} className="flex min-w-0 items-center">
          {i > 0 && <Glyph g={G.chevronRight} size={8} style={{ color: "var(--text-3)", margin: "0 1px" }} />}
          <button type="button" className="crumb truncate" onClick={() => onNavigate(c.id)} title={c.name} style={i === crumbs.length - 1 ? { fontWeight: 600 } : undefined}>
            {i === 0 ? c.name.replace(/\\$/, "") : c.name}
          </button>
        </span>
      ))}
    </nav>
  );
}

function Legend({
  colorBy,
  tree,
  highlight,
  onHighlight,
}: {
  colorBy: "type" | "safety";
  tree: TreeNode | null;
  highlight: Category | null;
  onHighlight: (c: Category | null) => void;
}) {
  const bar = { background: "var(--chrome)", borderTop: "1px solid var(--line)" };
  if (colorBy === "safety") {
    return (
      <div className="flex flex-wrap items-center gap-3 px-2 py-1" style={bar}>
        {(["safe", "review", "protected"] as const).map((l) => (
          <span key={l} className="flex items-center gap-[6px]">
            <span className="legend-swatch" style={{ background: `var(${SAFETY_VARS[l]})` }} />
            {SAFETY_LABELS[l]}
          </span>
        ))}
        <span style={{ color: "var(--text-2)" }}>Rule-based guidance, not a guarantee.</span>
      </div>
    );
  }
  const entry = tree?.entry;
  const shares = entry ? breakdown(entry) : [];
  // Keep the active highlight's chip even where this folder has none of that type.
  if (highlight && !shares.some((s) => s.category === highlight)) shares.push({ category: highlight, bytes: 0 });
  // Scans made before per-type folder totals existed report zero for every type; spot
  // that when a file directly inside contradicts it, and say how to get the colours.
  const stale =
    entry?.kind === "directory" &&
    tree!.children.some((c) => {
      const i = BYTES_ORDER.indexOf(c.entry.category);
      return c.entry.kind === "file" && i >= 0 && c.entry.size > 0 && (entry.categoryBytes?.[i] ?? 0) < c.entry.size;
    });
  return (
    <div className="flex flex-wrap items-center gap-x-1 gap-y-[2px] px-2 py-[3px]" style={bar} role="group" aria-label="File types in this folder">
      {shares.map((s) => (
        <button
          key={s.category}
          type="button"
          className={`legend-chip${highlight && highlight !== s.category ? " dim" : ""}`}
          aria-pressed={highlight === s.category}
          onClick={() => onHighlight(highlight === s.category ? null : s.category)}
          title={highlight === s.category ? "Show all types" : `Highlight ${CATEGORY_LABELS[s.category].toLowerCase()} in the map`}
        >
          <span className="legend-swatch" style={{ background: `var(${CATEGORY_VARS[s.category]})` }} />
          {CATEGORY_LABELS[s.category]}
          <span className="num" style={{ color: "var(--text-2)" }}>
            {formatBytes(s.bytes)} · {percent(s.bytes, entry!.size)}
          </span>
        </button>
      ))}
      <span className="flex-1" />
      <span style={{ color: "var(--text-2)" }}>
        {stale
          ? "Rescan to color folders by what they contain."
          : highlight
            ? `Showing ${CATEGORY_LABELS[highlight].toLowerCase()}; folders fill by their share. Click again to clear.`
            : "Folders take the colour of their largest type. Click a type to highlight it."}
      </span>
    </div>
  );
}

function ScanningView() {
  const progress = useApp((s) => s.progress);
  const drives = useApp((s) => s.drives);
  const queue = useApp((s) => s.queue);
  const queueTotal = useApp((s) => s.queueTotal);
  const drive = drives?.find((d) => progress && d.root.toLowerCase() === progress.rootPath.toLowerCase());
  const fraction = drive?.usedBytes && progress ? Math.min(0.99, progress.bytes / drive.usedBytes) : null;
  const items = progress?.topLevel ?? [];
  const max = items[0]?.size ?? 1;
  const cols: Column<(typeof items)[number]>[] = [
    {
      key: "name",
      title: "Name",
      width: 300,
      render: (i) => (
        <>
          <ShellIcon req={i.isDir ? { kind: "folder" } : { kind: "extension", value: "" }} />
          <span className="truncate">{i.name}</span>
        </>
      ),
    },
    { key: "size", title: "Size so far", width: 100, align: "right", render: (i) => formatBytes(i.size) },
    { key: "bar", title: "", width: 200, render: (i) => <ProportionBar fraction={i.size / max} /> },
  ];
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-col gap-2 p-[11px]" style={{ background: "var(--pane)", borderBottom: "1px solid var(--line)" }}>
        <div>
          {progress?.phase === "finalizing" ? "Finishing folder totals" : "Scanning"} <b>{progress?.rootPath}</b>
          {queueTotal > 1 && ` (drive ${queueTotal - queue.length} of ${queueTotal})`}
        </div>
        <ProgressBar value={fraction} label="Scan progress" />
        <div className="num flex flex-wrap gap-x-6" style={{ color: "var(--text-2)" }}>
          <span>{formatCount(progress?.files ?? 0)} files</span>
          <span>{formatCount(progress?.dirs ?? 0)} folders</span>
          <span>{formatBytes(progress?.bytes ?? 0)}</span>
          <span>{formatCount(progress?.errors ?? 0)} unreadable</span>
          <span>Elapsed {formatDuration(progress?.elapsedMs ?? 0)}</span>
        </div>
        <div className="truncate" style={{ color: "var(--text-3)" }} title={progress?.currentPath}>
          {progress?.currentPath}
        </div>
      </div>
      <div className="px-[11px] py-[5px]" style={{ color: "var(--text-2)", background: "var(--chrome)" }}>
        Largest items found so far (partial results). The full tree and treemap open when the scan finishes.
      </div>
      <ListView id="analyzer-partial" ariaLabel="Largest items so far" className="min-h-0 flex-1" columns={cols} rows={items} rowKey={(i) => i.name} />
      <TabStatus>
        <div>Scanning… {fraction != null ? `about ${Math.round(fraction * 100)}%` : ""}</div>
      </TabStatus>
    </div>
  );
}

