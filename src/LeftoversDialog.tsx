// Leftovers: what an uninstalled app left behind (src-tauri/src/leftovers.rs). Opened after
// an uninstall finishes, from Installed Apps > Leftovers…, or with "Remove what's left…"
// for an app whose uninstaller is missing.

import { useEffect, useState } from "react";
import { api, errorCode, errorMessage } from "./lib/api";
import { formatBytes, formatCount, formatDate } from "./lib/format";
import { afterUndo, loadApps, notify, openLeftovers, restartAsAdmin, setState, useApp } from "./lib/store";
import type { Leftover, LeftoverKind, LeftoverRemoval, LeftoverScan, UninstalledApp } from "./lib/types";
import { Dialog, ProgressBar } from "./win/Controls";
import { G, Glyph, SafetyIndicator } from "./win/Glyph";

const GROUPS: { kinds: LeftoverKind[]; title: string; g: string }[] = [
  { kinds: ["folder"], title: "Folders", g: G.folder },
  { kinds: ["shortcut"], title: "Shortcuts", g: G.link },
  { kinds: ["registryKey", "registryValue"], title: "Registry", g: G.settings },
  { kinds: ["service", "task"], title: "Services and tasks", g: G.services },
];

/** What Undo can put back: registry entries, services and tasks, as a phrase. */
function savedKinds(items: Leftover[]): string | null {
  const parts = [
    items.some((i) => i.kind === "registryKey" || i.kind === "registryValue") && "registry entries",
    items.some((i) => i.kind === "service") && "services",
    items.some((i) => i.kind === "task") && "scheduled tasks",
  ].filter((p): p is string => !!p);
  if (parts.length === 0) return null;
  const text = parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
  return text[0].toUpperCase() + text.slice(1);
}

