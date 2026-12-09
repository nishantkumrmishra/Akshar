import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import SettingsView from "./components/SettingsView";
import TitleBar from "./components/TitleBar";
import { CheckIcon, CopyIcon, KeyOffIcon, SwapIcon } from "./components/WinIcons";
import {
  AppSettings,
  ConversionTask,
  ConvertResponse,
  getTaskMeta,
  ModelStatus,
  ProviderError,
  SettingsTab,
  TASKS,
  TranslationTone,
} from "./types";

const INDIC_MODEL_ID = "indic-transliterate-onnx";

const DEFAULT_SETTINGS: AppSettings = {
  engineMode: "online",
  onlineProvider: "sarvam",
  fallbackToOffline: false,
  selectedOfflineModel: null,
  task: "hinglish-to-hindi",
  translationTone: "formal",
  corrections: [],
  conversionMode: "transliterate",
  fromLang: "en-IN",
  toLang: "hi-IN",
  theme: "dark",
  cornerStyle: "rounded",
  alwaysOnTop: false,
  autoConvert: false,
  floatingHotkey: "Ctrl+Alt+Space",
  hotkeyMode: "hold",
};

interface LastResultInfo {
  providerUsed: string;
  usedFallback: boolean;
  chunkCount: number;
}

function formatEngineLabel(
  providerUsed: string,
  usedFallback: boolean,
): string {
  if (usedFallback) {
    return "Offline · Indic-Transliterate (fallback)";
  }
  if (providerUsed === "offline-indic-transliterate") {
    return "Offline · Indic-Transliterate";
  }
  return "Sarvam AI (Online)";
}

