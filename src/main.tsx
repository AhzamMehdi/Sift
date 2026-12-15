import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import TrayPanel from "./tray/TrayPanel";
import "./index.css";
import "./vorp-theme.css";

// In a plain browser (pnpm dev without Tauri), serve sample data so the UI can be previewed.
if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) await import("./dev/mockTauri");

// The tray's quick panel is a second window running this page (src-tauri/src/tray.rs). In a
// browser preview, add ?tray to the address to see it.
type Internals = { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: string } } } };
const label = (window as Internals).__TAURI_INTERNALS__?.metadata?.currentWindow?.label;
const trayPanel = label === "tray" || new URLSearchParams(location.search).has("tray");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>{trayPanel ? <TrayPanel /> : <App />}</React.StrictMode>,
);