export function LeftoversDialog() {
  const appId = useApp((s) => s.leftoversFor);
  const elevated = useApp((s) => s.system?.elevated ?? false);
  const [recent, setRecent] = useState<UninstalledApp[] | null>(null);
  const [scan, setScan] = useState<LeftoverScan | null>(null);
  const [searching, setSearching] = useState(false);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const [ack, setAck] = useState(false);
  const [restore, setRestore] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [report, setReport] = useState<LeftoverRemoval | null>(null);
  const [undone, setUndone] = useState(false);
  const done = () => setState({ dialog: null, leftoversFor: null });

  const search = async (id: string) => {
    setSearching(true);
    setError(null);
    setScan(null);
    setReport(null);
    try {
      const s = await api.findLeftovers(id);
      setScan(s);
      setPicked(new Set(s.items.filter((i) => i.level === "safe").map((i) => i.id)));
      setAck(false);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSearching(false);
    }
  };

  useEffect(() => {
    if (appId) void search(appId);
    else
      api
        .recentUninstalls()
        .then(setRecent)
        .catch((e) => setError(errorMessage(e)));
  }, [appId]);

  const chosen = scan?.items.filter((i) => picked.has(i.id)) ?? [];
  const review = chosen.filter((i) => i.level !== "safe");
  const needAdmin = elevated ? [] : chosen.filter((i) => i.needsAdmin);
  const canRun = chosen.length > 0 && (review.length === 0 || ack) && !busy;

  const toggle = (ids: number[], on: boolean) =>
    setPicked((p) => {
      const next = new Set(p);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await api.removeLeftovers(
        chosen.map((i) => i.id),
        review.length > 0 && ack,
        elevated && restore,
      );
      setReport(r);
      const removed = r.results.filter((x) => x.outcome === "removed").length;
      notify(r.results.some((x) => x.outcome === "failed") ? "error" : "info", `Removed ${formatCount(removed)} of ${formatCount(r.results.length)} leftovers of ${scan?.name}.`);
      if (scan?.forced) void loadApps();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const undo = async () => {
    if (!report?.changeId) return;
    setError(null);
    try {
      const r = await api.undoChange(report.changeId, false);
      if (r.status === "done") {
        afterUndo(r.area);
        setUndone(true);
      } else setState({ dialog: "changes", leftoversFor: null });
    } catch (e) {
      if (errorCode(e) === "needs_admin") setError(`${errorMessage(e)}`);
      else setError(errorMessage(e));
    }
  };

  const title = scan ? `Leftovers of ${scan.name}` : "Leftovers";
  const buttons =
    scan && !report && scan.items.length > 0 ? (
      <>
        <button type="button" className="btn default" disabled={!canRun} onClick={() => void run()}>
          {busy ? "Removing…" : chosen.length === 1 ? "Remove 1 item" : `Remove ${formatCount(chosen.length)} items`}
        </button>
        <button type="button" className="btn" onClick={done} disabled={busy}>
          Cancel
        </button>
      </>
    ) : (
      <button type="button" className="btn default" onClick={done} disabled={busy || searching}>
        Close
      </button>
    );

  return (
    <Dialog title={title} onClose={busy ? () => undefined : done} width={720} buttons={buttons}>
      {error && (
        <div className="mb-[7px] flex gap-[7px]" style={{ color: "var(--protected)" }}>
          <Glyph g={G.error} size={14} />
          <span>{error}</span>
        </div>
      )}

      {!appId && !scan && !searching && <RecentUninstalls recent={recent} />}

      {searching && (
        <>
          <ProgressBar label="Looking for leftovers" />
          <p className="mt-[7px]" style={{ color: "var(--text-2)" }}>
            Looking in Program Files, AppData, the Start menu and the registry…
          </p>
        </>
      )}

      {scan && !report && scan.items.length === 0 && (
        <p>Nothing left behind: Sift found no folders, shortcuts or registry entries from {scan.name}.</p>
      )}

      {scan && !report && scan.items.length > 0 && (
        <div className="flex flex-col gap-[9px]">
          <div>
            Sift found {scan.items.length === 1 ? "1 thing" : `${formatCount(scan.items.length)} things`} {scan.name} left behind. Generally safe items are selected;
            check Review first items before you select them.
            <div style={{ color: "var(--text-2)" }}>
              Folders and shortcuts go to the Recycle Bin. Registry entries, services and scheduled tasks are saved first, so File &gt; Change
              history can put them back.
            </div>
            {scan.forced && (
              <div className="mt-[4px]" style={{ color: "var(--text-2)" }}>
                Its uninstaller is missing. Removing its entry from the registry also takes it off the list of installed apps.
              </div>
            )}
          </div>

          <div className="max-h-[330px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
            {GROUPS.map((group) => {
              const items = scan.items.filter((i) => group.kinds.includes(i.kind));
              if (items.length === 0) return null;
              const on = items.filter((i) => picked.has(i.id)).length;
              return (
                <div key={group.title}>
                  <label className="flex items-center gap-[7px] px-[7px] py-[5px]" style={{ background: "var(--chrome)", borderBottom: "1px solid var(--line)", fontWeight: 600 }}>
                    <input
                      type="checkbox"
                      checked={on === items.length}
                      ref={(el) => {
                        if (el) el.indeterminate = on > 0 && on < items.length;
                      }}
                      onChange={(e) => toggle(
                        items.map((i) => i.id),
                        e.target.checked,
                      )}
                      disabled={busy}
                    />
                    <Glyph g={group.g} size={14} style={{ color: "var(--text-2)" }} />
                    {group.title}
                    <span style={{ color: "var(--text-2)", fontWeight: 400 }}>
                      {on} of {items.length} selected
                    </span>
                  </label>
                  {items.map((i) => (
                    <label key={i.id} className="flex items-start gap-[7px] px-[7px] py-[4px]" style={{ borderBottom: "1px solid var(--line)" }}>
                      <input type="checkbox" className="mt-[2px]" checked={picked.has(i.id)} onChange={(e) => toggle([i.id], e.target.checked)} disabled={busy} />
                      <div className="min-w-0 flex-1">
                        <div className="selectable truncate" title={i.location}>
                          {i.location}
                        </div>
                        <div className="truncate" style={{ color: "var(--text-3)", fontSize: 11 }} title={i.reason}>
                          {i.reason}
                          {i.needsAdmin && !elevated ? " Needs administrator rights." : ""}
                        </div>
                      </div>
                      {i.kind === "folder" && i.size != null && (
                        <span className="shrink-0 tabular-nums" style={{ color: "var(--text-2)" }}>
                          {formatBytes(i.size)}
                        </span>
                      )}
                      <span className="w-[104px] shrink-0">
                        <SafetyIndicator level={i.level} />
                      </span>
                    </label>
                  ))}
                </div>
              );
            })}
          </div>

          {review.length > 0 && (
            <label className="flex items-center gap-[7px]">
              <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} disabled={busy} />
              I've checked the {review.length === 1 ? "item" : `${formatCount(review.length)} items`} marked Review first and want to remove{" "}
              {review.length === 1 ? "it" : "them"}
            </label>
          )}
          {elevated ? (
            <label className="flex items-center gap-[7px]">
              <input type="checkbox" checked={restore} onChange={(e) => setRestore(e.target.checked)} disabled={busy} />
              Create a restore point first
            </label>
          ) : (
            needAdmin.length > 0 && (
              <div className="flex items-center gap-[7px]">
                <Glyph g={G.admin} size={14} style={{ color: "var(--text-2)" }} />
                <span className="min-w-0 flex-1">
                  {needAdmin.length === 1 ? "1 selected item needs" : `${formatCount(needAdmin.length)} selected items need`} administrator rights. Sift will
                  skip {needAdmin.length === 1 ? "it" : "them"}, or restart as administrator and open Installed Apps &gt; Leftovers again.
                </span>
                <button type="button" className="btn small" onClick={() => void restartAsAdmin()} disabled={busy}>
                  Restart as administrator
                </button>
              </div>
            )
          )}
        </div>
      )}

      {scan && report && <LeftoverResults scan={scan} report={report} undone={undone} onUndo={() => void undo()} />}
    </Dialog>
  );
}

function RecentUninstalls({ recent }: { recent: UninstalledApp[] | null }) {
  if (!recent) return <div style={{ color: "var(--text-2)" }}>Reading recent uninstalls…</div>;
  if (recent.length === 0)
    return (
      <p>
        No apps to look at yet. When an app's uninstaller finishes in Sift, Sift offers to look for what it left behind; apps whose install Sift
        recorded (Track an install) appear here once they're uninstalled, however that happened. For an app whose uninstaller is missing, select it in
        Installed Apps and choose Remove what's left.
      </p>
    );
  return (
    <>
      <p className="mb-[7px]">
        Apps you uninstalled with Sift, and apps whose install Sift recorded that are gone now. Choose one to look for what it left behind.
      </p>
      <div className="max-h-[330px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
        {recent.map((a) => (
          <div key={a.id} className="flex items-center gap-[7px] px-[7px] py-[5px]" style={{ borderBottom: "1px solid var(--line)" }}>
            <Glyph g={G.apps} size={14} style={{ color: "var(--text-2)" }} />
            <div className="min-w-0 flex-1">
              <div className="truncate" style={{ fontWeight: 600 }}>
                {a.name}
              </div>
              <div style={{ color: "var(--text-2)" }}>
                {a.publisher ? `${a.publisher} · ` : ""}
                {a.outside ? `Uninstalled outside Sift; install recorded ${formatDate(a.atMs)}` : `Uninstalled ${formatDate(a.atMs)}`}
              </div>
            </div>
            <button type="button" className="btn small shrink-0" onClick={() => openLeftovers(a.id)}>
              Look for leftovers
            </button>
          </div>
        ))}
      </div>
    </>
  );
}

function LeftoverResults({ scan, report, undone, onUndo }: { scan: LeftoverScan; report: LeftoverRemoval; undone: boolean; onUndo: () => void }) {
  const removed = report.results.filter((r) => r.outcome === "removed");
  const problems = report.results.filter((r) => r.outcome !== "removed");
  const item = (id: number) => scan.items.find((i) => i.id === id);
  const saved = savedKinds(removed.map((r) => item(r.id)).filter((i): i is Leftover => !!i));
  return (
    <div className="flex flex-col gap-[9px]">
      <div className="flex gap-[11px]">
        <Glyph g={problems.length ? G.warning : G.completed} size={28} style={{ color: problems.length ? "var(--review)" : "var(--safe)" }} />
        <div className="min-w-0">
          <div>
            Removed {formatCount(removed.length)} of {formatCount(report.results.length)} {report.results.length === 1 ? "item" : "items"}
            {report.recycledBytes > 0 ? ` (${formatBytes(report.recycledBytes)} moved to the Recycle Bin)` : ""}.
          </div>
          {report.alsoRemoved.length > 0 && (
            <div style={{ color: "var(--text-2)" }} title={report.alsoRemoved.join("\n")}>
              Also removed {report.alsoRemoved.length === 1 ? "an empty publisher folder or key" : `${report.alsoRemoved.length} empty publisher folders and keys`}.
            </div>
          )}
          {report.restorePoint != null && <div style={{ color: "var(--text-2)" }}>Restore point made first (number {report.restorePoint}).</div>}
          {saved && report.changeId != null && (
            <div className="mt-[4px]">
              {undone ? (
                `${saved} are back.`
              ) : (
                <>
                  {saved} were saved first.{" "}
                  <button type="button" className="link" onClick={onUndo}>
                    Put them back
                  </button>
                </>
              )}
            </div>
          )}
        </div>
      </div>
      {problems.length > 0 && (
        <div className="max-h-[200px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
          {problems.map((r) => (
            <div key={r.id} className="px-[7px] py-[4px]" style={{ borderBottom: "1px solid var(--line)" }}>
              <div className="truncate" title={item(r.id)?.location}>
                {item(r.id)?.location}
              </div>
              <div style={{ color: r.outcome === "failed" ? "var(--protected)" : "var(--text-2)", fontSize: 11 }}>
                {r.outcome === "failed" ? "Not removed: " : "Skipped: "}
                {r.message}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
