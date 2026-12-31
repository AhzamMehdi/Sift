// The main window's side of the tray (src-tauri/src/tray.rs): runs what the tray menu and
// the quick panel ask for, with the same code as the window's own menus and buttons.

import { listen } from "@tauri-apps/api/event";
import { TABS, notify, scanAllDrives, setState, setTab, startScan, stopScan, updateSettings, type TabId } from "../lib/store";
import type { CloseAction, TrayAction } from "../lib/types";
import { pickFolderAndScan } from "../tabs/scanMenu";

let listening = false;

export function listenToTray() {
  if (listening) return;
  listening = true;
  void listen<TrayAction>("tray-action", (e) => run(e.payload));
  // The close button, before the user has said what it should do.
  void listen("close-requested", () => setState({ dialog: "closeToTray", contextMenu: null }));
  // The installer asked Sift to close in the middle of a change (src-tauri/src/closing.rs).
  void listen<"installer" | "user">("close-refused", ({ payload }) =>
    payload === "user"
      ? notify("info", "Sift is still changing something, and stopping halfway can leave it unfinished. To close Sift anyway, choose Exit again.")
      : notify("info", "Sift's installer asked to close Sift, but Sift is still changing something. When it's done, choose Retry in the installer."),
  );
  // The tray menu's "Keep running here when closed".
  void listen<CloseAction>("tray-settings", (e) => updateSettings({ closeAction: e.payload }));
}

function run(a: TrayAction) {
  switch (a.kind) {
    case "tab":
      if (TABS.some((t) => t.id === a.tab)) setTab(a.tab as TabId);
      break;
    case "scan":
      setTab("analyzer");
      void startScan(a.root);
      break;
    case "scanAll":
      setTab("analyzer");
      void scanAllDrives();
      break;
    case "scanFolder":
      setTab("analyzer");
      void pickFolderAndScan();
      break;
    case "stopScan":
      void stopScan();
      break;
    case "open":
      break;
  }
}
