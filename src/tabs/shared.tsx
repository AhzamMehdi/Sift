// Pieces shared by the tabs: toolbar/status slots, the scan picker, the entry details
// pane and the standard file/folder context menu.

import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { api, errorMessage } from "../lib/api";
import { CATEGORY_LABELS } from "../lib/categories";
import { formatBytes, formatCount, formatDate, formatAgo } from "../lib/format";
import { iconForEntry, useTypeName } from "../lib/icons";
import { isPhonePath, copyText, notify, openInAnalyzer, requestRemoval, setState, useApp } from "../lib/store";
import type { Entry, EntryDetails } from "../lib/types";
import { G, Glyph, SafetyNote, ShellIcon } from "../win/Glyph";
import { PropRow } from "../win/Controls";
import type { MenuItem } from "../win/Menu";

export const SlotContext = createContext<{ toolbar: HTMLElement | null; status: HTMLElement | null }>({ toolbar: null, status: null });

/** The current tab's toolbar, rendered above the tab strip. */
export function TabToolbar({ children }: { children: ReactNode }) {
  const { toolbar } = useContext(SlotContext);
  return toolbar ? createPortal(children, toolbar) : null;
}

/** The current tab's status-bar panes. */
export function TabStatus({ children }: { children: ReactNode }) {
  const { status } = useContext(SlotContext);
  return status ? createPortal(children, status) : null;
}

/** Combo box listing saved scans (complete or partial). */
export function ScanPicker({ width = 230 }: { width?: number }) {
  const scans = useApp((s) => s.scans);
  const scanId = useApp((s) => s.scanId);
  const browsable = scans.filter((s) => s.status === "completed" || s.status === "cancelled");
  return (
    <select
      className="combo"
      style={{ width }}
      value={scanId ?? ""}
      onChange={(e) => setState({ scanId: Number(e.target.value) })}
      aria-label="Saved scan"
      title="Saved scan to show"
    >
      {browsable.length === 0 && <option value="">No saved scans</option>}
      {browsable.map((s) => (
        <option key={s.id} value={s.id}>
          {s.rootPath} ({s.status === "cancelled" ? "partial, " : ""}
          {formatAgo(s.finishedAtMs)})
        </option>
      ))}
    </select>
  );
}

export function useCurrentScan() {
  const scans = useApp((s) => s.scans);
  const scanId = useApp((s) => s.scanId);
  return scans.find((s) => s.id === scanId) ?? null;
}

const PHONE_NOTE = "Not available for files on a phone";

export function reveal(path: string) {
  if (isPhonePath(path)) return notify("info", "Files on a phone can't be shown from here. Open the phone under This PC in File Explorer.");
  api.revealPath(path).catch((e) => notify("error", errorMessage(e)));
}

export function openFolder(path: string) {
  api.openFolder(path).catch((e) => notify("error", errorMessage(e)));
}

export function properties(path: string) {
  if (isPhonePath(path)) return notify("info", "Windows can't show properties for files on a phone from here.");
  api.properties(path).catch((e) => notify("error", errorMessage(e)));
}

/** The standard menu for a file or folder from a saved scan. */
export function entryMenu(entry: Entry, path: string, opts: { scanId?: number | null; inAnalyzer?: boolean; onOpen?: () => void } = {}): MenuItem[] {
  const items: MenuItem[] = [];
  const phone = isPhonePath(path);
  if (opts.onOpen && entry.kind === "directory") items.push({ label: "&Open", shortcut: "Enter", onClick: opts.onOpen });
  if (!opts.inAnalyzer && opts.scanId != null) {
    items.push({ label: "Show in Disk &Analyzer", onClick: () => openInAnalyzer(opts.scanId!, entry.id) });
  }
  items.push(
    { label: "Show in File &Explorer", disabled: phone, title: phone ? PHONE_NOTE : undefined, onClick: () => reveal(path) },
    { separator: true },
    { label: "Copy &path", shortcut: "Ctrl+Shift+C", onClick: () => void copyText(path) },
    { label: "Copy &name", onClick: () => void copyText(entry.name) },
    { separator: true },
    ...deleteItems(entry, phone),
    { separator: true },
    { label: "P&roperties", shortcut: "Alt+Enter", disabled: phone, title: phone ? PHONE_NOTE : undefined, onClick: () => properties(path) },
  );
  return items;
}

/** Delete and Delete permanently for a scan entry; both open the Delete dialog to confirm. */
export function deleteItems(entry: Entry, phone = false): MenuItem[] {
  const why =
    entry.parentId == null
      ? "This is the scanned folder itself. Remove items inside it instead."
      : entry.kind === "link"
        ? "Links and junctions take no space, so Sift does not remove them."
        : undefined;
  // No Recycle Bin there, so there is only one way to delete.
  if (phone) return [{ label: "Delete permanen&tly…", shortcut: "Del", disabled: !!why, title: why, onClick: () => requestRemoval([entry.id], "permanent") }];
  return [
    { label: "&Delete…", shortcut: "Del", disabled: !!why, title: why, onClick: () => requestRemoval([entry.id], "recycle") },
    { label: "Delete permanen&tly…", shortcut: "Shift+Del", disabled: !!why, title: why, onClick: () => requestRemoval([entry.id], "permanent") },
  ];
}

function TypeLabel({ entry }: { entry: Entry }) {
  const name = useTypeName(entry.kind === "file" ? entry.extension : null);
  if (entry.kind === "directory") return <>File folder</>;
  if (entry.kind === "link") return <>Link or junction (not followed)</>;
  return <>{name || `${CATEGORY_LABELS[entry.category]} file`}</>;
}

