import React from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import App from "./App";
import "./index.css";
// Side-effect imports: the stores apply the persisted appearance and the
// optional interface-effect reduction to <html> before the first React render.
// themeStore applies the saved theme or Liquid Glass; performanceStore migrates
// the old profile keys and applies the reduced-effects attribute.
import "./stores/themeStore";
import "./stores/performanceStore";
import { ensureInstallerLanguage } from "./lib/installerLanguage";

// Kick off installer-language resolution immediately (also awaited by App's
// startup splash readiness barrier before revealing the main UI).
void ensureInstallerLanguage();

// The main window starts hidden (`visible: false`) to prevent a Windows
// WebView2 white flash before CSS/HTML paint. Wait two animation frames so
// the dark branded splash is composited cleanly, then reveal the window.
if (typeof requestAnimationFrame === "function") {
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      invoke("cmd_show_main_window").catch(() => {});
    });
  });
} else {
  invoke("cmd_show_main_window").catch(() => {});
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
