// Startup: apps that start with Windows, with the same enabled state Task Manager shows.
// Enable/Disable changes that state as Task Manager does (src-tauri/src/startup.rs):
// Protected apps are never disabled, Review apps only after a confirmation, and apps that
// start for all users need administrator rights.

import { useEffect, useMemo, useState } from "react";
import { copyText, loadStartup, notify, openContextMenu, restartAsAdmin, setStartupEnabled, useApp, setSelection } from "../lib/store";
import type { StartupItem } from "../lib/types";
import { Dialog, EmptyState, InfoBar, PropRow, Splitter, ToolButton, ToolSep, usePaneWidth } from "../win/Controls";
import { G, Glyph, SafetyIndicator, SafetyNote, ShellIcon } from "../win/Glyph";
import { ListView, type Column } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar, properties, reveal } from "./shared";

type SortKey = "name" | "publisher" | "status" | "scope" | "source" | "safety";

const status = (i: StartupItem) => (i.enabled == null ? "Runs once" : i.enabled ? "Enabled" : "Disabled");

/** Why Enable/Disable can't be used on this app, if it can't. */
function cantToggle(i: StartupItem): string | null {
  if (i.enabled == null) return "Run-once entries start only once, at the next sign-in, and can't be enabled or disabled.";
  if (i.enabled && i.safety.level === "protected") return `Sift doesn't disable this app. ${i.safety.reason}`;
  return null;
}

type Pending = { item: StartupItem; ask: "review" | "admin" };

export function StartupTab() {
  const startup = useApp((s) => s.startup);
  const [selected, setSelected] = useState<string | null>(null);
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "name", desc: false });
  const [width, dragWidth] = usePaneWidth(320);
  const elevated = useApp((s) => s.system?.elevated ?? false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const needsAdmin = (i: StartupItem) => i.scope === "allUsers" && !elevated;

  const toggle = async (i: StartupItem) => {
    const why = cantToggle(i);
    if (why) return notify("info", why);
    if (needsAdmin(i)) return setPending({ item: i, ask: "admin" });
    if (i.enabled && i.safety.level === "review") return setPending({ item: i, ask: "review" });
    setBusy(true);
    await setStartupEnabled(i, !i.enabled);
    setBusy(false);
  };

  useEffect(() => {
    if (!startup.data && !startup.loading) void loadStartup();
  }, [startup.data, startup.loading]);
  useEffect(() => {
    const onRefresh = () => void loadStartup();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);

  const rows = useMemo(() => {
    const rank = { safe: 0, review: 1, protected: 2 };
    const val = (i: StartupItem): string | number =>
      sort.key === "publisher"
        ? (i.publisher ?? "").toLowerCase()
        : sort.key === "status"
          ? status(i)
          : sort.key === "scope"
            ? i.scope
            : sort.key === "source"
              ? i.source
              : sort.key === "safety"
                ? rank[i.safety.level]
                : i.name.toLowerCase();
    return [...(startup.data ?? [])].sort((x, y) => {
      const a = val(x);
      const b = val(y);
      const c = typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b));
      return sort.desc ? -c : c;
    });
  }, [startup.data, sort]);

  const sel = rows.find((i) => i.id === selected) ?? null;
  useEffect(() => {
    setSelection(sel?.targetPath && sel.targetExists ? { name: sel.name, path: sel.targetPath } : null);
  }, [sel]);

  const columns: Column<StartupItem>[] = [
    {
      key: "name",
      title: "Name",
      width: 260,
      render: (i) => (
        <>
          <ShellIcon req={i.targetPath && i.targetExists ? { kind: "file", value: i.targetPath } : null} fallback={G.startup} />
          <span className="truncate">{i.name}</span>
        </>
      ),
    },
    { key: "publisher", title: "Publisher", width: 180, render: (i) => <span className="truncate">{i.publisher ?? ""}</span> },
    { key: "status", title: "Status", width: 90, render: (i) => status(i) },
    { key: "scope", title: "For", width: 100, render: (i) => (i.scope === "allUsers" ? "All users" : "Current user") },
    { key: "source", title: "Started from", width: 140, render: (i) => i.source },
    { key: "safety", title: "Safety", width: 110, render: (i) => <SafetyIndicator level={i.safety.level} reason={i.safety.reason} /> },
  ];

  const menu = (i: StartupItem) => [
    { label: i.enabled === false ? "&Enable" : "&Disable", disabled: busy || !!cantToggle(i), title: cantToggle(i) ?? undefined, onClick: () => void toggle(i) },
    { separator: true as const },
    { label: "Open file &location", disabled: !i.targetExists, onClick: () => i.targetPath && reveal(i.targetPath) },
    { label: "P&roperties", disabled: !i.targetExists, onClick: () => i.targetPath && properties(i.targetPath) },
    { separator: true as const },
    { label: "Copy &command", onClick: () => void copyText(i.command) },
  ];

  const enabled = rows.filter((i) => i.enabled).length;

  return (
    <>
      <TabToolbar>
        <span title={sel ? (cantToggle(sel) ?? (needsAdmin(sel) ? "Needs administrator rights: this app starts for all users." : "")) : ""} className="inline-flex">
          <ToolButton
            glyph={sel && needsAdmin(sel) ? G.admin : G.power}
            label={sel?.enabled === false ? "Enable" : "Disable"}
            onClick={() => sel && void toggle(sel)}
            disabled={!sel || busy || !!cantToggle(sel)}
          />
        </span>
        <ToolSep />
        <ToolButton glyph={G.reveal} label="Open file location" onClick={() => sel?.targetPath && reveal(sel.targetPath)} disabled={!sel?.targetExists} />
        <ToolButton glyph={G.info} label="Properties" onClick={() => sel?.targetPath && properties(sel.targetPath)} disabled={!sel?.targetExists} />
        <ToolSep />
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void loadStartup()} title="Refresh (F5)" />
      </TabToolbar>
      {startup.error && <InfoBar>{startup.error}</InfoBar>}
      {!startup.data ? (
        <EmptyState glyph={G.startup} title={startup.loading ? "Reading startup apps…" : "Startup apps could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="startup"
            ariaLabel="Startup apps"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(i) => i.id}
            selected={selected}
            onSelect={(i) => setSelected(i.id)}
            sort={sort}
            onSort={(key, desc) => setSort({ key: key as SortKey, desc })}
            onContextMenu={(i, e) => i && openContextMenu(e, menu(i))}
            rowClass={(i) => (i.enabled === false ? "dim" : "")}
            empty="No apps start with Windows."
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {sel ? (
              <div className="flex h-full flex-col overflow-y-auto p-3">
                <div className="flex items-center gap-3">
                  <ShellIcon req={sel.targetPath && sel.targetExists ? { kind: "file", value: sel.targetPath, large: true } : null} size={32} fallback={G.startup} />
                  <div className="min-w-0">
                    <div className="selectable break-words text-[13px] font-semibold">{sel.name}</div>
                    <div style={{ color: "var(--text-2)" }}>{sel.publisher ?? "Unknown publisher"}</div>
                  </div>
                </div>
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <PropRow label="Status">{status(sel)}</PropRow>
                  <PropRow label="Entry name">{sel.entryName}</PropRow>
                  <PropRow label="Program">{sel.targetPath ? `${sel.targetPath}${sel.targetExists ? "" : " (not found)"}` : "Unknown"}</PropRow>
                  <PropRow label="Command">
                    <span className="break-all" style={{ fontFamily: "var(--mono)", fontSize: 11 }}>
                      {sel.command}
                    </span>
                  </PropRow>
                  <PropRow label="Registered in">
                    <span className="break-all">{sel.location}</span>
                  </PropRow>
                </div>
                <div className="mt-3">
                  <SafetyNote level={sel.safety.level} reason={sel.safety.reason} />
                </div>
              </div>
            ) : (
              <div className="p-3" style={{ color: "var(--text-2)" }}>Select a startup app to see its details.</div>
            )}
          </DetailsFrame>
        </div>
      )}
      {pending?.ask === "review" && <DisableDialog item={pending.item} onClose={() => setPending(null)} />}
      {pending?.ask === "admin" && <AdminDialog item={pending.item} onClose={() => setPending(null)} />}

      <TabStatus>
        <div>
          {rows.length} startup apps, {enabled} enabled
        </div>
        <div className="min-w-0 flex-1">Scheduled tasks and services are not listed.</div>
      </TabStatus>
    </>
  );
}

