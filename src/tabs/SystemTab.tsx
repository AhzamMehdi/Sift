// System: power plans, DNS servers, Windows Update, Windows features, repairs and
// Windows' own tools, one per sub tab.
//
// Power plan, DNS and Windows Update changes are recorded in File > Change history with what they replaced,
// so Undo puts it back (src-tauri/src/power.rs, dns.rs, updates.rs). Features and repairs run Windows'
// own command-line tools, one at a time, with progress above the list (features.rs,
// repair.rs, jobs.rs); they go on when another tab is shown. Windows tools only open
// (panels.rs); Sift changes nothing there.

import { useEffect, useState, type ReactNode } from "react";
import { api, errorMessage } from "../lib/api";
import { addPowerPlan, loadDns, loadFeatures, loadPanels, loadPower, loadRepairs, loadUpdates, notify, openContextMenu, runRepair, setDns, setFeature, setPowerMode, setPowerPlan, setState, setUpdateMode, useApp } from "../lib/store";
import type { DnsAdapter, DnsChoice, DnsPreset, FeatureItem, PanelItem, PolicyValue, PowerMode, PowerPlan, RepairItem, UpdateMode } from "../lib/types";
import { Dialog, EmptyState, InfoBar, ProgressBar, PropRow, Splitter, ToolButton, ToolSep, usePaneWidth, Switch } from "../win/Controls";
import { G, Glyph, RowGlyph, ShellIcon, StatusDot } from "../win/Glyph";
import { formatDate } from "../lib/format";
import { ListView, type Column } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar } from "./shared";
import { AdminDialog, plural } from "./startupShared";

