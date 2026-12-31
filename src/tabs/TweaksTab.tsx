// Tweaks: Windows settings Sift can turn on and off (src-tauri/src/tweaks.rs).
//
// Each row shows whether a tweak is on now. Its switch only marks a change;
// nothing changes until Apply, which can make a restore point first and records everything
// in File > Change history, where Undo puts back exactly what was there before. Review
// tweaks are turned on only after a confirmation.

import { useEffect, useMemo, useState } from "react";
import { errorMessage } from "../lib/api";
import { formatCount } from "../lib/format";
import { applyTweaks, loadTweaks, openContextMenu, setState, useApp } from "../lib/store";
import type { TweakApplies, TweakApplyReport, TweakGroup, TweakItem, TweakState } from "../lib/types";
import { Dialog, EmptyState, InfoBar, PropRow, Splitter, ToolButton, ToolSep, usePaneWidth, Switch } from "../win/Controls";
import { tweakGlyph, TWEAK_GROUP_GLYPHS } from "../win/glyphMaps";
import { G, Glyph, RowGlyph, SafetyIndicator, SafetyNote } from "../win/Glyph";
import { ListView, type Column } from "../win/ListView";
import { DetailsFrame, TabStatus, TabToolbar } from "./shared";

const GROUPS: Record<TweakGroup, { label: string; about: string }> = {
  explorer: { label: "File Explorer", about: "What File Explorer shows and where it opens." },
  taskbar: { label: "Taskbar and Start", about: "What the taskbar and Start show." },
  appearance: { label: "Appearance", about: "Colours and effects." },
  input: { label: "Keyboard and mouse", about: "How the keyboard and mouse behave." },
  privacy: { label: "Privacy", about: "What Windows records, suggests and sends to Microsoft." },
  performance: { label: "Performance", about: "Small changes that make Windows feel quicker." },
  system: { label: "System", about: "Settings for the whole PC: startup, errors and file paths." },
};

const APPLIES: Record<TweakApplies, { label: string; about: string }> = {
  now: { label: "Right away", about: "Right away." },
  explorer: {
    label: "When Explorer restarts",
    about: "When File Explorer restarts: sign out and back in, or restart Windows Explorer in Task Manager.",
  },
  signOut: { label: "After signing out", about: "After you sign out and back in." },
  restart: { label: "After a restart", about: "After you restart the PC." },
};

const STATE: Record<TweakState, string> = { on: "On", off: "Off", partly: "Partly on" };

type Row = { kind: "group"; group: TweakGroup; total: number; on: number } | { kind: "tweak"; t: TweakItem };
const rowKey = (r: Row) => (r.kind === "group" ? `group:${r.group}` : r.t.id);

/** The changes marked: tweak id → turn on (true) or off. */
type Marked = Record<string, boolean>;

/** Is turning `t` to `on` a change? A partly-on tweak always changes. */
const changes = (t: TweakItem, on: boolean) => t.state === "partly" || on !== (t.state === "on");

