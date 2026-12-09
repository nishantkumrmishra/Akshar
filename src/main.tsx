import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import App from "./App";
import FloatingBar from "./components/FloatingBar";
import "./App.css";
import "./setup.css";
import "./floating.css";

function isFloatingWindow(): boolean {
  const params = new URLSearchParams(window.location.search);
  if (params.get("window") === "floating") return true;
  if ("__TAURI_INTERNALS__" in window) {
    try {
      return getCurrentWebviewWindow().label === "floating";
    } catch {
      return false;
    }
  }
  return false;
}

const floatingMode = isFloatingWindow();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {floatingMode ? <FloatingBar /> : <App />}
  </React.StrictMode>,
);
