// Formatting helpers. Units follow the Options setting: Windows-style binary (1 KB = 1,024
// bytes, as File Explorer shows) or decimal (1 kB = 1,000 bytes, as drive makers use).

let decimal = false;

export function setDecimalUnits(on: boolean) {
  decimal = on;
}

export function formatBytes(bytes: number | null | undefined, digits = 1): string {
  if (bytes == null || !Number.isFinite(bytes)) return "";
  const base = decimal ? 1000 : 1024;
  const units = decimal ? ["bytes", "kB", "MB", "GB", "TB", "PB"] : ["bytes", "KB", "MB", "GB", "TB", "PB"];
  if (bytes < base) return `${bytes.toLocaleString()} ${bytes === 1 ? "byte" : "bytes"}`;
  let v = bytes;
  let i = 0;
  while (v >= base && i < units.length - 1) {
    v /= base;
    i++;
  }
  return `${v.toLocaleString(undefined, { maximumFractionDigits: v >= 100 ? 0 : digits, minimumFractionDigits: v >= 100 ? 0 : digits })} ${units[i]}`;
}

/** An entry's size, or "Hard link" for a file name whose size is counted at another name. */
export function formatSize(e: { kind: string; size: number; linkedBytes: number }): string {
  return e.kind === "file" && e.linkedBytes > 0 ? "Hard link" : formatBytes(e.size);
}

export function formatCount(n: number | null | undefined): string {
  return n == null ? "" : n.toLocaleString();
}

/** Short date and time, as File Explorer's "Date modified" column shows it. */
export function formatDate(ms: number | null | undefined): string {
  if (ms == null) return "";
  return new Date(ms).toLocaleString(undefined, { year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "2-digit" });
}

export function formatDay(ms: number | null | undefined): string {
  if (ms == null) return "";
  return new Date(ms).toLocaleDateString(undefined, { year: "numeric", month: "numeric", day: "numeric" });
}

export function formatAgo(ms: number | null | undefined): string {
  if (ms == null) return "never";
  const min = Math.round((Date.now() - ms) / 60_000);
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  const h = Math.round(min / 60);
  if (h < 24) return `${h} hr ago`;
  const d = Math.round(h / 24);
  if (d < 30) return d === 1 ? "1 day ago" : `${d} days ago`;
  return formatDay(ms);
}

export function formatDuration(ms: number): string {
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function percent(part: number, whole: number): string {
  if (!whole) return "";
  const p = (part / whole) * 100;
  if (p > 0 && p < 0.1) return "<0.1%";
  return `${p.toFixed(1)}%`;
}

export function joinPath(...parts: string[]): string {
  return parts.reduce((acc, p) => (acc === "" ? p : acc.endsWith("\\") ? acc + p : `${acc}\\${p}`), "");
}
