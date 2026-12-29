// Startup tab > Show: Services. Windows services (not drivers) and how each starts.
// The one change offered is Automatic (starts with Windows) or Manual (starts when
// something needs it), as the Services console does (src-tauri/src/services.rs). Sift
// never sets a service to Disabled, never starts or stops one, and leaves Windows' own
// services and security software alone. Changing a service always needs administrator
// rights.

import { useEffect, useMemo, useState } from "react";
import { copyText, loadServices, notify, openContextMenu, setServiceAutomatic, setSelection, useApp } from "../lib/store";
import type { ServiceItem } from "../lib/types";
import { EmptyState, InfoBar, PropRow, SearchField, Splitter, ToolButton, ToolSep, usePaneWidth } from "../win/Controls";
import { G, SafetyIndicator, SafetyNote, ShellIcon, StatusDot } from "../win/Glyph";
import { ListView, type Column } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar, properties, reveal } from "./shared";
import { AdminDialog, ConfirmDialog, SAFETY_RANK, plural, sortRows } from "./startupShared";

type SortKey = "name" | "publisher" | "starts" | "status" | "account" | "safety";

const START_LABELS: Record<ServiceItem["start"], string> = {
  automatic: "Automatic",
  delayed: "Automatic (delayed)",
  manual: "Manual",
  disabled: "Disabled",
  other: "Other",
};

const isAutomatic = (s: ServiceItem) => s.start === "automatic" || s.start === "delayed";
const starts = (s: ServiceItem) => `${START_LABELS[s.start]}${s.triggered && s.start !== "disabled" ? ", on triggers" : ""}`;
const status = (s: ServiceItem) => (s.running ? "Running" : "Stopped");

/** Why the start type can't be changed here, if it can't. */
function cantChange(s: ServiceItem): string | null {
  if (s.safety.level === "protected") return `Sift doesn't change how this service starts. ${s.safety.reason}`;
  if (s.start === "other") return "This service starts with Windows' core and can't be changed here.";
  return null;
}

type Pending = { service: ServiceItem; ask: "review" | "admin" };