export default function App() {
  const [view, setView] = useState<"main" | "settings">("main");
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("appearance");
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const [hasOnlineKey, setHasOnlineKey] = useState<boolean>(true);
  const [indicInstalled, setIndicInstalled] = useState<boolean>(false);
  const [inputText, setInputText] = useState<string>("");
  const [outputText, setOutputText] = useState<string>("");
  const [latencyMs, setLatencyMs] = useState<number | null>(null);
  const [lastResultInfo, setLastResultInfo] = useState<LastResultInfo | null>(
    null,
  );
  const [copied, setCopied] = useState<boolean>(false);
  const [busy, setBusy] = useState<boolean>(false);
  const [errorText, setErrorText] = useState<string>("");
  const [statusOverride, setStatusOverride] = useState<string | null>(
    "Connecting...",
  );

  const lastAutoConverted = useRef<string>("");
  const currentTask = getTaskMeta(settings.task);

  const resolvedTheme: "dark" | "light" =
    settings.theme === "system"
      ? systemDark
        ? "dark"
        : "light"
      : settings.theme;

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const listener = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", listener);
    return () => mq.removeEventListener("change", listener);
  }, []);

  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
    document.documentElement.dataset.corners = settings.cornerStyle;
  }, [resolvedTheme, settings.cornerStyle]);

  const refreshOnlineKeyPresence = useCallback(async (providerId: string) => {
    try {
      const exists = await invoke<boolean>("has_api_key", { providerId });
      setHasOnlineKey(exists);
    } catch {
      setHasOnlineKey(false);
    }
  }, []);

  const refreshModelPresence = useCallback(async () => {
    try {
      const list = await invoke<ModelStatus[]>("list_offline_models");
      setIndicInstalled(
        list.some((m) => m.id === INDIC_MODEL_ID && m.installed),
      );
    } catch {
      setIndicInstalled(false);
    }
  }, []);

  useEffect(() => {
    Promise.all([
      invoke<string>("health_check"),
      invoke<AppSettings>("get_settings"),
    ])
      .then(([, loaded]) => {
        setStatusOverride(null);
        setSettings({
          ...DEFAULT_SETTINGS,
          ...loaded,
          corrections: loaded.corrections ?? [],
        });
        void refreshOnlineKeyPresence(loaded.onlineProvider);
        void refreshModelPresence();
      })
      .catch(() => {
        setStatusOverride("Browser preview");
        setHasOnlineKey(false);
        setIndicInstalled(false);
      });
  }, [refreshOnlineKeyPresence, refreshModelPresence]);

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let active = true;
    let unlistenOpen: (() => void) | undefined;

    listen<{ view: "main" | "settings"; tab?: SettingsTab | null }>(
      "open-main-view",
      (ev) => {
        if (!active) return;
        if (ev.payload.view === "settings") {
          if (ev.payload.tab) setSettingsTab(ev.payload.tab);
          setView("settings");
        } else {
          setView("main");
          void refreshModelPresence();
        }
      },
    )
      .then((fn) => {
        if (active) unlistenOpen = fn;
        else fn();
      })
      .catch(() => {});

    return () => {
      active = false;
      unlistenOpen?.();
    };
  }, [refreshModelPresence]);

  const persistSettings = async (next: AppSettings) => {
    const taskMeta = getTaskMeta(next.task);
    const synced: AppSettings = {
      ...next,
      conversionMode: taskMeta.usesTranslate ? "translate" : "transliterate",
      fromLang:
        next.task === "hindi-to-hinglish" || next.task === "hindi-to-english"
          ? "hi-IN"
          : "en-IN",
      toLang:
        next.task === "hinglish-to-hindi" || next.task === "english-to-hindi"
          ? "hi-IN"
          : "en-IN",
    };

    const routingChanged =
      synced.engineMode !== settings.engineMode ||
      synced.onlineProvider !== settings.onlineProvider ||
      synced.task !== settings.task ||
      synced.translationTone !== settings.translationTone ||
      synced.fallbackToOffline !== settings.fallbackToOffline ||
      synced.corrections !== settings.corrections;

    setSettings(synced);
    if (routingChanged) {
      setLastResultInfo(null);
      setErrorText("");
      if (statusOverride !== "Browser preview") {
        setStatusOverride(null);
      }
    }
    try {
      await invoke("save_settings", { newSettings: synced });
    } catch (err) {
      setErrorText(String(err));
    }
  };

  const handleToggleThemeQuick = () => {
    const nextTheme = resolvedTheme === "dark" ? "light" : "dark";
    void persistSettings({ ...settings, theme: nextTheme });
  };

  const handleTaskChange = (task: ConversionTask) => {
    void persistSettings({ ...settings, task });
  };

  const handleToneChange = (translationTone: TranslationTone) => {
    void persistSettings({ ...settings, translationTone });
  };

  const handleSwap = () => {
    if (!currentTask.swapTo) return;
    void persistSettings({
      ...settings,
      task: currentTask.swapTo,
    });
    if (outputText) {
      setInputText(outputText);
      setOutputText("");
      setLatencyMs(null);
      setLastResultInfo(null);
    }
  };

  const runConvert = useCallback(
    async (text: string) => {
      if (!text.trim()) {
        setOutputText("");
        setLatencyMs(null);
        setLastResultInfo(null);
        return;
      }
      setBusy(true);
      setErrorText("");
      setLastResultInfo(null);
      const t0 = performance.now();
      try {
        const res = await invoke<ConvertResponse>("convert_text", {
          text,
          task: settings.task,
          tone: settings.translationTone,
        });
        const elapsed = Math.max(1, Math.round(performance.now() - t0));
        setOutputText(res.output);
        setLatencyMs(elapsed);
        setLastResultInfo({
          providerUsed: res.providerUsed,
          usedFallback: res.usedFallback,
          chunkCount: res.chunkCount,
        });
        setStatusOverride(null);
      } catch (err) {
        const parsed = err as Partial<ProviderError>;
        setErrorText(parsed?.message ?? String(err));
      } finally {
        setBusy(false);
      }
    },
    [settings.task, settings.translationTone],
  );

  useEffect(() => {
    if (!settings.autoConvert) return;
    if (!inputText.trim()) {
      setOutputText("");
      setLatencyMs(null);
      setLastResultInfo(null);
      lastAutoConverted.current = "";
      return;
    }
    const corrKey = settings.corrections
      .map((r) => `${r.from}=>${r.to}`)
      .join("|");
    const key = `${settings.task}:${settings.translationTone}:${settings.engineMode}:${corrKey}:${inputText}`;
    if (lastAutoConverted.current === key) return;

    const timer = setTimeout(() => {
      lastAutoConverted.current = key;
      void runConvert(inputText);
    }, 600);
    return () => clearTimeout(timer);
  }, [
    inputText,
    settings.autoConvert,
    settings.task,
    settings.translationTone,
    settings.engineMode,
    settings.corrections,
    runConvert,
  ]);

  const handleCopy = async () => {
    if (!outputText) return;
    try {
      await navigator.clipboard.writeText(outputText);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      setStatusOverride("Clipboard copy failed");
      setTimeout(() => setStatusOverride(null), 2000);
    }
  };

  const plannedEngineLabel =
    settings.engineMode === "online"
      ? "Sarvam AI (Online)"
      : !currentTask.supportsOffline
        ? "Offline (Translation unavailable)"
        : indicInstalled
          ? "Offline · Indic-Transliterate"
          : "Offline · No model installed";

  const activeEngineLabel = lastResultInfo
    ? formatEngineLabel(
        lastResultInfo.providerUsed,
        lastResultInfo.usedFallback,
      )
    : plannedEngineLabel;

  const statusText =
    statusOverride ??
    (lastResultInfo && lastResultInfo.chunkCount > 1
      ? `${currentTask.shortLabel} · ${activeEngineLabel} (${lastResultInfo.chunkCount} chunks)`
      : `${currentTask.shortLabel} · ${activeEngineLabel}`);

  const openSettingsAt = (tab: SettingsTab) => {
    setSettingsTab(tab);
    setView("settings");
  };

  return (
    <div className="app-shell">
      <TitleBar
        mode={view}
        resolvedTheme={resolvedTheme}
        onToggleTheme={handleToggleThemeQuick}
        onOpenSettings={() => openSettingsAt("appearance")}
        onBack={() => {
          setView("main");
          void refreshModelPresence();
        }}
      />

      {view === "settings" ? (
        <SettingsView
          settings={settings}
          activeTab={settingsTab}
          onChangeTab={setSettingsTab}
          onUpdateSettings={persistSettings}
          onKeyStatusChanged={() =>
            void refreshOnlineKeyPresence(settings.onlineProvider)
          }
          onModelsChanged={() => void refreshModelPresence()}
        />
      ) : (
        <div className="workspace">
          <div className="task-toolbar">
            <div className="toolbar-row">
              <div className="lang-group task-picker-group">
                <label htmlFor="task-selector" className="task-picker-label">
                  What do you want to do?
                </label>
                <select
                  id="task-selector"
                  aria-label="What do you want to do?"
                  value={settings.task}
                  onChange={(e) =>
                    handleTaskChange(e.target.value as ConversionTask)
                  }
                >
                  {TASKS.map((t) => (
                    <option key={t.id} value={t.id}>
                      {t.label}
                    </option>
                  ))}
                </select>

                <button
                  type="button"
                  className="win-btn swap-btn"
                  onClick={handleSwap}
                  disabled={!currentTask.swapTo}
                  title={
                    currentTask.swapTo
                      ? "Swap direction"
                      : "No reverse task for Hinglish → English"
                  }
                  aria-label="Swap task direction"
                >
                  <SwapIcon className="win-icon" />
                </button>
              </div>

              {currentTask.usesTranslate && (
                <div
                  className="segmented-control tone-control"
                  role="tablist"
                  aria-label="Translation style"
                >
                  <button
                    type="button"
                    className={
                      settings.translationTone === "formal" ? "active" : ""
                    }
                    onClick={() => handleToneChange("formal")}
                  >
                    Formal
                  </button>
                  <button
                    type="button"
                    className={
                      settings.translationTone === "casual" ? "active" : ""
                    }
                    onClick={() => handleToneChange("casual")}
                  >
                    Casual
                  </button>
                </div>
              )}
            </div>

            <div className="meta task-example-line">
              Example: {currentTask.example}
            </div>
          </div>

          <div className="panes-grid">
            <div className="pane">
              <div className="pane-header">
                <label htmlFor="input-box" className="pane-label">
                  INPUT
                </label>
                <div className="pane-header-right">
                  <span className="meta">
                    {inputText.length} chars
                    {inputText.length > 1000 ? " · chunked" : ""}
                  </span>
                  <button
                    type="button"
                    className="link-btn"
                    onClick={() => {
                      setInputText("");
                      setOutputText("");
                      setErrorText("");
                      setLatencyMs(null);
                      setLastResultInfo(null);
                    }}
                    disabled={busy || (!inputText && !outputText && !errorText)}
                  >
                    Clear
                  </button>
                </div>
              </div>

              <textarea
                id="input-box"
                placeholder={currentTask.placeholder}
                value={inputText}
                onChange={(e) => setInputText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                    e.preventDefault();
                    void runConvert(inputText);
                  }
                }}
              />

              <div className="pane-footer">
                <label className="inline-toggle">
                  <input
                    type="checkbox"
                    className="fluent-switch small"
                    checked={settings.autoConvert}
                    onChange={(e) =>
                      void persistSettings({
                        ...settings,
                        autoConvert: e.target.checked,
                      })
                    }
                  />
                  <span>Auto-convert</span>
                </label>
                <span className="pane-footer-meta">
                  {currentTask.shortLabel}
                </span>
              </div>
            </div>

            <div className="pane">
              <div className="pane-header">
                <label htmlFor="output-box" className="pane-label">
                  OUTPUT
                </label>
                <button
                  type="button"
                  className="win-btn copy-btn"
                  onClick={() => void handleCopy()}
                  disabled={!outputText}
                >
                  {copied ? (
                    <CheckIcon className="win-icon-sm" />
                  ) : (
                    <CopyIcon className="win-icon-sm" />
                  )}
                  <span>{copied ? "Copied" : "Copy"}</span>
                </button>
              </div>

              <textarea
                id="output-box"
                readOnly
                placeholder="Converted text will appear here..."
                value={outputText}
              />

              <div className="pane-footer">
                <span className="pane-footer-meta">{activeEngineLabel}</span>
                <span className="pane-footer-meta">
                  {latencyMs !== null ? `${latencyMs} ms` : "—"}
                </span>
              </div>
            </div>
          </div>

          <div className="bottom-action-row">
            {errorText ? (
              <div className="notice-pill notice-err" role="alert">
                <span className="notice-text">{errorText}</span>
              </div>
            ) : settings.engineMode === "offline" &&
              currentTask.supportsOffline &&
              !indicInstalled ? (
              <div className="notice-pill">
                <span className="notice-text">
                  Download a model in Settings → Offline Models.
                </span>
                <button
                  type="button"
                  className="notice-link"
                  onClick={() => openSettingsAt("offline")}
                >
                  Offline Models →
                </button>
              </div>
            ) : settings.engineMode === "offline" &&
              !currentTask.supportsOffline ? (
              <div className="notice-pill notice-subtle">
                <span className="notice-text">
                  Translation needs Online mode, or the offline English↔Hindi model (coming soon)
                </span>
              </div>
            ) : settings.engineMode === "offline" ? (
              <div className="notice-pill notice-subtle">
                <span className="notice-text">
                  Offline · Indic-Transliterate ready on device
                </span>
              </div>
            ) : lastResultInfo?.usedFallback ? (
              <div className="notice-pill notice-subtle">
                <span className="notice-text">
                  Online failed — converted via Offline · Indic-Transliterate (fallback)
                </span>
              </div>
            ) : !hasOnlineKey ? (
              <div className="notice-pill">
                <KeyOffIcon className="win-icon notice-icon" />
                <span className="notice-text">
                  Sarvam AI key not saved in Windows Credential Manager.
                </span>
                <button
                  type="button"
                  className="notice-link"
                  onClick={() => openSettingsAt("online")}
                >
                  Add key →
                </button>
              </div>
            ) : (
              <div className="notice-pill notice-subtle">
                <span className="notice-text">
                  Sarvam AI key stored in Windows Credential Manager
                </span>
              </div>
            )}

            <button
              type="button"
              className="primary-btn convert-btn"
              onClick={() => void runConvert(inputText)}
              disabled={busy || !inputText.trim()}
              aria-busy={busy}
            >
              {busy ? (
                <span className="btn-loading">
                  <span className="spinner" aria-hidden="true" />
                  <span>Converting...</span>
                </span>
              ) : (
                <>
                  <span>Convert</span>
                  <kbd className="btn-kbd">Ctrl+↵</kbd>
                </>
              )}
            </button>
          </div>
        </div>
      )}

      <footer className="statusbar">
        <span>
          {view === "settings" ? "Preferences saved automatically" : statusText}
        </span>
        <span className="shortcut-hint">Global shortcut: {settings.floatingHotkey}</span>
      </footer>
    </div>
  );
}
