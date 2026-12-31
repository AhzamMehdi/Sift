// Details-view list (like File Explorer's): sortable, resizable columns, virtualised rows,
// keyboard navigation and context menus.

import { formatBytes } from "../lib/format";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Face } from "./Face";
import { G, Glyph } from "./Glyph";
import { getState, updateSettings } from "../lib/store";

export const ROW_HEIGHT = 32;
const HEADER_HEIGHT = 34;

export interface Column<T> {
  key: string;
  title: string;
  width: number;
  min?: number;
  align?: "right";
  sortable?: boolean;
  render: (row: T) => ReactNode;
  tip?: (row: T) => string | undefined;
}

type Key = string | number;

export interface ListViewProps<T> {
  id: string;
  columns: Column<T>[];
  rows: T[];
  rowKey: (row: T) => Key;
  selected?: Key | null;
  onSelect?: (row: T) => void;
  onActivate?: (row: T) => void;
  onContextMenu?: (row: T | null, e: { clientX: number; clientY: number; preventDefault(): void }) => void;
  sort?: { key: string; desc: boolean };
  onSort?: (key: string, desc: boolean) => void;
  /** Return true when handled (e.g. tree expand/collapse). */
  onKeyDown?: (e: React.KeyboardEvent, row: T | null) => boolean;
  rowClass?: (row: T) => string;
  empty?: ReactNode;
  /** Scroll this key into view when the nonce changes. */
  reveal?: { key: Key; nonce: number } | null;
  ariaLabel: string;
  className?: string;
}

