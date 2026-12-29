// System: power plans, DNS servers and Windows' own tools, picked with Show.
//
// Power plan and DNS changes are recorded in File > Change history with what they replaced,
// so Undo puts it back (src-tauri/src/power.rs, dns.rs). Windows tools only open
// (panels.rs); Sift changes nothing there.

import { useEffect, useState, type ReactNode } from "react";
import { api, errorMessage } from "../lib/api";
import { addPowerPlan, loadDns, loadPanels, loadPower, notify, openContextMenu, setDns, setPowerPlan, setState, updateSettings, useApp, type SystemView } from "../lib/store";
import type { DnsAdapter, DnsChoice, DnsPreset, PanelItem, PowerPlan } from "../lib/types";
import { Dialog, EmptyState, InfoBar, PropRow, Splitter, ToolButton, ToolSep, usePaneWidth } from "../win/Controls";
import { G } from "../win/Glyph";
import { ListView, type Column } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar } from "./shared";
import { AdminDialog, plural } from "./startupShared";

export function SystemTab() {
  const view = useApp((s) => s.settings.systemView);
  if (view === "dns") return <DnsView />;
  if (view === "tools") return <ToolsView />;
  return <PowerView />;
}

function SystemViewPicker() {
  const view = useApp((s) => s.settings.systemView);
  return (
    <>
      <span className="tb-label">Show:</span>
      <select className="combo" value={view} onChange={(e) => updateSettings({ systemView: e.target.value as SystemView })} aria-label="Show">
        <option value="power">Power plans</option>
        <option value="dns">DNS servers</option>
        <option value="tools">Windows tools</option>
      </select>
    </>
  );
}