export function SystemTab() {
  const view = useApp((s) => s.settings.systemView);
  if (view === "modes") return <PowerModesView />;
  if (view === "dns") return <DnsView />;
  if (view === "updates") return <UpdatesView />;
  if (view === "features") return <FeaturesView />;
  if (view === "repairs") return <RepairsView />;
  if (view === "tools") return <ToolsView />;
  return <PowerView />;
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

/** Windows' own plans by id; plans added from them have new ids, so by English name too. */
const planGlyph = (p: PowerPlan) =>
  p.id.toLowerCase().startsWith("e9a42b02") || /ultimate/i.test(p.name)
    ? G.bolt
    : p.id.toLowerCase().startsWith("8c5e7fda") || /high perf/i.test(p.name)
      ? G.speedHigh
      : p.id.toLowerCase().startsWith("a1841308") || /saver/i.test(p.name)
        ? G.battery
        : G.speedMedium;
const planStatus = (p: PowerPlan) => (p.active ? "In use" : p.added ? "Available" : "Not added");

const FEATURE_GLYPHS: [RegExp, string][] = [
  [/VM|Virtual|Hyper/i, G.pc],
  [/Linux|Telnet/i, G.terminal],
  [/NetFx/i, G.code],
  [/DirectPlay/i, G.game],
  [/Media/i, G.media],
  [/Print/i, G.printer],
  [/ProjFS/i, G.folder],
  [/NFS|SMB/i, G.network],
];
const featureGlyph = (id: string) => FEATURE_GLYPHS.find(([re]) => re.test(id))?.[1] ?? G.apps;

const REPAIR_GLYPHS: Record<string, string> = {
  "check-image": G.shield,
  "check-files": G.search,
  "flush-dns": G.broom,
  "reset-network": G.network,
};

const modeGlyph = (m: PowerMode) => (/efficiency/i.test(m.name) ? G.battery : /performance/i.test(m.name) ? G.speedHigh : G.speedMedium);
const modeStatus = (m: PowerMode) => (m.pluggedIn && m.onBattery ? "In use" : m.pluggedIn ? "When plugged in" : m.onBattery ? "On battery" : "Available");

const NO_MODES: PowerMode[] = [];

/** Windows' power modes, for PCs with Modern Standby. */
function PowerModesView() {
  const power = useApp((s) => s.power);
  const error = power.error;
  const modes = power.data?.modes ?? NO_MODES;
  const plan = power.data?.plans.find((p) => p.active);
  const [selected, setSelected] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [needsAdmin, setNeedsAdmin] = useState(false);
  const [width, dragWidth] = usePaneWidth(320);
  useLoaded(!!power.data, loadPower);
  const sel = modes.find((m) => m.id === selected) ?? null;

  const act = async (m: PowerMode, pluggedIn: boolean, onBattery: boolean) => {
    if (busy || ((!pluggedIn || m.pluggedIn) && (!onBattery || m.onBattery))) return;
    setBusy(true);
    const r = await setPowerMode(m, pluggedIn, onBattery);
    setBusy(false);
    if (r === "needsAdmin") setNeedsAdmin(true);
  };

  const columns: Column<PowerMode>[] = [
    { key: "name", title: "Power mode", width: 260, render: (m) => (
        <>
          <RowGlyph g={modeGlyph(m)} />
          <span className="truncate">{m.name}</span>
        </>
      ) },
    { key: "status", title: "Status", width: 160, render: (m) => <StatusDot on={m.pluggedIn || m.onBattery}>{modeStatus(m)}</StatusDot> },
    { key: "about", title: "Description", width: 460, render: (m) => <span className="truncate">{m.description}</span>, tip: (m) => m.description },
  ];
  const using = (on: (m: PowerMode) => boolean) => modes.find(on)?.name ?? "another mode";

  return (
    <>
      <TabToolbar>
        <ToolButton glyph={G.power} label="Use this mode" onClick={() => sel && void act(sel, true, true)} disabled={!sel || busy || (sel.pluggedIn && sel.onBattery)} title="Use it both when plugged in and on battery" />
        <ToolButton glyph={G.bolt} label="Only when plugged in" onClick={() => sel && void act(sel, true, false)} disabled={!sel || busy || sel.pluggedIn} />
        <ToolButton glyph={G.battery} label="Only on battery" onClick={() => sel && void act(sel, false, true)} disabled={!sel || busy || sel.onBattery} />
        <ToolSep />
        <ToolButton glyph={G.settings} label="Windows' Settings" onClick={() => void openPanel("power-mode")} title="Open Power in Windows' Settings" />
        <CommonButtons onRefresh={() => void loadPower()} />
      </TabToolbar>
      {error && <InfoBar>{error}</InfoBar>}
      {!modes.length ? (
        <EmptyState title={power.loading ? "Reading power modes…" : power.data ? "This PC uses power plans instead of power modes" : "Power modes could not be read"} />
      ) : (
      <div className="flex min-h-0 flex-1">
        <ListView
          id="power-modes"
          ariaLabel="Power modes"
          className="min-h-0 min-w-0 flex-1"
          columns={columns}
          rows={modes}
          rowKey={(m) => m.id}
          selected={selected}
          onSelect={(m) => setSelected(m.id)}
          onActivate={(m) => void act(m, true, true)}
          onContextMenu={(m, e) =>
            m &&
            openContextMenu(e, [
              { label: "&Use this mode", disabled: busy || (m.pluggedIn && m.onBattery), onClick: () => void act(m, true, true) },
              { label: "Only when &plugged in", disabled: busy || m.pluggedIn, onClick: () => void act(m, true, false) },
              { label: "Only on &battery", disabled: busy || m.onBattery, onClick: () => void act(m, false, true) },
            ])
          }
        />
        <Splitter direction="vertical" onDrag={dragWidth} />
        <DetailsFrame width={width}>
          {sel ? (
            <div className="flex h-full flex-col overflow-y-auto p-3">
              <div className="selectable break-words text-[13px] font-semibold">{sel.name}</div>
              <p className="mt-2">{sel.description}</p>
              <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                <PropRow label="Status">{modeStatus(sel)}</PropRow>
              </div>
              <div className="mt-3" style={{ color: "var(--text-2)" }}>
                Switching takes effect right away. Undo goes back to the mode used before. Modes are meant for the Balanced plan{plan ? `; this PC now uses ${plan.name}` : ""}.
              </div>
            </div>
          ) : (
            <Hint>Select a power mode to see what it does.</Hint>
          )}
        </DetailsFrame>
      </div>
      )}
      {needsAdmin && <AdminDialog onClose={() => setNeedsAdmin(false)}>Windows only lets an administrator change the power mode.</AdminDialog>}
      <TabStatus>
        <div className="min-w-0 flex-1">
          {modes.length > 0 && `Plugged in: ${using((m) => m.pluggedIn)}. On battery: ${using((m) => m.onBattery)}.`}
        </div>
      </TabStatus>
    </>
  );
}

function PowerView() {
  const power = useApp((s) => s.power);
  const [selected, setSelected] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [needsAdmin, setNeedsAdmin] = useState(false);
  const [width, dragWidth] = usePaneWidth(320);
  useLoaded(!!power.data, loadPower);

  const rows = power.data?.plans ?? [];
  const sel = rows.find((p) => p.id === selected) ?? null;

  const act = async (p: PowerPlan) => {
    if (busy || p.active) return;
    setBusy(true);
    const r = await (p.added ? setPowerPlan(p) : addPowerPlan(p));
    setBusy(false);
    if (r === "needsAdmin") setNeedsAdmin(true);
  };

  const columns: Column<PowerPlan>[] = [
    { key: "name", title: "Power plan", width: 260, render: (p) => (
        <>
          <RowGlyph g={planGlyph(p)} />
          <span className="truncate">{p.name}</span>
        </>
      ) },
    { key: "status", title: "Status", width: 120, render: (p) => <StatusDot on={p.active}>{planStatus(p)}</StatusDot> },
    { key: "about", title: "Description", width: 460, render: (p) => <span className="truncate">{p.description}</span>, tip: (p) => p.description },
  ];

  return (
    <>
      <TabToolbar>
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
                    : "Windows comes with this plan, but this PC doesn't list it. Adding it makes a plan with its settings that you can then switch to; Undo removes it."}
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
    { key: "name", title: "Network adapter", width: 220, render: (a) => (
        <>
          <RowGlyph g={/wi-?fi|wireless|wlan|802\.11/i.test(`${a.name} ${a.device}`) ? G.wifi : G.ethernet} />
          <span className="truncate">{a.name}</span>
        </>
      ) },
    { key: "status", title: "Status", width: 130, render: (a) => <StatusDot on={a.connected}>{a.connected ? "Connected" : "Not connected"}</StatusDot> },
    { key: "dns", title: "DNS", width: 190, render: choice },
    { key: "servers", title: "Servers in use", width: 300, render: (a) => <span className="truncate">{a.inUse.join(", ")}</span>, tip: (a) => a.inUse.join(", ") },
  ];

  return (
    <>
      <TabToolbar>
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

// ---------------------------------------------------------------- Windows Update

interface UpdateChoice {
  mode: Exclude<UpdateMode, "custom">;
  name: string;
  feature: string;
  quality: string;
}

const Values = ({ values }: { values: PolicyValue[] }) =>
  values.map((v) => (
    <div key={`${v.key}\\${v.name}`} className="mt-1">
      <div className="selectable break-all" style={{ fontFamily: "var(--mono)", fontSize: 11 }}>
        {v.key}\{v.name}
      </div>
      <div style={{ color: "var(--text-2)" }}>Now: {v.value}</div>
    </div>
  ));

function UpdatesView() {
  const updates = useApp((s) => s.updates);
  const elevated = useApp((s) => s.system?.elevated ?? true);
  const [selected, setSelected] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [width, dragWidth] = usePaneWidth(360);
  useLoaded(!!updates.data, loadUpdates);

  const u = updates.data;
  const rows: UpdateChoice[] = u
    ? [
        { mode: "default", name: "Windows' default", feature: "When Windows offers them", quality: "Right away" },
        { mode: "delayed", name: "Delay updates", feature: `${u.featureDays} days after release`, quality: `${u.qualityDays} days after release` },
      ]
    : [];
  const sel = rows.find((r) => r.mode === selected) ?? null;
  const cant = (r: UpdateChoice) =>
    u?.mode === r.mode
      ? "This is what Windows does now."
      : r.mode === "delayed" && u?.unavailable
        ? u.unavailable
        : !elevated
          ? "Needs administrator rights, and Sift isn't running as administrator."
          : null;
  const apply = async (mode: UpdateMode, acknowledge: boolean) => {
    setBusy(true);
    await setUpdateMode(mode, acknowledge);
    setBusy(false);
  };
  const use = (r: UpdateChoice) => {
    if (busy || cant(r)) return;
    if (r.mode === "delayed") setAsking(true);
    else void apply(r.mode, false);
  };
  const paused = u?.pausedUntil && Date.parse(u.pausedUntil) > Date.now() ? formatDate(Date.parse(u.pausedUntil)) : null;

  const columns: Column<UpdateChoice>[] = [
    { key: "name", title: "Setting", width: 200, render: (r) => (
        <>
          <RowGlyph g={r.mode === "delayed" ? G.calendar : G.refresh} />
          <span className="truncate">{r.name}</span>
        </>
      ) },
    { key: "status", title: "Status", width: 110, render: (r) => (u?.mode === r.mode ? <StatusDot on>In use</StatusDot> : r.mode === "delayed" && u?.unavailable ? "Not available" : "") },
    { key: "feature", title: "New Windows versions", width: 210, render: (r) => r.feature },
    { key: "quality", title: "Monthly and security updates", width: 220, render: (r) => r.quality },
  ];

  return (
    <>
      <TabToolbar>
        <ToolButton glyph={G.check} label={sel?.mode === "delayed" ? "Use this…" : "Use this"} onClick={() => sel && use(sel)} disabled={!sel || busy || !!cant(sel)} title={(sel && cant(sel)) ?? undefined} />
        <ToolButton glyph={G.settings} label="Open Windows Update" onClick={() => void openPanel("windows-update")} title="Check for updates or pause them in Windows' Settings" />
        <ToolSep />
        <CommonButtons onRefresh={() => void loadUpdates()} />
      </TabToolbar>
      {updates.error && <InfoBar>{updates.error}</InfoBar>}
      {!u ? (
        <EmptyState title={updates.loading ? "Reading update settings…" : "Update settings could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="updates"
            ariaLabel="When Windows installs updates"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(r) => r.mode}
            selected={selected}
            onSelect={(r) => setSelected(r.mode)}
            onActivate={use}
            onContextMenu={(r, e) => r && openContextMenu(e, [{ label: "&Use this", disabled: busy || !!cant(r), title: cant(r) ?? undefined, onClick: () => use(r) }])}
            rowClass={(r) => (r.mode === "delayed" && u.unavailable ? "dim" : "")}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            <div className="flex h-full flex-col overflow-y-auto p-3">
              {!sel ? (
                <div style={{ color: "var(--text-2)" }}>Choose when Windows installs updates. Sift has no way to turn updates off.</div>
              ) : sel.mode === "default" ? (
                <>
                  <div className="text-[13px] font-semibold">Windows' default</div>
                  <p className="mt-2">Security and monthly updates arrive as soon as they're released, and new versions of Windows when Microsoft offers them to this PC.</p>
                </>
              ) : (
                <>
                  <div className="text-[13px] font-semibold">Delay updates</div>
                  <p className="mt-2">
                    New versions of Windows wait {u.featureDays} days, so others find their problems first. Monthly updates wait {u.qualityDays} days, long enough
                    for a bad one to be withdrawn.
                  </p>
                  <p className="mt-2">
                    Monthly updates include security fixes, so those arrive {u.qualityDays} days late too. Preview versions of Windows can only wait 14 days for new
                    versions.
                  </p>
                  {u.unavailable && <p className="mt-2 font-semibold">{u.unavailable}</p>}
                </>
              )}
              {u.mode === "custom" && (
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <b>Other delays are set on this PC</b>
                  <div style={{ color: "var(--text-2)" }}>By another program or an organization. Either choice here replaces them; Undo puts them back.</div>
                </div>
              )}
              {paused && <p className="mt-3">Updates are paused in Windows Update until {paused}.</p>}
              {u.delays.length > 0 && (
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <b>Delays set now</b>
                  <Values values={u.delays} />
                </div>
              )}
              {u.others.length > 0 && (
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <b>Other update policies</b>
                  <div style={{ color: "var(--text-2)" }}>Set by another program or an organization. They can also change how updates work, and Sift leaves them alone.</div>
                  <Values values={u.others} />
                </div>
              )}
            </div>
          </DetailsFrame>
        </div>
      )}
      {asking && u && (
        <RunDialog
          title="Delay Windows updates"
          action="Delay updates"
          warning={`Security fixes arrive ${u.qualityDays} days after release instead of right away.`}
          onRun={() => void apply("delayed", true)}
          onClose={() => setAsking(false)}
        >
          New versions of Windows will wait {u.featureDays} days, and monthly updates {u.qualityDays} days. Windows Update may then say that some settings are managed by
          your organization. You can undo this at any time.
        </RunDialog>
      )}
      <TabStatus>
        <div className="min-w-0 flex-1">{u && (u.mode === "default" ? "Updates aren't delayed" : u.mode === "delayed" ? "Updates are delayed" : "Other update delays are set")}</div>
      </TabStatus>
    </>
  );
}

// ---------------------------------------------------------------- Windows features and repairs

/** The Windows tool running now. */
function JobBar() {
  const job = useApp((s) => s.job);
  if (!job) return null;
  return (
    <div className="pt-[10px]">
      <InfoBar kind="info">
        <div className="flex items-center gap-[11px]">
          <span>
            {job.label}…{job.percent != null && ` ${Math.floor(job.percent)}%`}
          </span>
          <ProgressBar width={180} value={job.percent == null ? null : job.percent / 100} label={job.label} />
          <span style={{ color: "var(--text-2)" }}>You can use other tabs meanwhile. Keep Sift open.</span>
        </div>
      </InfoBar>
    </div>
  );
}

/** Confirm running a Windows tool; with a warning, only after ticking that it was read. */
function RunDialog({ title, action, warning, onRun, onClose, children }: { title: string; action: string; warning: string | null; onRun: () => void; onClose: () => void; children: ReactNode }) {
  const [ack, setAck] = useState(false);
  return (
    <Dialog
      title={title}
      onClose={onClose}
      width={460}
      buttons={
        <>
          <button
            type="button"
            className={warning ? "btn" : "btn default"}
            onClick={() => {
              onClose();
              onRun();
            }}
            disabled={!!warning && !ack}
          >
            {action}
          </button>
          <button type="button" className={warning ? "btn default" : "btn"} onClick={onClose}>
            Cancel
          </button>
        </>
      }
    >
      <div>{children}</div>
      {warning && (
        <>
          <div className="mt-[11px] flex gap-[9px]">
            <Glyph g={G.warning} size={16} style={{ color: "var(--review)", marginTop: 2 }} />
            <span>{warning}</span>
          </div>
          <label className="mt-[11px] flex items-center gap-[7px]">
            <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} />
            I've read this and want to go on
          </label>
        </>
      )}
    </Dialog>
  );
}

function FeaturesView() {
  const features = useApp((s) => s.features);
  const pending = useApp((s) => s.featuresPending);
  const job = useApp((s) => s.job);
  const [selected, setSelected] = useState<string | null>(null);
  const [asking, setAsking] = useState<FeatureItem | null>(null);
  const [width, dragWidth] = usePaneWidth(320);
  useLoaded(!!features.data, loadFeatures);

  const rows = features.data ?? [];
  const sel = rows.find((f) => f.id === selected) ?? null;
  const status = (f: FeatureItem) =>
    job?.id === f.id ? "Changing…" : f.id in pending ? `${pending[f.id] ? "On" : "Off"} after a restart` : f.on ? "On" : "Off";
  const cant = (f: FeatureItem) =>
    job ? "Wait for the Windows tool that's running to finish." : f.id in pending ? "Restart the PC to finish the last change first." : null;
  const ask = (f: FeatureItem) => !cant(f) && setAsking(f);

  const columns: Column<FeatureItem>[] = [
    { key: "name", title: "Windows feature", width: 260, render: (f) => (
        <>
          <RowGlyph g={featureGlyph(f.id)} />
          <span className="truncate">{f.name}</span>
        </>
      ) },
    { key: "status", title: "Status", width: 150, render: (f) => (
        <>
          <Switch on={f.id in pending ? pending[f.id] : f.on} label={f.name} disabled={!!cant(f)} title={cant(f) ?? undefined} onToggle={() => ask(f)} />
          {(job?.id === f.id || f.id in pending) && <span className="truncate">{job?.id === f.id ? "Changing…" : "After a restart"}</span>}
        </>
      ) },
    { key: "about", title: "What it's for", width: 460, render: (f) => <span className="truncate">{f.description}</span>, tip: (f) => f.description },
  ];

  return (
    <>
      <TabToolbar>
        <ToolButton glyph={G.power} label={sel?.on ? "Turn off…" : "Turn on…"} onClick={() => sel && ask(sel)} disabled={!sel || !!cant(sel)} title={(sel && cant(sel)) ?? undefined} />
        <ToolButton glyph={G.more} label="All Windows features" onClick={() => void openPanel("windows-features")} title="Open Windows' own list, with every feature" />
        <ToolSep />
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void loadFeatures()} title="Refresh (F5)" />
      </TabToolbar>
      <JobBar />
      {features.error && <InfoBar>{features.error}</InfoBar>}
      {!features.data ? (
        <EmptyState title={features.loading ? "Reading Windows features…" : "Windows features could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="features"
            ariaLabel="Windows features"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(f) => f.id}
            selected={selected}
            onSelect={(f) => setSelected(f.id)}
            onActivate={ask}
            onContextMenu={(f, e) => f && openContextMenu(e, [{ label: f.on ? "Turn &off…" : "Turn &on…", disabled: !!cant(f), title: cant(f) ?? undefined, onClick: () => ask(f) }])}
            empty="This edition of Windows has none of the features Sift lists."
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {sel ? (
              <div className="flex h-full flex-col overflow-y-auto p-3">
                <div className="selectable break-words text-[13px] font-semibold">{sel.name}</div>
                <p className="mt-2">{sel.description}</p>
                <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                  <PropRow label="Status">{status(sel)}</PropRow>
                  <PropRow label="Windows name">
                    <span className="break-all">{sel.id}</span>
                  </PropRow>
                </div>
                {(sel.on ? sel.offWarning : sel.onWarning) && (
                  <p className="mt-3">
                    <b>Before turning it {sel.on ? "off" : "on"}:</b> {sel.on ? sel.offWarning : sel.onWarning}
                  </p>
                )}
                <div className="mt-3" style={{ color: "var(--text-2)" }}>
                  Windows makes this change, so it isn't in Sift's change history. To go back, turn it {sel.on ? "on" : "off"} again here.
                </div>
              </div>
            ) : (
              <Hint>Optional parts of Windows. Select one to see what it's for.</Hint>
            )}
          </DetailsFrame>
        </div>
      )}
      {asking && (
        <RunDialog
          title={`Turn ${asking.on ? "off" : "on"} a Windows feature`}
          action={asking.on ? "Turn off" : "Turn on"}
          warning={asking.on ? asking.offWarning : asking.onWarning}
          onRun={() => void setFeature(asking, !asking.on, true)}
          onClose={() => setAsking(null)}
        >
          Turn {asking.on ? "off" : "on"} <b>{asking.name}</b>? This can take a few minutes, and Windows may need a restart to finish.
          {!asking.on && " Windows may download the feature from Windows Update, and also turns on any features it needs."}
        </RunDialog>
      )}
      <TabStatus>
        <div className="min-w-0 flex-1">
          {plural(rows.length, "Windows feature")}, {rows.filter((f) => f.on).length} on
        </div>
      </TabStatus>
    </>
  );
}