export function ServicesView() {
  const services = useApp((s) => s.services);
  const elevated = useApp((s) => s.system?.elevated ?? false);
  const [selected, setSelected] = useState<string | null>(null);
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "name", desc: false });
  const [showWindows, setShowWindows] = useState(false);
  const [query, setQuery] = useState("");
  const [width, dragWidth] = usePaneWidth(340);
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);

  const change = async (s: ServiceItem, automatic: boolean, acknowledgeReview = false) => {
    setBusy(true);
    const outcome = await setServiceAutomatic(s, automatic, acknowledgeReview);
    setBusy(false);
    if (outcome === "needsAdmin") setPending({ service: s, ask: "admin" });
  };
  /** Set the start type to Automatic or Manual, asking first where needed. */
  const setStart = (s: ServiceItem, automatic: boolean) => {
    const why = cantChange(s);
    if (why) return notify("info", why);
    if (!elevated) return setPending({ service: s, ask: "admin" });
    if (!automatic && isAutomatic(s) && s.safety.level === "review") return setPending({ service: s, ask: "review" });
    void change(s, automatic);
  };

  useEffect(() => {
    if (!services.data && !services.loading) void loadServices();
  }, [services.data, services.loading]);
  useEffect(() => {
    const onRefresh = () => void loadServices();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);

  const hiddenCount = (services.data ?? []).filter((s) => s.windows).length;
  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = (services.data ?? []).filter(
      (s) => (showWindows || !s.windows) && (!q || s.name.toLowerCase().includes(q) || s.id.toLowerCase().includes(q) || (s.publisher ?? "").toLowerCase().includes(q)),
    );
    const val = (s: ServiceItem): string | number => {
      switch (sort.key) {
        case "publisher":
          return (s.publisher ?? "").toLowerCase();
        case "starts":
          return starts(s);
        case "status":
          return status(s);
        case "account":
          return (s.account ?? "").toLowerCase();
        case "safety":
          return SAFETY_RANK[s.safety.level];
        default:
          return s.name.toLowerCase();
      }
    };
    return sortRows(list, val, sort.desc);
  }, [services.data, query, showWindows, sort]);

  const sel = rows.find((s) => s.id === selected) ?? null;
  useEffect(() => {
    setSelection(sel?.targetPath && sel.targetExists ? { name: sel.name, path: sel.targetPath } : null);
  }, [sel]);

  const columns: Column<ServiceItem>[] = [
    {
      key: "name",
      title: "Name",
      width: 270,
      render: (s) => (
        <>
          <ShellIcon req={s.targetPath && s.targetExists && !s.sharedProcess ? { kind: "file", value: s.targetPath } : null} fallback={G.services} />
          <span className="truncate">{s.name}</span>
        </>
      ),
      tip: (s) => s.id,
    },
    { key: "publisher", title: "Publisher", width: 170, render: (s) => <span className="truncate">{s.publisher ?? ""}</span> },
    { key: "starts", title: "Starts", width: 150, render: (s) => <span className="truncate">{starts(s)}</span> },
    { key: "status", title: "Status", width: 100, render: (s) => <StatusDot on={s.running}>{status(s)}</StatusDot> },
    { key: "account", title: "Runs as", width: 150, render: (s) => <span className="truncate">{s.account ?? ""}</span> },
    { key: "safety", title: "Safety", width: 110, render: (s) => <SafetyIndicator level={s.safety.level} reason={s.safety.reason} /> },
  ];

  const menu = (s: ServiceItem) => [
    { label: "Start &automatically", disabled: busy || !!cantChange(s) || isAutomatic(s), title: cantChange(s) ?? undefined, onClick: () => setStart(s, true) },
    { label: "Start &manually", disabled: busy || !!cantChange(s) || s.start === "manual", title: cantChange(s) ?? undefined, onClick: () => setStart(s, false) },
    { separator: true as const },
    { label: "Open file &location", disabled: !s.targetExists, onClick: () => s.targetPath && reveal(s.targetPath) },
    { label: "P&roperties", disabled: !s.targetExists, onClick: () => s.targetPath && properties(s.targetPath) },
    { separator: true as const },
    { label: "Copy &command", onClick: () => void copyText(s.command) },
    { label: "Copy service &name", onClick: () => void copyText(s.id) },
  ];

  // The toolbar button flips between the two: Automatic → Manual, anything else → Automatic.
  const toggleLabel = sel && isAutomatic(sel) ? "Start manually" : "Start automatically";
  const automaticCount = rows.filter(isAutomatic).length;

  return (
    <>
      <TabToolbar>
        <span title={sel ? (cantChange(sel) ?? (elevated ? "" : "Needs administrator rights: Windows only lets an administrator change services.")) : ""} className="inline-flex">
          <ToolButton
            glyph={sel && !elevated ? G.admin : G.power}
            label={toggleLabel}
            onClick={() => sel && setStart(sel, !isAutomatic(sel))}
            disabled={!sel || busy || !!cantChange(sel)}
          />
        </span>
        <ToolSep />
        <ToolButton glyph={G.reveal} label="Open file location" onClick={() => sel?.targetPath && reveal(sel.targetPath)} disabled={!sel?.targetExists} />
        <ToolButton glyph={G.info} label="Properties" onClick={() => sel?.targetPath && properties(sel.targetPath)} disabled={!sel?.targetExists} />
        <ToolSep />
        <label className="flex items-center gap-[6px] whitespace-nowrap px-1">
          <input type="checkbox" checked={showWindows} onChange={(e) => setShowWindows(e.target.checked)} />
          Show Windows services
        </label>
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void loadServices()} title="Refresh (F5)" />
        <span className="flex-1" />
        <SearchField value={query} onChange={setQuery} placeholder="Search services (Ctrl+F)" />
      </TabToolbar>
      {services.error && <InfoBar>{services.error}</InfoBar>}
      {!services.data ? (
        <EmptyState glyph={G.services} title={services.loading ? "Reading services…" : "Services could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="services"
            ariaLabel="Services"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(s) => s.id}
            selected={selected}
            onSelect={(s) => setSelected(s.id)}
            sort={sort}
            onSort={(key, desc) => setSort({ key: key as SortKey, desc })}
            onContextMenu={(s, e) => s && openContextMenu(e, menu(s))}
            rowClass={(s) => (isAutomatic(s) ? "" : "dim")}
            empty={query ? "No services match your search." : "No services besides Windows' own."}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {sel ? <ServiceDetails service={sel} /> : <div className="p-3" style={{ color: "var(--text-2)" }}>Select a service to see its details.</div>}
          </DetailsFrame>
        </div>
      )}
      {pending?.ask === "review" && (
        <ConfirmDialog
          title="Start service manually"
          action="Start manually"
          check="I've checked this service and want it to start manually"
          safety={pending.service.safety}
          onConfirm={() => change(pending.service, false, true)}
          onClose={() => setPending((p) => (p?.ask === "review" ? null : p))}
        >
          Stop <b>{pending.service.name}</b> from starting with Windows? It will start when an app or Windows needs it, and you can set it back to Automatic here or in Services.
        </ConfirmDialog>
      )}
      {pending?.ask === "admin" && (
        <AdminDialog onClose={() => setPending(null)}>Windows only lets an administrator change how <b>{pending.service.name}</b> starts.</AdminDialog>
      )}

      <TabStatus>
        <div className="min-w-0 flex-1">
          {plural(rows.length, "service")}, {automaticCount} {automaticCount === 1 ? "starts" : "start"} with Windows
          {!showWindows && hiddenCount > 0 ? `, ${plural(hiddenCount, "Windows service")} hidden` : ""}
        </div>
      </TabStatus>
    </>
  );
}

function ServiceDetails({ service: s }: { service: ServiceItem }) {
  return (
    <div className="flex h-full flex-col overflow-y-auto p-3">
      <div className="flex items-center gap-3">
        <ShellIcon req={s.targetPath && s.targetExists && !s.sharedProcess ? { kind: "file", value: s.targetPath, large: true } : null} size={32} fallback={G.services} />
        <div className="min-w-0">
          <div className="selectable break-words text-[13px] font-semibold">{s.name}</div>
          <div style={{ color: "var(--text-2)" }}>{s.publisher ?? "Unknown publisher"}</div>
        </div>
      </div>
      {s.description && (
        <p className="selectable m-0 mt-3" style={{ color: "var(--text-2)" }}>
          {s.description}
        </p>
      )}
      <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
        <PropRow label="Starts">{starts(s)}</PropRow>
        <PropRow label="Status">
          {status(s)}
          {s.processId != null ? ` (process ${s.processId})` : ""}
        </PropRow>
        <PropRow label="Service name">
          <span className="selectable">{s.id}</span>
        </PropRow>
        <PropRow label="Program">
          {s.targetPath ? `${s.targetPath}${s.targetExists ? "" : " (not found)"}` : "Unknown"}
          {s.sharedProcess ? ", shared with other services" : ""}
        </PropRow>
        <PropRow label="Command">
          <span className="break-all" style={{ fontFamily: "var(--mono)", fontSize: 11 }}>
            {s.command}
          </span>
        </PropRow>
        <PropRow label="Runs as">{s.account ?? "Unknown"}</PropRow>
      </div>
      <div className="mt-3">
        <SafetyNote level={s.safety.level} reason={s.safety.reason} />
      </div>
    </div>
  );
}
