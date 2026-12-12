/*
  WinBS website: the example scan in the hero, and the download button.

  The treemap is drawn the way the app draws it (src/win/Treemap.tsx): two levels,
  squarified at ratio 1.2, 1px gaps, 15px folder headers, cushion shading, a type-mix
  strip along the bottom of folder tiles, and the legend highlight. The scan below is an
  invented example of a user folder; file types follow src-tauri/src/categories.rs and
  safety ratings follow src-tauri/src/safety.rs.
*/

const GB = 1024 ** 3;

const TYPES = {
  video: "Video",
  audio: "Audio",
  image: "Pictures",
  document: "Documents",
  archive: "Archives and disk images",
  executable: "Programs and libraries",
  code: "Code and settings",
  data: "Data and logs",
  system: "System files",
  other: "Other",
};

const SAFETY = { safe: "Generally safe", review: "Review first", protected: "Protected" };

// ---------------------------------------------------------------------------- example scan

/** A folder inside a top-level folder, drawn as one tile. `mix` is GB by type. */
const dir = (name, mix, files, folders, modified, safety, reason) => ({ name, kind: "dir", mix, files, folders, modified, safety, reason });
/** A file. */
const file = (name, gb, type, modified, safety, reason) => ({ name, kind: "file", gb, type, modified, safety, reason });
/** The "N smaller items" remainder of a folder. */
const more = (count, mix) => ({ kind: "more", count, mix });
/** A top-level folder, drawn with a header and its contents inside. */
const group = (name, files, folders, modified, safety, reason, children) => ({ name, kind: "dir", files, folders, modified, safety, reason, children });

// Ratings and reasons as src-tauri/src/safety.rs gives them.
const PERSONAL = ["review", "Your personal files. WinBS never treats them as junk."];
const DOWNLOADS = ["review", "Your downloads. Often holds installers you no longer need, but check each item first."];
const APP_DATA = ["review", "App data: settings, caches and saved state. Some of it can be rebuilt, some cannot."];
const UNKNOWN = ["review", "Not classified. Check what it is before removing it."];
const HIVE = ["protected", "User registry hive. Windows loads it when you sign in."];