function RepairsView() {
  const repairs = useApp((s) => s.repairs);
  const results = useApp((s) => s.repairResults);
  const job = useApp((s) => s.job);
  const selected = useApp((s) => s.repairSelected);
  const [asking, setAsking] = useState<RepairItem | null>(null);
  const [width, dragWidth] = usePaneWidth(360);
  useLoaded(!!repairs.data, loadRepairs);

  const rows = repairs.data ?? [];
  const sel = rows.find((r) => r.id === selected) ?? null;
  const result = sel ? results[sel.id] : undefined;
  const status = (r: RepairItem) => (job?.id === r.id ? "Running…" : results[r.id] ? (results[r.id].report.ok ? "Finished" : "See result") : "");
  const start = (r: RepairItem) => {
    if (job) return;
    if (r.warning) setAsking(r);
    else void runRepair(r, false);
  };

  const columns: Column<RepairItem>[] = [
    { key: "name", title: "Check or repair", width: 240, render: (r) => (
        <>
          <RowGlyph g={REPAIR_GLYPHS[r.id] ?? G.repair} />
          <span className="truncate">{r.name}</span>
        </>
      ) },
    { key: "time", title: "Usually takes", width: 170, render: (r) => r.time },
    { key: "status", title: "Status", width: 110, render: (r) => (status(r) ? <StatusDot on={job?.id === r.id || !!results[r.id]?.report.ok}>{status(r)}</StatusDot> : null) },
    { key: "about", title: "What it does", width: 440, render: (r) => <span className="truncate">{r.description}</span>, tip: (r) => r.description },
  ];

  return (
    <>
      <TabToolbar>
        <ToolButton
          glyph={G.play}
          label={sel?.warning ? "Run…" : "Run"}
          onClick={() => sel && start(sel)}
          disabled={!sel || !!job}
          title={job ? "Wait for the Windows tool that's running to finish." : undefined}
        />
      </TabToolbar>
      <JobBar />
      {repairs.error && <InfoBar>{repairs.error}</InfoBar>}
      {!repairs.data ? (
        <EmptyState title={repairs.loading ? "Loading…" : "Repairs could not be listed"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="repairs"
            ariaLabel="Repairs"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={(r) => r.id}
            selected={selected}
            onSelect={(r) => setState({ repairSelected: r.id })}
            onActivate={start}
            onContextMenu={(r, e) => r && openContextMenu(e, [{ label: r.warning ? "&Run…" : "&Run", disabled: !!job, onClick: () => start(r) }])}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {sel ? (
              <div className="flex h-full flex-col overflow-y-auto p-3">
                <div className="selectable break-words text-[13px] font-semibold">{sel.name}</div>
                <p className="mt-2">{sel.description}</p>
                {sel.warning && (
                  <p className="mt-2">
                    <b>Before you run it:</b> {sel.warning}
                  </p>
                )}
                {result && (
                  <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
                    <div className="font-semibold">What Windows said</div>
                    <div style={{ color: "var(--text-2)" }}>{formatDate(result.atMs)}</div>
                    <div className="selectable mt-2 break-words">
                      {result.report.lines.length ? result.report.lines.map((l, i) => <div key={i}>{l}</div>) : "Nothing."}
                    </div>
                    {!result.report.ok && <p className="mt-2">The tool reported a problem, or something it found. Its message is above.</p>}
                    {result.report.restart && <p className="mt-2 font-semibold">Restart the PC to finish.</p>}
                  </div>
                )}
              </div>
            ) : (
              <Hint>Windows' own checks and repairs, for when Windows misbehaves. The checks change nothing, so start there.</Hint>
            )}
          </DetailsFrame>
        </div>
      )}
      {asking && (
        <RunDialog title={asking.name} action="Run" warning={asking.warning} onRun={() => void runRepair(asking, true)} onClose={() => setAsking(null)}>
          {asking.description} This can't be undone.
        </RunDialog>
      )}
      <TabStatus>
        <div className="min-w-0 flex-1">{plural(rows.length, "check or repair", "checks and repairs")}</div>
      </TabStatus>
    </>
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
    { key: "name", title: "Tool", width: 260, render: (r) => (
        <>
          {!r.group && <ShellIcon req={{ kind: "file", value: r.panel.path }} fallback={G.settings} />}
          <span className="truncate">{r.group ? r.name : r.panel.name}</span>
        </>
      ) },
    { key: "about", title: "What it's for", width: 520, render: (r) => (r.group ? "" : <span className="truncate">{r.panel.description}</span>) },
  ];

  return (
    <>
      <TabToolbar>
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
