// Startup tab > Show: Scheduled tasks. Tasks from Task Scheduler with the enabled state it
// shows. Enable/Disable changes only that flag (src-tauri/src/tasks.rs): Windows' own tasks
// and security software are never disabled, Review tasks only after a confirmation, and
// Windows asks for administrator rights for tasks that run as another account.

import { useEffect, useMemo, useState } from "react";
import { formatDate } from "../lib/format";
import { copyText, loadTasks, notify, openContextMenu, setSelection, setTaskEnabled, useApp } from "../lib/store";
import type { ScheduledTask } from "../lib/types";
import { EmptyState, InfoBar, PropRow, SearchField, Splitter, ToolButton, ToolSep, usePaneWidth, Switch } from "../win/Controls";
import { G, SafetyIndicator, SafetyNote, ShellIcon } from "../win/Glyph";
import { ListView, type Column } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar, properties, reveal } from "./shared";
import { AdminDialog, ConfirmDialog, SAFETY_RANK, plural, sortRows } from "./startupShared";

type SortKey = "name" | "publisher" | "status" | "runs" | "lastRun" | "nextRun" | "folder" | "safety";

/** Task Scheduler's local times ("YYYY-MM-DDTHH:MM:SS") as epoch ms; JS reads them as local. */
const localMs = (s: string | null) => (s ? new Date(s).getTime() : null);
const status = (t: ScheduledTask) => (t.running ? "Running" : t.enabled ? "Enabled" : "Disabled");
const runs = (t: ScheduledTask) => (t.triggers.length ? t.triggers.join(", ") : "When started");

/** Task Scheduler's result code for the last run, in words. */
export function resultText(code: number | null): string {
  if (code == null) return "";
  const u = code >>> 0;
  if (u === 0) return "Succeeded";
  if (u === 0x41301) return "Running now";
  if (u === 0x41303) return "Hasn't run yet";
  if (u === 0x41306) return "Stopped before it finished";
  if (u === 0x41325) return "Waiting to run";
  return `Failed (0x${u.toString(16).toUpperCase().padStart(8, "0")})`;
}

/** Why Enable/Disable can't be used on this task, if it can't. */
function cantToggle(t: ScheduledTask): string | null {
  if (t.enabled && t.safety.level === "protected") return `Sift doesn't disable this task. ${t.safety.reason}`;
  return null;
}

type Pending = { task: ScheduledTask; ask: "review" | "admin" };

