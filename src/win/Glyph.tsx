// Windows system icon font (Segoe Fluent Icons on Windows 11, Segoe MDL2 Assets on 10).
// Code points were checked against the installed font.

import type { CSSProperties } from "react";
import { useShellIcon } from "../lib/icons";
import type { IconRequest, SafetyLevel } from "../lib/types";
import { SAFETY_LABELS } from "../lib/categories";

export const G = {
  scan: "",
  refresh: "",
  stop: "",
  play: "",
  folderOpen: "",
  folder: "",
  reveal: "",
  up: "",
  back: "",
  copy: "",
  info: "",
  settings: "",
  search: "",
  close: "",
  chevronDown: "",
  chevronUp: "",
  chevronRight: "",
  chevronRightSmall: "",
  chevronDownSmall: "",
  check: "",
  dash: "",
  more: "",
  pane: "",
  treemap: "",
  broom: "",
  apps: "",
  startup: "",
  calendar: "\uE787",
  services: "\uE912",
  tweaks: "\uE9E9",
  history: "\uE81C",
  phone: "\uE8EA",
  wifi: "\uE701",
  ethernet: "\uE839",
  network: "\uE968",
  speedMedium: "\uEC49",
  speedHigh: "\uEC4A",
  bolt: "\uE945",
  battery: "\uE83F",
  terminal: "\uE756",
  printer: "\uE749",
  code: "\uE943",
  game: "\uE7FC",
  repair: "\uE90F",
  media: "\uE8B2",
  delete: "",
  drive: "",
  pc: "",
  admin: "",
  shield: "",
  warning: "",
  error: "",
  completed: "",
  page: "",
  chart: "",
  duplicates: "",
  power: "",
  filter: "",
  link: "",
  clear: "",
} as const;

export function Glyph({ g, size = 14, className = "", style }: { g: string; size?: number; className?: string; style?: CSSProperties }) {
  return (
    <span className={`glyph ${className}`} style={{ fontSize: size, ...style }} aria-hidden>
      {g}
    </span>
  );
}

/** A native shell icon (file type, folder, drive or app), with a glyph while loading. */
export function ShellIcon({ req, size = 16, fallback = G.page }: { req: IconRequest | null; size?: number; fallback?: string }) {
  const src = useShellIcon(req);
  if (src) return <img src={src} width={size} height={size} alt="" draggable={false} style={{ flexShrink: 0, objectFit: "contain" }} />;
  return <Glyph g={fallback} size={size - 2} style={{ width: size, flexShrink: 0, color: "var(--text-3)" }} />;
}

/** A row's icon in a list. */
export function RowGlyph({ g }: { g: string }) {
  return <Glyph g={g} size={14} style={{ width: 16, flexShrink: 0, textAlign: "center", color: "var(--text-2)" }} />;
}

/** A state in a list: a filled dot when active, a ring when not. */
export function StatusDot({ on, children }: { on: boolean; children: string }) {
  return (
    <span className={`status-dot${on ? " on" : ""}`}>
      <span className="dot" />
      <span className="truncate">{children}</span>
    </span>
  );
}

export function SafetyIndicator({ level, reason, short = false }: { level: SafetyLevel; reason?: string; short?: boolean }) {
  return (
    <span className={`safety ${level}`} title={reason ? `${SAFETY_LABELS[level]}: ${reason}` : SAFETY_LABELS[level]}>
      <span className="dot" />
      {!short && SAFETY_LABELS[level]}
    </span>
  );
}

export function SafetyNote({ level, reason }: { level: SafetyLevel; reason: string }) {
  return (
    <div className={`safety-note ${level}`}>
      <SafetyIndicator level={level} />
      <div className="mt-1">{reason}</div>
      <div className="mt-1" style={{ color: "var(--text-2)" }}>
        Rule-based guidance from known Windows locations, not a guarantee. Sift never removes or disables anything rated Protected.
      </div>
    </div>
  );
}