/** Load when first shown, and again on F5. */
function useLoaded(loaded: boolean, load: () => Promise<unknown>) {
  useEffect(() => {
    if (!loaded) void load();
    const onRefresh = () => void load();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
    // Once per view: a failed read is retried with Refresh, not in a loop.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}

function CommonButtons({ onRefresh }: { onRefresh: () => void }) {
  return (
    <>
      <ToolButton glyph={G.history} label="Change history" onClick={() => setState({ dialog: "changes" })} />
      <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={onRefresh} title="Refresh (F5)" />
    </>
  );
}

const Hint = ({ children }: { children: ReactNode }) => (
  <div className="p-3" style={{ color: "var(--text-2)" }}>
    {children}
  </div>
);

// ---------------------------------------------------------------- power plans

const planStatus = (p: PowerPlan) => (p.active ? "In use" : p.added ? "Available" : "Not added");

function PowerView() {
  const power = useApp((s) => s.power);
  const [selected, setSelected] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [needsAdmin, setNeedsAdmin] = useState(false);
  const [width, dragWidth] = usePaneWidth(320);
  useLoaded(!!power.data, loadPower);

  const rows = power.data ?? [];
  const sel = rows.find((p) => p.id === selected) ?? null;

  const act = async (p: PowerPlan) => {
    if (busy || p.active) return;
    setBusy(true);
    const r = await (p.added ? setPowerPlan(p) : addPowerPlan(p));
    setBusy(false);
    if (r === "needsAdmin") setNeedsAdmin(true);
  };

  const columns: Column<PowerPlan>[] = [
    { key: "name", title: "Power plan", width: 260, render: (p) => <span className="truncate">{p.name}</span> },
    { key: "status", title: "Status", width: 120, render: planStatus },
    { key: "about", title: "Description", width: 460, render: (p) => <span className="truncate">{p.description}</span>, tip: (p) => p.description },
  ];

  return (
    <>
      <TabToolbar>
        <SystemViewPicker />
        <ToolSep />
        <ToolButton
          glyph={sel && !sel.added ? G.check : G.power}
          label={sel && !sel.added ? "Add this plan" : "Use this plan"}
          onClick={() => sel && void act(sel)}
          disabled={!sel || sel.active || busy}
          title={sel?.active ? "This plan is in use" : undefined}
        />
        <ToolButton glyph={G.settings} label="Power Options" onClick={() => void openPanel("power")} title="Change a plan's own settings in Windows' Power Options" />
        <ToolSep />
        <CommonButtons onRefresh={() => void loadPower()} />
      </TabToolbar>
      {power.error && <InfoBar>{power.error}</InfoBar>}
      {!power.data ? (
        <EmptyState title={power.loading ? "Reading power plans…" : "Power plans could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="power"
            ariaLabel="Power plans"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(p) => p.id}
            selected={selected}
            onSelect={(p) => setSelected(p.id)}
            onActivate={(p) => void act(p)}
            onContextMenu={(p, e) =>
              p && openContextMenu(e, [{ label: p.added ? "&Use this plan" : "&Add this plan", disabled: p.active || busy, onClick: () => void act(p) }])
            }
            rowClass={(p) => (p.added ? "" : "dim")}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {sel ? (
              <div className="flex h-full flex-col overflow-y-auto p-3">
                <div className="selectable break-words text-[13px] font-semibold">{sel.name}</div>
                {sel.description && <p className="mt-2">{sel.description}</p>}
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <PropRow label="Status">{planStatus(sel)}</PropRow>
                  <PropRow label="Plan id">
                    <span className="break-all" style={{ fontFamily: "var(--mono)", fontSize: 11 }}>
                      {sel.id}
                    </span>
                  </PropRow>
                </div>
                <div className="mt-3" style={{ color: "var(--text-2)" }}>
                  {sel.added
                    ? "Switching takes effect right away. Undo goes back to the plan used before."
                    : "Windows comes with this plan, but this PC doesn't list it. Adding it makes a copy you can then switch to; Undo removes the copy."}
                </div>
              </div>
            ) : (
              <Hint>Select a power plan to see what it does.</Hint>
            )}
          </DetailsFrame>
        </div>
      )}
      {needsAdmin && <AdminDialog onClose={() => setNeedsAdmin(false)}>Windows only lets an administrator make this change to power plans.</AdminDialog>}
      <TabStatus>
        <div className="min-w-0 flex-1">
          {plural(rows.filter((p) => p.added).length, "power plan")}
          {rows.some((p) => p.active) && `, using ${rows.find((p) => p.active)!.name}`}
        </div>
      </TabStatus>
    </>
  );
}

// ---------------------------------------------------------------- DNS servers

function DnsView() {
  const dns = useApp((s) => s.dns);
  const [selected, setSelected] = useState<string | null>(null);
  const [changing, setChanging] = useState<DnsAdapter | null>(null);
  const [width, dragWidth] = usePaneWidth(320);
  useLoaded(!!dns.data, loadDns);

  const rows = dns.data?.adapters ?? [];
  const presets = dns.data?.presets ?? [];
  const sel = rows.find((a) => a.id === selected) ?? null;
  const choice = (a: DnsAdapter) =>
    a.choice === "automatic" ? "From the network" : (presets.find((p) => p.id === a.choice)?.name ?? "Custom");

  const columns: Column<DnsAdapter>[] = [
    { key: "name", title: "Network adapter", width: 220, render: (a) => <span className="truncate">{a.name}</span> },
    { key: "status", title: "Status", width: 120, render: (a) => (a.connected ? "Connected" : "Not connected") },
    { key: "dns", title: "DNS", width: 190, render: choice },
    { key: "servers", title: "Servers in use", width: 300, render: (a) => <span className="truncate">{a.inUse.join(", ")}</span>, tip: (a) => a.inUse.join(", ") },
  ];

  return (
    <>
      <TabToolbar>
        <SystemViewPicker />
        <ToolSep />
        <ToolButton glyph={G.settings} label="Change DNS…" onClick={() => setChanging(sel)} disabled={!sel} />
        <ToolButton glyph={G.link} label="Network Connections" onClick={() => void openPanel("network")} />
        <ToolSep />
        <CommonButtons onRefresh={() => void loadDns()} />
      </TabToolbar>
      {dns.error && <InfoBar>{dns.error}</InfoBar>}
      {!dns.data ? (
        <EmptyState title={dns.loading ? "Reading network adapters…" : "Network adapters could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="dns"
            ariaLabel="Network adapters"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(a) => a.id}
            selected={selected}
            onSelect={(a) => setSelected(a.id)}
            onActivate={setChanging}
            onContextMenu={(a, e) => a && openContextMenu(e, [{ label: "&Change DNS…", onClick: () => setChanging(a) }])}
            rowClass={(a) => (a.connected ? "" : "dim")}
            empty="No Ethernet or Wi-Fi adapters."
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {sel ? (
              <div className="flex h-full flex-col overflow-y-auto p-3">
                <div className="selectable break-words text-[13px] font-semibold">{sel.name}</div>
                <div style={{ color: "var(--text-2)" }}>{sel.device}</div>
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <PropRow label="Status">{sel.connected ? "Connected" : "Not connected"}</PropRow>
                  <PropRow label="DNS">{choice(sel)}</PropRow>
                  <PropRow label="Set here">{sel.own.length ? sel.own.map((s) => <div key={s}>{s}</div>) : "Nothing: the network's servers are used"}</PropRow>
                  <PropRow label="In use now">{sel.inUse.length ? sel.inUse.map((s) => <div key={s}>{s}</div>) : "None"}</PropRow>
                </div>
                <div className="mt-3" style={{ color: "var(--text-2)" }}>
                  DNS servers turn names like example.com into addresses. Whoever runs them can see which sites this PC looks up.
                </div>
              </div>
            ) : (
              <Hint>Select a network adapter to see its DNS servers. Each adapter has its own.</Hint>
            )}
          </DetailsFrame>
        </div>
      )}
      {changing && <DnsDialog adapter={changing} presets={presets} onClose={() => setChanging(null)} />}
      <TabStatus>
        <div className="min-w-0 flex-1">
          {plural(rows.length, "network adapter")}, {rows.filter((a) => a.connected).length} connected
        </div>
      </TabStatus>
    </>
  );
}

function DnsDialog({ adapter, presets, onClose }: { adapter: DnsAdapter; presets: DnsPreset[]; onClose: () => void }) {
  const [pick, setPick] = useState<string>(adapter.choice);
  const [custom, setCustom] = useState(adapter.choice === "custom" ? adapter.own.join(", ") : "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const preset = presets.find((p) => p.id === pick);
  const unchanged = pick === adapter.choice && (pick !== "custom" || custom === adapter.own.join(", "));

  const apply = async () => {
    const choice: DnsChoice = pick === "automatic" ? { kind: "automatic" } : pick === "custom" ? { kind: "custom", servers: [custom] } : { kind: "preset", id: pick };
    setBusy(true);
    setError(null);
    try {
      await setDns(adapter, choice);
      onClose();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={`DNS servers for ${adapter.name}`}
      onClose={busy ? () => undefined : onClose}
      width={480}
      buttons={
        <>
          <button type="button" className="btn default" onClick={() => void apply()} disabled={busy || unchanged || (pick === "custom" && !custom.trim())}>
            Apply
          </button>
          <button type="button" className="btn" onClick={onClose} disabled={busy}>
            Cancel
          </button>
        </>
      }
    >
      <label className="flex items-center gap-[7px]">
        <span>Use:</span>
        <select className="combo min-w-0 flex-1" value={pick} onChange={(e) => (setPick(e.target.value), setError(null))} disabled={busy} aria-label="DNS service">
          <option value="automatic">The network's servers (automatic)</option>
          {presets.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
          <option value="custom">Custom addresses</option>
        </select>
      </label>
      {pick === "custom" ? (
        <div className="mt-[11px]">
          <input
            className="field w-full"
            value={custom}
            onChange={(e) => setCustom(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && !busy && !unchanged && custom.trim() && void apply()}
            placeholder="For example 1.1.1.1, 1.0.0.1"
            aria-label="DNS server addresses"
            spellCheck={false}
            disabled={busy}
            maxLength={400}
          />
          <p className="mt-[7px]" style={{ color: "var(--text-2)" }}>
            IPv4 or IPv6 addresses, separated by commas. If you enter only one kind, the network's servers are used for the other.
          </p>
        </div>
      ) : (
        <p className="mt-[11px]" style={{ color: "var(--text-2)" }}>
          {preset ? `${preset.description} ${preset.servers.join(", ")}` : "Usually your router or internet provider."}
        </p>
      )}
      {pick !== "automatic" && (
        <p className="mt-[11px]">
          On a work or school network, or with parental controls, internal sites or filtering may stop working. If sites stop loading, use Undo in File &gt;
          Change history.
        </p>
      )}
      {error && (
        <p className="mt-[7px]" style={{ color: "var(--protected)" }} role="alert">
          {error}
        </p>
      )}
    </Dialog>
  );
}

// ---------------------------------------------------------------- Windows tools

type ToolRow = { group: true; id: string; name: string } | { group: false; id: string; panel: PanelItem };

const PANEL_GROUPS: Record<PanelItem["group"], string> = { controlPanel: "Control Panel", tools: "Administration and tools" };

async function openPanel(id: string) {
  try {
    await api.openPanel(id);
  } catch (e) {
    notify("error", errorMessage(e));
  }
}

function ToolsView() {
  const panels = useApp((s) => s.panels);
  const [selected, setSelected] = useState<string | null>(null);
  const [width, dragWidth] = usePaneWidth(320);
  useLoaded(!!panels.data, loadPanels);

  const list = panels.data ?? [];
  const rows: ToolRow[] = (Object.keys(PANEL_GROUPS) as PanelItem["group"][]).flatMap((g) => {
    const items = list.filter((p) => p.group === g);
    return items.length === 0
      ? []
      : [{ group: true as const, id: `group:${g}`, name: PANEL_GROUPS[g] }, ...items.map((panel) => ({ group: false as const, id: panel.id, panel }))];
  });
  const sel = list.find((p) => p.id === selected) ?? null;

  const columns: Column<ToolRow>[] = [
    { key: "name", title: "Tool", width: 260, render: (r) => <span className="truncate">{r.group ? r.name : r.panel.name}</span> },
    { key: "about", title: "What it's for", width: 520, render: (r) => (r.group ? "" : <span className="truncate">{r.panel.description}</span>) },
  ];

  return (
    <>
      <TabToolbar>
        <SystemViewPicker />
        <ToolSep />
        <ToolButton glyph={G.reveal} label="Open" onClick={() => sel && void openPanel(sel.id)} disabled={!sel} title="Open the selected tool (Enter)" />
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void loadPanels()} title="Refresh (F5)" />
      </TabToolbar>
      {panels.error && <InfoBar>{panels.error}</InfoBar>}
      {!panels.data ? (
        <EmptyState title={panels.loading ? "Looking for Windows tools…" : "Windows tools could not be listed"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="panels"
            ariaLabel="Windows tools"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(r) => r.id}
            selected={selected}
            onSelect={(r) => setSelected(r.id)}
            onActivate={(r) => !r.group && void openPanel(r.id)}
            onContextMenu={(r, e) => r && !r.group && openContextMenu(e, [{ label: "&Open", onClick: () => void openPanel(r.id) }])}
            rowClass={(r) => (r.group ? "lv-group" : "")}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {sel ? (
              <div className="flex h-full flex-col overflow-y-auto p-3">
                <div className="selectable break-words text-[13px] font-semibold">{sel.name}</div>
                <p className="mt-2">{sel.description}</p>
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <PropRow label="File">
                    <span className="break-all">{sel.path}</span>
                  </PropRow>
                </div>
                <div className="mt-3" style={{ color: "var(--text-2)" }}>
                  This is part of Windows. Changes you make in it aren't in Sift's change history.
                </div>
              </div>
            ) : (
              <Hint>Windows' own settings windows and tools. Double-click one to open it.</Hint>
            )}
          </DetailsFrame>
        </div>
      )}
      <TabStatus>
        <div className="min-w-0 flex-1">{plural(list.length, "Windows tool")}</div>
      </TabStatus>
    </>
  );
}
