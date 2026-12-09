import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type React from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import CustomSelect, { SelectOption } from "./CustomSelect";
import {
  AppSettings,
  ConversionTask,
  FloatingBarState,
  getTaskMeta,
  isEnglishDictationTask,
  OfflineModelStatusEvent,
  TASKS,
} from "../types";
import {
  CheckIcon,
  CloseIcon,
  GripIcon,
  MicIcon,
  OpenWindowIcon,
  SettingsIcon,
  StopIcon,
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
  engineLabel: "Offline · Indic-Transliterate",
  targetTitle: "",
  notice: null,
  error: null,
  hotkeyLabel: "Ctrl+Alt+H",
  voiceHotkeyLabel: "Ctrl+Alt+Space",
  hotkeyMode: "hold",
  inputLevel: 0,
};

function statusLabel(
  status: FloatingBarState["status"],
  loadingModel: boolean,
  notice?: string | null,
): string {
  switch (status) {
    case "listening":
      return "Listening...";
    case "working":
      if (loadingModel) return "Loading model...";
      if (notice?.toLowerCase().includes("finishing"))
        return "Finishing dictation...";
      if (notice?.toLowerCase().includes("insert"))
        return "Converting & inserting...";
      if (notice?.toLowerCase().includes("transcrib")) return "Transcribing...";
      return "Converting...";
    default:
      return "Ready";
  }
}