export function ListView<T>(p: ListViewProps<T>) {
  const { columns, rows, rowKey, selected } = p;
  const ref = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(400);
  const saved = getState().settings.columns[p.id];
  const [widths, setWidths] = useState<number[]>(() =>
    columns.map((c, i) => (saved && saved.length === columns.length ? Math.max(c.min ?? 40, saved[i]) : c.width)),
  );

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setHeight(el.clientHeight));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const indexOf = useMemo(() => {
    const m = new Map<Key, number>();
    rows.forEach((r, i) => m.set(rowKey(r), i));
    return m;
  }, [rows, rowKey]);
  const selIndex = selected != null ? (indexOf.get(selected) ?? -1) : -1;

  const ensureVisible = (i: number) => {
    const el = ref.current;
    if (!el || i < 0) return;
    const top = i * ROW_HEIGHT;
    const viewH = el.clientHeight - HEADER_HEIGHT;
    if (top < el.scrollTop) el.scrollTop = top;
    else if (top + ROW_HEIGHT > el.scrollTop + viewH) el.scrollTop = top + ROW_HEIGHT - viewH;
  };

  useEffect(() => {
    if (!p.reveal) return;
    const i = indexOf.get(p.reveal.key);
    if (i != null) {
      const el = ref.current;
      if (el) el.scrollTop = Math.max(0, i * ROW_HEIGHT - (el.clientHeight - HEADER_HEIGHT) / 2);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.reveal?.nonce, p.reveal?.key, indexOf]);

  const template = widths.map((w, i) => (i === widths.length - 1 ? `minmax(${w}px, 1fr)` : `${w}px`)).join(" ");
  const totalWidth = widths.reduce((a, b) => a + b, 0);

  const first = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - 8);
  const last = Math.min(rows.length, Math.ceil((scrollTop + height) / ROW_HEIGHT) + 8);

  const select = (i: number) => {
    const r = rows[Math.max(0, Math.min(rows.length - 1, i))];
    if (!r) return;
    p.onSelect?.(r);
    ensureVisible(Math.max(0, Math.min(rows.length - 1, i)));
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const row = selIndex >= 0 ? rows[selIndex] : null;
    if (p.onKeyDown?.(e, row)) {
      e.preventDefault();
      return;
    }
    const page = Math.max(1, Math.floor((height - HEADER_HEIGHT) / ROW_HEIGHT) - 1);
    switch (e.key) {
      case "ArrowDown":
        select(selIndex + 1);
        break;
      case "ArrowUp":
        select(selIndex < 0 ? 0 : selIndex - 1);
        break;
      case "PageDown":
        select(selIndex + page);
        break;
      case "PageUp":
        select(selIndex - page);
        break;
      case "Home":
        select(0);
        break;
      case "End":
        select(rows.length - 1);
        break;
      case "Enter":
        if (row) p.onActivate?.(row);
        break;
      case "ContextMenu":
      case "F10": {
        if (e.key === "F10" && !e.shiftKey) return;
        const el = ref.current;
        if (!el) return;
        const r = el.getBoundingClientRect();
        const y = r.top + HEADER_HEIGHT + (selIndex >= 0 ? selIndex * ROW_HEIGHT - el.scrollTop + ROW_HEIGHT : 0);
        p.onContextMenu?.(row, { clientX: r.left + 40, clientY: y, preventDefault() {} });
        break;
      }
      default:
        return;
    }
    e.preventDefault();
  };

  const startResize = (col: number, e: React.PointerEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const startX = e.clientX;
    const startW = widths[col];
    const min = columns[col].min ?? 40;
    let latest = widths;
    const move = (ev: PointerEvent) => {
      latest = widths.map((w, i) => (i === col ? Math.max(min, startW + ev.clientX - startX) : w));
      setWidths(latest);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      updateSettings({ columns: { ...getState().settings.columns, [p.id]: latest } });
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  return (
    <div
      ref={ref}
      className={`listview ${p.className ?? ""}`}
      tabIndex={0}
      role="grid"
      aria-label={p.ariaLabel}
      aria-rowcount={rows.length}
      onScroll={(e) => setScrollTop((e.target as HTMLDivElement).scrollTop)}
      onKeyDown={onKeyDown}
      onContextMenu={(e) => {
        if ((e.target as Element).closest(".lv-row")) return;
        p.onContextMenu?.(null, e);
        if (!p.onContextMenu) e.preventDefault();
      }}
    >
      <div className="lv-header" style={{ gridTemplateColumns: template, minWidth: totalWidth }} role="row">
        {columns.map((c, i) => {
          const active = p.sort?.key === c.key;
          const sortable = c.sortable !== false && !!p.onSort;
          return (
            <button
              key={c.key}
              type="button"
              tabIndex={-1}
              role="columnheader"
              aria-sort={active ? (p.sort!.desc ? "descending" : "ascending") : undefined}
              className={`lv-head ${sortable ? "sortable" : ""} ${c.align === "right" ? "right" : ""}`}
              onClick={() => sortable && p.onSort!(c.key, active ? !p.sort!.desc : c.align === "right")}
            >
              <span className="truncate">{c.title}</span>
              {active && <Glyph g={p.sort!.desc ? G.chevronDown : G.chevronUp} size={8} style={{ color: "var(--text-3)" }} />}
              <span className="lv-resize" onPointerDown={(e) => startResize(i, e)} onClick={(e) => e.stopPropagation()} />
            </button>
          );
        })}
      </div>
      <div style={{ position: "relative", height: rows.length * ROW_HEIGHT, minWidth: totalWidth }}>
        {rows.slice(first, last).map((row, k) => {
          const i = first + k;
          const key = rowKey(row);
          return (
            <div
              key={key}
              role="row"
              aria-selected={i === selIndex}
              className={`lv-row ${i === selIndex ? "selected" : ""} ${p.rowClass?.(row) ?? ""}`}
              style={{ top: i * ROW_HEIGHT, height: ROW_HEIGHT, gridTemplateColumns: template, width: "100%", minWidth: totalWidth }}
              onMouseDown={(e) => {
                if (e.button === 0 || e.button === 2) p.onSelect?.(row);
              }}
              onDoubleClick={() => p.onActivate?.(row)}
              onContextMenu={(e) => {
                p.onSelect?.(row);
                if (p.onContextMenu) p.onContextMenu(row, e);
                else e.preventDefault();
              }}
            >
              {columns.map((c) => (
                <div key={c.key} role="gridcell" className={`lv-cell ${c.align === "right" ? "right num" : ""}`} title={c.tip?.(row)}>
                  <CellContent>{c.render(row)}</CellContent>
                </div>
              ))}
            </div>
          );
        })}
      </div>
      {rows.length === 0 && p.empty && (
        <div className="lv-empty">
          <Face seed={typeof p.empty === "string" ? p.empty : "empty"} size={56} />
          <div className="mt-3">{p.empty}</div>
        </div>
      )}
    </div>
  );
}

/** Plain text in a cell ends in "…" when it doesn't fit, instead of running up to the next
 *  column. (Cells lay out icons and text side by side, where text-overflow doesn't work.) */
function CellContent({ children }: { children: ReactNode }) {
  return typeof children === "string" || typeof children === "number" ? <span className="truncate">{children}</span> : children;
}

/** WinDirStat-style proportion bar inside a cell. */
export function ProportionBar({ fraction, color }: { fraction: number; color?: string }) {
  return (
    <span className="bar" aria-hidden>
      <span style={{ width: `${Math.max(0, Math.min(1, fraction)) * 100}%`, ...(color ? { background: color, opacity: 1 } : null) }} />
    </span>
  );
}

/** A size with a thin bar comparing it with the largest in the list. */
export function SizeCell({ bytes, max, color }: { bytes: number | null | undefined; max: number; color?: string }) {
  if (bytes == null) return null;
  return (
    <>
      <span className="size-bar">
        <ProportionBar fraction={bytes / (max || 1)} color={color} />
      </span>
      <span className="num shrink-0 text-right" style={{ minWidth: 56 }}>
        {formatBytes(bytes)}
      </span>
    </>
  );
}