export function TweaksTab() {
  const tweaks = useApp((s) => s.tweaks);
  const [selected, setSelected] = useState<string | null>(null);
  const [marked, setMarked] = useState<Marked>({});
  const [applying, setApplying] = useState(false);
  const [width, dragWidth] = usePaneWidth(340);

  useEffect(() => {
    if (!tweaks.data && !tweaks.loading) void loadTweaks();
  }, [tweaks.data, tweaks.loading]);
  useEffect(() => {
    const onRefresh = () => void loadTweaks();
    window.addEventListener("sift:refresh", onRefresh);
    return () => window.removeEventListener("sift:refresh", onRefresh);
  }, []);

  const list = useMemo(() => tweaks.data ?? [], [tweaks.data]);
  const rows = useMemo(() => {
    const out: Row[] = [];
    for (const g of Object.keys(GROUPS) as TweakGroup[]) {
      const items = list.filter((t) => t.group === g);
      if (items.length === 0) continue;
      out.push({ kind: "group", group: g, total: items.length, on: items.filter((t) => t.state === "on").length });
      for (const t of items) out.push({ kind: "tweak", t });
    }
    return out;
  }, [list]);

  // The marked changes that still change something, in the list's order.
  const pending = useMemo(
    () => list.filter((t) => t.id in marked && !t.unavailable && changes(t, marked[t.id])).map((t) => ({ t, on: marked[t.id] })),
    [list, marked],
  );
  const wanted = (t: TweakItem): boolean | null => (t.id in marked ? marked[t.id] : t.state === "partly" ? null : t.state === "on");

  const toggle = (t: TweakItem) => {
    if (t.unavailable || applying) return;
    const now = wanted(t);
    const next = now == null ? true : !now;
    setMarked((m) => {
      const copy = { ...m };
      if (t.state !== "partly" && !changes(t, next)) delete copy[t.id];
      else copy[t.id] = next;
      return copy;
    });
  };

  const sel = rows.find((r) => rowKey(r) === selected) ?? null;
  const selTweak = sel?.kind === "tweak" ? sel.t : null;

  const columns: Column<Row>[] = [
    {
      key: "name",
      title: "Tweak",
      width: 320,
      render: (r) =>
        r.kind === "group" ? (
          <>
            <RowGlyph g={TWEAK_GROUP_GLYPHS[r.group]} />
            <span className="truncate">{GROUPS[r.group].label}</span>
          </>
        ) : (
          <>
            <span className="w-[10px] shrink-0" />
            <RowGlyph g={tweakGlyph(r.t)} />
            <span className="truncate">{r.t.name}</span>
          </>
        ),
    },
    {
      key: "state",
      title: "Status",
      width: 130,
      render: (r) => {
        if (r.kind === "group") return <span style={{ color: "var(--text-2)" }}>{`${r.on} of ${r.total} on`}</span>;
        const w = wanted(r.t);
        const pendingHere = r.t.id in marked && w != null && changes(r.t, w);
        return (
          <>
            <Switch on={w} label={r.t.name} disabled={!!r.t.unavailable || applying} title={r.t.unavailable ?? undefined} onToggle={() => toggle(r.t)} />
            {pendingHere ? (
              <span style={{ color: "var(--accent)" }} title={`${STATE[r.t.state]} now. Changes when you click Apply.`}>
                Not applied
              </span>
            ) : (
              w == null && STATE.partly
            )}
          </>
        );
      },
    },
    { key: "applies", title: "Takes effect", width: 160, render: (r) => (r.kind === "tweak" ? APPLIES[r.t.applies].label : "") },
    { key: "for", title: "For", width: 110, render: (r) => (r.kind === "tweak" ? (r.t.forAllUsers ? "All accounts" : "Your account") : "") },
    {
      key: "safety",
      title: "Safety",
      width: 110,
      render: (r) => (r.kind === "tweak" ? <SafetyIndicator level={r.t.safety.level} reason={r.t.safety.reason} /> : ""),
    },
  ];

  const menu = (r: Row) =>
    r.kind === "group"
      ? []
      : [
          {
            label: wanted(r.t) ? "Turn &off" : "Turn &on",
            disabled: !!r.t.unavailable || applying,
            title: r.t.unavailable ?? undefined,
            onClick: () => toggle(r.t),
          },
          { label: "&Discard this change", disabled: !(r.t.id in marked), onClick: () => setMarked(({ [r.t.id]: _, ...rest }) => rest) },
        ];

  const on = list.filter((t) => t.state === "on").length;

  return (
    <>
      <TabToolbar>
        <ToolButton
          glyph={G.check}
          label={pending.length ? `Apply (${pending.length})` : "Apply"}
          onClick={() => setApplying(true)}
          disabled={pending.length === 0 || applying}
          title={pending.length ? "Make the marked changes" : "Turn tweaks on or off to mark changes first"}
        />
        <ToolButton glyph={G.back} label="Discard changes" onClick={() => setMarked({})} disabled={pending.length === 0 || applying} />
        <ToolSep />
        <ToolButton
          glyph={G.power}
          label={selTweak && wanted(selTweak) ? "Turn off" : "Turn on"}
          onClick={() => selTweak && toggle(selTweak)}
          disabled={!selTweak || !!selTweak.unavailable || applying}
          title={selTweak?.unavailable ?? "Mark the selected tweak to change (Space)"}
        />
        <ToolSep />
        <ToolButton glyph={G.history} label="Change history" onClick={() => setState({ dialog: "changes" })} />
        <ToolButton glyph={G.refresh} label="Refresh" showLabel={false} onClick={() => void loadTweaks()} title="Refresh (F5)" />
      </TabToolbar>
      {tweaks.error && <InfoBar>{tweaks.error}</InfoBar>}
      {!tweaks.data ? (
        <EmptyState glyph={G.tweaks} title={tweaks.loading ? "Reading settings…" : "Settings could not be read"} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <ListView
            id="tweaks"
            ariaLabel="Tweaks"
            className="min-h-0 min-w-0 flex-1"
            columns={columns}
            rows={rows}
            rowKey={rowKey}
            selected={selected}
            onSelect={(r) => setSelected(rowKey(r))}
            onActivate={(r) => r.kind === "tweak" && toggle(r.t)}
            onKeyDown={(e, r) => {
              if (e.key !== " " || r?.kind !== "tweak") return false;
              toggle(r.t);
              return true;
            }}
            onContextMenu={(r, e) => r && r.kind === "tweak" && openContextMenu(e, menu(r))}
            rowClass={(r) => (r.kind === "group" ? "lv-group" : r.t.unavailable ? "dim" : "")}
          />
          <Splitter direction="vertical" onDrag={dragWidth} />
          <DetailsFrame width={width}>
            {selTweak ? (
              <TweakDetails t={selTweak} wanted={wanted(selTweak)} marked={selTweak.id in marked} />
            ) : sel?.kind === "group" ? (
              <div className="p-3">
                <div className="text-[13px] font-semibold">{GROUPS[sel.group].label}</div>
                <div className="mt-1" style={{ color: "var(--text-2)" }}>
                  {GROUPS[sel.group].about} {`${sel.on} of ${sel.total} tweaks are on.`}
                </div>
              </div>
            ) : (
              <div className="p-3" style={{ color: "var(--text-2)" }}>
                Select a tweak to see what it changes. Use the switches, then click Apply: nothing changes before that.
              </div>
            )}
          </DetailsFrame>
        </div>
      )}
      {applying && (
        <ApplyDialog
          pending={pending}
          onApplied={(report) => {
            const done = new Set(report.results.filter((r) => r.ok).map((r) => r.id));
            setMarked((m) => Object.fromEntries(Object.entries(m).filter(([id]) => !done.has(id))));
          }}
          onClose={() => setApplying(false)}
        />
      )}

      <TabStatus>
        <div className="min-w-0 flex-1">
          {`${formatCount(list.length)} tweaks, ${formatCount(on)} on`}
          {pending.length > 0 && `; ${pending.length} change${pending.length === 1 ? "" : "s"} to apply`}
        </div>
      </TabStatus>
    </>
  );
}

