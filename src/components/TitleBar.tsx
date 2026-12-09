import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ArrowLeftIcon,
  CloseIcon,
  MaximizeIcon,
  MinimizeIcon,
  MoonIcon,
  RestoreIcon,
  SettingsIcon,
  SunIcon,
} from "./WinIcons";

interface TitleBarProps {
  mode: "main" | "settings";
  resolvedTheme: "dark" | "light";
  onToggleTheme: () => void;
  onOpenSettings?: () => void;
  onBack?: () => void;
}

export default function TitleBar({
  mode,
  resolvedTheme,
  onToggleTheme,
  onOpenSettings,
  onBack,
}: TitleBarProps) {
  const [isMaximized, setIsMaximized] = useState(false);
  const isTauri = "__TAURI_INTERNALS__" in window;

  useEffect(() => {
    if (!isTauri) return;
    const win = getCurrentWindow();
    win.isMaximized().then(setIsMaximized).catch(() => {});
  }, [isTauri]);

  const handleMinimize = () => {
    if (!isTauri) return;
    void getCurrentWindow().minimize();
  };

  const handleToggleMaximize = async () => {
    if (!isTauri) return;
    const win = getCurrentWindow();
    await win.toggleMaximize();
    setIsMaximized(await win.isMaximized());
  };

  const handleClose = () => {
    if (!isTauri) return;
    void getCurrentWindow().close();
  };

  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-left" data-tauri-drag-region>
        {mode === "main" ? (
          <>
            <span className="app-badge" aria-hidden="true">
              अ
            </span>
            <span className="app-title" data-tauri-drag-region>
              Akshar
            </span>
          </>
        ) : (
          <>
            <button
              type="button"
              className="win-btn back-btn"
              onClick={onBack}
              aria-label="Back to converter"
            >
              <ArrowLeftIcon className="win-icon" />
              <span>Back</span>
            </button>
            <span className="app-title" data-tauri-drag-region>
              Settings &amp; Preferences
            </span>
          </>
        )}
      </div>

      <div className="titlebar-right">
        <button
          type="button"
          className="win-btn icon-only"
          onClick={onToggleTheme}
          title={
            resolvedTheme === "dark"
              ? "Switch to Light mode"
              : "Switch to Dark mode"
          }
          aria-label={
            resolvedTheme === "dark"
              ? "Switch to Light mode"
              : "Switch to Dark mode"
          }
        >
          {resolvedTheme === "dark" ? (
            <SunIcon className="win-icon" />
          ) : (
            <MoonIcon className="win-icon" />
          )}
        </button>

        {mode === "main" && onOpenSettings && (
          <button
            type="button"
            className="win-btn icon-only"
            onClick={onOpenSettings}
            title="Settings & Preferences"
            aria-label="Open settings"
          >
            <SettingsIcon className="win-icon" />
          </button>
        )}

        <span className="titlebar-sep" aria-hidden="true" />

        <div className="caption-controls" role="group" aria-label="Window controls">
          <button
            type="button"
            className="caption-btn"
            onClick={handleMinimize}
            title="Minimize"
            aria-label="Minimize"
          >
            <MinimizeIcon className="caption-icon" />
          </button>
          <button
            type="button"
            className="caption-btn"
            onClick={() => void handleToggleMaximize()}
            title={isMaximized ? "Restore" : "Maximize"}
            aria-label={isMaximized ? "Restore" : "Maximize"}
          >
            {isMaximized ? (
              <RestoreIcon className="caption-icon" />
            ) : (
              <MaximizeIcon className="caption-icon" />
            )}
          </button>
          <button
            type="button"
            className="caption-btn caption-close"
            onClick={handleClose}
            title="Close"
            aria-label="Close"
          >
            <CloseIcon className="caption-icon" />
          </button>
        </div>
      </div>
    </header>
  );
}
