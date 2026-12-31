// Sift main window: menu bar, the current tab's toolbar, tabs with sub tabs below them,
// the tab page and a status bar.

import { memo, useEffect, useMemo, useState, type ComponentType } from "react";
import { api, errorMessage } from "./lib/api";
import { formatBytes, formatCount } from "./lib/format";
import {
  GROUPS,
  checkForUpdates,
  installUpdate,
  copyText,
  initApp,
  getState,
  groupOf,
  loadApps,
  loadStartup,
  measureJunk,
  notify,
  openGroup,
  requestRemoval,
  scanAllDrives,
  setState,
  signOut,
  setTab,
  startScan,
  stopScan,
  subTabs,
  updateSettings,
  useApp,
  type TabId,
} from "./lib/store";
import { useFit } from "./win/useFit";
import { SUBTAB_GLYPHS, TAB_GLYPHS } from "./win/glyphMaps";
import { checkOnStart } from "./lib/setup";
import { DialogHost } from "./dialogs";
import { AnalyzerTab } from "./tabs/AnalyzerTab";
import { AppsTab } from "./tabs/AppsTab";
import { DrivesTab } from "./tabs/DrivesTab";
import { JunkTab } from "./tabs/JunkTab";
import { DuplicatesTab, EmptyFoldersTab, InsightsTab, LargeFilesTab } from "./tabs/ScanTools";
import { SlotContext, properties, reveal } from "./tabs/shared";
import { SetupTab } from "./tabs/SetupTab";
import { StartupTab } from "./tabs/StartupTab";
import { SystemTab } from "./tabs/SystemTab";
import { TweaksTab } from "./tabs/TweaksTab";
import { pickFolderAndScan, scanTargets } from "./tabs/scanMenu";
import { listenToTray } from "./tray/bridge";
import { InfoBar, ProgressBar } from "./win/Controls";
import { Face } from "./win/Face";
import { G, Glyph } from "./win/Glyph";
import { ContextMenuHost, MenuBar, type MenuItem, type TopMenu } from "./win/Menu";

const PAGES: Record<TabId, ComponentType> = {
  drives: DrivesTab,
  analyzer: AnalyzerTab,
  junk: JunkTab,
  apps: AppsTab,
  startup: StartupTab,
  tweaks: TweaksTab,
  system: SystemTab,
  setup: SetupTab,
  large: LargeFilesTab,
  duplicates: DuplicatesTab,
  empty: EmptyFoldersTab,
  insights: InsightsTab,
};

/** The active tab, isolated from shell re-renders (menus, status, notices). */
const PageHost = memo(function PageHost({ tab }: { tab: TabId }) {
  const Page = PAGES[tab];
  return <Page />;
});

function refreshCurrent() {
  window.dispatchEvent(new Event("sift:refresh"));
}

function focusSearch() {
  const el = document.querySelector<HTMLInputElement>("[data-page-search]");
  if (el) {
    el.focus();
    el.select();
  }
}