export default function FloatingBar() {
  const [state, setState] = useState<FloatingBarState>(INITIAL_STATE);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [loadingModel, setLoadingModel] = useState<boolean>(false);
  const [themePref, setThemePref] = useState<AppSettings["theme"]>("dark");
  const [cornerStyle, setCornerStyle] =
    useState<AppSettings["cornerStyle"]>("rounded");
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const [menuPlacement, setMenuPlacement] = useState<"up" | "down">("up");
  const [closeSignal, setCloseSignal] = useState<number>(0);
  const [wavePhase, setWavePhase] = useState<number>(0);
  const [copiedErr, setCopiedErr] = useState<boolean>(false);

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
    setCopiedErr(false);
  }, [state.error]);

  useEffect(() => {
    if (state.status !== "listening") {
      setWavePhase(0);
      return;
    }
    const timer = window.setInterval(() => {
      setWavePhase((p) => (p + 0.55) % (Math.PI * 20));
    }, 65);
    return () => window.clearInterval(timer);
  }, [state.status]);

  useEffect(() => {
    Promise.all([
      invoke<FloatingBarState>("get_floating_state"),
      invoke<AppSettings>("get_settings"),
    ])
      .then(([floating, cfg]) => {
        setState(floating);
        setSettings(cfg);
        setThemePref(cfg.theme);
        setCornerStyle(cfg.cornerStyle);
      })
      .catch(() => {});

    let active = true;
    let unlistenState: (() => void) | undefined;
    let unlistenSettings: (() => void) | undefined;
    let unlistenModelStatus: (() => void) | undefined;
    let unlistenMenuClose: (() => void) | undefined;

    listen<FloatingBarState>("floating-state", (ev) => {
      if (active) {
        setState(ev.payload);
        if (ev.payload.status !== "working") {
          setLoadingModel(false);
        }
      }
    })
      .then((fn) => {
        if (active) unlistenState = fn;
        else fn();
      })
      .catch(() => {});

    listen<AppSettings>("settings-updated", (ev) => {
      if (!active) return;
      setSettings(ev.payload);
      setThemePref(ev.payload.theme);
      setCornerStyle(ev.payload.cornerStyle);
    })
      .then((fn) => {
        if (active) unlistenSettings = fn;
        else fn();
      })
      .catch(() => {});

    listen<OfflineModelStatusEvent>("offline-model-status", (ev) => {
      if (!active) return;
      setLoadingModel(ev.payload.state === "loading");
    })
      .then((fn) => {
        if (active) unlistenModelStatus = fn;
        else fn();
      })
      .catch(() => {});

    listen("floating-menu-close", () => {
      if (active) {
        setCloseSignal((s) => s + 1);
      }
    })
      .then((fn) => {
        if (active) unlistenMenuClose = fn;
        else fn();
      })
      .catch(() => {});

    return () => {
      active = false;
      unlistenState?.();
      unlistenSettings?.();
      unlistenModelStatus?.();
      unlistenMenuClose?.();
    };
  }, []);

  const floatingTaskOptions = useMemo<SelectOption<ConversionTask>[]>(() => {
    const autoPunct = settings?.autoPunctuation ?? true;
    const base = TASKS.filter((t) => !t.dictateOnly).map((t) => ({
      value: t.id,
      label: t.shortLabel,
      hint: t.actionLabel,
    }));
    return [
      ...base,
      {
        value: "english-dictate",
        label: "English (Live)",
        hint: autoPunct ? "Punct" : "No Punct",
      },
      {
        value: "english-dictate-raw",
        label: "English (No Punct)",
        hint: "Plain",
      },
    ];
  }, [settings?.autoPunctuation]);

  const handleMenuOpenChange = useCallback(async (open: boolean) => {
    try {
      const placement = await invoke<"up" | "down">("set_floating_menu_open", {
        open,
      });
      if (open) {
        setMenuPlacement(placement);
      }
    } catch {
      // Ignore resize error
    }
  }, []);

  const closeMenuIfOpen = useCallback(() => {
    setCloseSignal((s) => s + 1);
    void invoke("set_floating_menu_open", { open: false }).catch(() => {});
  }, []);

  const handleGripPointerDown = async (
    e: React.PointerEvent<HTMLDivElement>,
  ) => {
    e.preventDefault();
    closeMenuIfOpen();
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

  const handleHide = () => {
    setCloseSignal((s) => s + 1);
    void invoke("hide_floating_window");
  };

  const handleToggleRecording = () => {
    closeMenuIfOpen();
    void invoke("toggle_floating_recording");
  };

  const handleSwitchTask = async (nextTask: ConversionTask) => {
    const meta = getTaskMeta(nextTask);
    try {
      const base = settings ?? (await invoke<AppSettings>("get_settings"));
      const nextSettings: AppSettings = {
        ...base,
        task: nextTask,
        conversionMode: meta.usesTranslate ? "translate" : "transliterate",
        fromLang:
          nextTask === "hindi-to-hinglish" || nextTask === "hindi-to-english"
            ? "hi-IN"
            : "en-IN",
        toLang:
          nextTask === "hinglish-to-hindi" || nextTask === "english-to-hindi"
            ? "hi-IN"
            : "en-IN",
      };
      const saved = await invoke<AppSettings>("save_settings", {
        newSettings: nextSettings,
      });
      setSettings(saved);
    } catch {
      // Error surfaced via settings/floating state
    }
  };

  const handleOpenMain = (tab: string | null) => {
    closeMenuIfOpen();
    void invoke("open_main_window", { tab });
  };

  const handleCopyError = useCallback(async () => {
    if (!state.error) return;
    try {
      await navigator.clipboard.writeText(state.error);
      setCopiedErr(true);
      setTimeout(() => setCopiedErr(false), 1500);
    } catch {
      // Clipboard error ignored
    }
  }, [state.error]);

  const handleShellKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      handleHide();
    }
  };

  const voiceHotkey = state.voiceHotkeyLabel || "Ctrl+Alt+Space";
  const currentStatusText = statusLabel(
    state.status,
    loadingModel,
    state.notice,
  );
  const isListening = state.status === "listening";
  const isWorking = state.status === "working";
  const isContinuousEnglish =
    isEnglishDictationTask(state.task) &&
    (settings?.continuousDictation ?? true);
  const normLevel = Math.min(
    1,
    Math.pow(Math.max(0, state.inputLevel) * 5.5, 0.72),
  );

  const getWaveBarHeight = (index: number): number | undefined => {
    if (!isListening) return undefined;
    if (normLevel <= 0.04) {
      const breath = 0.5 + 0.5 * Math.sin(wavePhase * 0.45 + index * 1.2);
      return Math.round(5 + breath * 3);
    }
    const wave = 0.35 + 0.65 * Math.abs(Math.sin(wavePhase + index * 1.05));
    const h = 5 + normLevel * 15 * wave;
    return Math.min(20, Math.max(5, Math.round(h)));
  };

  const preventSteal = (e: React.MouseEvent) => {
    e.preventDefault();
  };

  return (
    <div
      className={`floating-shell is-menu-${menuPlacement}`}
      onKeyDown={handleShellKeyDown}
    >
      <div className="floating-bar-card">
        <div
          className="floating-grip"
          title="Drag mini bar"
          onPointerDown={(e) => void handleGripPointerDown(e)}
          onPointerMove={handleGripPointerMove}
          onPointerUp={handleGripPointerEnd}
          onPointerCancel={handleGripPointerEnd}
        >
          <GripIcon className="win-icon" />
        </div>

        <div
          className={`floating-voice-wave status-${state.status}`}
          role="status"
          aria-label={currentStatusText}
          title={
            state.notice
              ? `${currentStatusText} (${state.notice})`
              : currentStatusText
          }
        >
          {[0, 1, 2].map((idx) => {
            const h = getWaveBarHeight(idx);
            return (
              <span
                key={idx}
                className="floating-wave-bar"
                style={h !== undefined ? { height: `${h}px` } : undefined}
              />
            );
          })}
        </div>

        <CustomSelect<ConversionTask>
          id="floating-task-select"
          ariaLabel="Output mode"
          value={state.task}
          options={floatingTaskOptions}
          onChange={(nextTask) => void handleSwitchTask(nextTask)}
          preventFocusSteal
          disabled={isWorking || isListening}
          menuPlacement={menuPlacement}
          closeSignal={closeSignal}
          onOpenChange={(open) => void handleMenuOpenChange(open)}
          className="floating-bar-select"
        />

        <button
          type="button"
          className={`win-btn floating-mic-btn ${isListening ? "is-listening" : ""}`}
          onMouseDown={preventSteal}
          onClick={handleToggleRecording}
          disabled={isWorking}
          title={
            isListening
              ? isContinuousEnglish
                ? `Stop live dictation (${voiceHotkey})`
                : `Stop & insert (${voiceHotkey})`
              : isContinuousEnglish
                ? `Live English dictation — types as you speak (${voiceHotkey})`
                : `Dictate & auto-insert (${voiceHotkey})`
          }
          aria-label={isListening ? "Stop dictation" : "Start dictation"}
        >
          {isListening ? (
            <StopIcon className="win-icon-sm" />
          ) : (
            <MicIcon className="win-icon-sm" />
          )}
          <span>{isListening ? "Stop" : "Dictate"}</span>
        </button>

        {state.error && (
          <button
            type="button"
            className="win-btn floating-icon-btn floating-err-btn"
            onMouseDown={preventSteal}
            onClick={() => void handleCopyError()}
            title={`${state.error}\n\nClick to copy error`}
            aria-label="Copy error details"
          >
            {copiedErr ? (
              <CheckIcon className="win-icon-sm" />
            ) : (
              <svg
                width="14"
                height="14"
                viewBox="0 0 16 16"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <circle cx="8" cy="8" r="6.2" />
                <path d="M8 4.8v3.7M8 11.2h.01" />
              </svg>
            )}
          </button>
        )}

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
            className="win-btn floating-icon-btn floating-close-btn"
            onMouseDown={preventSteal}
            onClick={handleHide}
            title="Close mini bar"
            aria-label="Close mini bar"
          >
            <CloseIcon className="win-icon" />
          </button>
        </div>
      </div>
    </div>
  );
}
