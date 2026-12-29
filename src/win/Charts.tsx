// Small charts that sit inside the lists and group boxes, at their row sizes. Colour never
// carries meaning alone: every segment has a tooltip, and the figures are beside the bars.

import { CATEGORY_LABELS, CATEGORY_VARS } from "../lib/categories";
import type { Share } from "../lib/categories";
import { formatBytes, percent } from "../lib/format";

export interface Part {
  key: string;
  label: string;
  bytes: number;
  color: string;
}

/** File-type shares in the treemap's colours. */
export const typeParts = (shares: Share[]): Part[] =>
  shares.map((s) => ({ key: s.category, label: CATEGORY_LABELS[s.category], bytes: s.bytes, color: `var(${CATEGORY_VARS[s.category]})` }));

/** One whole split into parts; whatever `total` leaves over stays as empty track. */
export function SegmentBar({ parts, total, height = 10, label }: { parts: Part[]; total: number; height?: number; label: string }) {
  return (
    <div className="segbar" style={{ height }} role="img" aria-label={`${label}: ${parts.map((p) => `${p.label} ${formatBytes(p.bytes)}`).join(", ")}`}>
      {parts
        .filter((p) => p.bytes > 0)
        .map((p) => (
          <span key={p.key} style={{ width: `${(p.bytes / (total || 1)) * 100}%`, background: p.color }} title={`${p.label}: ${formatBytes(p.bytes)} (${percent(p.bytes, total)})`} />
        ))}
    </div>
  );
}

/** Small vertical bars for an ordered scale, such as age. */
export function Columns({ rows, height = 92 }: { rows: { label: string; bytes: number; tip: string }[]; height?: number }) {
  const max = Math.max(1, ...rows.map((r) => r.bytes));
  return (
    <div className="grid" style={{ gridTemplateColumns: `repeat(${rows.length}, minmax(0, 1fr))` }}>
      {rows.map((r) => (
        <div key={r.label} className="flex min-w-0 flex-col items-center" title={r.tip}>
          <div className="flex w-full flex-col items-center justify-end" style={{ height, borderBottom: "1px solid var(--line-strong)" }}>
            <span className="num">{formatBytes(r.bytes)}</span>
            <span className="colbar" style={{ height: Math.max(r.bytes > 0 ? 2 : 0, (r.bytes / max) * (height - 20)) }} />
          </div>
          <span className="mt-[3px] text-center" style={{ color: "var(--text-2)" }}>
            {r.label}
          </span>
        </div>
      ))}
    </div>
  );
}