export function TasksView() {
  const tasks = useApp((s) => s.tasks);
  const [selected, setSelected] = useState<string | null>(null);
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "name", desc: false });
  const [showWindows, setShowWindows] = useState(false);
  const [query, setQuery] = useState("");
  const [width, dragWidth] = usePaneWidth(340);
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);

  const change = async (t: ScheduledTask, enabled: boolean, acknowledgeReview = false) => {
    setBusy(true);
    const outcome = await setTaskEnabled(t, enabled, acknowledgeReview);
    setBusy(false);
    if (outcome === "needsAdmin") setPending({ task: t, ask: "admin" });
  };
  const toggle = (t: ScheduledTask) => {
    const why = cantToggle(t);
    if (why) return notify("info", why);
    if (t.enabled && t.safety.level === "review") return setPending({ task: t, ask: "review" });
    void change(t, !t.enabled);
  };

  useEffect(() => {
    if (!tasks.data && !tasks.loading) void loadTasks();
  }, [tasks.data, tasks.loading]);
  useEffect(() => {
    const onRefresh = () => void loadTasks();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);

  const hiddenCount = (tasks.data ?? []).filter((t) => t.windows).length;
  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = (tasks.data ?? []).filter(
      (t) => (showWindows || !t.windows) && (!q || t.name.toLowerCase().includes(q) || t.id.toLowerCase().includes(q) || (t.publisher ?? "").toLowerCase().includes(q)),
    );
    const val = (t: ScheduledTask): string | number => {
      switch (sort.key) {
        case "publisher":
          return (t.publisher ?? "").toLowerCase();
        case "status":
          return status(t);
        case "runs":
          return runs(t);
        case "lastRun":
          return localMs(t.lastRun) ?? 0;
        case "nextRun":
          return localMs(t.nextRun) ?? Number.MAX_SAFE_INTEGER;
        case "folder":
          return t.folder.toLowerCase();
        case "safety":
          return SAFETY_RANK[t.safety.level];
        default:
          return t.name.toLowerCase();
      }
    };
    return sortRows(list, val, sort.desc);
  }, [tasks.data, query, showWindows, sort]);

  const sel = rows.find((t) => t.id === selected) ?? null;
  useEffect(() => {
    setSelection(sel?.targetPath && sel.targetExists ? { name: sel.name, path: sel.targetPath } : null);
  }, [sel]);

  const columns: Column<ScheduledTask>[] = [
    {
      key: "name",
      title: "Name",
      width: 230,
      render: (t) => (
        <>
          <ShellIcon req={t.targetPath && t.targetExists ? { kind: "file", value: t.targetPath } : null} fallback={G.calendar} />
          <span className="truncate">{t.name}</span>
        </>
      ),
      tip: (t) => t.id,
    },
    { key: "publisher", title: "Publisher", width: 150, render: (t) => <span className="truncate">{t.publisher ?? ""}</span> },
    { key: "status", title: "Status", width: 110, render: (t) => (
        <>
          <Switch on={t.enabled} label={t.name} disabled={busy || !!cantToggle(t)} title={cantToggle(t) ?? status(t)} onToggle={() => toggle(t)} />
          {t.running && "Running"}
        </>
      ) },
    { key: "runs", title: "Runs", width: 140, render: (t) => <span className="truncate">{runs(t)}</span>, tip: runs },
    { key: "lastRun", title: "Last run", width: 120, render: (t) => formatDate(localMs(t.lastRun)) },
    { key: "nextRun", title: "Next run", width: 120, render: (t) => formatDate(localMs(t.nextRun)) },
    { key: "folder", title: "Folder", width: 120, render: (t) => <span className="truncate">{t.folder}</span>, tip: (t) => t.folder },
    { key: "safety", title: "Safety", width: 110, render: (t) => <SafetyIndicator level={t.safety.level} reason={t.safety.reason} /> },
  ];

  const menu = (t: ScheduledTask) => [
    { label: t.enabled ? "&Disable" : "&Enable", disabled: busy || !!cantToggle(t), title: cantToggle(t) ?? undefined, onClick: () => toggle(t) },
    { separator: true as const },
    { label: "Open file &location", disabled: !t.targetExists, onClick: () => t.targetPath && reveal(t.targetPath) },
    { label: "P&roperties", disabled: !t.targetExists, onClick: () => t.targetPath && properties(t.targetPath) },
    { separator: true as const },
    { label: "Copy &command", disabled: !t.command, onClick: () => t.command && void copyText(t.command) },
    { label: "Copy task &path", onClick: () => void copyText(t.id) },
  ];

  const enabled = rows.filter((t) => t.enabled).length;

  return (
    <>
      <TabToolbar>
        <span title={sel ? (cantToggle(sel) ?? "") : ""} className="inline-flex">
          <ToolButton glyph={G.power} label={sel?.enabled === false ? "Enable" : "Disable"} onClick={() => sel && toggle(sel)} disabled={!sel || busy || !!cantToggle(sel)} />
        </span>
        <ToolSep />
        <ToolButton glyph={G.reveal} label="Open file location" onClick={() => sel?.targetPath && reveal(sel.targetPath)} disabled={!sel?.targetExists} />
        <ToolButton glyph={G.info} label="Properties" onClick={() => sel?.targetPath && properties(sel.targetPath)} disabled={!sel?.targetExists} />
        <ToolSep />
        <label className="flex items-center gap-[6px] whitespace-nowrap px-1">
          <input type="checkbox" checked={showWindows} onChange={(e) => setShowWindows(e.target.checked)} />
          Show Windows tasks
        </label>
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void loadTasks()} title="Refresh (F5)" />
        <span className="flex-1" />
        <SearchField value={query} onChange={setQuery} placeholder="Search tasks (Ctrl+F)" />
      </TabToolbar>
      {tasks.error && <InfoBar>{tasks.error}</InfoBar>}
      {!tasks.data ? (
        <EmptyState glyph={G.calendar} title={tasks.loading ? "Reading scheduled tasks…" : "Scheduled tasks could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="tasks"
            ariaLabel="Scheduled tasks"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(t) => t.id}
            selected={selected}
            onSelect={(t) => setSelected(t.id)}
            sort={sort}
            onSort={(key, desc) => setSort({ key: key as SortKey, desc })}
            onContextMenu={(t, e) => t && openContextMenu(e, menu(t))}
            rowClass={(t) => (t.enabled ? "" : "dim")}
            empty={query ? "No tasks match your search." : "No scheduled tasks besides Windows' own."}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>{sel ? <TaskDetails task={sel} /> : <div className="p-3" style={{ color: "var(--text-2)" }}>Select a task to see its details.</div>}</DetailsFrame>
        </div>
      )}
      {pending?.ask === "review" && (
        <ConfirmDialog
          title="Disable scheduled task"
          action="Disable"
          check="I've checked this task and want to disable it"
          safety={pending.task.safety}
          onConfirm={() => change(pending.task, false, true)}
          onClose={() => setPending((p) => (p?.ask === "review" ? null : p))}
        >
          Stop <b>{pending.task.name}</b> from running? The app it belongs to stays installed, and you can enable the task again here or in Task Scheduler.
        </ConfirmDialog>
      )}
      {pending?.ask === "admin" && (
        <AdminDialog onClose={() => setPending(null)}>
          <b>{pending.task.name}</b> runs for another account or with administrator rights, so Windows only lets an administrator {pending.task.enabled ? "disable" : "enable"} it.
        </AdminDialog>
      )}

      <TabStatus>
        <div className="min-w-0 flex-1">
          {plural(rows.length, "task")}, {enabled} enabled{!showWindows && hiddenCount > 0 ? `, ${plural(hiddenCount, "Windows task")} hidden` : ""}
        </div>
      </TabStatus>
    </>
  );
}