function useMenus(): TopMenu[] {
  const tab = useApp((s) => s.tab);
  const settings = useApp((s) => s.settings);
  const running = useApp((s) => s.runningScanId != null);
  const selection = useApp((s) => s.selection);
  const scan = useApp((s) => s.scans.find((x) => x.id === s.scanId) ?? null);
  // Rebuilt when drives change so the Scan submenu is current.
  const drives = useApp((s) => s.drives);
  const vorp = useApp((s) => s.system?.vorp ?? false);
  const account = useApp((s) => s.account);
  const username = account.status === "signedIn" ? account.user.username : null;

  return useMemo<TopMenu[]>(() => {
    const view: MenuItem[] = [
      ...GROUPS.map<MenuItem>((g, i) => {
        const subs = subTabs(g, tab, settings);
        return subs.length
          ? { label: g.menuLabel, glyph: TAB_GLYPHS[g.tabs[0]], submenu: subs.map((s) => ({ label: s.label, glyph: SUBTAB_GLYPHS[g.tabs[0]]?.[s.key], radio: true, checked: s.current, onClick: s.open })) }
          : { label: g.menuLabel, glyph: TAB_GLYPHS[g.tabs[0]], shortcut: `Ctrl+${i + 1}`, radio: true, checked: g.tabs.includes(tab), onClick: () => openGroup(g) };
      }),
      { separator: true },
      { label: "Details &pane", checked: settings.showDetails, onClick: () => updateSettings({ showDetails: !settings.showDetails }) },
      { label: "&Status bar", checked: settings.showStatusBar, onClick: () => updateSettings({ showStatusBar: !settings.showStatusBar }) },
      { separator: true },
      {
        label: "Treemap &colors",
        submenu: [
          { label: "By file &type", radio: true, checked: settings.treemapColors === "type", onClick: () => updateSettings({ treemapColors: "type" }) },
          { label: "By &safety", radio: true, checked: settings.treemapColors === "safety", onClick: () => updateSettings({ treemapColors: "safety" }) },
        ],
      },
      { label: "Treemap &labels", checked: settings.treemapLabels, onClick: () => updateSettings({ treemapLabels: !settings.treemapLabels }) },
      {
        label: "T&heme",
        submenu: [
          { label: "Use my &Windows setting", radio: true, checked: settings.theme === "system", onClick: () => updateSettings({ theme: "system" }) },
          { label: "&Light", radio: true, checked: settings.theme === "light", onClick: () => updateSettings({ theme: "light" }) },
          { label: "&Dark", radio: true, checked: settings.theme === "dark", onClick: () => updateSettings({ theme: "dark" }) },
        ],
      },
      { separator: true },
      { label: "&Refresh", shortcut: "F5", onClick: refreshCurrent },
    ];
    // VORP sign-in and updates exist only in builds with the Rust `vorp` feature.
    const accountItems: MenuItem[] = vorp
      ? [
          username
            ? { label: `Sign &out of VORP (${username})`, glyph: G.person, onClick: () => void signOut() }
            : { label: "Sign &in to VORP…", onClick: () => setState({ dialog: "signIn" }) },
          { separator: true },
        ]
      : [];
    const updateItems: MenuItem[] = vorp ? [{ label: "Check for &updates…", onClick: () => void checkForUpdates(true) }] : [];
    return [
      {
        label: "&File",
        items: [
          { label: "&Clear scan history…", disabled: running, onClick: () => setState({ dialog: "clearHistory" }) },
          { label: "Removal &history…", onClick: () => setState({ dialog: "removalLog" }) },
          { label: "Chan&ge history…", onClick: () => setState({ dialog: "changes" }) },
          { separator: true },
          ...accountItems,
          { label: "E&xit", shortcut: "Alt+F4", onClick: () => void api.quit() },
        ],
      },
      {
        label: "&Edit",
        items: [
          { label: "Copy &path", shortcut: "Ctrl+Shift+C", disabled: !selection, onClick: () => selection && void copyText(selection.path) },
          { label: "Copy &name", disabled: !selection, onClick: () => selection && void copyText(selection.name) },
          { separator: true },
          {
            label: "&Delete…",
            shortcut: "Del",
            disabled: selection?.entryId == null || running,
            title: selection && selection.entryId == null ? "Only items from a saved scan can be deleted here." : undefined,
            onClick: () => selection?.entryId != null && requestRemoval([selection.entryId], "recycle"),
          },
          {
            label: "Delete permanen&tly…",
            shortcut: "Shift+Del",
            disabled: selection?.entryId == null || running,
            onClick: () => selection?.entryId != null && requestRemoval([selection.entryId], "permanent"),
          },
          { separator: true },
          { label: "&Find…", shortcut: "Ctrl+F", onClick: focusSearch },
        ],
      },
      { label: "&View", items: view },
      {
        label: "&Scan",
        items: [
          { label: "Scan &drive", submenu: scanTargets().slice(0, (drives ?? []).length), disabled: running },
          { label: "Scan a &folder…", shortcut: "Ctrl+O", disabled: running, onClick: () => void pickFolderAndScan() },
          { label: "Scan &all local drives", disabled: running, onClick: () => void scanAllDrives().then(() => setTab("analyzer")) },
          { label: "&Rescan", disabled: running || !scan, onClick: () => scan && void startScan(scan.rootPath) },
          { label: "&Stop scan", disabled: !running, onClick: () => void stopScan() },
          { separator: true },
          { label: "Measure &junk again", onClick: () => void measureJunk() },
          { label: "Refresh installed &apps", onClick: () => void loadApps() },
          { label: "Refresh start&up apps", onClick: () => void loadStartup() },
        ],
      },
      {
        label: "&Tools",
        items: [
          { label: "Show in File &Explorer", disabled: !selection, onClick: () => selection && reveal(selection.path) },
          { label: "P&roperties", shortcut: "Alt+Enter", disabled: !selection, onClick: () => selection && properties(selection.path) },
          { separator: true },
          { label: "Create a restore &point…", onClick: () => setState({ dialog: "restorePoint" }) },
          { label: "&Options…", onClick: () => setState({ dialog: "options" }) },
        ],
      },
      {
        label: "&Help",
        items: [
          { label: "&Keyboard shortcuts", onClick: () => setState({ dialog: "shortcuts" }) },
          ...updateItems,
          { separator: true },
          { label: "&About Sift", onClick: () => setState({ dialog: "about" }) },
        ],
      },
    ];
  }, [tab, settings, running, selection, scan, drives, username, vorp]);
}

