// Junk Cleaner: measured junk by category with safety guidance. Clean opens a dialog that
// lists exactly what will be deleted; src-tauri/src/clean.rs derives the locations again,
// skips Protected ones, and Review ones unless the user includes them.

import { useEffect, useMemo, useState } from "react";
import { OUTCOME_GLYPH, OUTCOME_LABEL } from "../dialogs";
import { api, errorMessage } from "../lib/api";
import { SAFETY_LABELS } from "../lib/categories";
import { formatAgo, formatBytes, formatCount } from "../lib/format";
import { copyText, measureJunk, notify, openContextMenu, useApp, setSelection } from "../lib/store";
import type { CleanProgress, CleanReport, JunkCategory, JunkLocation } from "../lib/types";
import { Dialog, EmptyState, InfoBar, Splitter, ToolButton, ToolSep, usePaneWidth } from "../win/Controls";
import { G, Glyph, SafetyIndicator, SafetyNote } from "../win/Glyph";
import { SegmentBar } from "../win/Charts";
import { SizeCell, ListView, type Column } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar, reveal } from "./shared";

const CATEGORY_GLYPH: Record<string, string> = {
  temp: "",
  windowsCache: "",
  browserCache: "",
  recycleBin: "",
  thumbnails: "",
  appCache: "",
  logs: "",
};

type Row = { type: "category"; key: string; cat: JunkCategory } | { type: "location"; key: string; cat: JunkCategory; loc: JunkLocation };