const SCAN = group("Alex", 0, 0, "2026-12-05T09:14", ...PERSONAL, [
  group("Videos", 1510, 14, "2026-11-30T21:12", ...PERSONAL, [
    file("Wedding 2025 (4K).mp4", 14.2, "video", "2025-09-14T22:40", ...PERSONAL),
    file("Japan trip.mp4", 8.6, "video", "2026-05-02T19:03", ...PERSONAL),
    dir("Screen recordings", { video: 6.1, image: 0.2 }, 38, 1, "2026-11-30T21:12", ...PERSONAL),
    file("Graduation.mov", 4.9, "video", "2024-06-21T16:15", ...PERSONAL),
    dir("Phone backup", { video: 3.2, image: 1.4 }, 1420, 12, "2026-01-08T10:33", ...PERSONAL),
    more(48, { video: 2.8, image: 0.3 }),
  ]),
  group("Pictures", 18635, 96, "2026-12-04T18:20", ...PERSONAL, [
    dir("Camera Roll", { image: 9.8, video: 2.6 }, 6120, 4, "2026-12-04T18:20", ...PERSONAL),
    dir("2025", { image: 5.1, video: 0.6 }, 4388, 22, "2025-12-31T23:10", ...PERSONAL),
    dir("2024", { image: 3.9, video: 0.4 }, 3902, 19, "2024-12-29T14:52", ...PERSONAL),
    dir("RAW exports", { image: 2.7 }, 312, 3, "2026-08-11T20:05", ...PERSONAL),
    dir("Screenshots", { image: 0.9 }, 3601, 0, "2026-12-05T08:47", ...PERSONAL),
    more(312, { image: 0.6 }),
  ]),
  group("AppData", 236114, 41870, "2026-12-05T09:14", ...APP_DATA, [
    dir("Local", { data: 9.4, executable: 5.1, system: 1.4, other: 1.3, code: 1.2, image: 0.8 }, 198530, 35220, "2026-12-05T09:14", ...APP_DATA),
    dir("Roaming", { data: 2.2, executable: 1.6, code: 0.7, other: 0.4 }, 35870, 6402, "2026-12-05T09:02", ...APP_DATA),
    dir("LocalLow", { data: 0.9, other: 0.2 }, 1714, 246, "2026-11-28T21:40", ...APP_DATA),
  ]),
  group("Downloads", 262, 9, "2026-12-03T14:09", ...DOWNLOADS, [
    file("Win11_24H2_x64.iso", 5.4, "archive", "2026-02-17T09:21", ...DOWNLOADS),
    file("dev-vm.vhdx", 3.8, "archive", "2026-07-19T11:48", ...DOWNLOADS),
    dir("Installers", { executable: 2.4, archive: 1.1 }, 46, 3, "2026-11-20T15:02", ...DOWNLOADS),
    file("Photos backup.zip", 2.6, "archive", "2025-11-02T13:30", ...DOWNLOADS),
    file("GameSetup.exe", 1.9, "executable", "2026-10-11T18:57", ...DOWNLOADS),
    file("Lecture 12.mp4", 1.2, "video", "2026-03-28T08:15", ...DOWNLOADS),
    more(206, { document: 0.6, archive: 0.5, image: 0.4, executable: 0.3 }),
  ]),
  group("Documents", 2905, 205, "2026-12-02T11:31", ...PERSONAL, [
    dir("Virtual Machines", { archive: 4.2 }, 6, 2, "2026-09-30T17:44", ...PERSONAL),
    dir("Work", { document: 3.1, image: 0.6, archive: 0.4 }, 1640, 118, "2026-12-02T11:31", ...PERSONAL),
    file("Mail archive.pst", 2.4, "document", "2026-12-01T19:20", ...PERSONAL),
    dir("School", { document: 1.2, image: 0.3 }, 960, 74, "2025-06-12T10:08", ...PERSONAL),
    dir("Taxes", { document: 0.9 }, 212, 9, "2026-04-14T21:55", ...PERSONAL),
    more(88, { document: 0.5 }),
  ]),
  group("Music", 2140, 158, "2026-10-22T20:11", ...PERSONAL, [
    dir("Albums", { audio: 4.6, image: 0.1 }, 1630, 142, "2026-10-22T20:11", ...PERSONAL),
    dir("Podcasts", { audio: 1.1 }, 210, 14, "2026-09-05T07:30", ...PERSONAL),
    dir("Recordings", { audio: 0.7 }, 260, 2, "2026-05-18T12:42", ...PERSONAL),
    more(40, { audio: 0.3 }),
  ]),
  group("source", 152352, 21370, "2026-12-05T01:38", ...UNKNOWN, [
    dir("game-engine", { code: 1.8, executable: 0.9, data: 0.4 }, 88120, 11040, "2026-12-04T23:51", ...UNKNOWN),
    dir("ml-notebooks", { data: 1.1, code: 0.4 }, 2290, 310, "2026-10-30T16:26", ...UNKNOWN),
    dir("website", { code: 0.9, data: 0.3 }, 61930, 10020, "2026-12-05T01:38", ...UNKNOWN),
    more(12, { code: 0.3 }),
  ]),
  group("OneDrive", 1457, 63, "2026-12-04T22:03", ...PERSONAL, [
    dir("Shared", { document: 1.1, image: 0.9 }, 1420, 61, "2026-12-04T22:03", ...PERSONAL),
    dir("Backups", { archive: 1.3 }, 14, 2, "2026-08-01T09:00", ...PERSONAL),
    more(23, { document: 0.2, image: 0.1 }),
  ]),
  file("NTUSER.DAT", 0.03, "data", "2026-12-05T09:14", ...HIVE),
]);
SCAN.path = "C:\\Users\\Alex";

/** Sizes, type shares and paths, bottom up. */
function prepare(node, parentPath) {
  if (parentPath != null) node.path = `${parentPath}\\${node.name}`;
  const bytes = {};
  const add = (type, b) => (bytes[type] = (bytes[type] ?? 0) + b);
  if (node.children) {
    for (const c of node.children) {
      prepare(c, node.path);
      for (const s of c.shares) add(s.type, s.bytes);
    }
  } else if (node.kind === "file") {
    add(node.type, node.gb * GB);
  } else {
    for (const [t, gb] of Object.entries(node.mix)) add(t, gb * GB);
  }
  node.shares = Object.entries(bytes)
    .map(([type, b]) => ({ type, bytes: b }))
    .sort((a, b) => b.bytes - a.bytes);
  node.size = node.shares.reduce((s, x) => s + x.bytes, 0);
  if (node.children) node.children.sort((a, b) => (a.kind === "more") - (b.kind === "more") || b.size - a.size);
  return node;
}
prepare(SCAN, null);
SCAN.files = SCAN.children.reduce((s, c) => s + (c.kind === "file" ? 1 : c.files), 0);
SCAN.folders = SCAN.children.reduce((s, c) => s + (c.kind === "dir" ? 1 + c.folders : 0), 0);