function TweakDetails({ t, wanted, marked }: { t: TweakItem; wanted: boolean | null; marked: boolean }) {
  return (
    <div className="flex h-full flex-col overflow-y-auto p-3">
      <div className="flex items-center gap-3">
        <Glyph g={tweakGlyph(t)} size={24} style={{ flexShrink: 0, color: "var(--text-2)" }} />
        <div className="min-w-0">
          <div className="selectable break-words text-[13px] font-semibold">{t.name}</div>
          <div style={{ color: "var(--text-2)" }}>{GROUPS[t.group].label}</div>
        </div>
      </div>
      <p className="mt-2">{t.description}</p>
      {t.unavailable && (
        <div className="mt-2 flex gap-[7px]" style={{ color: "var(--text-2)" }}>
          <Glyph g={G.info} size={14} style={{ marginTop: 2 }} />
          <span>{t.unavailable}</span>
        </div>
      )}
      <div className="mt-3 border-t pt-2" style={{ borderColor: "var(--line)" }}>
        <PropRow label="Status">
          {STATE[t.state]}
          {marked && wanted != null && changes(t, wanted) && ` (turns ${wanted ? "on" : "off"} when you click Apply)`}
        </PropRow>
        <PropRow label="Takes effect">{APPLIES[t.applies].about}</PropRow>
        <PropRow label="For">{t.forAllUsers ? "Every account on this PC" : "Your Windows account"}</PropRow>
      </div>
      <div className="mt-3 font-semibold">What it changes</div>
      <div className="mt-1" style={{ color: "var(--text-2)" }}>
        Turning it off puts back Windows' default. To put back exactly what was there before, use Undo in File &gt; Change history.
      </div>
      {t.settings.map((s) => (
        <div key={`${s.key}\\${s.name}`} className="mt-2">
          <div className="selectable break-all" style={{ fontFamily: "var(--mono)", fontSize: 11 }}>
            {s.key}\{s.name}
          </div>
          <div style={{ color: "var(--text-2)" }}>
            Now: {s.now}. Turned on: {s.on}. Turned off: {s.off}.
          </div>
        </div>
      ))}
      <div className="mt-3">
        <SafetyNote level={t.safety.level} reason={t.safety.reason} />
      </div>
    </div>
  );
}

