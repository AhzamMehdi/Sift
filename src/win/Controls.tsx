// Small Win32-style building blocks: toolbar buttons, dialogs, splitters, info bars.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Face } from "./Face";
import { G, Glyph } from "./Glyph";

export function ToolButton({
  glyph,
  label,
  onClick,
  disabled,
  title,
  pressed,
  showLabel = true,
}: {
  glyph?: string;
  label: string;
  onClick?: () => void;
  disabled?: boolean;
  title?: string;
  pressed?: boolean;
  showLabel?: boolean;
}) {
  // Disabled buttons get no pointer events, so the tooltip sits on a wrapper.
  return (
    <span title={title ?? (showLabel ? undefined : label)} className="inline-flex">
      <button type="button" className={`tb-btn${glyph && showLabel ? " labelled" : ""}`} onClick={onClick} disabled={disabled} aria-pressed={pressed} aria-label={label}>
        {glyph && <Glyph g={glyph} />}
        {showLabel && <span>{label}</span>}
      </button>
    </span>
  );
}

export const ToolSep = () => <span className="tb-sep" role="separator" />;

export function SearchField({
  value,
  onChange,
  placeholder,
  width = 220,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder: string;
  width?: number;
}) {
  return (
    <div className="search relative flex items-center" style={{ width }}>
      <input
        className="field w-full pr-7"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape" && value) {
            onChange("");
            e.stopPropagation();
          }
        }}
        placeholder={placeholder}
        spellCheck={false}
        maxLength={256}
        data-page-search
        aria-label={placeholder}
      />
      <span className="absolute right-2 flex items-center" style={{ color: "var(--text-2)" }}>
        {value ? (
          <button type="button" className="link" style={{ color: "var(--text-2)" }} onClick={() => onChange("")} aria-label="Clear search" title="Clear">
            <Glyph g={G.clear} size={10} />
          </button>
        ) : (
          <Glyph g={G.search} size={12} />
        )}
      </span>
    </div>
  );
}

export function Dialog({
  title,
  onClose,
  children,
  buttons,
  width = 460,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  buttons: ReactNode;
  width?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    const first = ref.current?.querySelector<HTMLElement>(".btn.default, .dialog-body button, .dialog-body input, .dialog-body select");
    (first ?? ref.current)?.focus();
    return () => prev?.focus?.();
  }, []);
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onClose();
    }
    if (e.key === "Tab") {
      const items = [...(ref.current?.querySelectorAll<HTMLElement>("button:not(:disabled), input, select, [tabindex='0']") ?? [])];
      if (items.length === 0) return;
      const i = items.indexOf(document.activeElement as HTMLElement);
      const next = e.shiftKey ? (i <= 0 ? items.length - 1 : i - 1) : i === items.length - 1 ? 0 : i + 1;
      items[next].focus();
      e.preventDefault();
    }
  };
  return createPortal(
    <div className="dialog-layer" onMouseDown={(e) => e.target === e.currentTarget && e.preventDefault()}>
      <div ref={ref} className="dialog" role="dialog" aria-modal="true" aria-label={title} style={{ width }} tabIndex={-1} onKeyDown={onKeyDown}>
        <div className="dialog-title">
          <span>{title}</span>
          <button type="button" className="dialog-close" onClick={onClose} aria-label="Close" tabIndex={-1}>
            <Glyph g={G.close} size={10} />
          </button>
        </div>
        <div className="dialog-body">{children}</div>
        <div className="dialog-buttons">{buttons}</div>
      </div>
    </div>,
    document.body,
  );
}

