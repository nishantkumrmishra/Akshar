import { useCallback, useEffect, useRef, useState } from "react";
import type React from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  AppSettings,
  FloatingBarState,
  getTaskMeta,
} from "../types";
import {
  CheckIcon,
  ChevronDownIcon,
  ChevronUpIcon,
  CopyIcon,
  GripIcon,
  InsertIcon,
  OpenWindowIcon,
  SettingsIcon,
} from "./WinIcons";

const INITIAL_STATE: FloatingBarState = {
  status: "idle",
  expanded: false,
  originalText: "",
  convertedText: "",
  task: "hinglish-to-hindi",
  taskLabel: "Hinglish → Hindi",
  fromLang: "en-IN",
  toLang: "hi-IN",
  conversionMode: "transliterate",
  engineLabel: "Sarvam AI (Online)",
  usedFallback: false,
  targetTitle: "",
  notice: null,
  error: null,
  hotkeyLabel: "Ctrl+Alt+Space",
  hotkeyMode: "hold",
};

function statusLabel(status: FloatingBarState["status"]): string {
  switch (status) {
    case "listening":
      return "Listening";
    case "working":
      return "Working";
    default:
      return "Idle";
  }
}

export default function FloatingBar() {
  const [state, setState] = useState<FloatingBarState>(INITIAL_STATE);
  const [themePref, setThemePref] = useState<AppSettings["theme"]>("dark");
  const [cornerStyle, setCornerStyle] =
    useState<AppSettings["cornerStyle"]>("rounded");
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const [inserting, setInserting] = useState<boolean>(false);
  const [copied, setCopied] = useState<boolean>(false);

  const dragRef = useRef<{
    pointerId: number;
    startScreenX: number;
    startScreenY: number;
    startWinX: number;
    startWinY: number;
  } | null>(null);

  const resolvedTheme: "dark" | "light" =
    themePref === "system" ? (systemDark ? "dark" : "light") : themePref;

  useEffect(() => {
    document.body.classList.add("floating-window-body");
    return () => {
      document.body.classList.remove("floating-window-body");
    };
  }, []);

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const listener = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", listener);
    return () => mq.removeEventListener("change", listener);
  }, []);

  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
    document.documentElement.dataset.corners = cornerStyle;
  }, [resolvedTheme, cornerStyle]);

  useEffect(() => {
    Promise.all([
      invoke<FloatingBarState>("get_floating_state"),
      invoke<AppSettings>("get_settings"),
    ])
      .then(([floating, cfg]) => {
        setState(floating);
        setThemePref(cfg.theme);
        setCornerStyle(cfg.cornerStyle);
      })
      .catch(() => {});

    let active = true;
    let unlistenState: (() => void) | undefined;
    let unlistenSettings: (() => void) | undefined;

    listen<FloatingBarState>("floating-state", (ev) => {
      if (active) setState(ev.payload);
    })
      .then((fn) => {
        if (active) unlistenState = fn;
        else fn();
      })
      .catch(() => {});

    listen<AppSettings>("settings-updated", (ev) => {
      if (!active) return;
      setThemePref(ev.payload.theme);
      setCornerStyle(ev.payload.cornerStyle);
    })
      .then((fn) => {
        if (active) unlistenSettings = fn;
        else fn();
      })
      .catch(() => {});

    return () => {
      active = false;
      unlistenState?.();
      unlistenSettings?.();
    };
  }, []);

  const handleGripPointerDown = async (
    e: React.PointerEvent<HTMLDivElement>,
  ) => {
    e.preventDefault();
    const target = e.currentTarget;
    const pointerId = e.pointerId;
    const startScreenX = e.screenX;
    const startScreenY = e.screenY;
    try {
      const [startWinX, startWinY] = await invoke<[number, number]>(
        "get_floating_position",
      );
      dragRef.current = {
        pointerId,
        startScreenX,
        startScreenY,
        startWinX,
        startWinY,
      };
      target.setPointerCapture(pointerId);
    } catch {
      dragRef.current = null;
    }
  };

  const handleGripPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    void invoke("move_floating_window", {
      startX: drag.startWinX,
      startY: drag.startWinY,
      dxLogical: e.screenX - drag.startScreenX,
      dyLogical: e.screenY - drag.startScreenY,
    });
  };

  const handleGripPointerEnd = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    dragRef.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  const handleToggleExpand = () => {
    void invoke("set_floating_expanded", { expanded: !state.expanded });
  };

  const handleOpenMain = (tab: string | null) => {
    void invoke("open_main_window", { tab });
  };

  const handleCopy = useCallback(async () => {
    if (!state.convertedText) return;
    try {
      await navigator.clipboard.writeText(state.convertedText);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard error ignored in compact bar
    }
  }, [state.convertedText]);

  const handleInsert = async () => {
    if (!state.convertedText || inserting) return;
    setInserting(true);
    try {
      await invoke<string>("insert_floating_text");
    } catch {
      // Error surfaced via floating-state event
    } finally {
      setInserting(false);
    }
  };

  const taskLabel = state.taskLabel || getTaskMeta(state.task).shortLabel;

  const preventSteal = (e: React.MouseEvent) => {
    e.preventDefault();
  };

  return (
    <div
      className={`floating-shell ${state.expanded ? "is-expanded" : "is-collapsed"}`}
    >
      <div className="floating-bar-row">
        <div
          className="floating-grip"
          title="Drag floating bar"
          onPointerDown={(e) => void handleGripPointerDown(e)}
          onPointerMove={handleGripPointerMove}
          onPointerUp={handleGripPointerEnd}
          onPointerCancel={handleGripPointerEnd}
        >
          <GripIcon className="win-icon" />
        </div>

        <div className="app-badge floating-logo" aria-hidden="true">
          अ
        </div>

        <div
          className={`floating-status-pill status-${state.status}`}
          title={`Status: ${statusLabel(state.status)}`}
        >
          <span className="status-dot" aria-hidden="true" />
          <span>{statusLabel(state.status)}</span>
        </div>

        <kbd
          className="floating-hotkey-pill"
          title={`Hotkey (${state.hotkeyMode === "hold" ? "Hold to talk" : "Toggle"})`}
        >
          {state.hotkeyLabel}
        </kbd>

        <div className="floating-actions">
          <button
            type="button"
            className="win-btn floating-icon-btn"
            onMouseDown={preventSteal}
            onClick={() => handleOpenMain(null)}
            title="Open main app"
            aria-label="Open main app"
          >
            <OpenWindowIcon className="win-icon" />
          </button>

          <button
            type="button"
            className="win-btn floating-icon-btn"
            onMouseDown={preventSteal}
            onClick={() => handleOpenMain("behavior")}
            title="Settings"
            aria-label="Settings"
          >
            <SettingsIcon className="win-icon" />
          </button>

          <button
            type="button"
            className="win-btn floating-icon-btn"
            onMouseDown={preventSteal}
            onClick={handleToggleExpand}
            title={state.expanded ? "Collapse review card" : "Expand review card"}
            aria-label={state.expanded ? "Collapse review card" : "Expand review card"}
          >
            {state.expanded ? (
              <ChevronDownIcon className="win-icon" />
            ) : (
              <ChevronUpIcon className="win-icon" />
            )}
          </button>
        </div>
      </div>

      {state.expanded && (
        <div className="floating-review-card">
          <div className="floating-review-meta">
            <span>
              {taskLabel} · {state.engineLabel}
            </span>
            {state.targetTitle && (
              <span className="floating-target-tag" title={state.targetTitle}>
                {state.targetTitle}
              </span>
            )}
          </div>

          <div className="floating-text-block">
            <span className="floating-block-label">ORIGINAL</span>
            <div className="floating-block-body">
              {state.originalText ? (
                state.originalText
              ) : (
                <span className="floating-placeholder">
                  Highlight text in an app and use {state.hotkeyLabel}, or convert in the main window.
                </span>
              )}
            </div>
          </div>

          <div className="floating-text-block">
            <span className="floating-block-label">CONVERTED</span>
            <div className="floating-block-body floating-converted">
              {state.convertedText ? (
                state.convertedText
              ) : (
                <span className="floating-placeholder">
                  Converted text will appear here...
                </span>
              )}
            </div>
          </div>

          {(state.error || state.notice) && (
            <div
              className={`floating-feedback ${state.error ? "is-err" : "is-ok"}`}
              role={state.error ? "alert" : undefined}
            >
              {state.error ?? state.notice}
            </div>
          )}

          <div className="floating-review-footer">
            <button
              type="button"
              className="ghost-btn floating-action-btn"
              onMouseDown={preventSteal}
              onClick={() => void handleCopy()}
              disabled={!state.convertedText}
            >
              {copied ? (
                <CheckIcon className="win-icon-sm" />
              ) : (
                <CopyIcon className="win-icon-sm" />
              )}
              <span>{copied ? "Copied" : "Copy"}</span>
            </button>

            <button
              type="button"
              className="primary-btn floating-action-btn"
              onMouseDown={preventSteal}
              onClick={() => void handleInsert()}
              disabled={!state.convertedText || inserting}
            >
              <InsertIcon className="win-icon-sm" />
              <span>{inserting ? "Inserting..." : "Insert"}</span>
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