// ---------------------------------------------------------------------------- formatting

function formatBytes(bytes) {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  if (bytes < 1024) return `${bytes.toLocaleString()} bytes`;
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  const d = v >= 100 ? 0 : 1;
  return `${v.toLocaleString(undefined, { maximumFractionDigits: d, minimumFractionDigits: d })} ${units[i]}`;
}
const formatCount = (n) => n.toLocaleString();
const percent = (part, whole) => `${((part / whole) * 100).toFixed(1)}%`;
const formatDate = (iso) => new Date(iso).toLocaleString(undefined, { dateStyle: "short", timeStyle: "short" });

function typeLine(n) {
  if (n.kind === "file") return `${TYPES[n.type]} (.${n.name.split(".").pop()})`;
  const t = n.shares[0];
  const share = Math.round((t.bytes / n.size) * 100);
  return share >= 99 ? `All ${TYPES[t.type].toLowerCase()}` : `Mostly ${TYPES[t.type].toLowerCase()} (${share}%)`;
}

// ---------------------------------------------------------------------------- layout (d3-hierarchy's squarify, ratio 1.2)

const RATIO = 1.2;
const HEADER = 15;

function squarify(parent, x0, y0, x1, y1) {
  const nodes = parent.children;
  const n = nodes.length;
  let value = parent.size;
  let i0 = 0;
  let i1 = 0;
  while (i0 < n) {
    const dx = x1 - x0;
    const dy = y1 - y0;
    let sum;
    do sum = nodes[i1++].size;
    while (!sum && i1 < n);
    let min = sum;
    let max = sum;
    const alpha = Math.max(dy / dx, dx / dy) / (value * RATIO);
    let beta = sum * sum * alpha;
    let best = Math.max(max / beta, beta / min);
    for (; i1 < n; ++i1) {
      const v = nodes[i1].size;
      sum += v;
      if (v < min) min = v;
      if (v > max) max = v;
      beta = sum * sum * alpha;
      const r = Math.max(max / beta, beta / min);
      if (r > best) {
        sum -= v;
        break;
      }
      best = r;
    }
    const row = nodes.slice(i0, i1);
    if (dx < dy) {
      const y = value ? y0 + (dy * sum) / value : y1;
      let x = x0;
      const k = sum ? (x1 - x0) / sum : 0;
      for (const c of row) Object.assign(c, { x0: x, y0, x1: (x += c.size * k), y1: y });
      y0 = y;
    } else {
      const x = value ? x0 + (dx * sum) / value : x1;
      let y = y0;
      const k = sum ? (y1 - y0) / sum : 0;
      for (const c of row) Object.assign(c, { x0, y0: y, x1: x, y1: (y += c.size * k) });
      x0 = x;
    }
    value -= sum;
    i0 = i1;
  }
}

/** Positions every node (as d3's treemap does) and returns them in drawing order. */
function layout(root, w, h) {
  const out = [];
  const visit = (node, depth, p) => {
    let x0 = node.x0 + p;
    let y0 = node.y0 + p;
    let x1 = node.x1 - p;
    let y1 = node.y1 - p;
    if (x1 < x0) x0 = x1 = (x0 + x1) / 2;
    if (y1 < y0) y0 = y1 = (y0 + y1) / 2;
    Object.assign(node, { x0, y0, x1, y1, depth });
    if (depth > 0) out.push(node);
    if (node.children && depth < 2) {
      const q = 0.5; // paddingInner(1) / 2
      const outer = depth === 0 ? 0 : 1;
      const topPad = depth === 1 ? HEADER : outer;
      x0 += outer - q;
      y0 += topPad - q;
      x1 -= outer - q;
      y1 -= outer - q;
      if (x1 < x0) x0 = x1 = (x0 + x1) / 2;
      if (y1 < y0) y0 = y1 = (y0 + y1) / 2;
      squarify(node, x0, y0, x1, y1);
      for (const c of node.children) {
        c.parent = node;
        visit(c, depth + 1, q);
      }
    }
  };
  Object.assign(root, { x0: 0, y0: 0, x1: w, y1: h });
  visit(root, 0, 0);
  for (const n of out) {
    n.x0 = Math.round(n.x0);
    n.y0 = Math.round(n.y0);
    n.x1 = Math.round(n.x1);
    n.y1 = Math.round(n.y1);
  }
  return out.filter((n) => n.x1 - n.x0 >= 1 && n.y1 - n.y0 >= 1);
}