export function JunkTab() {
  const junk = useApp((s) => s.junk);
  const report = junk.data;
  const [checked, setChecked] = useState<Set<string> | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<string | null>(null);
  const [cleaning, setCleaning] = useState(false);
  const [width, dragWidth] = usePaneWidth(300);

  useEffect(() => {
    if (!report && !junk.loading && !junk.error) void measureJunk();
  }, [report, junk.loading, junk.error]);
  useEffect(() => {
    const onRefresh = () => void measureJunk();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);

  // Default selection: categories that are generally safe and hold data.
  const ticks = useMemo(() => checked ?? new Set((report?.categories ?? []).filter((c) => c.level === "safe" && c.bytes > 0).map((c) => c.id)), [checked, report]);
  const toggle = (id: string) => {
    const next = new Set(ticks);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setChecked(next);
  };

  const rows: Row[] = [];
  for (const cat of report?.categories ?? []) {
    rows.push({ type: "category", key: cat.id, cat });
    if (expanded.has(cat.id)) cat.locations.forEach((loc, i) => rows.push({ type: "location", key: `${cat.id}/${i}`, cat, loc }));
  }
  const sel = rows.find((r) => r.key === selected) ?? null;
  const chosen = (report?.categories ?? []).filter((c) => ticks.has(c.id));
  const biggest = Math.max(1, ...(report?.categories ?? []).map((c) => c.bytes));
  const foundBytes = (report?.categories ?? []).reduce((a, c) => a + c.bytes, 0);
  const chosenBytes = chosen.reduce((a, c) => a + c.bytes, 0);

  useEffect(() => {
    const path = sel?.type === "location" ? sel.loc.path : "";
    setSelection(path ? { name: sel!.type === "location" ? sel!.loc.label : "", path } : null);
  }, [sel]);

  const setExpand = (id: string, open: boolean) => {
    const next = new Set(expanded);
    if (open) next.add(id);
    else next.delete(id);
    setExpanded(next);
  };

  const columns: Column<Row>[] = [
    {
      key: "name",
      title: "Name",
      width: 300,
      render: (r) =>
        r.type === "category" ? (
          <>
            <span
              className="expander"
              onMouseDown={(e) => {
                e.stopPropagation();
                setExpand(r.cat.id, !expanded.has(r.cat.id));
              }}
            >
              {r.cat.locations.length > 0 && <Glyph g={expanded.has(r.cat.id) ? G.chevronDownSmall : G.chevronRightSmall} size={8} />}
            </span>
            <input
              type="checkbox"
              checked={ticks.has(r.cat.id)}
              onChange={() => toggle(r.cat.id)}
              onMouseDown={(e) => e.stopPropagation()}
              aria-label={`Include ${r.cat.name}`}
            />
            <Glyph g={CATEGORY_GLYPH[r.cat.id] ?? G.page} size={14} style={{ color: "var(--text-2)" }} />
            <span className="truncate">{r.cat.name}</span>
          </>
        ) : (
          <>
            <span style={{ width: 54, flexShrink: 0 }} />
            <span className="truncate">{r.loc.label}</span>
            {r.loc.status !== "ok" && (
              <span title={r.loc.status === "denied" ? "Needs administrator rights to measure" : "Some items could not be read"} style={{ color: "var(--text-3)" }}>
                <Glyph g={G.admin} size={11} />
              </span>
            )}
          </>
        ),
      tip: (r) => (r.type === "category" ? r.cat.description : r.loc.path),
    },
    {
      key: "items",
      title: "Items",
      width: 90,
      align: "right",
      render: (r) => formatCount(r.type === "category" ? r.cat.files : r.loc.files),
    },
    {
      key: "size",
      title: "Size",
      width: 170,
      align: "right",
      render: (r) => {
        const { bytes, level } = r.type === "category" ? r.cat : r.loc;
        return <SizeCell bytes={bytes} max={biggest} color={`var(--${level})`} />;
      },
    },
    {
      key: "safety",
      title: "Safety",
      width: 120,
      render: (r) => {
        const level = r.type === "category" ? r.cat.level : r.loc.level;
        return <SafetyIndicator level={level} reason={r.type === "location" ? r.loc.reason : undefined} />;
      },
    },
    {
      key: "where",
      title: "Location",
      width: 300,
      render: (r) => <span className="truncate" style={{ color: "var(--text-2)" }}>{r.type === "category" ? r.cat.description : r.loc.path || "All drives"}</span>,
    },
  ];

  return (
    <>
      <TabToolbar>
        <ToolButton glyph={G.refresh} label={junk.loading ? "Measuring…" : "Measure again"} onClick={() => void measureJunk()} disabled={junk.loading} title="Measure again (F5)" />
        <ToolButton glyph={G.broom} label="Clean…" onClick={() => setCleaning(true)} disabled={chosen.length === 0 || junk.loading} title="Clean the selected categories" />
        <ToolSep />
        <ToolButton
          glyph={G.reveal}
          label="Show in Explorer"
          onClick={() => sel?.type === "location" && sel.loc.path && reveal(sel.loc.path)}
          disabled={sel?.type !== "location" || !sel.loc.path}
        />
        <ToolSep />
        <ToolButton label="Select all" onClick={() => setChecked(new Set((report?.categories ?? []).map((c) => c.id)))} disabled={!report} />
        <ToolButton label="Select none" onClick={() => setChecked(new Set())} disabled={!report} />
      </TabToolbar>

      {junk.error && <InfoBar>{junk.error}</InfoBar>}

      {!report ? (
        <EmptyState glyph={G.broom} title={junk.loading ? "Measuring junk…" : "Junk has not been measured"}>
          {junk.loading ? "Checking temporary files, caches, logs and the Recycle Bin." : "Choose Measure again on the toolbar."}
        </EmptyState>
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="junk"
            ariaLabel="Junk categories"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(r) => r.key}
            selected={selected}
            onSelect={(r) => setSelected(r.key)}
            onActivate={(r) => (r.type === "category" ? setExpand(r.cat.id, !expanded.has(r.cat.id)) : r.loc.path && reveal(r.loc.path))}
            onKeyDown={(e, r) => {
              if (!r) return false;
              if (e.key === " " && r.type === "category") {
                toggle(r.cat.id);
                return true;
              }
              if (e.key === "ArrowRight" && r.type === "category") {
                setExpand(r.cat.id, true);
                return true;
              }
              if (e.key === "ArrowLeft") {
                if (r.type === "category") setExpand(r.cat.id, false);
                else setSelected(r.cat.id);
                return true;
              }
              return false;
            }}
            onContextMenu={(r, e) =>
              r &&
              openContextMenu(
                e,
                r.type === "category"
                  ? [
                      { label: ticks.has(r.cat.id) ? "&Exclude from cleanup" : "&Include in cleanup", onClick: () => toggle(r.cat.id) },
                      { label: expanded.has(r.cat.id) ? "&Collapse" : "E&xpand", onClick: () => setExpand(r.cat.id, !expanded.has(r.cat.id)) },
                    ]
                  : [
                      { label: "Show in File &Explorer", disabled: !r.loc.path, onClick: () => reveal(r.loc.path) },
                      { label: "Copy &path", disabled: !r.loc.path, onClick: () => void copyText(r.loc.path) },
                    ],
              )
            }
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            <div className="flex h-full flex-col gap-[11px] overflow-y-auto p-3">
              <fieldset className="group">
                <legend>Selected to clean</legend>
                <div className="mb-[7px]">
                  <span className="text-[13px] font-semibold">{formatBytes(chosenBytes)}</span>
                  <span style={{ color: "var(--text-2)" }}> of {formatBytes(foundBytes)} found</span>
                </div>
                <SegmentBar
                  label="Selected to clean"
                  total={foundBytes}
                  parts={chosen.map((c) => ({ key: c.id, label: c.name, bytes: c.bytes, color: `var(--${c.level})` }))}
                />
                <div className="mt-2 flex flex-col gap-[3px]">
                  {chosen.map((c) => (
                    <div key={c.id} className="flex items-center gap-2">
                      <SafetyIndicator level={c.level} short />
                      <span className="min-w-0 flex-1 truncate">{c.name}</span>
                      <span className="num">{formatBytes(c.bytes)}</span>
                    </div>
                  ))}
                </div>
              </fieldset>
              {sel && (
                <div>
                  <div className="font-semibold">{sel.type === "category" ? sel.cat.name : sel.loc.label}</div>
                  <div className="mt-1" style={{ color: "var(--text-2)" }}>
                    {sel.type === "category" ? sel.cat.description : sel.loc.path || "Recycle Bin on every drive"}
                  </div>
                  {sel.type === "location" && sel.loc.status !== "ok" && (
                    <div className="mt-2">
                      {sel.loc.status === "denied"
                        ? "Sift needs administrator rights to measure this location, so it shows as empty."
                        : "Some items here could not be read, so the size is a minimum."}
                    </div>
                  )}
                  <div className="mt-2">
                    <SafetyNote
                      level={sel.type === "category" ? sel.cat.level : sel.loc.level}
                      reason={
                        sel.type === "location"
                          ? sel.loc.reason
                          : `${SAFETY_LABELS[sel.cat.level]} overall. Expand the category to see the guidance for each location.`
                      }
                    />
                  </div>
                </div>
              )}
              <div style={{ color: "var(--text-3)" }}>Measured {formatAgo(report.measuredAtMs)}.</div>
            </div>
          </DetailsFrame>
        </div>
      )}

      {cleaning && report && <CleanDialog categories={chosen} onClose={() => setCleaning(false)} />}

      <TabStatus>
        <div>{report ? `${formatBytes(report.categories.reduce((a, c) => a + c.bytes, 0))} found` : junk.loading ? "Measuring…" : ""}</div>
        <div className="min-w-0 flex-1">{report ? `${formatBytes(chosenBytes)} selected to clean` : ""}</div>
      </TabStatus>
    </>
  );
}

