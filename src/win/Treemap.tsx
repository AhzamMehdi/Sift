// Canvas treemap built on d3-hierarchy. Canvas keeps thousands of tiles responsive;
// hover is drawn directly, never through React state. Areas are exact: folders whose
// children were not all loaded carry an "N smaller items" tile with the remainder.
//
// Colour: files take their type's colour; a folder tile takes the colour of the type
// that fills most of it, with a strip along its bottom edge showing the full mix.

import { hierarchy, treemap, treemapSquarify, type HierarchyRectangularNode } from "d3-hierarchy";
import { memo, useEffect, useMemo, useRef, useState } from "react";
import { breakdown, CATEGORY_LABELS, CATEGORY_VARS, SAFETY_LABELS, SAFETY_VARS, type Share } from "../lib/categories";
import { formatBytes, formatCount, formatDate, joinPath, percent } from "../lib/format";
import type { Category, Entry, SortKey, TreeNode } from "../lib/types";

interface Datum {
  key: string;
  entry: Entry | null;
  others: { count: number; size: number; parent: Entry } | null;
  /** Folders: bytes by type, largest first. */
  shares: Share[] | null;
  children?: Datum[];
}
type LNode = HierarchyRectangularNode<Datum>;

function toDatum(node: TreeNode, isRoot: boolean): Datum {
  const hasChildren = node.children.length > 0 || (isRoot && node.others != null);
  const shares = node.entry.kind === "directory" ? breakdown(node.entry) : null;
  if (!hasChildren && !isRoot) return { key: `e${node.entry.id}`, entry: node.entry, others: null, shares };
  const children: Datum[] = node.children.map((c) => toDatum(c, false));
  if (node.others && node.others.size > 0)
    children.push({ key: `o${node.entry.id}`, entry: null, others: { ...node.others, parent: node.entry }, shares: null });
  return { key: `e${node.entry.id}`, entry: node.entry, others: null, shares, children };
}

function compare(sort: SortKey) {
  return (a: { data: Datum; value?: number }, b: { data: Datum; value?: number }) => {
    if (a.data.others && !b.data.others) return 1;
    if (b.data.others && !a.data.others) return -1;
    const ea = a.data.entry;
    const eb = b.data.entry;
    if (sort === "name") return (ea?.name ?? "").localeCompare(eb?.name ?? "", undefined, { sensitivity: "base" });
    if (sort === "modified") return (eb?.modifiedMs ?? 0) - (ea?.modifiedMs ?? 0);
    if (sort === "type") {
      const ka = ea?.kind === "directory" ? "" : (ea?.extension ?? "~");
      const kb = eb?.kind === "directory" ? "" : (eb?.extension ?? "~");
      return ka.localeCompare(kb) || (b.value ?? 0) - (a.value ?? 0);
    }
    return (b.value ?? 0) - (a.value ?? 0);
  };
}