// ---------------------------------------------------------------------------- colour helpers (as in the app)

function rgb(hex) {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return null;
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}
function mix(a, b, t) {
  const x = rgb(a);
  const y = rgb(b);
  if (!x || !y) return b;
  return `#${x.map((v, i) => Math.round(v * t + y[i] * (1 - t)).toString(16).padStart(2, "0")).join("")}`;
}
function luminance(hex) {
  const c = rgb(hex);
  if (!c) return 1;
  const lin = (v) => {
    const s = v / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
}
function labelColor(hex) {
  const L = luminance(mix("#ffffff", hex, 0.06));
  const onDark = 1.05 / (L + 0.05);
  const onLight = (L + 0.05) / (luminance("#111111") + 0.05);
  return onLight > onDark ? "#111111" : "#ffffff";
}
function shade(ctx, x, y, w, h) {
  if (w < 4 || h < 4) return;
  const g = ctx.createLinearGradient(x, y, x + w, y + h);
  g.addColorStop(0, "rgba(255,255,255,0.14)");
  g.addColorStop(0.45, "rgba(255,255,255,0)");
  g.addColorStop(1, "rgba(0,0,0,0.22)");
  ctx.fillStyle = g;
  ctx.fillRect(x, y, w, h);
}
function hatch(ctx, x, y, w, h, color) {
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
function drawText(ctx, text, x, y, maxW) {
  if (maxW <= 4) return;
  if (ctx.measureText(text).width <= maxW) return ctx.fillText(text, x, y);
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (ctx.measureText(text.slice(0, mid) + "…").width <= maxW) lo = mid;
    else hi = mid - 1;
  }
  if (lo > 0) ctx.fillText(text.slice(0, lo) + "…", x, y);
}

// ---------------------------------------------------------------------------- the example window

const FONT = "11px 'Segoe UI Variable Small','Segoe UI',system-ui,sans-serif";
const FONT_BOLD = "600 11px 'Segoe UI Variable Small','Segoe UI',system-ui,sans-serif";

function exampleWindow() {
  const wrap = document.getElementById("treemap");
  if (!wrap) return;
  const canvas = wrap.querySelector("canvas");
  const tip = document.getElementById("tm-tip");
  const rowsEl = document.getElementById("tree-rows");
  const legendEl = document.getElementById("legend");
  const statusMain = document.getElementById("status-main");
  const statusScan = document.getElementById("status-scan");
  const statusSize = document.getElementById("status-size");
  const reduceMotion = matchMedia("(prefers-reduced-motion: reduce)").matches;

  let nodes = [];
  let size = { w: 0, h: 0 };
  let hovered = null;
  let selected = null;
  let highlight = null;
  let shown = Infinity; // how many nodes the opening scan has reached

  // Tree list: the scanned folder, expanded, with its items largest first. The root is
  // named by its full path, as in the app.
  const CHEV_DOWN = '<svg viewBox="0 0 8 8" width="8" height="8"><path d="M1 2.5l3 3 3-3" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  const CHEV_RIGHT = '<svg viewBox="0 0 8 8" width="8" height="8"><path d="M2.5 1l3 3-3 3" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  const rows = new Map();
  for (const c of [SCAN, ...SCAN.children]) {
    const root = c === SCAN;
    const tr = document.createElement("tr");
    if (!root) tr.className = "child";
    const isDir = c.kind === "dir";
    const name = document.createElement("td");
    name.innerHTML = `<span class="chev">${root ? CHEV_DOWN : isDir ? CHEV_RIGHT : ""}</span><span class="${isDir ? "ico-folder" : "ico-file"}"></span>`;
    name.append(document.createTextNode(root ? SCAN.path : c.name));
    const sizeTd = document.createElement("td");
    sizeTd.textContent = formatBytes(c.size);
    const pct = document.createElement("td");
    pct.innerHTML = `<span class="bar"><span style="width:${((c.size / SCAN.size) * 100).toFixed(2)}%"></span></span>`;
    pct.append(document.createTextNode(percent(c.size, SCAN.size)));
    const files = document.createElement("td");
    files.textContent = isDir ? formatCount(c.files) : "";
    const mod = document.createElement("td");
    mod.textContent = formatDate(c.modified);
    tr.append(name, sizeTd, pct, files, mod);
    tr.addEventListener("click", () => select(c));
    rowsEl.append(tr);
    rows.set(c, tr);
  }

  // Legend: one chip per type in this folder, with its size and share; a click isolates
  // that type, as in the app.
  const chips = new Map();
  const note = document.createElement("span");
  note.className = "legend-note";
  const NOTE = "Folders take the colour of their largest type. Click a type to highlight it.";
  note.textContent = NOTE;
  for (const { type, bytes } of SCAN.shares) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "chip";
    b.setAttribute("aria-pressed", "false");
    b.innerHTML = `<span class="swatch" style="background:var(--cat-${type})"></span>`;
    const num = document.createElement("span");
    num.className = "num";
    num.textContent = `${formatBytes(bytes)} · ${percent(bytes, SCAN.size)}`;
    b.append(document.createTextNode(TYPES[type]), num);
    b.addEventListener("click", () => {
      highlight = highlight === type ? null : type;
      for (const [t, el] of chips) {
        el.setAttribute("aria-pressed", String(t === highlight));
        el.classList.toggle("dim", highlight != null && t !== highlight);
      }
      note.textContent = highlight ? `Showing ${TYPES[highlight].toLowerCase()}; folders fill by their share. Click again to clear.` : NOTE;
      draw();
    });
    legendEl.append(b);
    chips.set(type, b);
  }
  legendEl.append(note);

  function select(n) {
    selected = n;
    const row = rows.has(n) ? n : n?.parent;
    for (const [c, tr] of rows) tr.classList.toggle("selected", c === row);
    draw();
  }

  function draw() {
    const { w, h } = size;
    if (w < 10 || h < 10) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    const ctx = canvas.getContext("2d");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const cs = getComputedStyle(wrap);
    const v = (name) => cs.getPropertyValue(name).trim();
    const cat = Object.fromEntries(Object.keys(TYPES).map((t) => [t, v(`--cat-${t}`)]));
    const header = v("--tm-header");
    const muted = v("--tm-folder");
    const text = v("--text");
    const text2 = v("--text-2");
    ctx.fillStyle = v("--tm-gap");
    ctx.fillRect(0, 0, w, h);
    ctx.textBaseline = "top";

    for (let i = 0; i < nodes.length && i < shown; i++) {
      const n = nodes[i];
      const nw = n.x1 - n.x0;
      const nh = n.y1 - n.y0;
      const container = n.depth === 1 && !!n.children;
      const topShare = n.shares[0];

      let fill;
      if (container) fill = !highlight ? mix(cat[topShare.type], header, 0.28) : header;
      else if (n.kind === "more") fill = muted;
      else if (highlight) fill = n.kind === "file" && n.type === highlight ? cat[highlight] : muted;
      else if (n.kind === "file") fill = cat[n.type];
      else fill = cat[topShare.type];
      ctx.fillStyle = fill;
      ctx.fillRect(n.x0, n.y0, nw, nh);
      let labelBg = fill;

      if (!container) {
        if (n.kind === "more") hatch(ctx, n.x0, n.y0, nw, nh, text2);
        if (highlight && n.kind === "dir") {
          const part = n.shares.find((s) => s.type === highlight)?.bytes ?? 0;
          const fh = Math.round((nh * part) / n.size);
          if (fh > 0) {
            ctx.fillStyle = cat[highlight];
            ctx.fillRect(n.x0, n.y1 - fh, nw, fh);
            if (fh > nh - 16) labelBg = cat[highlight];
          }
        }
        if (n.kind !== "more") shade(ctx, n.x0, n.y0, nw, nh);
        if (!highlight && n.kind === "dir" && n.shares.length > 1 && nw >= 24 && nh >= 28) {
          const sh = Math.min(6, Math.max(3, Math.round(nh * 0.08)));
          let x = n.x0;
          for (const s of n.shares) {
            const sw = (nw * s.bytes) / n.size;
            ctx.fillStyle = cat[s.type];
            ctx.fillRect(Math.round(x), n.y1 - sh, Math.max(1, Math.round(x + sw) - Math.round(x)), sh);
            x += sw;
          }
          ctx.fillStyle = "rgba(0,0,0,0.25)";
          ctx.fillRect(n.x0, n.y1 - sh - 1, nw, 1);
        }
      }

      if (n === hovered) {
        ctx.globalAlpha = 0.25;
        ctx.fillStyle = "#ffffff";
        ctx.fillRect(n.x0, n.y0, nw, nh);
        ctx.globalAlpha = 1;
      }

      if (container) {
        if (nw > 30) {
          ctx.font = FONT_BOLD;
          ctx.fillStyle = text;
          drawText(ctx, `${n.name}   ${formatBytes(n.size)}   ${percent(n.size, SCAN.size)}`, n.x0 + 4, n.y0 + 2, nw - 8);
        }
      } else if (nw > 40 && nh > 16) {
        const ink = n.kind === "more" ? text : labelColor(labelBg);
        ctx.fillStyle = ink;
        if (n.kind !== "more") {
          ctx.shadowColor = ink === "#ffffff" ? "rgba(0,0,0,0.55)" : "rgba(255,255,255,0.45)";
          ctx.shadowBlur = 3;
        }
        ctx.font = n.kind === "dir" ? FONT_BOLD : FONT;
        drawText(ctx, n.kind === "more" ? `${formatCount(n.count)} smaller items` : n.name, n.x0 + 4, n.y0 + 3, nw - 8);
        ctx.font = FONT;
        ctx.globalAlpha = 0.85;
        if (nh > 32) drawText(ctx, `${formatBytes(n.size)}  ·  ${percent(n.size, SCAN.size)}`, n.x0 + 4, n.y0 + 17, nw - 8);
        if (nh > 50 && n.kind !== "more") drawText(ctx, typeLine(n), n.x0 + 4, n.y0 + 31, nw - 8);
        ctx.globalAlpha = 1;
        ctx.shadowColor = "transparent";
        ctx.shadowBlur = 0;
      }
      if (n === selected) {
        ctx.strokeStyle = text;
        ctx.lineWidth = 2;
        ctx.strokeRect(n.x0 + 1, n.y0 + 1, nw - 2, nh - 2);
      }
    }
  }

  // Tooltip, filled with textContent only, as in the app.
  function fillTip(n) {
    tip.replaceChildren();
    const line = (t, cls) => {
      const d = document.createElement("div");
      d.textContent = t;
      if (cls) d.className = cls;
      tip.append(d);
      return d;
    };
    const swatchRow = (type, t) => {
      const d = line("", "sw-row");
      const s = document.createElement("span");
      s.className = "swatch";
      s.style.background = `var(--cat-${type})`;
      const l = document.createElement("span");
      l.textContent = t;
      d.append(s, l);
    };
    if (n.kind === "more") {
      line(`${formatCount(n.count)} smaller items`, "strong");
      line(`${formatBytes(n.size)} (${percent(n.size, SCAN.size)} of this view)`);
      line(`In ${n.parent.name}.`, "muted");
      return;
    }
    line(n.name, "strong");
    line(n.path, "muted");
    line(`Size: ${formatBytes(n.size)} (${percent(n.size, SCAN.size)} of this view)`);
    if (n.kind === "dir") {
      line(`Folder: ${formatCount(n.files)} files, ${formatCount(n.folders)} folders`);
      for (const s of n.shares.slice(0, 5)) swatchRow(s.type, `${TYPES[s.type]}: ${formatBytes(s.bytes)} (${percent(s.bytes, n.size)})`);
      if (n.shares.length > 5) line(`and ${n.shares.length - 5} more types`, "muted");
    } else {
      swatchRow(n.type, typeLine(n));
    }
    line(`Modified: ${formatDate(n.modified)}`);
    line(`${SAFETY[n.safety]}: ${n.reason}`, `muted safety-${n.safety}`);
  }

  function placeTip(x, y) {
    const left = x + 16 + tip.offsetWidth > window.innerWidth ? x - tip.offsetWidth - 8 : x + 16;
    const topPos = y + 20 + tip.offsetHeight > window.innerHeight ? y - tip.offsetHeight - 8 : y + 20;
    tip.style.left = `${Math.max(4, left)}px`;
    tip.style.top = `${Math.max(4, topPos)}px`;
  }

  function hitTest(ev) {
    const r = canvas.getBoundingClientRect();
    const x = ev.clientX - r.left;
    const y = ev.clientY - r.top;
    for (let i = nodes.length - 1; i >= 0; i--) {
      const n = nodes[i];
      if (x >= n.x0 && x < n.x1 && y >= n.y0 && y < n.y1) return n;
    }
    return null;
  }

  function hover(ev) {
    const n = hitTest(ev);
    if (n !== hovered) {
      hovered = n;
      draw();
      if (n) fillTip(n);
    }
    tip.hidden = !n;
    if (n) placeTip(ev.clientX, ev.clientY);
  }

  let lastPointer = "mouse";
  canvas.addEventListener("pointerdown", (ev) => (lastPointer = ev.pointerType));
  canvas.addEventListener("pointermove", (ev) => ev.pointerType === "mouse" && hover(ev));
  canvas.addEventListener("pointerleave", () => {
    hovered = null;
    tip.hidden = true;
    draw();
  });
  canvas.addEventListener("click", (ev) => {
    const n = hitTest(ev);
    if (n && n.kind !== "more") select(n);
    if (lastPointer !== "mouse") hover(ev); // touch and pen: show the details on tap
  });
  document.addEventListener("pointerdown", (ev) => {
    if (ev.target !== canvas) {
      tip.hidden = true;
      if (hovered) {
        hovered = null;
        draw();
      }
    }
  });

  new ResizeObserver(([e]) => {
    size = { w: Math.floor(e.contentRect.width), h: Math.floor(e.contentRect.height) };
    canvas.style.width = `${size.w}px`;
    canvas.style.height = `${size.h}px`;
    nodes = layout(SCAN, size.w, size.h);
    draw();
  }).observe(wrap);

  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", draw);

  // The status bar, and the one animation on the page: the scan that fills the map.
  const finish = () => {
    statusScan.textContent = `${formatCount(SCAN.files)} files, ${formatCount(SCAN.folders)} folders`;
    statusSize.textContent = `${formatBytes(SCAN.size)} scanned on ${new Date().toLocaleString(undefined, { dateStyle: "short", timeStyle: "short" })}`;
  };
  if (reduceMotion) {
    finish();
    return;
  }
  shown = 0;
  const start = performance.now();
  const DURATION = 1600;
  statusMain.classList.add("scanning");
  const tick = (now) => {
    const t = Math.min(1, (now - start) / DURATION);
    const eased = 1 - (1 - t) ** 2;
    shown = Math.ceil(eased * nodes.length);
    const reached = nodes.slice(0, shown).filter((n) => !n.children);
    const bytes = reached.reduce((s, n) => s + n.size, 0);
    const files = reached.reduce((s, n) => s + (n.kind === "file" ? 1 : n.kind === "more" ? n.count : n.files), 0);
    statusMain.lastChild.textContent = `Scanning ${formatCount(files)} files, ${formatBytes(bytes)}`;
    draw();
    if (t < 1) return requestAnimationFrame(tick);
    shown = Infinity;
    statusMain.classList.remove("scanning");
    statusMain.lastChild.textContent = "Ready";
    finish();
    draw();
  };
  // Wait a beat so the page has painted before the scan starts.
  setTimeout(() => requestAnimationFrame(tick), 350);
}