/** Disabling an app rated Review first: say why, and ask for a confirmation. */
function DisableDialog({ item, onClose }: { item: StartupItem; onClose: () => void }) {
  const [ack, setAck] = useState(false);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    await setStartupEnabled(item, false, true);
    onClose();
  };
  return (
    <Dialog
      title="Disable startup app"
      onClose={busy ? () => undefined : onClose}
      width={460}
      buttons={
        <>
          <button type="button" className="btn" onClick={() => void run()} disabled={!ack || busy}>
            Disable
          </button>
          <button type="button" className="btn default" onClick={onClose} disabled={busy}>
            Cancel
          </button>
        </>
      }
    >
      <p className="m-0">
        Stop <b>{item.name}</b> from starting with Windows? The app itself keeps working, and you can enable it again here or in Task Manager.
      </p>
      <div className="mt-[11px]">
        <SafetyNote level={item.safety.level} reason={item.safety.reason} />
      </div>
      <label className="mt-[11px] flex items-center gap-[7px]">
        <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} disabled={busy} />
        I've checked this app and want to disable it
      </label>
    </Dialog>
  );
}

/** Apps that start for all users are registered under HKLM, which needs elevation. */
function AdminDialog({ item, onClose }: { item: StartupItem; onClose: () => void }) {
  return (
    <Dialog
      title="Administrator rights needed"
      onClose={onClose}
      width={460}
      buttons={
        <>
          <button
            type="button"
            className="btn default"
            onClick={() => {
              onClose();
              void restartAsAdmin();
            }}
          >
            Restart as administrator
          </button>
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
        </>
      }
    >
      <div className="flex gap-[11px]">
        <Glyph g={G.admin} size={28} style={{ color: "var(--text-2)" }} />
        <div>
          <b>{item.name}</b> starts for all users, so Windows only lets an administrator {item.enabled ? "disable" : "enable"} it. Restart Sift as administrator, then try again.
        </div>
      </div>
    </Dialog>
  );
}
