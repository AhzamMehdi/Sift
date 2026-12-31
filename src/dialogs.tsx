// Options (property sheet), About, Keyboard shortcuts, Clear history, Delete and
// Removal history dialogs.

import { useEffect, useRef, useState } from "react";
import { api, errorCode, errorMessage } from "./lib/api";
import { SAFETY_LABELS } from "./lib/categories";
import { formatBytes, formatCount, formatDate } from "./lib/format";
import type { ChangeArea, ChangeSetInfo } from "./lib/types";
import { TABS, afterRemoval, afterUndo, notify, refreshScans, setState, updateSettings, useApp, type Settings } from "./lib/store";
import type { ItemResult, Outcome, PlannedItem, RemovalLogEntry, RemovalMode, RemovalPlan, RemovalReport, RuleInfo, SystemDetails } from "./lib/types";
import { Dialog, ProgressBar, PropRow } from "./win/Controls";
import { G, Glyph, SafetyIndicator } from "./win/Glyph";
import { reveal } from "./tabs/shared";
import { SignInDialog } from "./SignIn";
import { LeftoversDialog } from "./LeftoversDialog";
import { TrackInstallDialog } from "./TrackInstallDialog";

const close = () => setState({ dialog: null });

export function DialogHost() {
  const dialog = useApp((s) => s.dialog);
  if (dialog === "options") return <OptionsDialog />;
  if (dialog === "about") return <AboutDialog />;
  if (dialog === "shortcuts") return <ShortcutsDialog />;
  if (dialog === "clearHistory") return <ClearHistoryDialog />;
  if (dialog === "signIn") return <SignInDialog />;
  if (dialog === "remove") return <RemoveDialog />;
  if (dialog === "removalLog") return <RemovalLogDialog />;
  if (dialog === "closeToTray") return <CloseDialog />;
  if (dialog === "changes") return <ChangeHistoryDialog />;
  if (dialog === "restorePoint") return <RestorePointDialog />;
  if (dialog === "leftovers") return <LeftoversDialog />;
  if (dialog === "trackInstall") return <TrackInstallDialog />;
  return null;
}

const AREA: Record<ChangeArea, { label: string; g: string }> = {
  startup: { label: "Startup apps", g: G.startup },
  tasks: { label: "Scheduled tasks", g: G.calendar },
  services: { label: "Services", g: G.services },
  uninstall: { label: "Leftovers", g: G.broom },
  tweaks: { label: "Tweaks", g: G.tweaks },
  system: { label: "System", g: G.settings },
};