// ---------------------------------------------------------------------------- download button

/**
  Points every [data-download] link at the newest published installer, and fills
  [data-release] with its version and size. Without a release (or without network
  access to the GitHub API), the links stay on the releases page.
*/
async function latestRelease() {
  const repo = document.documentElement.dataset.repo;
  if (!repo) return;
  try {
    const res = await fetch(`https://api.github.com/repos/${repo}/releases?per_page=10`, { headers: { Accept: "application/vnd.github+json" } });
    if (!res.ok) return;
    const list = await res.json();
    for (const rel of list) {
      if (rel.draft) continue;
      const asset = rel.assets.find((a) => /x64-setup\.exe$/i.test(a.name));
      if (!asset) continue;
      const version = rel.tag_name.replace(/^v/, "");
      for (const a of document.querySelectorAll("[data-download]")) a.href = asset.browser_download_url;
      for (const el of document.querySelectorAll("[data-release]"))
        el.textContent = `Version ${version}${rel.prerelease ? " (pre-release)" : ""}, ${formatBytes(asset.size)}. For Windows 10 and 11, 64-bit.`;
      for (const el of document.querySelectorAll("[data-version]")) el.textContent = `WinBS ${version}`;
      return;
    }
  } catch {
    // Offline or rate-limited: the links already point at the releases page.
  }
}

exampleWindow();
latestRelease();
