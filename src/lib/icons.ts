// Native Windows shell icons and type names, fetched in batches and cached.

import { useEffect, useReducer } from "react";
import { api } from "./api";
import type { Entry, IconRequest, InstalledApp } from "./types";

type Waiters = Map<string, Set<() => void>>;

function makeBatcher<Req>(fetchBatch: (reqs: Req[]) => Promise<(string | null)[]>) {
  const cache = new Map<string, string | null>();
  const pending = new Map<string, Req>();
  const waiters: Waiters = new Map();
  let scheduled = false;

  const flush = () => {
    scheduled = false;
    const batch = [...pending.entries()].slice(0, 256);
    batch.forEach(([k]) => pending.delete(k));
    if (batch.length === 0) return;
    const settle = (values: (string | null)[]) =>
      batch.forEach(([k], i) => {
        cache.set(k, values[i] ?? null);
        waiters.get(k)?.forEach((f) => f());
        waiters.delete(k);
      });
    fetchBatch(batch.map((b) => b[1]))
      .then(settle)
      .catch(() => settle([]));
    if (pending.size) schedule();
  };
  const schedule = () => {
    if (!scheduled) {
      scheduled = true;
      requestAnimationFrame(flush);
    }
  };

  return function use(key: string | null, req: Req | null): string | null {
    const [, force] = useReducer((x: number) => x + 1, 0);
    useEffect(() => {
      if (!key || !req || cache.has(key)) return;
      let set = waiters.get(key);
      if (!set) waiters.set(key, (set = new Set()));
      set.add(force);
      if (!pending.has(key)) pending.set(key, req);
      schedule();
      return () => {
        waiters.get(key)?.delete(force);
      };
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [key]);
    return key ? (cache.get(key) ?? null) : null;
  };
}

const useIconBatch = makeBatcher<IconRequest>((reqs) => api.icons(reqs));
const useTypeBatch = makeBatcher<string>((exts) =>
  api.typeNames(exts).then((names) => exts.map((e) => names.find((n) => n.extension === e.toLowerCase())?.name ?? null)),
);

export function useShellIcon(req: IconRequest | null): string | null {
  const key = req ? `${req.kind}|${req.value ?? ""}|${req.large ? 1 : 0}` : null;
  return useIconBatch(key, req);
}

/** Windows' name for a file type, e.g. "PDF Document". */
export function useTypeName(extension: string | null | undefined): string | null {
  const ext = extension ?? "";
  return useTypeBatch(`t|${ext}`, ext);
}

/** An installed app's own icon. */
export function appIcon(a: Pick<InstalledApp, "packageFullName" | "displayIcon" | "foundIcon">, large = false): IconRequest | null {
  if (a.packageFullName) return { kind: "package", value: a.packageFullName, large };
  const file = a.displayIcon ?? a.foundIcon;
  return file ? { kind: "location", value: file, large } : null;
}

export function iconForEntry(e: Pick<Entry, "kind" | "extension" | "parentId" | "name">, large = false): IconRequest {
  if (e.parentId == null && /^[A-Za-z]:\\$/.test(e.name)) return { kind: "drive", value: e.name, large };
  if (e.kind === "directory" || e.kind === "link") return { kind: "folder", large };
  return { kind: "extension", value: e.extension ?? "", large };
}