/** File > Change history: changes Sift made to Windows settings, each with Undo. */
function ChangeHistoryDialog() {
  const [sets, setSets] = useState<ChangeSetInfo[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [needsAdmin, setNeedsAdmin] = useState<string | null>(null);
  const [busy, setBusy] = useState<number | null>(null);
  /** Settings changed since Sift's change: confirm before undoing anyway. */
  const [ask, setAsk] = useState<{ id: number; lines: string[] } | null>(null);
  const load = () =>
    api
      .listChanges()
      .then(setSets)
      .catch((e) => setError(errorMessage(e)));
  useEffect(() => void load(), []);

  const undo = async (id: number, force: boolean) => {
    setBusy(id);
    setError(null);
    setNeedsAdmin(null);
    setAsk(null);
    try {
      const r = await api.undoChange(id, force);
      if (r.status === "changedSince") setAsk({ id, lines: r.lines });
      else {
        afterUndo(r.area);
        await load();
      }
    } catch (e) {
      if (errorCode(e) === "needs_admin") setNeedsAdmin(errorMessage(e));
      else setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Dialog
      title="Change history"
      onClose={close}
      width={640}
      buttons={
        <button type="button" className="btn default" onClick={close}>
          Close
        </button>
      }
    >
      <div className="mb-[7px]" style={{ color: "var(--text-2)" }}>
        Changes Sift has made to Windows settings, newest first. Undo puts back exactly what a change replaced.
      </div>
      {needsAdmin && (
        <div className="mb-[7px] flex items-center gap-[7px]">
          <span className="min-w-0 flex-1">{needsAdmin}</span>
        </div>
      )}
      {error && (
        <div className="mb-[7px]" style={{ color: "var(--protected)" }}>
          {error}
        </div>
      )}
      {sets && sets.length === 0 && <div>Sift hasn't changed any Windows settings yet.</div>}
      {sets && sets.length > 0 && (
        <div className="max-h-[360px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
          {sets.map((c) => {
            const area = c.area ? AREA[c.area] : null;
            return (
              <div key={c.id} className="px-[7px] py-[6px]" style={{ borderBottom: "1px solid var(--line)" }}>
                <div className="flex items-start gap-[7px]">
                  <Glyph g={area?.g ?? G.settings} size={14} style={{ marginTop: 2, color: "var(--text-2)" }} />
                  <div className="min-w-0 flex-1">
                    <div className="truncate" style={{ fontWeight: 600, opacity: c.undoneAtMs ? 0.6 : 1 }} title={c.title}>
                      {c.title}
                    </div>
                    <div style={{ color: "var(--text-2)" }}>
                      {formatDate(c.atMs)}
                      {area ? ` · ${area.label}` : ""}
                      {c.undoneAtMs ? ` · Undone ${formatDate(c.undoneAtMs)}` : ""}
                    </div>
                    {c.lines.map((l, i) => (
                      <div key={i} className="selectable truncate" style={{ color: "var(--text-3)", fontSize: 11 }} title={l}>
                        {l}
                      </div>
                    ))}
                  </div>
                  {!c.undoneAtMs && (
                    <button type="button" className="btn small shrink-0" disabled={busy != null} onClick={() => void undo(c.id, false)}>
                      {busy === c.id ? "Undoing…" : "Undo"}
                    </button>
                  )}
                </div>
                {ask?.id === c.id && (
                  <div className="mt-[6px] rounded-[6px] p-[7px]" style={{ background: "var(--review-bg)", color: "var(--text)" }}>
                    <div>Something has changed these settings since Sift did. Undo anyway puts back what Sift replaced, over the newer setting:</div>
                    {ask.lines.map((l, i) => (
                      <div key={i} className="truncate" style={{ fontSize: 11 }} title={l}>
                        {l}
                      </div>
                    ))}
                    <div className="mt-[6px] flex gap-[7px]">
                      <button type="button" className="btn small" onClick={() => void undo(c.id, true)}>
                        Undo anyway
                      </button>
                      <button type="button" className="btn small" onClick={() => setAsk(null)}>
                        Cancel
                      </button>
                    </div>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </Dialog>
  );
}

/** Tools > Create a restore point. */
function RestorePointDialog() {
  const elevated = useApp((s) => s.system?.elevated ?? false);
  const [step, setStep] = useState<"ready" | "working" | "created" | "off" | "failed">("ready");
  const [sequence, setSequence] = useState<number | null>(null);
  const [message, setMessage] = useState("");
  const create = async () => {
    setStep("working");
    try {
      const r = await api.createRestorePoint();
      if (r.status === "created") {
        setSequence(r.sequence);
        setStep("created");
      } else setStep("off");
    } catch (e) {
      setMessage(errorMessage(e));
      setStep("failed");
    }
  };
  const openSettings = () => void api.openSystemProtection().catch((e) => notify("error", errorMessage(e)));
  return (
    <Dialog
      title="Create a restore point"
      onClose={close}
      width={460}
      buttons={
        step === "ready" ? (
          <>
            <button type="button" className="btn default" disabled={!elevated} onClick={() => void create()}>
              Create restore point
            </button>
            <button type="button" className="btn" onClick={close}>
              Cancel
            </button>
          </>
        ) : (
          <>
            {(step === "created" || step === "off") && (
              <button type="button" className="btn" onClick={openSettings}>
                Open System Protection
              </button>
            )}
            <button type="button" className="btn default" disabled={step === "working"} onClick={close}>
              Close
            </button>
          </>
        )
      }
    >
      {step === "ready" && (
        <>
          <p>
            A restore point saves Windows' system files, settings and installed programs, so System Restore can take the PC back to this moment if
            something goes wrong. Your documents and photos aren't affected.
          </p>
          <p className="mt-[7px]" style={{ color: "var(--text-2)" }}>
            Windows makes at most one restore point a day: if it made one in the last 24 hours, it keeps that one.
            {!elevated && " Making a restore point needs administrator rights."}
          </p>
        </>
      )}
      {step === "working" && (
        <>
          <ProgressBar label="Creating a restore point" />
          <p className="mt-[7px]">Creating a restore point. This can take a minute or two.</p>
        </>
      )}
      {step === "created" && (
        <p>
          Restore point ready (number {sequence}). To go back to it, open System Protection and choose System Restore.
        </p>
      )}
      {step === "off" && (
        <p>
          System Protection is off for your system drive, so Windows can't make restore points. To turn it on, open System Protection, select the
          drive, choose Configure, then Turn on system protection.
        </p>
      )}
      {step === "failed" && <p style={{ color: "var(--protected)" }}>{message}</p>}
    </Dialog>
  );
}

/** The close button, until the user says what it should do (src-tauri/src/tray.rs). */
function CloseDialog() {
  const [remember, setRemember] = useState(true);
  const choose = (action: "tray" | "exit") => {
    if (remember) updateSettings({ closeAction: action });
    close();
    void (action === "tray" ? api.hideToTray() : api.quit()).catch((e) => notify("error", errorMessage(e)));
  };
  return (
    <Dialog
      title="Close Sift"
      onClose={close}
      width={400}
      buttons={
        <>
          <button type="button" className="btn default" onClick={() => choose("tray")}>
            Keep running
          </button>
          <button type="button" className="btn" onClick={() => choose("exit")}>
            Exit Sift
          </button>
          <button type="button" className="btn" onClick={close}>
            Cancel
          </button>
        </>
      }
    >
      <p>Keep Sift running next to the clock? Scans keep going while the window is closed.</p>
      <p className="mt-[7px]" style={{ color: "var(--text-2)" }}>
        Can't see the icon? Click ^ next to the clock.
      </p>
      <label className="mt-[11px] flex items-center gap-[7px]">
        <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
        Don't ask again
      </label>
    </Dialog>
  );
}

function useSystemDetails() {
  const [d, setD] = useState<SystemDetails | null>(null);
  useEffect(() => {
    api.systemDetails().then(setD).catch(() => undefined);
  }, []);
  return d;
}

type Page = "general" | "appearance" | "safety";

function OptionsDialog() {
  const settings = useApp((s) => s.settings);
  const [draft, setDraft] = useState<Settings>(settings);
  const [page, setPage] = useState<Page>("general");
  const dirty = JSON.stringify(draft) !== JSON.stringify(settings);
  const set = (patch: Partial<Settings>) => setDraft((d) => ({ ...d, ...patch }));
  const apply = () => updateSettings(draft);

  return (
    <Dialog
      title="Options"
      onClose={close}
      width={560}
      buttons={
        <>
          <button
            type="button"
            className="btn default"
            onClick={() => {
              apply();
              close();
            }}
          >
            OK
          </button>
          <button type="button" className="btn" onClick={close}>
            Cancel
          </button>
          <button type="button" className="btn" onClick={apply} disabled={!dirty}>
            Apply
          </button>
        </>
      }
    >
      <div className="tabstrip" role="tablist" style={{ background: "transparent", padding: 0 }}>
        {(
          [
            ["general", "General"],
            ["appearance", "Appearance"],
            ["safety", "Safety and privacy"],
          ] as const
        ).map(([id, label]) => (
          <button key={id} type="button" role="tab" className="tab" aria-selected={page === id} onClick={() => setPage(id)}>
            {label}
          </button>
        ))}
      </div>
      <div className="flex min-h-[330px] flex-col gap-[11px] border border-t-0 p-[11px]" style={{ borderColor: "var(--line-strong)", background: "var(--pane)" }}>
        {page === "general" && (
          <>
            <fieldset className="group">
              <legend>Startup</legend>
              <label className="flex items-center gap-[7px]">
                Open Sift on
                <select className="combo" value={draft.startTab} onChange={(e) => set({ startTab: e.target.value as Settings["startTab"] })}>
                  {TABS.map((t) => (
                    <option key={t.id} value={t.id}>
                      the {t.label} tab
                    </option>
                  ))}
                  <option value="last">the tab I used last</option>
                </select>
              </label>
            </fieldset>
            <fieldset className="group">
              <legend>Drivers and Windows updates</legend>
              <label className="flex items-center gap-[7px]">
                <input type="checkbox" checked={draft.checkOnStart} onChange={(e) => set({ checkOnStart: e.target.checked })} />
                Look for new ones when Sift opens, once a day
              </label>
              <div className="mt-[7px]" style={{ color: "var(--text-2)" }}>
                Asks Windows Update. Sift tells you what it finds and installs nothing by itself.
              </div>
            </fieldset>
            <fieldset className="group">
              <legend>Closing the window</legend>
              <label className="flex items-center gap-[7px]">
                When I close the window,
                <select className="combo" value={draft.closeAction} onChange={(e) => set({ closeAction: e.target.value as Settings["closeAction"] })}>
                  <option value="tray">keep Sift running in the notification area</option>
                  <option value="exit">exit Sift</option>
                  <option value="ask">ask me what to do</option>
                </select>
              </label>
              <div className="mt-[7px]" style={{ color: "var(--text-2)" }}>
                File &gt; Exit, and Exit in the tray icon's menu, always close Sift.
              </div>
            </fieldset>
            <fieldset className="group">
              <legend>Scanning</legend>
              <label className="flex items-center gap-[7px]">
                Folders read at once
                <select className="combo" value={draft.scanThreads} onChange={(e) => set({ scanThreads: Number(e.target.value) })}>
                  <option value={0}>Automatic (recommended)</option>
                  <option value={2}>2 (gentler on hard drives)</option>
                  <option value={4}>4</option>
                  <option value={8}>8 (fastest on SSDs)</option>
                </select>
              </label>
              <div className="mt-[7px]" style={{ color: "var(--text-2)" }}>
                Scanning reads file information only. It never opens, changes or deletes your files.
              </div>
            </fieldset>
            <fieldset className="group">
              <legend>Sizes</legend>
              <label className="flex items-center gap-[7px]">
                <input type="radio" name="units" checked={!draft.decimalUnits} onChange={() => set({ decimalUnits: false })} />
                Like File Explorer (1 KB = 1,024 bytes)
              </label>
              <label className="mt-[5px] flex items-center gap-[7px]">
                <input type="radio" name="units" checked={draft.decimalUnits} onChange={() => set({ decimalUnits: true })} />
                Like drive makers (1 kB = 1,000 bytes)
              </label>
            </fieldset>
          </>
        )}
        {page === "appearance" && (
          <>
            <fieldset className="group">
              <legend>Theme</legend>
              {(
                [
                  ["system", "Use my Windows setting"],
                  ["light", "Light"],
                  ["dark", "Dark"],
                ] as const
              ).map(([v, label]) => (
                <label key={v} className="mb-[5px] flex items-center gap-[7px]">
                  <input type="radio" name="theme" checked={draft.theme === v} onChange={() => set({ theme: v })} />
                  {label}
                </label>
              ))}
              <label className="mt-[4px] flex items-center gap-[7px]">
                <input type="checkbox" checked={draft.useWindowsAccent} onChange={(e) => set({ useWindowsAccent: e.target.checked })} />
                Use my Windows accent color
              </label>
            </fieldset>
            <fieldset className="group">
              <legend>Treemap</legend>
              <label className="flex items-center gap-[7px]">
                Color tiles
                <select className="combo" value={draft.treemapColors} onChange={(e) => set({ treemapColors: e.target.value as Settings["treemapColors"] })}>
                  <option value="type">by file type</option>
                  <option value="safety">by safety</option>
                </select>
              </label>
              <label className="mt-[7px] flex items-center gap-[7px]">
                <input type="checkbox" checked={draft.treemapLabels} onChange={(e) => set({ treemapLabels: e.target.checked })} />
                Show names on tiles
              </label>
            </fieldset>
            <fieldset className="group">
              <legend>Window</legend>
              <label className="flex items-center gap-[7px]">
                <input type="checkbox" checked={draft.showStatusBar} onChange={(e) => set({ showStatusBar: e.target.checked })} />
                Show the status bar
              </label>
              <label className="mt-[5px] flex items-center gap-[7px]">
                <input type="checkbox" checked={draft.showDetails} onChange={(e) => set({ showDetails: e.target.checked })} />
                Show the details pane
              </label>
            </fieldset>
          </>
        )}
        {page === "safety" && <SafetyPage draft={draft} set={set} />}
      </div>
    </Dialog>
  );
}

function SafetyPage({ draft, set }: { draft: Settings; set: (p: Partial<Settings>) => void }) {
  const [rules, setRules] = useState<RuleInfo[]>([]);
  const details = useSystemDetails();
  useEffect(() => {
    api.safetyRules().then(setRules).catch(() => undefined);
  }, []);
  return (
    <>
      <fieldset className="group">
        <legend>Safety guidance</legend>
        <div style={{ color: "var(--text-2)" }}>
          Sift rates items with fixed rules about known Windows locations. Names alone are never trusted, and anything unrecognized is marked Review first. The
          ratings are guidance, not a guarantee.
        </div>
        <div className="mt-[7px] max-h-[110px] overflow-y-auto border p-[5px]" style={{ borderColor: "var(--line)" }}>
          {rules.map((r) => (
            <div key={r.rule} className="flex gap-2 py-[2px]">
              <span style={{ width: 104, flexShrink: 0 }}>
                <SafetyIndicator level={r.level} />
              </span>
              <span className="min-w-0">{r.reason}</span>
            </div>
          ))}
        </div>
        <label className="mt-[7px] flex items-center gap-[7px]">
          <input type="checkbox" checked={draft.includeProtected} onChange={(e) => set({ includeProtected: e.target.checked })} />
          Show {SAFETY_LABELS.protected.toLowerCase()} items in Large Files, Duplicates and Empty Folders
        </label>
      </fieldset>
      <fieldset className="group">
        <legend>Privacy</legend>
        <div>Scan results stay on this PC. Sift does not connect to the internet.</div>
        <PropRow label="Scan database">
          {details ? `${details.databasePath} (${formatBytes(details.databaseBytes)})` : ""}
        </PropRow>
        <div className="mt-[5px] flex gap-[7px]">
          <button type="button" className="btn" onClick={() => details && reveal(details.databasePath)} disabled={!details}>
            Open folder
          </button>
          <button type="button" className="btn" onClick={() => setState({ dialog: "clearHistory" })}>
            Clear scan history…
          </button>
        </div>
      </fieldset>
      <fieldset className="group">
        <legend>Administrator access</legend>
        <div className="flex items-center gap-[7px]">
          <Glyph g={G.admin} size={14} />
          <span className="flex-1">
            {details?.elevated
              ? "Sift is running as administrator and can read protected folders."
              : "Sift is running as a standard user. Some protected folders cannot be read."}
          </span>
        </div>
      </fieldset>
    </>
  );
}

function AboutDialog() {
  const d = useSystemDetails();
  return (
    <Dialog
      title="About Sift"
      onClose={close}
      width={440}
      buttons={
        <button type="button" className="btn default" onClick={close}>
          OK
        </button>
      }
    >
      <div className="flex gap-[11px]">
        <img
          src="/icon-48.png"
          srcSet="/icon-48.png 1x, /icon-60.png 1.25x, /icon-72.png 1.5x, /icon-96.png 2x"
          width={48}
          height={48}
          className="flex-none self-start"
          alt=""
        />
        <div>
          <div className="text-[14px] font-semibold">Sift</div>
          <div>Version {d?.version ?? ""}</div>
          <div className="mt-[7px]" style={{ color: "var(--text-2)" }}>
            Shows what is using your storage and which of it is safe to deal with. Sift deletes only what you choose, checks each item again first, and never removes or disables Protected items. Files you delete go to the Recycle Bin unless you ask otherwise; junk you clean is deleted permanently.
          </div>
        </div>
      </div>
      <div className="mt-[11px] border-t pt-[7px]" style={{ borderColor: "var(--line)" }}>
        <PropRow label="Windows">{d ? `${d.osName} (build ${d.osBuild})` : ""}</PropRow>
        <PropRow label="WebView2">{d?.webviewVersion ?? ""}</PropRow>
        <PropRow label="Built with">Tauri, React, d3-hierarchy and SQLite</PropRow>
        <PropRow label="Log files">{d?.logDir ?? ""}</PropRow>
      </div>
    </Dialog>
  );
}

const SHORTCUTS: [string, string][] = [
  ["Ctrl+1 to Ctrl+7", "Switch to a tab"],
  ["Ctrl+Tab, Ctrl+Shift+Tab", "Next or previous tab"],
  ["Ctrl+Page Down, Ctrl+Page Up", "Next or previous sub tab"],
  ["Ctrl+F", "Search in the current tab"],
  ["F5", "Refresh, or rescan in Disk Analyzer"],
  ["Ctrl+O", "Scan a folder"],
  ["Alt, then a letter", "Open a menu"],
  ["Arrow keys, Home, End", "Move through lists"],
  ["Right, Left", "Expand or collapse a folder"],
  ["Backspace", "Up one folder in Disk Analyzer"],
  ["Enter", "Open the selected item"],
  ["Shift+F10, Menu key", "Show the context menu"],
  ["Ctrl+Shift+C", "Copy the selected item's path"],
  ["Alt+Enter", "Properties of the selected item"],
  ["Esc", "Close a menu or dialog"],
];

function ShortcutsDialog() {
  return (
    <Dialog
      title="Keyboard shortcuts"
      onClose={close}
      width={440}
      buttons={
        <button type="button" className="btn default" onClick={close}>
          OK
        </button>
      }
    >
      <div className="grid grid-cols-[170px_1fr] gap-y-[5px]">
        {SHORTCUTS.map(([k, v]) => (
          <div key={k} className="contents">
            <span style={{ color: "var(--text-2)" }}>{k}</span>
            <span>{v}</span>
          </div>
        ))}
      </div>
    </Dialog>
  );
}

function ClearHistoryDialog() {
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    try {
      const freed = await api.clearScanHistory();
      await refreshScans();
      setState({ scanId: null, dataVersion: Date.now() });
      notify("info", `Scan history cleared. ${formatBytes(freed)} freed.`);
      close();
    } catch (e) {
      notify("error", errorMessage(e));
      setBusy(false);
    }
  };
  return (
    <Dialog
      title="Clear scan history"
      onClose={close}
      width={420}
      buttons={
        <>
          <button type="button" className="btn default" onClick={() => void run()} disabled={busy}>
            {busy ? "Clearing…" : "Clear history"}
          </button>
          <button type="button" className="btn" onClick={close} disabled={busy}>
            Cancel
          </button>
        </>
      }
    >
      <div className="flex gap-[11px]">
        <Glyph g={G.warning} size={28} style={{ color: "var(--review)" }} />
        <div>
          Remove all saved scan results from Sift? You will need to scan again to use Disk Analyzer and the scan-based tools.
          <div className="mt-[7px]" style={{ color: "var(--text-2)" }}>
            This deletes only Sift's own database records. Your files are not affected.
          </div>
        </div>
      </div>
    </Dialog>
  );
}

// ---------------------------------------------------------------- Delete

export const OUTCOME_LABEL: Record<Outcome, string> = { removed: "Removed", partial: "Partly removed", skipped: "Skipped", failed: "Failed" };
export const OUTCOME_GLYPH: Record<Outcome, { g: string; color: string }> = {
  removed: { g: G.completed, color: "var(--safe)" },
  partial: { g: G.warning, color: "var(--review)" },
  skipped: { g: G.info, color: "var(--text-2)" },
  failed: { g: G.error, color: "var(--protected)" },
};

function itemsLabel(items: { name: string }[]) {
  return items.length === 1 ? `"${items[0].name}"` : `${formatCount(items.length)} items`;
}

function reportSummary(r: RemovalReport) {
  const done = r.results.filter((x) => x.outcome === "removed" || x.outcome === "partial");
  const notDone = r.results.length - done.length;
  const verb = r.mode === "recycle" ? "Moved to the Recycle Bin" : "Permanently deleted";
  const head = done.length ? `${verb}: ${itemsLabel(done)}, ${formatBytes(r.bytesFreed)}.` : "Nothing was removed.";
  return notDone ? `${head} ${formatCount(notDone)} not removed.` : head;
}

/** Delete: shows what Sift would do with the request, item by item, then does it. */
function RemoveDialog() {
  const request = useApp((s) => s.removal);
  const [plan, setPlan] = useState<RemovalPlan | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [chosen, setMode] = useState<RemovalMode>(request?.mode ?? "recycle");
  const [ack, setAck] = useState(false);
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<RemovalReport | null>(null);
  const actionRef = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const done = () => setState({ dialog: null, removal: null });

  useEffect(() => {
    if (!request) return;
    let stale = false;
    api
      .planRemoval(request.entryIds)
      .then((p) => !stale && setPlan(p))
      .catch((e) => !stale && setError(errorMessage(e)));
    return () => {
      stale = true;
    };
  }, [request]);

  const mode: RemovalMode = plan?.permanentOnly ? "permanent" : chosen;
  const items = plan?.items ?? [];
  const removable = items.filter((i) => i.verdict === "ready" || i.verdict === "review");
  const review = items.filter((i) => i.verdict === "review");
  const blocked = items.filter((i) => i.verdict === "blocked");
  const gone = items.filter((i) => i.verdict === "gone");
  const actionable = [...removable, ...gone];
  const canRun = !!plan && !busy && !report && actionable.length > 0 && (review.length === 0 || ack);

  // Enter confirms a Recycle Bin move; for permanent deletion the safe choice has focus.
  useEffect(() => {
    if (!plan || report) return;
    (mode === "recycle" && canRun ? actionRef.current : cancelRef.current)?.focus();
  }, [plan, mode, report]);

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await api.removeEntries(
        actionable.map((i) => i.entryId),
        mode,
        ack,
      );
      setReport(r);
      notify(r.results.some((x) => x.outcome === "failed") ? "error" : "info", reportSummary(r));
      await afterRemoval();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const actionLabel = busy ? "Removing…" : mode === "recycle" ? "Move to Recycle Bin" : "Delete permanently";
  const buttons = report ? (
    <button type="button" className="btn default" onClick={done}>
      Close
    </button>
  ) : (
    <>
      <button ref={actionRef} type="button" className={`btn${mode === "recycle" ? " default" : ""}`} onClick={() => void run()} disabled={!canRun}>
        {actionLabel}
      </button>
      <button ref={cancelRef} type="button" className={`btn${mode === "permanent" ? " default" : ""}`} onClick={done} disabled={busy}>
        Cancel
      </button>
    </>
  );

  return (
    <Dialog title="Delete" onClose={busy ? () => undefined : done} width={560} buttons={buttons}>
      {error && (
        <div className="mb-[7px] flex gap-[7px]" style={{ color: "var(--protected)" }}>
          <Glyph g={G.error} size={14} />
          <span>{error}</span>
        </div>
      )}
      {report ? (
        <RemovalResults report={report} />
      ) : !plan ? (
        !error && <div style={{ color: "var(--text-2)" }}>Checking the selection…</div>
      ) : (
        <div className="flex flex-col gap-[9px]">
          <div className="flex gap-[11px]">
            <Glyph g={mode === "recycle" ? G.delete : G.warning} size={28} style={{ color: mode === "recycle" ? "var(--text-2)" : "var(--protected)" }} />
            <div className="min-w-0">
              {actionable.length === 0 ? (
                <div>None of the selected items can be removed.</div>
              ) : mode === "recycle" ? (
                <div>
                  Move {itemsLabel(removable.length ? removable : gone)} ({formatBytes(plan.bytes)}) to the Recycle Bin?
                  <div style={{ color: "var(--text-2)" }}>You can restore it from the Recycle Bin until it is emptied.</div>
                </div>
              ) : (
                <div>
                  Permanently delete {itemsLabel(removable.length ? removable : gone)} ({formatBytes(plan.bytes)})?
                  <div style={{ color: "var(--protected)", fontWeight: 600 }}>{plan.permanentOnly ? "A phone has no Recycle Bin, so this can't be undone." : "This can't be undone."}</div>
                </div>
              )}
            </div>
          </div>

          <PlannedList items={items} />

          {review.length > 0 && (
            <fieldset className="group">
              <legend>Check before removing</legend>
              <div className="flex flex-col gap-[3px]">
                {[...new Set(review.map((r) => r.safety.reason))].map((reason) => (
                  <div key={reason} className="flex gap-[7px]">
                    <SafetyIndicator level="review" short />
                    <span>{reason}</span>
                  </div>
                ))}
              </div>
              <label className="mt-[7px] flex items-center gap-[7px]">
                <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} disabled={busy} />
                I've checked {review.length === 1 ? "this item" : `these ${formatCount(review.length)} items`} and want to remove {review.length === 1 ? "it" : "them"}
              </label>
            </fieldset>
          )}

          {actionable.length > 0 && !plan.permanentOnly && (
            <fieldset className="group">
              <legend>How to remove</legend>
              <label className="flex items-center gap-[7px]">
                <input type="radio" name="removal-mode" checked={mode === "recycle"} onChange={() => setMode("recycle")} disabled={busy} />
                Move to the Recycle Bin (can be restored)
              </label>
              <label className="mt-[3px] flex items-center gap-[7px]">
                <input type="radio" name="removal-mode" checked={mode === "permanent"} onChange={() => setMode("permanent")} disabled={busy} />
                Delete permanently (can't be undone)
              </label>
            </fieldset>
          )}

          <div style={{ color: "var(--text-2)" }}>
            Just before removing, Sift checks each item again and skips anything that changed since the scan.
            {blocked.length > 0 && ` ${formatCount(blocked.length)} of the selected items will be left alone.`}
          </div>
        </div>
      )}
    </Dialog>
  );
}

function PlannedList({ items }: { items: PlannedItem[] }) {
  return (
    <div className="max-h-[180px] overflow-y-auto border" style={{ borderColor: "var(--line)", background: "var(--pane)" }}>
      {items.map((i) => {
        const out = i.verdict === "blocked";
        return (
          <div key={i.entryId} className="flex items-start gap-[7px] px-[7px] py-[4px]" style={{ borderBottom: "1px solid var(--line)", opacity: out ? 0.75 : 1 }}>
            <Glyph g={i.kind === "directory" ? G.folder : G.page} size={14} style={{ marginTop: 1, color: "var(--text-2)" }} />
            <div className="min-w-0 flex-1">
              <div className="truncate" style={{ fontWeight: 600, textDecoration: out ? "line-through" : undefined }} title={i.path}>
                {i.name}
              </div>
              <div className="truncate" style={{ color: "var(--text-2)" }} title={i.path}>
                {i.path}
              </div>
              {(i.reason || i.verdict === "gone") && (
                <div style={{ color: out ? "var(--protected)" : "var(--text-2)" }}>
                  {i.verdict === "gone" ? "Already gone from disk. It will be cleared from the scan." : `Won't be removed: ${i.reason}`}
                </div>
              )}
              {i.keptBytes > 0 && (
                <div style={{ color: "var(--text-2)" }}>{formatBytes(i.keptBytes)} stays on disk: the same files have other names (hard links).</div>
              )}
            </div>
            <div className="num shrink-0 text-right" style={{ width: 70 }}>
              {formatBytes(i.size)}
            </div>
            <div className="shrink-0" style={{ width: 104 }}>
              <SafetyIndicator level={i.safety.level} reason={i.safety.reason} />
            </div>
          </div>
        );
      })}
    </div>
  );
}

function RemovalResults({ report }: { report: RemovalReport }) {
  const outcomes = report.results.map((r) => r.outcome);
  const head: Outcome = outcomes.includes("failed")
    ? "failed"
    : outcomes.every((o) => o === "removed")
      ? "removed"
      : outcomes.some((o) => o === "removed" || o === "partial")
        ? "partial"
        : "skipped";
  return (
    <div className="flex flex-col gap-[9px]">
      <div className="flex gap-[11px]">
        <Glyph g={OUTCOME_GLYPH[head].g} size={28} style={{ color: OUTCOME_GLYPH[head].color }} />
        <div>{reportSummary(report)}</div>
      </div>
      <div className="max-h-[220px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
        {report.results.map((r: ItemResult) => (
          <div key={r.entryId} className="flex items-start gap-[7px] px-[7px] py-[4px]" style={{ borderBottom: "1px solid var(--line)" }}>
            <Glyph g={OUTCOME_GLYPH[r.outcome].g} size={14} style={{ marginTop: 1, color: OUTCOME_GLYPH[r.outcome].color }} />
            <div className="min-w-0 flex-1">
              <div className="truncate" title={r.path}>
                <span style={{ fontWeight: 600 }}>{r.name}</span>
                <span style={{ color: "var(--text-2)" }}> · {OUTCOME_LABEL[r.outcome]}</span>
              </div>
              {r.message && <div style={{ color: "var(--text-2)" }}>{r.message}</div>}
            </div>
            <div className="num shrink-0 text-right" style={{ width: 70 }}>
              {r.bytesFreed ? formatBytes(r.bytesFreed) : ""}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- Removal history

function RemovalLogDialog() {
  const [log, setLog] = useState<RemovalLogEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api
      .removalLog()
      .then(setLog)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  return (
    <Dialog
      title="Removal history"
      onClose={close}
      width={640}
      buttons={
        <button type="button" className="btn default" onClick={close}>
          Close
        </button>
      }
    >
      <div className="mb-[7px]" style={{ color: "var(--text-2)" }}>
        Everything Sift has removed or tried to remove, newest first. Items moved to the Recycle Bin can be restored from there.
      </div>
      {error && <div style={{ color: "var(--protected)" }}>{error}</div>}
      {log && log.length === 0 && <div>Sift hasn't removed anything yet.</div>}
      {log && log.length > 0 && (
        <div className="max-h-[340px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
          {log.map((l, i) => (
            <div key={i} className="flex items-start gap-[7px] px-[7px] py-[4px]" style={{ borderBottom: "1px solid var(--line)" }}>
              <Glyph g={OUTCOME_GLYPH[l.outcome].g} size={14} style={{ marginTop: 1, color: OUTCOME_GLYPH[l.outcome].color }} />
              <div className="min-w-0 flex-1">
                <div className="truncate" title={l.path}>
                  {l.path}
                </div>
                <div style={{ color: "var(--text-2)" }}>
                  {formatDate(l.atMs)} · {OUTCOME_LABEL[l.outcome]}
                  {l.outcome !== "skipped" && (l.mode === "uninstall" ? " by its uninstaller" : l.mode === "recycle" ? " to the Recycle Bin" : " permanently")}
                  {l.message ? ` · ${l.message}` : ""}
                </div>
              </div>
              <div className="num shrink-0 text-right" style={{ width: 70 }}>
                {l.bytes ? formatBytes(l.bytes) : ""}
              </div>
            </div>
          ))}
        </div>
      )}
    </Dialog>
  );
}