function TaskDetails({ task: t }: { task: ScheduledTask }) {
  return (
    <div className="flex h-full flex-col overflow-y-auto p-3">
      <div className="flex items-center gap-3">
        <ShellIcon req={t.targetPath && t.targetExists ? { kind: "file", value: t.targetPath, large: true } : null} size={32} fallback={G.calendar} />
        <div className="min-w-0">
          <div className="selectable break-words text-[13px] font-semibold">{t.name}</div>
          <div style={{ color: "var(--text-2)" }}>{t.publisher ?? "Unknown publisher"}</div>
        </div>
      </div>
      {t.description && (
        <p className="selectable m-0 mt-3" style={{ color: "var(--text-2)" }}>
          {t.description}
        </p>
      )}
      <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
        <PropRow label="Status">{status(t)}</PropRow>
        <PropRow label="Runs">{runs(t)}</PropRow>
        <PropRow label="Last run">{t.lastRun ? `${formatDate(localMs(t.lastRun))}, ${resultText(t.lastResult).toLowerCase()}` : "Never"}</PropRow>
        <PropRow label="Next run">{t.nextRun ? formatDate(localMs(t.nextRun)) : "Not scheduled"}</PropRow>
        <PropRow label="Program">{t.targetPath ? `${t.targetPath}${t.targetExists ? "" : " (not found)"}` : t.command ? "Unknown" : (t.actionNote ?? "None")}</PropRow>
        {t.command && (
          <PropRow label="Command">
            <span className="break-all" style={{ fontFamily: "var(--mono)", fontSize: 11 }}>
              {t.command}
            </span>
          </PropRow>
        )}
        <PropRow label="Runs as">
          {t.runAs ?? "Unknown"}
          {t.highestPrivileges ? ", with administrator rights" : ""}
        </PropRow>
        <PropRow label="Task path">
          <span className="break-all">
            {t.id}
            {t.hidden ? " (hidden in Task Scheduler)" : ""}
          </span>
        </PropRow>
      </div>
      <div className="mt-3">
        <SafetyNote level={t.safety.level} reason={t.safety.reason} />
      </div>
    </div>
  );
}