function useGlobalKeys() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (getState().dialog) return;
      const k = e.key;
      const ctrl = e.ctrlKey && !e.altKey;
      if (ctrl && /^[1-9]$/.test(k) && Number(k) <= GROUPS.length) {
        openGroup(GROUPS[Number(k) - 1]);
      } else if (ctrl && k === "Tab") {
        const i = GROUPS.indexOf(groupOf(getState().tab));
        openGroup(GROUPS[(i + (e.shiftKey ? GROUPS.length - 1 : 1)) % GROUPS.length]);
      } else if (ctrl && (k === "PageDown" || k === "PageUp")) {
        const { tab, settings } = getState();
        const subs = subTabs(groupOf(tab), tab, settings);
        const i = subs.findIndex((s) => s.current);
        if (subs.length) subs[(i + (k === "PageUp" ? subs.length - 1 : 1)) % subs.length].open();
      } else if (ctrl && k.toLowerCase() === "f") {
        focusSearch();
      } else if (ctrl && k.toLowerCase() === "o") {
        if (getState().runningScanId == null) void pickFolderAndScan();
      } else if (ctrl && e.shiftKey && k.toLowerCase() === "c") {
        const s = getState().selection;
        if (s) void copyText(s.path);
      } else if (e.altKey && k === "Enter") {
        const s = getState().selection;
        if (s) properties(s.path);
      } else if (k === "Delete" && !e.ctrlKey && !e.altKey) {
        // Not while typing: Delete edits text in search boxes.
        const t = e.target as HTMLElement | null;
        if (t?.closest("input, textarea, select, [contenteditable='true']")) return;
        const s = getState().selection;
        if (s?.entryId == null) return;
        requestRemoval([s.entryId], e.shiftKey ? "permanent" : "recycle");
      } else if (k === "F5") {
        refreshCurrent();
      } else if ((ctrl && ["r", "p", "s", "u", "g", "j"].includes(k.toLowerCase())) || k === "F3" || k === "F7") {
        // Browser shortcuts that make no sense in a desktop app.
      } else {
        return;
      }
      e.preventDefault();
    };
    // Block the browser's right-click menu everywhere except editable text.
    const onContext = (e: MouseEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, .selectable")) return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("contextmenu", onContext);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("contextmenu", onContext);
    };
  }, []);
}

