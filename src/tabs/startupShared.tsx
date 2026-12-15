// Pieces shared by the Startup tab's three views (startup apps, scheduled tasks, services):
// the Show picker, the Review-first confirmation, the administrator prompt and sorting.

import { useState, type ReactNode } from "react";
import { restartAsAdmin, updateSettings, useApp, type StartupView } from "../lib/store";
import type { AppSafety } from "../lib/types";
import { Dialog } from "../win/Controls";
import { G, Glyph, SafetyNote } from "../win/Glyph";

/** Toolbar combo that switches the Startup tab between its three lists. */
export function ViewPicker() {
  const view = useApp((s) => s.settings.startupView);
  return (
    <>
      <span className="tb-label">Show:</span>
      <select className="combo" value={view} onChange={(e) => updateSettings({ startupView: e.target.value as StartupView })} aria-label="Show">
        <option value="apps">Startup apps</option>
        <option value="tasks">Scheduled tasks</option>
        <option value="services">Services</option>
      </select>
    </>
  );
}

/** Sort rows by a column value; numbers numerically, text naturally. */
export function sortRows<T>(rows: readonly T[], val: (row: T) => string | number, desc: boolean): T[] {
  return [...rows].sort((x, y) => {
    const a = val(x);
    const b = val(y);
    const c = typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b), undefined, { numeric: true });
    return desc ? -c : c;
  });
}

export const SAFETY_RANK = { safe: 0, review: 1, protected: 2 } as const;

/** "1 task", "3 tasks". */
export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** A change to something rated Review first: say why, and ask for a confirmation. */
export function ConfirmDialog({
  title,
  action,
  check,
  safety,
  onConfirm,
  onClose,
  children,
}: {
  title: string;
  /** The button's label, e.g. "Disable". */
  action: string;
  /** The checkbox's label. */
  check: string;
  safety: AppSafety;
  /** Runs the change with the confirmation given. */
  onConfirm: () => Promise<unknown>;
  onClose: () => void;
  children: ReactNode;
}) {
  const [ack, setAck] = useState(false);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    await onConfirm();
    onClose();
  };
  return (
    <Dialog
      title={title}
      onClose={busy ? () => undefined : onClose}
      width={460}
      buttons={
        <>
          <button type="button" className="btn" onClick={() => void run()} disabled={!ack || busy}>
            {action}
          </button>
          <button type="button" className="btn default" onClick={onClose} disabled={busy}>
            Cancel
          </button>
        </>
      }
    >
      <p className="m-0">{children}</p>
      <div className="mt-[11px]">
        <SafetyNote level={safety.level} reason={safety.reason} />
      </div>
      <label className="mt-[11px] flex items-center gap-[7px]">
        <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} disabled={busy} />
        {check}
      </label>
    </Dialog>
  );
}

/** Windows wants administrator rights for this change: offer to restart Sift elevated. */
export function AdminDialog({ onClose, children }: { onClose: () => void; children: ReactNode }) {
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
        <div>{children} Restart Sift as administrator, then try again.</div>
      </div>
    </Dialog>
  );
}