type CleanState = { phase: "confirm" } | { phase: "cleaning"; progress: CleanProgress | null; stopping: boolean } | { phase: "done"; report: CleanReport };

/** Clean: what will be removed, then progress, then what happened at each location. */
function CleanDialog({ categories, onClose }: { categories: JunkCategory[]; onClose: () => void }) {
  const elevated = useApp((s) => s.system?.elevated ?? false);
  const [includeReview, setIncludeReview] = useState(false);
  const [state, setState] = useState<CleanState>({ phase: "confirm" });
  const [error, setError] = useState<string | null>(null);

  const withData = categories.flatMap((c) => c.locations.filter((l) => l.bytes > 0).map((l) => ({ cat: c, loc: l })));
  const review = withData.filter((x) => x.loc.level === "review");
  const included = withData.filter((x) => x.loc.level === "safe" || (includeReview && x.loc.level === "review"));
  const bytes = included.reduce((a, x) => a + x.loc.bytes, 0);
  const files = included.reduce((a, x) => a + x.loc.files, 0);
  const needAdmin = !elevated && categories.some((c) => c.locations.some((l) => l.status === "denied"));
  const busy = state.phase === "cleaning";

  const run = async () => {
    setError(null);
    setState({ phase: "cleaning", progress: null, stopping: false });
    try {
      const report = await api.cleanJunk(
        categories.map((c) => c.id),
        includeReview,
        (p) => setState((s) => (s.phase === "cleaning" ? { ...s, progress: p } : s)),
      );
      setState({ phase: "done", report });
      notify(report.locations.some((l) => l.outcome === "failed") ? "error" : "info", cleanSummary(report));
    } catch (e) {
      setError(errorMessage(e));
      setState({ phase: "confirm" });
    }
    void measureJunk();
  };
  const stop = () => {
    setState((s) => (s.phase === "cleaning" ? { ...s, stopping: true } : s));
    void api.cancelJunkClean();
  };

  const buttons =
    state.phase === "done" ? (
      <button type="button" className="btn default" onClick={onClose}>
        Close
      </button>
    ) : state.phase === "cleaning" ? (
      <button type="button" className="btn" onClick={stop} disabled={state.stopping}>
        {state.stopping ? "Stopping…" : "Stop"}
      </button>
    ) : (
      <>
        <button type="button" className="btn" onClick={() => void run()} disabled={included.length === 0}>
          Clean
        </button>
        <button type="button" className="btn default" onClick={onClose}>
          Cancel
        </button>
      </>
    );

  return (
    <Dialog title="Clean junk" onClose={busy ? () => undefined : onClose} width={600} buttons={buttons}>
      {error && (
        <div className="mb-[7px] flex gap-[7px]" style={{ color: "var(--protected)" }}>
          <Glyph g={G.error} size={14} />
          <span>{error}</span>
        </div>
      )}
      {state.phase === "done" ? (
        <CleanResults report={state.report} />
      ) : state.phase === "cleaning" ? (
        <div className="flex gap-[11px]">
          <Glyph g={G.broom} size={28} style={{ color: "var(--text-2)" }} />
          <div className="min-w-0">
            <div className="truncate">{state.progress ? `Cleaning ${state.progress.label}…` : "Starting…"}</div>
            <div style={{ color: "var(--text-2)" }}>
              {formatBytes(state.progress?.bytesFreed ?? 0)} freed, {formatCount(state.progress?.filesRemoved ?? 0)} files removed
            </div>
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-[9px]">
          <div className="flex gap-[11px]">
            <Glyph g={G.warning} size={28} style={{ color: "var(--protected)" }} />
            <div className="min-w-0">
              {included.length === 0 ? (
                <div>Nothing selected can be cleaned{review.length > 0 ? " unless you include the locations marked Review first" : ""}.</div>
              ) : (
                <div>
                  Permanently delete about <b>{formatCount(files)} items</b> ({formatBytes(bytes)}) of junk?
                  <div style={{ color: "var(--protected)", fontWeight: 600 }}>Junk is deleted, not moved to the Recycle Bin. This can't be undone.</div>
                </div>
              )}
            </div>
          </div>

          <div className="max-h-[220px] overflow-y-auto border p-2" style={{ borderColor: "var(--line-strong)", borderRadius: 4 }}>
            {categories.map((c) => (
              <div key={c.id} className="mb-2">
                <div className="flex items-center gap-2 font-semibold">
                  <span className="min-w-0 flex-1">{c.name}</span>
                  <span className="num">{formatBytes(c.bytes)}</span>
                </div>
                {c.locations
                  .filter((l) => l.bytes > 0)
                  .map((l) => {
                    const skipped = l.level !== "safe" && !(includeReview && l.level === "review");
                    return (
                      <div key={l.path || l.label} className="flex items-center gap-2 pl-4" style={{ opacity: skipped ? 0.6 : 1 }}>
                        <SafetyIndicator level={l.level} reason={l.reason} short />
                        <span className="min-w-0 flex-1 truncate" title={l.path} style={{ textDecoration: skipped ? "line-through" : undefined }}>
                          {l.label}
                        </span>
                        <span className="num" style={{ color: "var(--text-2)" }}>
                          {formatBytes(l.bytes)}
                        </span>
                      </div>
                    );
                  })}
              </div>
            ))}
          </div>

          {review.length > 0 && (
            <fieldset className="group">
              <legend>Check before cleaning</legend>
              <div className="flex flex-col gap-[3px]">
                {[...new Set(review.map((x) => x.loc.reason))].map((reason) => (
                  <div key={reason} className="flex gap-[7px]">
                    <SafetyIndicator level="review" short />
                    <span>{reason}</span>
                  </div>
                ))}
              </div>
              <label className="mt-[7px] flex items-center gap-[7px]">
                <input type="checkbox" checked={includeReview} onChange={(e) => setIncludeReview(e.target.checked)} />
                Also clean {review.length === 1 ? `"${review[0].loc.label}"` : `the ${review.length} locations marked Review first`} ({formatBytes(review.reduce((a, x) => a + x.loc.bytes, 0))})
              </label>
            </fieldset>
          )}

          <div style={{ color: "var(--text-2)" }}>
            Sift skips files in use, links, and temporary files changed in the last 24 hours. The folders themselves stay.
            {categories.some((c) => c.id === "browserCache") && " Close your browsers first: files they have open can't be removed."}
            {needAdmin && " Some locations need administrator rights; without them, they are skipped."}
          </div>
        </div>
      )}
    </Dialog>
  );
}