/** Explorer-style details pane for an entry in a saved scan. */
export function EntryDetailsPane({ entryId, scanId, inAnalyzer = false }: { entryId: number | null; scanId: number | null; inAnalyzer?: boolean }) {
  const dataVersion = useApp((s) => s.dataVersion);
  const [d, setD] = useState<EntryDetails | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (entryId == null) {
      setD(null);
      return;
    }
    let stale = false;
    setError(null);
    const t = window.setTimeout(() => {
      api
        .details(entryId)
        .then((r) => !stale && setD(r))
        .catch((e) => !stale && setError(errorMessage(e)));
    }, 60);
    return () => {
      stale = true;
      window.clearTimeout(t);
    };
  }, [entryId, dataVersion]);

  if (entryId == null) return <div className="p-3" style={{ color: "var(--text-2)" }}>Select an item to see its details.</div>;
  if (error) return <div className="p-3">{error}</div>;
  if (!d || d.entry.id !== entryId) return <div className="p-3" style={{ color: "var(--text-3)" }}>Loading…</div>;
  const e = d.entry;
  const fileSize = e.kind === "file" ? e.size + e.linkedBytes : e.size;

  return (
    <div className="flex h-full flex-col overflow-y-auto p-3">
      <div className="flex items-center gap-3">
        <ShellIcon req={iconForEntry(e, true)} size={32} />
        <div className="min-w-0">
          <div className="selectable break-all text-[13px] font-semibold">{e.name}</div>
          <div style={{ color: "var(--text-2)" }}>
            <TypeLabel entry={e} />
          </div>
        </div>
      </div>

      {(!d.live.exists || d.live.changedSinceScan || e.access !== "ok" || e.scanState === "notScanned") && (
        <div className="mt-3 flex flex-col gap-1">
          {!d.live.exists && <Flag glyph={G.error}>No longer exists on disk.</Flag>}
          {d.live.exists && d.live.changedSinceScan && <Flag glyph={G.info}>Changed since the scan.</Flag>}
          {e.access === "denied" && <Flag glyph={G.warning}>Access denied. Contents were not counted.</Flag>}
          {e.scanState === "notScanned" && <Flag glyph={G.warning}>Not scanned (the scan was stopped).</Flag>}
        </div>
      )}

      <div className="mt-3 flex flex-wrap gap-[7px]">
        <button type="button" className="btn small" onClick={() => reveal(d.path)} disabled={!d.live.exists || isPhonePath(d.path)}>
          <Glyph g={G.reveal} size={12} /> Show in Explorer
        </button>
        <button type="button" className="btn small" onClick={() => properties(d.path)} disabled={!d.live.exists || isPhonePath(d.path)}>
          Properties
        </button>
        <button type="button" className="btn small" onClick={() => void copyText(d.path)}>
          Copy path
        </button>
        {!inAnalyzer && scanId != null && (
          <button type="button" className="btn small" onClick={() => openInAnalyzer(scanId, e.id)}>
            Show in Disk Analyzer
          </button>
        )}
      </div>

      <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
        <PropRow label="Location">
          <span className="break-all">{d.parentPath ?? d.path}</span>
        </PropRow>
        <PropRow label="Size">
          {formatBytes(fileSize)} <span style={{ color: "var(--text-2)" }}>({fileSize.toLocaleString()} bytes)</span>
        </PropRow>
        {e.kind === "directory" && e.linkedBytes > 0 && (
          <PropRow label="Hard links">{formatBytes(e.linkedBytes)} more in files already counted under another name</PropRow>
        )}
        {d.otherNames.length > 0 && (
          <PropRow label="Hard links">
            {e.linkedBytes > 0 ? "The same file is counted at:" : "Counted here. The same file is also at:"}
            {d.otherNames.map((n) => (
              <div key={n.entryId} className="break-all" style={{ color: "var(--text-2)" }}>
                {n.path}
              </div>
            ))}
          </PropRow>
        )}
        {e.kind === "file" && (
          <PropRow label="Size on disk">{d.live.allocatedSize != null ? formatBytes(d.live.allocatedSize) : "Unavailable"}</PropRow>
        )}
        {e.kind === "directory" && (
          <PropRow label="Contains">
            {formatCount(e.fileCount)} files, {formatCount(e.dirCount)} folders
          </PropRow>
        )}
        <PropRow label="Created">{formatDate(e.createdMs)}</PropRow>
        <PropRow label="Modified">{formatDate(e.modifiedMs)}</PropRow>
        <PropRow label="Attributes">{attributeText(e) || "None"}</PropRow>
      </div>

      {e.safety && (
        <div className="mt-3">
          <SafetyNote level={e.safety.level} reason={e.safety.reason} />
        </div>
      )}
    </div>
  );
}

function Flag({ glyph, children }: { glyph: string; children: ReactNode }) {
  return (
    <div className="flex items-center gap-2">
      <Glyph g={glyph} size={12} style={{ color: "var(--text-2)" }} />
      <span>{children}</span>
    </div>
  );
}

function attributeText(e: Entry) {
  return [e.readOnly && "Read-only", e.hidden && "Hidden", e.system && "System"].filter(Boolean).join(", ");
}

/** A details pane frame with a header, used to the right of list views. */
export function DetailsFrame({ width, children }: { width: number; children: ReactNode }) {
  return (
    <aside className="pane flex min-h-0 flex-col" style={{ width, flexShrink: 0 }} aria-label="Details">
      {children}
    </aside>
  );
}