function useStatusBar() {
  const progress = useApp((s) => s.progress);
  const running = useApp((s) => s.runningScanId != null);
  const elevated = useApp((s) => s.system?.elevated);
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  return { slot, setSlot, node: (
    <footer className="statusbar" role="status">
      <div style={{ minWidth: 210 }}>
        {running ? (
          <>
            <ProgressBar width={60} label="Scanning" />
            Scanning {progress ? `${formatCount(progress.files)} files, ${formatBytes(progress.bytes)}` : "…"}
          </>
        ) : (
          "Ready"
        )}
      </div>
      <div ref={setSlot} className="status-slot" />
      <div className="ml-auto" title={elevated ? "Running as administrator" : "Running as a standard user"}>
        <Glyph g={G.admin} size={12} />
        {elevated == null ? "" : elevated ? "Administrator" : "Standard user"}
      </div>
    </footer>
  ) };
}

export default function App() {
  useEffect(() => {
    void initApp().then(checkOnStart);
    listenToTray();
    // Show the window after the first paint so it never flashes unstyled.
    requestAnimationFrame(() => requestAnimationFrame(() => api.appReady().catch((e) => notify("error", errorMessage(e)))));
  }, []);

  return <MainWindow />;
}

function MainWindow() {
  const tab = useApp((s) => s.tab);
  const settings = useApp((s) => s.settings);
  const showStatus = settings.showStatusBar;
  const group = groupOf(tab);
  const subs = subTabs(group, tab, settings);
  const notice = useApp((s) => s.notice);
  const update = useApp((s) => s.update);
  const dialog = useApp((s) => s.dialog);
  const menus = useMenus();
  const [toolbar, setToolbar] = useState<HTMLElement | null>(null);
  const [tabs, setTabs] = useState<HTMLElement | null>(null);
  const [subRow, setSubRow] = useState<HTMLElement | null>(null);
  useFit(toolbar, ".tb-btn.labelled");
  useFit(tabs, ".tab", true);
  useFit(subRow, ".subtab", true);
  const status = useStatusBar();
  useGlobalKeys();

  return (
    <SlotContext.Provider value={{ toolbar, status: status.slot }}>
      <div className="flex h-full flex-col">
        <MenuBar menus={menus} disabled={dialog != null} />
        <div ref={setToolbar} className="toolbar" role="toolbar" aria-label="Commands" />
        <div ref={setTabs} className="tabstrip" role="tablist" aria-label="Sections">
          <span className="brand">
            <Face seed="sift" size={26} bob={false} />
            Sift
          </span>
          {GROUPS.map((g) => (
            <button key={g.label} type="button" role="tab" className="tab" aria-selected={g === group} onClick={() => openGroup(g)}>
              <Glyph g={TAB_GLYPHS[g.tabs[0]] ?? G.page} />
              {g.label}
            </button>
          ))}
        </div>
        {subs.length > 0 && (
          <div ref={setSubRow} className="subtabs" role="tablist" aria-label={`${group.label} sections`}>
            {subs.map((s) => (
              <button key={s.key} type="button" role="tab" className="subtab" aria-selected={s.current} onClick={s.open}>
                <Glyph g={SUBTAB_GLYPHS[group.tabs[0]]?.[s.key] ?? G.page} size={13} />
                {s.label}
              </button>
            ))}
          </div>
        )}
        {update && (
          <InfoBar kind="info">
            <span className="mr-2">Sift {update.version} is ready.</span>
            <button type="button" className="btn small" disabled={update.installing} onClick={() => void installUpdate()}>
              {update.installing ? "Installing…" : "Install and restart"}
            </button>
          </InfoBar>
        )}
        {notice && (
          <InfoBar kind={notice.kind === "error" ? "warning" : "info"} onClose={() => setState({ notice: null })}>
            {notice.text}
            {notice.action && (
              <button
                type="button"
                className="link ml-[7px]"
                onClick={() => {
                  const run = notice.action!.run;
                  setState({ notice: null });
                  run();
                }}
              >
                {notice.action.label}
              </button>
            )}
          </InfoBar>
        )}
        <main className="flex min-h-0 flex-1 flex-col" style={{ background: "var(--pane)" }} role="tabpanel" aria-label={subs.find((s) => s.current)?.label ?? group.label}>
          <PageHost key={tab} tab={tab} />
        </main>
        {showStatus && status.node}
      </div>
      <ContextMenuHost />
      <DialogHost />
    </SlotContext.Provider>
  );
}