function cleanSummary(r: CleanReport) {
  const head = r.bytesFreed > 0 || r.filesRemoved > 0 ? `Junk cleaned: ${formatBytes(r.bytesFreed)} freed.` : "No junk was removed.";
  return r.cancelled ? `${head} Stopped before the end.` : head;
}

function CleanResults({ report }: { report: CleanReport }) {
  const worked = report.locations.filter((l) => l.outcome === "removed" || l.outcome === "partial");
  return (
    <div className="flex flex-col gap-[9px]">
      <div className="flex gap-[11px]">
        <Glyph g={worked.length ? G.completed : G.info} size={28} style={{ color: worked.length ? "var(--safe)" : "var(--text-2)" }} />
        <div>
          <div>{cleanSummary(report)}</div>
          <div style={{ color: "var(--text-2)" }}>
            {report.locations.length === 0
              ? "The selected locations held nothing that could be removed."
              : `${formatCount(report.filesRemoved)} items removed from ${worked.length} of ${report.locations.length} locations. Each is listed in File > Removal history.`}
          </div>
        </div>
      </div>
      {report.locations.length > 0 && (
        <div className="max-h-[260px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
          {report.locations.map((l) => (
            <div key={`${l.categoryId}/${l.path || l.label}`} className="flex items-start gap-[7px] px-[7px] py-[4px]" style={{ borderBottom: "1px solid var(--line)" }}>
              <Glyph g={OUTCOME_GLYPH[l.outcome].g} size={14} style={{ marginTop: 1, color: OUTCOME_GLYPH[l.outcome].color }} />
              <div className="min-w-0 flex-1">
                <div className="truncate" title={l.path}>
                  <span style={{ fontWeight: 600 }}>{l.label}</span>
                  <span style={{ color: "var(--text-2)" }}> · {OUTCOME_LABEL[l.outcome]}</span>
                </div>
                {l.message && <div style={{ color: "var(--text-2)" }}>{l.message}</div>}
              </div>
              <div className="num shrink-0 text-right" style={{ width: 70 }}>
                {l.bytesFreed ? formatBytes(l.bytesFreed) : ""}
              </div>
            </div>
          ))}
        </div>
      )}
      <div style={{ color: "var(--text-2)" }}>Disk Analyzer still shows your last scan. Rescan to see the space you got back there.</div>
    </div>
  );
}