export function Splitter({
  direction,
  onDrag,
}: {
  direction: "vertical" | "horizontal";
  /** Called with the pointer delta since drag start; return nothing. */
  onDrag: (delta: number, done: boolean) => void;
}) {
  const start = (e: React.PointerEvent) => {
    e.preventDefault();
    const origin = direction === "vertical" ? e.clientX : e.clientY;
    const move = (ev: PointerEvent) => onDrag((direction === "vertical" ? ev.clientX : ev.clientY) - origin, false);
    const up = (ev: PointerEvent) => {
      onDrag((direction === "vertical" ? ev.clientX : ev.clientY) - origin, true);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  return <div className={direction === "vertical" ? "splitter-v" : "splitter-h"} onPointerDown={start} role="separator" aria-orientation={direction} />;
}

export function InfoBar({ kind = "warning", children, onClose }: { kind?: "warning" | "info"; children: ReactNode; onClose?: () => void }) {
  return (
    <div className={`infobar ${kind}`} role={kind === "warning" ? "alert" : "status"}>
      <Glyph g={kind === "warning" ? G.warning : G.info} size={14} style={{ color: kind === "warning" ? "var(--review)" : "var(--accent)" }} />
      <div className="min-w-0 flex-1">{children}</div>
      {onClose && (
        <button type="button" className="tb-btn" onClick={onClose} aria-label="Dismiss">
          <Glyph g={G.close} size={10} />
        </button>
      )}
    </div>
  );
}

/** Label/value rows for details panes and dialogs. */
export function PropRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[104px_1fr] gap-2 py-[3px]">
      <div style={{ color: "var(--text-2)" }}>{label}</div>
      <div className="selectable min-w-0 break-words">{children}</div>
    </div>
  );
}

/** The Sift icon at `size` CSS px, from the pixel-fitted PNGs in public/ for each display scale. */
export function AppLogo({ size, className }: { size: 48 | 64; className?: string }) {
  const src = (scale: number) => `/icon-${Math.round(size * scale)}.png`;
  return (
    <img
      src={src(1)}
      srcSet={`${src(1)} 1x, ${src(1.25)} 1.25x, ${src(1.5)} 1.5x, ${src(2)} 2x`}
      width={size}
      height={size}
      alt=""
      draggable={false}
      className={className}
    />
  );
}

/** Centred message for an empty view: the app icon when `logo` is set (first-run views),
 *  otherwise a VORP face. `glyph` is kept for callers but no longer drawn. */
export function EmptyState({ glyph: _glyph, logo, title, children }: { glyph?: string; logo?: boolean; title: string; children?: ReactNode }) {
  return (
    <div className="flex h-full items-center justify-center p-6" style={{ background: "var(--pane)" }}>
      <div className="max-w-sm text-center">
        {logo ? <AppLogo size={64} className="mx-auto block" /> : <Face seed={title} size={72} />}
        <div className="mt-4 text-[17px] font-bold" style={{ letterSpacing: "-0.02em" }}>{title}</div>
        {children && <div className="mt-2" style={{ color: "var(--text-2)" }}>{children}</div>}
      </div>
    </div>
  );
}

/** Windows 11-style progress bar; omit `value` for the indeterminate animation. */
export function ProgressBar({ value, width = "100%", label }: { value?: number | null; width?: number | string; label: string }) {
  const known = value != null;
  return (
    <div
      className={`progress ${known ? "" : "indeterminate"}`}
      style={{ width }}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={known ? Math.round(value! * 100) : undefined}
    >
      <span style={known ? { width: `${Math.max(0, Math.min(1, value!)) * 100}%` } : undefined} />
    </div>
  );
}

/** Width of a right-hand pane resized by a vertical splitter (dragging left widens it). */
export function usePaneWidth(initial: number, min = 220, max = 520, onDone?: (w: number) => void) {
  const [width, setWidth] = useState(initial);
  const base = useRef(initial);
  const onDrag = (delta: number, done: boolean) => {
    const next = Math.min(max, Math.max(min, base.current - delta));
    setWidth(next);
    if (done) {
      base.current = next;
      onDone?.(next);
    }
  };
  return [width, onDrag] as const;
}

/**
 * A small on/off switch for list rows. `on` null means partly on. Not a tab stop: the list
 * has the keyboard focus, and each action is also in the toolbar and the right-click menu.
 */
export function Switch({ on, label, disabled, title, onToggle }: { on: boolean | null; label: string; disabled?: boolean; title?: string; onToggle: () => void }) {
  return (
    <input
      type="checkbox"
      role="switch"
      className="switch"
      tabIndex={-1}
      aria-label={`${label}: ${on == null ? "partly on" : on ? "on" : "off"}`}
      checked={on === true}
      ref={(el) => {
        if (el) el.indeterminate = on == null;
      }}
      disabled={disabled}
      title={title ?? (on == null ? "Partly on" : on ? "On" : "Off")}
      onChange={onToggle}
      onDoubleClick={(e) => e.stopPropagation()}
    />
  );
}