function rgb(hex: string): [number, number, number] | null {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return null;
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** `a` blended toward `b`; `t` is the share of `a`. */
function mix(a: string, b: string, t: number) {
  const x = rgb(a);
  const y = rgb(b);
  if (!x || !y) return b;
  const c = x.map((v, i) => Math.round(v * t + y[i] * (1 - t)));
  return `#${c.map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

function luminance(hex: string) {
  const c = rgb(hex);
  if (!c) return 1;
  const lin = (v: number) => {
    const s = v / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
}

/** White or near-black text, whichever has more contrast on the fill (as shaded at the label). */
function labelColor(hex: string) {
  const L = luminance(mix("#ffffff", hex, 0.06));
  const onDark = 1.05 / (L + 0.05); // white text
  const onLight = (L + 0.05) / (luminance("#111111") + 0.05);
  return onLight > onDark ? "#111111" : "#ffffff";
}

/** Light from the top left, shadow toward the bottom right: tiles read as separate cushions. */
function shade(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number) {
  if (w < 4 || h < 4) return;
  const g = ctx.createLinearGradient(x, y, x + w, y + h);
  g.addColorStop(0, "rgba(255,255,255,0.14)");
  g.addColorStop(0.45, "rgba(255,255,255,0)");
  g.addColorStop(1, "rgba(0,0,0,0.22)");
  ctx.fillStyle = g;
  ctx.fillRect(x, y, w, h);
}

/** Diagonal hatching marks the "N smaller items" remainder as an aggregate, not a file. */
function hatch(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, color: string) {
  ctx.save();
  ctx.beginPath();
  ctx.rect(x, y, w, h);
  ctx.clip();
  ctx.strokeStyle = color;
  ctx.lineWidth = 1;
  ctx.globalAlpha = 0.5;
  ctx.beginPath();
  for (let d = -h; d < w; d += 6) {
    ctx.moveTo(x + d, y + h);
    ctx.lineTo(x + d + h, y);
  }
  ctx.stroke();
  ctx.restore();
}

const HEADER = 15;
const FONT = "11px 'Segoe UI Variable Small','Segoe UI',sans-serif";
const FONT_BOLD = "600 11px 'Segoe UI Variable Small','Segoe UI',sans-serif";

export interface TreemapProps {
  tree: TreeNode;
  basePath: string;
  sort: SortKey;
  theme: string;
  colorBy: "type" | "safety";
  labels: boolean;
  highlight: Category | null;
  selectedId: number | null;
  onSelect: (entry: Entry, path: string) => void;
  onOpenFolder: (entry: Entry, path: string) => void;
  onContextMenu: (entry: Entry, path: string, e: React.MouseEvent) => void;
}

export const Treemap = memo(function Treemap(props: TreemapProps) {
  const { tree, basePath, sort, theme, colorBy, labels, highlight, selectedId } = props;
  const wrapRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const hoverRef = useRef<LNode | null>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setSize({ w: Math.floor(e.contentRect.width), h: Math.floor(e.contentRect.height) }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const { nodes, total } = useMemo(() => {
    if (size.w < 10 || size.h < 10) return { nodes: [] as LNode[], total: 0 };
    const root = hierarchy<Datum>(toDatum(tree, true))
      .sum((d) => (d.children ? 0 : d.entry ? d.entry.size : (d.others?.size ?? 0)))
      .sort(compare(sort));
    const laid = treemap<Datum>()
      .tile(treemapSquarify.ratio(1.2))
      .size([size.w, size.h])
      .paddingInner(1)
      .paddingOuter((n) => (n.depth === 0 ? 0 : 1))
      .paddingTop((n) => (n.depth === 1 ? HEADER : 0))
      .round(true)(root);
    return { nodes: laid.descendants().filter((n) => n.depth > 0 && n.x1 - n.x0 >= 1 && n.y1 - n.y0 >= 1), total: laid.value ?? 0 };
  }, [tree, sort, size.w, size.h]);

  const pathOf = (n: LNode) => {
    const e = n.data.entry;
    if (!e) return basePath;
    return n.depth > 1 && n.parent?.data.entry ? joinPath(basePath, n.parent.data.entry.name, e.name) : joinPath(basePath, e.name);
  };

  const draw = useMemo(
    () => () => {
      const canvas = canvasRef.current;
      const wrap = wrapRef.current;
      if (!canvas || !wrap) return;
      const dpr = window.devicePixelRatio || 1;
      canvas.width = size.w * dpr;
      canvas.height = size.h * dpr;
      canvas.style.width = `${size.w}px`;
      canvas.style.height = `${size.h}px`;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      const cs = getComputedStyle(wrap);
      const v = (name: string) => cs.getPropertyValue(name).trim();
      const cat = Object.fromEntries(Object.entries(CATEGORY_VARS).map(([c, name]) => [c, v(name)])) as Record<Category, string>;
      const safetyColor = { safe: v(SAFETY_VARS.safe), review: v(SAFETY_VARS.review), protected: v(SAFETY_VARS.protected) };
      const gap = v("--tm-gap");
      const header = v("--tm-header");
      const muted = v("--tm-folder");
      const text = v("--text");
      const text2 = v("--text-2");
      ctx.fillStyle = gap;
      ctx.fillRect(0, 0, size.w, size.h);
      ctx.textBaseline = "top";
      const hovered = hoverRef.current;
      const byType = colorBy === "type";

      for (const n of nodes) {
        const w = n.x1 - n.x0;
        const h = n.y1 - n.y0;
        const e = n.data.entry;
        const shares = n.data.shares;
        const top = shares?.[0];
        const container = !!n.children;

        // Base fill.
        let fill: string;
        if (container) fill = byType && top && !highlight ? mix(cat[top.category], header, 0.28) : header;
        else if (n.data.others || !e || e.kind === "link") fill = muted;
        else if (!byType) fill = e.safety ? safetyColor[e.safety.level] : muted;
        else if (highlight) fill = e.kind === "file" && e.category === highlight ? cat[highlight] : muted;
        else if (e.kind === "file") fill = cat[e.category];
        else fill = top ? cat[top.category] : muted;
        ctx.fillStyle = fill;
        ctx.fillRect(n.x0, n.y0, w, h);
        let labelBg = fill; // what the label at the top left is drawn over

        if (!container) {
          if (n.data.others) hatch(ctx, n.x0, n.y0, w, h, text2);
          // Highlight: a folder fills from the bottom by the highlighted type's share.
          if (byType && highlight && e?.kind === "directory" && e.size > 0) {
            const part = shares?.find((x) => x.category === highlight)?.bytes ?? 0;
            const fh = Math.round((h * part) / e.size);
            if (fh > 0) {
              ctx.fillStyle = cat[highlight];
              ctx.fillRect(n.x0, n.y1 - fh, w, fh);
              if (fh > h - 16) labelBg = cat[highlight];
            }
          }
          if (e && e.kind !== "link") shade(ctx, n.x0, n.y0, w, h);
          // A folder's mix of types, as a strip along its bottom edge.
          if (byType && !highlight && shares && shares.length > 1 && w >= 24 && h >= 28 && e) {
            const sh = Math.min(6, Math.max(3, Math.round(h * 0.08)));
            let x = n.x0;
            for (const sp of shares) {
              const sw = (w * sp.bytes) / e.size;
              ctx.fillStyle = cat[sp.category];
              ctx.fillRect(Math.round(x), n.y1 - sh, Math.max(1, Math.round(x + sw) - Math.round(x)), sh);
              x += sw;
            }
            ctx.fillStyle = "rgba(0,0,0,0.25)";
            ctx.fillRect(n.x0, n.y1 - sh - 1, w, 1);
          }
        }

        if (n === hovered) {
          ctx.globalAlpha = 0.25;
          ctx.fillStyle = "#ffffff";
          ctx.fillRect(n.x0, n.y0, w, h);
          ctx.globalAlpha = 1;
        }

        const value = n.value ?? 0;
        if (container) {
          if (w > 30) {
            ctx.font = FONT_BOLD;
            ctx.fillStyle = text;
            drawText(ctx, `${e?.name ?? ""}   ${formatBytes(value)}   ${percent(value, total)}`, n.x0 + 4, n.y0 + 2, w - 8);
          }
        } else if (labels && w > 40 && h > 16) {
          // Labels sit at the top left; pick the ink against what is drawn there.
          const ink = n.data.others ? text : labelColor(labelBg);
          ctx.fillStyle = ink;
          // A soft halo of the opposite ink keeps labels crisp over the shading and strip.
          if (!n.data.others) {
            ctx.shadowColor = ink === "#ffffff" ? "rgba(0,0,0,0.55)" : "rgba(255,255,255,0.45)";
            ctx.shadowBlur = 3;
          }
          ctx.font = e?.kind === "directory" ? FONT_BOLD : FONT;
          const name = e ? e.name : `${formatCount(n.data.others!.count)} smaller items`;
          drawText(ctx, name, n.x0 + 4, n.y0 + 3, w - 8);
          ctx.font = FONT;
          ctx.globalAlpha = 0.85;
          if (h > 32) drawText(ctx, `${formatBytes(value)}  ·  ${percent(value, total)}`, n.x0 + 4, n.y0 + 17, w - 8);
          if (h > 50 && e) drawText(ctx, typeLine(e, shares), n.x0 + 4, n.y0 + 31, w - 8);
          ctx.globalAlpha = 1;
          ctx.shadowColor = "transparent";
          ctx.shadowBlur = 0;
        }
        if (e && e.id === selectedId) {
          ctx.strokeStyle = text;
          ctx.lineWidth = 2;
          ctx.strokeRect(n.x0 + 1, n.y0 + 1, w - 2, h - 2);
        }
      }
    },
    [nodes, total, size.w, size.h, colorBy, labels, highlight, selectedId],
  );

  useEffect(() => {
    draw();
  }, [draw, theme]);

  const hitTest = (x: number, y: number): LNode | null => {
    for (let i = nodes.length - 1; i >= 0; i--) {
      const n = nodes[i];
      if (x >= n.x0 && x < n.x1 && y >= n.y0 && y < n.y1) return n;
    }
    return null;
  };
  const local = (ev: React.MouseEvent) => {
    const r = canvasRef.current!.getBoundingClientRect();
    return { x: ev.clientX - r.left, y: ev.clientY - r.top };
  };

  const onMove = (ev: React.MouseEvent) => {
    const { x, y } = local(ev);
    const n = hitTest(x, y);
    const tip = tipRef.current!;
    if (n !== hoverRef.current) {
      hoverRef.current = n;
      requestAnimationFrame(draw);
      if (n) fillTooltip(tip, n, pathOf(n), total);
    }
    if (!n) {
      tip.style.display = "none";
      return;
    }
    tip.style.display = "block";
    const left = ev.clientX + 16 + tip.offsetWidth > window.innerWidth ? ev.clientX - tip.offsetWidth - 8 : ev.clientX + 16;
    const top = ev.clientY + 20 + tip.offsetHeight > window.innerHeight ? ev.clientY - tip.offsetHeight - 8 : ev.clientY + 20;
    tip.style.left = `${Math.max(0, left)}px`;
    tip.style.top = `${Math.max(0, top)}px`;
  };
  const onLeave = () => {
    hoverRef.current = null;
    tipRef.current!.style.display = "none";
    requestAnimationFrame(draw);
  };
  const onClick = (ev: React.MouseEvent) => {
    const { x, y } = local(ev);
    const n = hitTest(x, y);
    if (!n) return;
    if (n.data.others) {
      if (n.depth > 1) props.onOpenFolder(n.data.others.parent, joinPath(basePath, n.data.others.parent.name));
      return;
    }
    const e = n.data.entry!;
    if (e.kind === "directory") props.onOpenFolder(e, pathOf(n));
    else props.onSelect(e, pathOf(n));
  };
  const onContext = (ev: React.MouseEvent) => {
    ev.preventDefault();
    const { x, y } = local(ev);
    const n = hitTest(x, y);
    if (!n || !n.data.entry) return;
    tipRef.current!.style.display = "none";
    props.onSelect(n.data.entry, pathOf(n));
    props.onContextMenu(n.data.entry, pathOf(n), ev);
  };

  return (
    <div ref={wrapRef} className="relative h-full w-full overflow-hidden" style={{ background: "var(--tm-gap)" }}>
      <canvas ref={canvasRef} onMouseMove={onMove} onMouseLeave={onLeave} onClick={onClick} onContextMenu={onContext} aria-label="Treemap of the current folder" role="img" />
      <div ref={tipRef} className="tooltip" style={{ display: "none" }} />
      {nodes.length === 0 && size.w > 0 && (
        <div className="absolute inset-0 flex items-center justify-center" style={{ color: "var(--text-2)" }}>
          {tree.entry.size > 0 ? "" : tree.entry.linkedBytes > 0 ? "Everything here is a hard link to a file counted in another folder." : "This folder holds no data."}
        </div>
      )}
    </div>
  );
});

function drawText(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, maxW: number) {
  if (maxW <= 4) return;
  if (ctx.measureText(text).width <= maxW) {
    ctx.fillText(text, x, y);
    return;
  }
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (ctx.measureText(text.slice(0, mid) + "…").width <= maxW) lo = mid;
    else hi = mid - 1;
  }
  if (lo > 0) ctx.fillText(text.slice(0, lo) + "…", x, y);
}

/** Third label line: what kind of thing the tile is. */
function typeLine(e: Entry, shares: Share[] | null) {
  if (e.kind === "file") return e.extension ? `${CATEGORY_LABELS[e.category]} (.${e.extension})` : CATEGORY_LABELS[e.category];
  const top = shares?.[0];
  if (!top) return "Empty folder";
  const share = Math.round((top.bytes / e.size) * 100);
  return share >= 99 ? `All ${CATEGORY_LABELS[top.category].toLowerCase()}` : `Mostly ${CATEGORY_LABELS[top.category].toLowerCase()} (${share}%)`;
}

/** Fill the tooltip with textContent only: names come from the disk and are untrusted. */
function fillTooltip(tip: HTMLDivElement, n: LNode, path: string, total: number) {
  tip.replaceChildren();
  const line = (text: string, strong = false, muted = false) => {
    const div = document.createElement("div");
    div.textContent = text;
    if (strong) div.style.fontWeight = "600";
    if (muted) div.style.color = "var(--text-2)";
    div.style.wordBreak = "break-all";
    tip.appendChild(div);
    return div;
  };
  const swatchRow = (category: Category, text: string) => {
    const div = line("");
    div.style.display = "flex";
    div.style.alignItems = "center";
    div.style.gap = "6px";
    const sw = document.createElement("span");
    sw.style.cssText = `width:10px;height:10px;flex:none;border-radius:2px;background:var(${CATEGORY_VARS[category]})`;
    const label = document.createElement("span");
    label.textContent = text;
    div.append(sw, label);
  };
  const size = n.value ?? 0;
  if (n.data.others) {
    const o = n.data.others;
    line(`${formatCount(o.count)} smaller items`, true);
    line(`${formatBytes(o.size)} (${percent(o.size, total)} of this view)`);
    line(`In ${o.parent.name}. Click to open the folder.`, false, true);
    return;
  }
  const e = n.data.entry!;
  line(e.name, true);
  line(path, false, true);
  line(`Size: ${formatBytes(e.size)} (${percent(size, total)} of this view)`);
  if (e.kind === "directory") {
    line(`Folder: ${formatCount(e.fileCount)} files, ${formatCount(e.dirCount)} folders`);
    const shares = n.data.shares ?? [];
    for (const sp of shares.slice(0, 5)) swatchRow(sp.category, `${CATEGORY_LABELS[sp.category]}: ${formatBytes(sp.bytes)} (${percent(sp.bytes, e.size)})`);
    if (shares.length > 5) line(`and ${shares.length - 5} more types`, false, true);
  } else if (e.kind === "file") {
    swatchRow(e.category, `${CATEGORY_LABELS[e.category]}${e.extension ? ` (.${e.extension})` : ""}`);
  }
  if (e.modifiedMs) line(`Modified: ${formatDate(e.modifiedMs)}`);
  if (e.safety) line(`${SAFETY_LABELS[e.safety.level]}: ${e.safety.reason}`, false, true);
}
