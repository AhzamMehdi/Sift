import { open } from "@tauri-apps/plugin-dialog";
import { errorMessage } from "../lib/api";
import { getState, notify, scanAllDrives, startScan } from "../lib/store";
import type { DriveInfo } from "../lib/types";
import { G } from "../win/Glyph";
import type { MenuItem } from "../win/Menu";

export function driveLabel(d: DriveInfo) {
  if (d.driveType === "phone") return d.label ?? "Phone";
  const name = d.label ?? (d.driveType === "fixed" ? "Local Disk" : d.driveType === "removable" ? "Removable Disk" : d.driveType === "network" ? "Network Drive" : "Drive");
  return `${name} (${d.letter}:)`;
}

export async function pickFolderAndScan() {
  try {
    const picked = await open({ directory: true, multiple: false, title: "Choose a folder to scan" });
    if (typeof picked === "string") await startScan(picked);
  } catch (e) {
    notify("error", errorMessage(e));
  }
}

/** Scan targets: every drive, a folder, or all local drives. */
export function scanTargets(): MenuItem[] {
  const drives = getState().drives ?? [];
  const busy = getState().runningScanId != null;
  return [
    ...drives.map<MenuItem>((d) => ({
      label: driveLabel(d),
      glyph: d.driveType === "phone" ? G.phone : d.driveType === "removable" ? G.usb : d.driveType === "network" ? G.network : G.drive,
      disabled: !d.available || busy,
      title: d.available ? "A scan is already running" : (d.error ?? "Not available"),
      onClick: () => void startScan(d.root),
    })),
    { separator: true },
    { label: "Scan a &folder…", shortcut: "Ctrl+O", disabled: busy, onClick: () => void pickFolderAndScan() },
    { label: "Scan &all local drives", disabled: busy, onClick: () => void scanAllDrives() },
  ];
}