function ApplyDialog({
  pending: marked,
  onApplied,
  onClose,
}: {
  pending: { t: TweakItem; on: boolean }[];
  onApplied: (report: TweakApplyReport) => void;
  onClose: () => void;
}) {
  // The changes as they were when the dialog opened: applying clears them in the tab.
  const [pending] = useState(marked);
  const elevated = useApp((s) => s.system?.elevated ?? false);
  const [restore, setRestore] = useState(elevated);
  const [ack, setAck] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [failed, setFailed] = useState<{ name: string; message: string }[] | null>(null);
  const review = pending.filter((p) => p.on && p.t.safety.level === "review");

  const apply = async () => {
    setBusy(true);
    setError(null);
    try {
      const report = await applyTweaks(
        pending.map((p) => ({ id: p.t.id, on: p.on })),
        review.length > 0 && ack,
        restore,
      );
      onApplied(report);
      const bad = report.results.filter((r) => !r.ok);
      if (bad.length === 0) return onClose();
      setFailed(bad.map((r) => ({ name: pending.find((p) => p.t.id === r.id)?.t.name ?? r.id, message: r.message ?? "Not changed." })));
    } catch (e) {
      setError(errorMessage(e));
    }
    setBusy(false);
  };

  if (failed)
    return (
      <Dialog
        title="Apply tweaks"
        onClose={onClose}
        width={500}
        buttons={
          <button type="button" className="btn default" onClick={onClose}>
            Close
          </button>
        }
      >
        <div className="flex gap-[11px]">
          <Glyph g={G.warning} size={24} style={{ color: "var(--review)" }} />
          <div className="min-w-0 flex-1">
            <p>
              {failed.length === pending.length ? "Nothing was changed." : `Changed ${pending.length - failed.length} of ${pending.length}. Undo is in File > Change history.`}
            </p>
            {failed.map((f) => (
              <div key={f.name} className="mt-2">
                <b>{f.name}</b>
                <div style={{ color: "var(--text-2)" }}>{f.message}</div>
              </div>
            ))}
          </div>
        </div>
      </Dialog>
    );

  return (
    <Dialog
      title="Apply tweaks"
      onClose={busy ? () => undefined : onClose}
      width={500}
      buttons={
        <>
          <button type="button" className="btn default" onClick={() => void apply()} disabled={busy || (review.length > 0 && !ack)}>
            Apply
          </button>
          <button type="button" className="btn" onClick={onClose} disabled={busy}>
            Cancel
          </button>
        </>
      }
    >
      <p>{pending.length === 1 ? "Sift will make this change:" : `Sift will make these ${pending.length} changes:`}</p>
      <div className="mt-2 max-h-[220px] overflow-y-auto rounded border px-[7px] py-[4px]" style={{ borderColor: "var(--line)" }}>
        {pending.map(({ t, on }) => (
          <div key={t.id} className="flex items-center gap-[7px] py-[2px]">
            <b className="min-w-0 flex-1 truncate">{t.name}</b>
            <span style={{ color: "var(--text-2)" }}>
              {STATE[t.state]} → {on ? "On" : "Off"}
            </span>
            <span className="w-[14px]">{on && t.safety.level === "review" && <SafetyIndicator level="review" reason={t.safety.reason} short />}</span>
          </div>
        ))}
      </div>
      {review.length > 0 && (
        <div className="mt-[11px]">
          {review.map(({ t }) => (
            <div key={t.id} className="mt-1" style={{ color: "var(--text-2)" }}>
              <b style={{ color: "var(--text)" }}>{t.name}:</b> {t.safety.reason}
            </div>
          ))}
          <label className="mt-2 flex items-center gap-[7px]">
            <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} disabled={busy} />
            {review.length === 1 ? "I've read about the tweak marked Review first and want to turn it on" : "I've read about the tweaks marked Review first and want to turn them on"}
          </label>
        </div>
      )}
      <label className="mt-[11px] flex items-center gap-[7px]" title={elevated ? undefined : "Making a restore point needs administrator rights."}>
        <input type="checkbox" checked={restore} onChange={(e) => setRestore(e.target.checked)} disabled={busy || !elevated} />
        Create a restore point first
      </label>
      <p className="mt-[7px]" style={{ color: "var(--text-2)" }}>
        {busy
          ? restore
            ? "Making a restore point, then applying. The restore point can take a minute…"
            : "Applying…"
          : "Every change is recorded in File > Change history, where Undo puts back exactly what was there before."}
      </p>
      {error && (
        <p className="mt-[7px]" style={{ color: "var(--protected)" }}>
          {error}
        </p>
      )}
    </Dialog>
  );
}
