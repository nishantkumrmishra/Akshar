import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import CustomSelect from "./components/CustomSelect";
import HistoryView from "./components/HistoryView";
import OfflineModelsView from "./components/OfflineModelsView";
import SettingsView from "./components/SettingsView";
import SetupWizard from "./components/SetupWizard";
import TitleBar from "./components/TitleBar";
import VoiceDictationView from "./components/VoiceDictationView";
import {
  CheckIcon,
  ConverterNavIcon,
  CopyIcon,
  HistoryIcon,
  MicIcon,
  ModelsCubeIcon,
  MoonIcon,
  PasteIcon,
  SettingsIcon,
  SidebarCollapseIcon,
  SunIcon,
  SwapIcon,
} from "./components/WinIcons";
import {
  AppSettings,
  ConversionMode,
  ConversionTask,
  ConvertResponse,
  DownloadProgressEvent,
  getAutoModelName,
  getRequiredModelIds,
  getTaskMeta,
  getValidTargetEndpoints,
  HistoryEntry,
  LANG_ENDPOINTS,
  LangEndpoint,
  MainNavView,
  MODEL_SHORT_NAMES,
  ModelStatus,
  OfflineModelStatusEvent,
  ProviderError,
  resolveTaskFromAction,
  resolveTaskFromEndpoints,
  SettingsTab,
  SystemSpecs,
  VoiceDictationResult,
} from "./types";

const DEFAULT_SETTINGS: AppSettings = {
  selectedOfflineModel: null,
  selectedTextModel: null,
  selectedVoiceModel: null,
  selectedEnHiModel: null,
  selectedHiEnModel: null,
  voiceLanguage: "auto",
  selectedMicrophone: null,
  micSensitivity: 1.0,
  setupCompleted: false,
  task: "hinglish-to-hindi",
  corrections: [],
  conversionMode: "transliterate",
  fromLang: "en-IN",
  toLang: "hi-IN",
  theme: "light",
  cornerStyle: "rounded",
  alwaysOnTop: false,
  autoConvert: false,
  autoPunctuation: true,
  continuousDictation: true,
  floatingHotkey: "Ctrl+Alt+H",
  voiceHotkey: "Ctrl+Alt+Space",
  hotkeyMode: "hold",
};

const HISTORY_STORAGE_KEY = "akshar_history_v1";
const AUTOCOPY_STORAGE_KEY = "akshar_auto_copy_v1";
const SIDEBAR_COLLAPSED_KEY = "akshar_sidebar_collapsed_v1";

interface LastResultInfo {
  providerUsed: string;
  chunkCount: number;
  containsUrlOrEmail: boolean;
}

function formatMb(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

function formatEngineLabel(providerUsed: string): string {
  switch (providerUsed) {
    case "offline-indictrans2":
      return "Offline · IndicTrans2";
    case "offline-opus-mt":
      return "Offline · OPUS-MT";
    case "offline-hinglish-to-english":
      return "Offline · Indic-Transliterate + IndicTrans2";
    case "offline-hinglish-to-english-opus":
      return "Offline · Indic-Transliterate + OPUS-MT";
    case "offline-english-dictate":
      return "Offline · Moonshine Base EN INT8";
    default:
      return "Offline · Indic-Transliterate";
  }
}

function loadHistory(): HistoryEntry[] {
  try {
    const raw = localStorage.getItem(HISTORY_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as HistoryEntry[]) : [];
  } catch {
    return [];
  }
}

export default function App() {
  const [activeNav, setActiveNav] = useState<MainNavView>("converter");
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(() => {
    try {
      return localStorage.getItem(SIDEBAR_COLLAPSED_KEY) === "true";
    } catch {
      return false;
    }
  });
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [showSetupWizard, setShowSetupWizard] = useState<boolean>(false);
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const [offlineModels, setOfflineModels] = useState<ModelStatus[]>([]);
  const [systemSpecs, setSystemSpecs] = useState<SystemSpecs | null>(null);
  const [downloadProgress, setDownloadProgress] = useState<
    Record<string, DownloadProgressEvent>
  >({});
  const [downloadingBatch, setDownloadingBatch] = useState<boolean>(false);
  const [loadingModelId, setLoadingModelId] = useState<string | null>(null);

  const [inputText, setInputText] = useState<string>("");
  const [outputText, setOutputText] = useState<string>("");
  const [latencyMs, setLatencyMs] = useState<number | null>(null);
  const [lastResultInfo, setLastResultInfo] = useState<LastResultInfo | null>(
    null,
  );
  const [copied, setCopied] = useState<boolean>(false);
  const [copiedError, setCopiedError] = useState<boolean>(false);
  const [autoCopy, setAutoCopy] = useState<boolean>(() => {
    try {
      return localStorage.getItem(AUTOCOPY_STORAGE_KEY) === "true";
    } catch {
      return false;
    }
  });
  const [busy, setBusy] = useState<boolean>(false);
  const [errorText, setErrorText] = useState<string>("");
  const [errorKind, setErrorKind] = useState<string | null>(null);
  const [statusOverride, setStatusOverride] = useState<string | null>(
    "Loading...",
  );
  const [voiceState, setVoiceState] = useState<
    "idle" | "recording" | "transcribing"
  >("idle");
  const [history, setHistory] = useState<HistoryEntry[]>(loadHistory);
  const voiceStateRef = useRef<"idle" | "recording" | "transcribing">(
    voiceState,
  );
  voiceStateRef.current = voiceState;

  const lastAutoConverted = useRef<string>("");
  const cancelDownloadBatchRef = useRef<boolean>(false);
  const currentTask = getTaskMeta(settings.task);
  const requiredModelIds = getRequiredModelIds(
    settings.task,
    settings,
    offlineModels,
    systemSpecs?.tier,
  );
  const autoModelName = getAutoModelName(
    settings.task,
    settings,
    offlineModels,
    systemSpecs?.tier,
  );
  const validTargets: LangEndpoint[] = getValidTargetEndpoints(
    currentTask.sourceEndpoint,
  );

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

  useEffect(() => {
    try {
      localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(history));
    } catch {
      // ignore quota errors
    }
  }, [history]);

  useEffect(() => {
    try {
      localStorage.setItem(AUTOCOPY_STORAGE_KEY, String(autoCopy));
    } catch {
      // ignore storage errors
    }
  }, [autoCopy]);

  useEffect(() => {
    try {
      localStorage.setItem(SIDEBAR_COLLAPSED_KEY, String(sidebarCollapsed));
    } catch {
      // ignore storage errors
    }
  }, [sidebarCollapsed]);

  const refreshModelPresence = useCallback(async () => {
    try {
      const list = await invoke<ModelStatus[]>("list_offline_models");
      setOfflineModels(list);
    } catch {
      setOfflineModels([]);
    }
  }, []);

  useEffect(() => {
    Promise.all([
      invoke<string>("health_check"),
      invoke<AppSettings>("get_settings"),
      invoke<SystemSpecs>("get_system_specs").catch(() => null),
    ])
      .then(([, loaded, specs]) => {
        setStatusOverride(null);
        setSystemSpecs(specs);
        setSettings({
          ...DEFAULT_SETTINGS,
          ...loaded,
          corrections: loaded.corrections ?? [],
        });
        if (import.meta.env.DEV || !loaded.setupCompleted) {
          setShowSetupWizard(true);
        }
        void refreshModelPresence();
      })
      .catch(() => {
        setStatusOverride("Browser preview");
        setOfflineModels([]);
        if (import.meta.env.DEV) {
          setShowSetupWizard(true);
        }
      });
  }, [refreshModelPresence]);

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let active = true;
    let unlistenOpen: (() => void) | undefined;
    let unlistenProgress: (() => void) | undefined;
    let unlistenModelStatus: (() => void) | undefined;
    let unlistenSettingsUpdated: (() => void) | undefined;

    listen<{ view: "main" | "settings"; tab?: SettingsTab | null }>(
      "open-main-view",
      (ev) => {
        if (!active) return;
        if (ev.payload.tab === "offline") {
          setActiveNav("models");
          void refreshModelPresence();
        } else if (ev.payload.view === "settings") {
          setActiveNav("settings");
        } else {
          setActiveNav("converter");
          void refreshModelPresence();
        }
      },
    )
      .then((fn) => {
        if (active) unlistenOpen = fn;
        else fn();
      })
      .catch(() => {});

    listen<AppSettings>("settings-updated", (ev) => {
      if (!active) return;
      setSettings({
        ...DEFAULT_SETTINGS,
        ...ev.payload,
        corrections: ev.payload.corrections ?? [],
      });
    })
      .then((fn) => {
        if (active) unlistenSettingsUpdated = fn;
        else fn();
      })
      .catch(() => {});

    listen<DownloadProgressEvent>("model-download-progress", (ev) => {
      if (!active) return;
      const payload = ev.payload;
      if (payload.state === "downloading") {
        setDownloadProgress((prev) => ({
          ...prev,
          [payload.modelId]: payload,
        }));
      } else {
        setDownloadProgress((prev) => {
          const next = { ...prev };
          delete next[payload.modelId];
          return next;
        });
        if (payload.state === "error" && payload.error) {
          setErrorText(payload.error);
          setErrorKind("download");
        }
        void refreshModelPresence();
      }
    })
      .then((fn) => {
        if (active) unlistenProgress = fn;
        else fn();
      })
      .catch(() => {});

    listen<OfflineModelStatusEvent>("offline-model-status", (ev) => {
      if (!active) return;
      if (ev.payload.state === "loading") {
        setLoadingModelId(ev.payload.modelId);
      } else {
        setLoadingModelId((cur) => (cur === ev.payload.modelId ? null : cur));
      }
    })
      .then((fn) => {
        if (active) unlistenModelStatus = fn;
        else fn();
      })
      .catch(() => {});

    return () => {
      active = false;
      unlistenOpen?.();
      unlistenSettingsUpdated?.();
      unlistenProgress?.();
      unlistenModelStatus?.();
    };
  }, [refreshModelPresence]);

  const persistSettings = async (next: AppSettings): Promise<void> => {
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
      synced.task !== settings.task ||
      synced.corrections !== settings.corrections ||
      synced.selectedEnHiModel !== settings.selectedEnHiModel ||
      synced.selectedHiEnModel !== settings.selectedHiEnModel ||
      synced.selectedTextModel !== settings.selectedTextModel ||
      synced.selectedVoiceModel !== settings.selectedVoiceModel;

    setSettings(synced);
    if (routingChanged) {
      setOutputText("");
      setLatencyMs(null);
      setLastResultInfo(null);
      setErrorText("");
      setErrorKind(null);
      if (statusOverride !== "Browser preview") {
        setStatusOverride(null);
      }
    }
    try {
      await invoke("save_settings", { newSettings: synced });
    } catch (err) {
      setErrorText(String(err));
      setErrorKind(null);
    }
  };

  const handleToggleThemeQuick = () => {
    const nextTheme = resolvedTheme === "dark" ? "light" : "dark";
    void persistSettings({ ...settings, theme: nextTheme });
  };

  const handleTaskChange = (task: ConversionTask) => {
    void persistSettings({ ...settings, task });
  };

  const handleSourceChange = (source: LangEndpoint) => {
    const nextTask = resolveTaskFromEndpoints(
      source,
      currentTask.targetEndpoint,
    );
    handleTaskChange(nextTask);
  };

  const handleTargetChange = (target: LangEndpoint) => {
    const nextTask = resolveTaskFromEndpoints(
      currentTask.sourceEndpoint,
      target,
    );
    handleTaskChange(nextTask);
  };

  const handleActionChange = (action: ConversionMode) => {
    const nextTask = resolveTaskFromAction(settings.task, action);
    handleTaskChange(nextTask);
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

  const pushHistory = useCallback(
    (
      sourceText: string,
      outText: string,
      taskId: ConversionTask,
      elapsed: number,
    ) => {
      if (!sourceText.trim() || !outText.trim()) return;
      const meta = getTaskMeta(taskId);
      const entry: HistoryEntry = {
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        sourceText: sourceText.trim(),
        outputText: outText.trim(),
        task: taskId,
        actionLabel: meta.actionLabel,
        taskShortLabel: meta.shortLabel,
        latencyMs: elapsed,
        createdAt: Date.now(),
      };
      setHistory((prev) => {
        const deduped = prev.filter(
          (item) =>
            !(
              item.sourceText === entry.sourceText &&
              item.outputText === entry.outputText &&
              item.task === entry.task
            ),
        );
        return [entry, ...deduped].slice(0, 50);
      });
    },
    [],
  );

  useEffect(() => {
    if (voiceState !== "recording") return;
    let active = true;
    const timer = window.setInterval(() => {
      invoke<number>("get_voice_level").catch((err) => {
        if (!active) return;
        setErrorText(String(err));
        setErrorKind(null);
        setVoiceState("idle");
        void invoke("cancel_voice_recording").catch(() => {});
      });
    }, 120);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [voiceState]);

  useEffect(() => {
    return () => {
      if (voiceStateRef.current === "recording") {
        void invoke("cancel_voice_recording").catch(() => {});
      }
    };
  }, []);

  const runConvert = useCallback(
    async (text: string, recordHistory = true) => {
      if (!text.trim()) {
        setOutputText("");
        setLatencyMs(null);
        setLastResultInfo(null);
        return;
      }
      setBusy(true);
      setErrorText("");
      setErrorKind(null);
      setLastResultInfo(null);
      const t0 = performance.now();
      try {
        const res = await invoke<ConvertResponse>("convert_text", {
          text,
          task: settings.task,
        });
        const elapsed = Math.max(1, Math.round(performance.now() - t0));
        setOutputText(res.output);
        setLatencyMs(elapsed);
        setLastResultInfo({
          providerUsed: res.providerUsed,
          chunkCount: res.chunkCount,
          containsUrlOrEmail: Boolean(res.containsUrlOrEmail),
        });
        setStatusOverride(null);
        if (recordHistory) {
          pushHistory(text, res.output, settings.task, elapsed);
        }
        if (autoCopy && res.output) {
          navigator.clipboard
            .writeText(res.output)
            .then(() => {
              setCopied(true);
              setTimeout(() => setCopied(false), 1200);
            })
            .catch(() => {});
        }
      } catch (err) {
        const parsed = err as Partial<ProviderError>;
        setOutputText("");
        setLatencyMs(null);
        setErrorText(parsed?.message ?? String(err));
        setErrorKind(parsed?.kind ?? null);
      } finally {
        setBusy(false);
        setLoadingModelId(null);
      }
    },
    [settings.task, autoCopy, pushHistory],
  );

  const missingModelIds = requiredModelIds.filter(
    (id) => !offlineModels.some((m) => m.id === id && m.installed),
  );
  const missingModelNames = missingModelIds.map(
    (id) => MODEL_SHORT_NAMES[id] ?? id,
  );
  const activeRequiredDownload = requiredModelIds
    .map((id) => downloadProgress[id])
    .find((p) => p?.state === "downloading");
  const isAnyRequiredDownloading =
    downloadingBatch ||
    Boolean(activeRequiredDownload) ||
    offlineModels.some(
      (m) => requiredModelIds.includes(m.id) && m.downloading,
    );

  const handleDownloadMissingModels = async () => {
    if (isAnyRequiredDownloading || missingModelIds.length === 0) return;
    cancelDownloadBatchRef.current = false;
    setDownloadingBatch(true);
    setErrorText("");
    setErrorKind(null);
    const idsToFetch = [...missingModelIds];
    try {
      for (const modelId of idsToFetch) {
        if (cancelDownloadBatchRef.current) break;
        await invoke("download_offline_model", { modelId });
        await refreshModelPresence();
      }
    } catch (err) {
      const msg = String(err);
      if (!msg.toLowerCase().includes("cancelled")) {
        setErrorText(msg);
        setErrorKind("download");
      }
    } finally {
      setDownloadingBatch(false);
      await refreshModelPresence();
    }
  };

  const handleVoiceButtonClick = async () => {
    if (voiceState === "transcribing") return;

    if (voiceState === "idle") {
      setErrorText("");
      setErrorKind(null);
      try {
        await invoke("start_voice_recording");
        setVoiceState("recording");
      } catch (err) {
        const msg = String(err);
        setErrorText(msg);
        setErrorKind(
          msg.includes("Missing offline voice model")
            ? "voiceModelNotInstalled"
            : null,
        );
      }
      return;
    }

    setVoiceState("transcribing");
    const t0 = performance.now();
    try {
      const res = await invoke<VoiceDictationResult>(
        "stop_voice_recording_and_transcribe",
        {
          langHint: currentTask.dictateOnly
            ? "en"
            : (settings.voiceLanguage ?? "auto"),
          translateWithTask:
            currentTask.usesTranslate || Boolean(currentTask.dictateOnly),
        },
      );
      const elapsed = Math.max(1, Math.round(performance.now() - t0));
      setInputText(res.transcript);
      if (!res.transcript.trim()) {
        setStatusOverride("No speech detected");
        setTimeout(() => setStatusOverride(null), 2500);
      } else if (
        (currentTask.usesTranslate || currentTask.dictateOnly) &&
        res.convertedText
      ) {
        const corrKey = settings.corrections
          .map((r) => `${r.from}=>${r.to}`)
          .join("|");
        lastAutoConverted.current = `${settings.task}:${corrKey}:${res.transcript}`;
        setOutputText(res.convertedText);
        setLatencyMs(elapsed);
        pushHistory(res.transcript, res.convertedText, settings.task, elapsed);
      }
    } catch (err) {
      const msg = String(err);
      setErrorText(msg);
      setErrorKind(
        msg.includes("Missing offline voice model")
          ? "voiceModelNotInstalled"
          : null,
      );
    } finally {
      setVoiceState("idle");
    }
  };

  const handleCancelVoice = async () => {
    if (voiceState !== "recording") return;
    try {
      await invoke("cancel_voice_recording");
    } catch {
      // ignore cancel errors
    }
    setVoiceState("idle");
  };

  const handleCancelMissingDownload = async (modelId: string) => {
    cancelDownloadBatchRef.current = true;
    try {
      await invoke("cancel_offline_download", { modelId });
    } catch {
      // ignore cancel errors
    }
  };

  useEffect(() => {
    if (
      errorKind === "voiceModelNotInstalled" &&
      offlineModels.some((m) => m.category === "voice" && m.installed)
    ) {
      setErrorText("");
      setErrorKind(null);
    }
  }, [errorKind, offlineModels]);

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
    const key = `${settings.task}:${corrKey}:${inputText}`;
    if (lastAutoConverted.current === key) return;

    const timer = setTimeout(() => {
      lastAutoConverted.current = key;
      void runConvert(inputText, false);
    }, 600);
    return () => clearTimeout(timer);
  }, [
    inputText,
    settings.autoConvert,
    settings.task,
    settings.corrections,
    runConvert,
  ]);

  useEffect(() => {
    setCopiedError(false);
  }, [errorText]);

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

  const handleCopyError = async () => {
    if (!errorText) return;
    try {
      await navigator.clipboard.writeText(errorText);
      setCopiedError(true);
      setTimeout(() => setCopiedError(false), 1500);
    } catch {
      setStatusOverride("Clipboard copy failed");
      setTimeout(() => setStatusOverride(null), 2000);
    }
  };

  const handlePaste = async () => {
    try {
      const clip = await navigator.clipboard.readText();
      if (clip) {
        setInputText(clip);
        setErrorText("");
        setErrorKind(null);
      }
    } catch {
      setStatusOverride("Clipboard read failed");
      setTimeout(() => setStatusOverride(null), 2000);
    }
  };

  const handleLoadHistoryEntry = (entry: HistoryEntry) => {
    void persistSettings({ ...settings, task: entry.task });
    setInputText(entry.sourceText);
    setOutputText(entry.outputText);
    setLatencyMs(entry.latencyMs);
    setErrorText("");
    setErrorKind(null);
    setActiveNav("converter");
  };

  const plannedEngineLabel = !currentTask.supportsOffline
    ? "Offline · Translation not yet available"
    : missingModelIds.length === 0
      ? `Offline · ${autoModelName}`
      : "Offline · Model not installed";

  const activeEngineLabel = lastResultInfo
    ? formatEngineLabel(lastResultInfo.providerUsed)
    : plannedEngineLabel;

  const statusText = loadingModelId
    ? "Loading model..."
    : statusOverride ??
      (lastResultInfo && lastResultInfo.chunkCount > 1
        ? `${currentTask.shortLabel} · ${activeEngineLabel} (${lastResultInfo.chunkCount} chunks)`
        : currentTask.dictateOnly
          ? `${currentTask.shortLabel} · Dictate`
          : `${currentTask.shortLabel} · ${currentTask.actionLabel}`);

  const totalMissingCount = offlineModels.filter((m) => !m.installed).length;

  return (
    <div className="app-shell">
      <TitleBar
        models={offlineModels}
        history={history}
        onSelectTask={handleTaskChange}
        onNavigate={setActiveNav}
        onLoadHistoryEntry={handleLoadHistoryEntry}
      />

      <div className="shell-body">
        <aside
          className={`shell-sidebar ${sidebarCollapsed ? "is-collapsed" : ""}`}
          aria-label="Application navigation"
        >
          <nav className="sidebar-nav-group">
            <button
              type="button"
              title="Converter"
              aria-current={activeNav === "converter" ? "page" : undefined}
              className={`sidebar-nav-btn ${activeNav === "converter" ? "is-active" : ""}`}
              onClick={() => {
                setActiveNav("converter");
                void refreshModelPresence();
              }}
            >
              <span className="nav-indicator" aria-hidden="true" />
              <ConverterNavIcon className="nav-icon" />
              {!sidebarCollapsed && (
                <span className="sidebar-label">Converter</span>
              )}
            </button>

            <button
              type="button"
              title="Voice Dictation"
              aria-current={activeNav === "dictation" ? "page" : undefined}
              className={`sidebar-nav-btn ${activeNav === "dictation" ? "is-active" : ""}`}
              onClick={() => setActiveNav("dictation")}
            >
              <span className="nav-indicator" aria-hidden="true" />
              <MicIcon className="nav-icon" />
              {!sidebarCollapsed && (
                <span className="sidebar-label">Voice Dictation</span>
              )}
            </button>

            <button
              type="button"
              title="History"
              aria-current={activeNav === "history" ? "page" : undefined}
              className={`sidebar-nav-btn ${activeNav === "history" ? "is-active" : ""}`}
              onClick={() => setActiveNav("history")}
            >
              <span className="nav-indicator" aria-hidden="true" />
              <HistoryIcon className="nav-icon" />
              {!sidebarCollapsed && (
                <span className="sidebar-label">History</span>
              )}
              {!sidebarCollapsed && history.length > 0 && (
                <span className="sidebar-count-pill">{history.length}</span>
              )}
            </button>

            <button
              type="button"
              title="Offline Models"
              aria-current={activeNav === "models" ? "page" : undefined}
              className={`sidebar-nav-btn ${activeNav === "models" ? "is-active" : ""}`}
              onClick={() => {
                setActiveNav("models");
                void refreshModelPresence();
              }}
            >
              <span className="nav-indicator" aria-hidden="true" />
              <ModelsCubeIcon className="nav-icon" />
              {!sidebarCollapsed && (
                <span className="sidebar-label">Offline Models</span>
              )}
              {!sidebarCollapsed &&
                currentTask.supportsOffline &&
                missingModelIds.length > 0 && (
                  <span
                    className="sidebar-alert-dot"
                    title={`${missingModelIds.length} needed model(s) not installed`}
                  />
                )}
            </button>
          </nav>

          <div className="sidebar-bottom-group">
            <button
              type="button"
              title={
                resolvedTheme === "dark"
                  ? "Switch to Light Mode"
                  : "Switch to Dark Mode"
              }
              aria-label="Toggle color theme"
              className="sidebar-nav-btn"
              onClick={handleToggleThemeQuick}
            >
              <span className="nav-indicator" aria-hidden="true" />
              {resolvedTheme === "dark" ? (
                <SunIcon className="nav-icon" />
              ) : (
                <MoonIcon className="nav-icon" />
              )}
              {!sidebarCollapsed && (
                <span className="sidebar-label">
                  {resolvedTheme === "dark" ? "Light Mode" : "Dark Mode"}
                </span>
              )}
            </button>

            <button
              type="button"
              title={sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"}
              aria-label={
                sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"
              }
              aria-expanded={!sidebarCollapsed}
              className="sidebar-nav-btn"
              onClick={() => setSidebarCollapsed((c) => !c)}
            >
              <span className="nav-indicator" aria-hidden="true" />
              <SidebarCollapseIcon
                className={`nav-icon collapse-svg ${sidebarCollapsed ? "is-rotated" : ""}`}
              />
              {!sidebarCollapsed && (
                <span className="sidebar-label">Collapse</span>
              )}
            </button>

            <button
              type="button"
              title="Settings"
              aria-current={activeNav === "settings" ? "page" : undefined}
              className={`sidebar-nav-btn ${activeNav === "settings" ? "is-active" : ""}`}
              onClick={() => setActiveNav("settings")}
            >
              <span className="nav-indicator" aria-hidden="true" />
              <SettingsIcon className="nav-icon" />
              {!sidebarCollapsed && (
                <span className="sidebar-label">Settings</span>
              )}
              {!sidebarCollapsed &&
                totalMissingCount === offlineModels.length &&
                offlineModels.length > 0 && <span className="sr-only" />}
            </button>
          </div>
        </aside>

        <main className="shell-main">
          {activeNav === "converter" && (
            <section className="shell-view converter-view">
              {/* Top Language & Action Row */}
              <div className="converter-toolbar">
                <div className="converter-lang-pair">
                  <CustomSelect<LangEndpoint>
                    id="shell-source-lang"
                    ariaLabel="Source language"
                    value={currentTask.sourceEndpoint}
                    options={LANG_ENDPOINTS}
                    onChange={handleSourceChange}
                    className="lang-select"
                  />

                  <button
                    type="button"
                    className="fluent-btn swap-icon-btn"
                    onClick={handleSwap}
                    disabled={!currentTask.swapTo}
                    title={
                      currentTask.swapTo
                        ? "Swap direction"
                        : "Swap not available for this mode"
                    }
                    aria-label="Swap languages"
                  >
                    <SwapIcon className="win-icon" />
                  </button>

                  <CustomSelect<LangEndpoint>
                    id="shell-target-lang"
                    ariaLabel="Target language"
                    value={currentTask.targetEndpoint}
                    options={LANG_ENDPOINTS.filter((o) =>
                      validTargets.includes(o.value),
                    )}
                    onChange={handleTargetChange}
                    className="lang-select"
                  />
                </div>

                <div className="converter-action-right">
                  <span
                    className="auto-model-caption"
                    title={`Model: ${autoModelName} (Auto)`}
                  >
                    Model: {autoModelName} (Auto)
                  </span>
                  <div className="action-select-wrap">
                    <span className="action-label">Action</span>
                    <CustomSelect<ConversionMode>
                      id="shell-task-mode"
                      ariaLabel="Conversion action"
                      value={
                        currentTask.usesTranslate
                          ? "translate"
                          : "transliterate"
                      }
                      options={[
                        {
                          value: "transliterate",
                          label:
                            currentTask.sourceEndpoint === "english"
                              ? "Dictate"
                              : "Transliterate",
                        },
                        { value: "translate", label: "Translate" },
                      ]}
                      onChange={handleActionChange}
                      className="action-select"
                    />
                  </div>
                </div>
              </div>

              {/* Dual-Pane Editor */}
              <div className="panes-grid">
                {/* Input Card */}
                <article className="fluent-card pane-card">
                  <header className="pane-card-header">
                    <label htmlFor="input-box" className="pane-header-title">
                      INPUT · {currentTask.sourceTag.toUpperCase()}
                    </label>
                    <div className="pane-header-right">
                      <span className="mono-sm char-count">
                        {inputText.length}{" "}
                        {inputText.length === 1 ? "char" : "chars"}
                        {inputText.length > 1000 ? " · chunked" : ""}
                      </span>
                      <button
                        type="button"
                        className="clear-link-btn"
                        disabled={
                          busy || (!inputText && !outputText && !errorText)
                        }
                        onClick={() => {
                          setInputText("");
                          setOutputText("");
                          setErrorText("");
                          setErrorKind(null);
                          setLatencyMs(null);
                          setLastResultInfo(null);
                        }}
                      >
                        Clear
                      </button>
                    </div>
                  </header>

                  <div className="pane-textarea-wrap">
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
                  </div>

                  <footer className="pane-card-footer">
                    <div className="footer-voice-controls">
                      <button
                        type="button"
                        className={`fluent-btn footer-voice-btn ${
                          voiceState === "recording" ? "is-recording" : ""
                        }`}
                        disabled={voiceState === "transcribing"}
                        onClick={() => void handleVoiceButtonClick()}
                      >
                        {voiceState === "recording" ? (
                          <span className="voice-dot-live" aria-hidden="true" />
                        ) : (
                          <MicIcon className="win-icon-sm accent-icon" />
                        )}
                        <span>
                          {voiceState === "recording"
                            ? "Stop & Transcribe"
                            : voiceState === "transcribing"
                              ? "Transcribing..."
                              : "Voice to Text"}
                        </span>
                      </button>
                      {voiceState === "recording" && (
                        <button
                          type="button"
                          className="fluent-btn footer-voice-btn"
                          onClick={() => void handleCancelVoice()}
                        >
                          Cancel
                        </button>
                      )}
                    </div>

                    <button
                      type="button"
                      className="auto-convert-chip"
                      onClick={() =>
                        void persistSettings({
                          ...settings,
                          autoConvert: !settings.autoConvert,
                        })
                      }
                      title="Toggle automatic conversion while typing"
                    >
                      Auto-convert {settings.autoConvert ? "on" : "off"}
                    </button>
                  </footer>
                </article>

                {/* Output Card */}
                <article className="fluent-card pane-card">
                  <header className="pane-card-header">
                    <label htmlFor="output-box" className="pane-header-title">
                      OUTPUT · {currentTask.targetTag.toUpperCase()}
                    </label>
                    <button
                      type="button"
                      className="fluent-btn copy-card-btn"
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
                  </header>

                  <div className="pane-textarea-wrap">
                    <textarea
                      id="output-box"
                      readOnly
                      placeholder="Converted text will appear here..."
                      value={outputText}
                    />
                  </div>

                  <footer className="pane-card-footer">
                    <span>{activeEngineLabel}</span>
                    <span className="mono-sm">
                      {latencyMs !== null ? `${latencyMs} ms` : "—"}
                    </span>
                  </footer>
                </article>
              </div>

              {/* Notice Strip when missing model, error, pending task, or URL note */}
              {(errorText ||
                !currentTask.supportsOffline ||
                isAnyRequiredDownloading ||
                missingModelIds.length > 0 ||
                (lastResultInfo?.containsUrlOrEmail &&
                  currentTask.usesTranslate)) && (
                <div className="converter-notice-wrap">
                  {errorText && !isAnyRequiredDownloading ? (
                    <div className="notice-pill notice-err" role="alert">
                      <span className="notice-text" title={errorText}>
                        {errorText}
                      </span>
                      <div className="notice-actions">
                        <button
                          type="button"
                          className="notice-copy-btn"
                          onClick={() => void handleCopyError()}
                          title="Copy full error message"
                        >
                          {copiedError ? (
                            <CheckIcon className="win-icon-sm" />
                          ) : (
                            <CopyIcon className="win-icon-sm" />
                          )}
                          <span>{copiedError ? "Copied" : "Copy Error"}</span>
                        </button>
                        {currentTask.supportsOffline &&
                          errorKind === "modelNotInstalled" &&
                          missingModelIds.length > 0 && (
                            <>
                              <button
                                type="button"
                                className="notice-link"
                                onClick={() => void handleDownloadMissingModels()}
                              >
                                Download now
                              </button>
                              <button
                                type="button"
                                className="notice-link"
                                onClick={() => setActiveNav("models")}
                              >
                                Offline Models →
                              </button>
                            </>
                          )}
                        {errorKind === "voiceModelNotInstalled" && (
                          <button
                            type="button"
                            className="notice-link"
                            onClick={() => setActiveNav("models")}
                          >
                            Offline Models →
                          </button>
                        )}
                      </div>
                    </div>
                  ) : !currentTask.supportsOffline ? (
                    <div className="notice-pill notice-subtle">
                      <span className="notice-text">
                        Offline English → Hindi translation is not available
                        yet.
                      </span>
                    </div>
                  ) : isAnyRequiredDownloading ? (
                    <div className="notice-pill">
                      <span className="notice-text">
                        {activeRequiredDownload
                          ? `Downloading ${MODEL_SHORT_NAMES[activeRequiredDownload.modelId] ?? activeRequiredDownload.modelId}… ${Math.round(activeRequiredDownload.percent)}% (${formatMb(activeRequiredDownload.bytesDownloaded)} / ${formatMb(activeRequiredDownload.totalBytes)})`
                          : `Preparing download for ${missingModelNames.join(" & ")}…`}
                      </span>
                      {activeRequiredDownload && (
                        <button
                          type="button"
                          className="notice-link"
                          onClick={() =>
                            void handleCancelMissingDownload(
                              activeRequiredDownload.modelId,
                            )
                          }
                        >
                          Cancel
                        </button>
                      )}
                      <button
                        type="button"
                        className="notice-link"
                        onClick={() => setActiveNav("models")}
                      >
                        Offline Models →
                      </button>
                    </div>
                  ) : missingModelIds.length > 0 ? (
                    <div className="notice-pill">
                      <span className="notice-text">
                        Missing {missingModelNames.join(" & ")} for offline{" "}
                        {currentTask.shortLabel}.
                      </span>
                      <button
                        type="button"
                        className="notice-link"
                        onClick={() => void handleDownloadMissingModels()}
                      >
                        Download now
                      </button>
                      <button
                        type="button"
                        className="notice-link"
                        onClick={() => setActiveNav("models")}
                      >
                        Offline Models →
                      </button>
                    </div>
                  ) : (
                    <div className="notice-pill notice-subtle">
                      <span className="notice-text">
                        Note: Input contains a URL or email — offline
                        translation may alter links or addresses.
                      </span>
                    </div>
                  )}
                </div>
              )}

              {/* Bottom Action Row */}
              <div className="bottom-action-row">
                <div className="bottom-utilities">
                  <button
                    type="button"
                    className="fluent-btn utility-btn"
                    onClick={() => void handlePaste()}
                  >
                    <PasteIcon className="win-icon-sm" />
                    <span>Paste</span>
                  </button>

                  <label className="autocopy-pill">
                    <input
                      type="checkbox"
                      className="fluent-switch small"
                      checked={autoCopy}
                      onChange={(e) => setAutoCopy(e.target.checked)}
                    />
                    <span>Auto-copy output</span>
                  </label>
                </div>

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
                      <span>
                        {loadingModelId ? "Loading model..." : "Converting..."}
                      </span>
                    </span>
                  ) : (
                    <>
                      <span>Convert</span>
                      <kbd className="btn-kbd">Ctrl+↵</kbd>
                    </>
                  )}
                </button>
              </div>
            </section>
          )}

          {activeNav === "dictation" && (
            <VoiceDictationView
              settings={settings}
              models={offlineModels}
              systemSpecs={systemSpecs}
              onUpdateSettings={persistSettings}
              onOpenSettings={() => setActiveNav("settings")}
              onOpenModels={() => setActiveNav("models")}
              onUseInConverter={(transcript, convertedText) => {
                setInputText(transcript);
                if (currentTask.usesTranslate && convertedText) {
                  const corrKey = settings.corrections
                    .map((r) => `${r.from}=>${r.to}`)
                    .join("|");
                  lastAutoConverted.current = `${settings.task}:${corrKey}:${transcript}`;
                  setOutputText(convertedText);
                } else {
                  setOutputText("");
                }
                setErrorText("");
                setErrorKind(null);
                setActiveNav("converter");
              }}
            />
          )}

          {activeNav === "history" && (
            <HistoryView
              entries={history}
              onClearAll={() => setHistory([])}
              onDeleteEntry={(id) =>
                setHistory((prev) => prev.filter((item) => item.id !== id))
              }
              onReuseEntry={handleLoadHistoryEntry}
            />
          )}

          {activeNav === "models" && (
            <OfflineModelsView
              settings={settings}
              models={offlineModels}
              systemSpecs={systemSpecs}
              onRefreshModels={refreshModelPresence}
              onUpdateSettings={persistSettings}
            />
          )}

          {activeNav === "settings" && (
            <SettingsView
              settings={settings}
              models={offlineModels}
              onUpdateSettings={persistSettings}
              onOpenModels={() => setActiveNav("models")}
              onOpenSetupWizard={() => setShowSetupWizard(true)}
            />
          )}
        </main>
      </div>

      <footer className="statusbar">
        <span>
          {activeNav === "settings"
            ? "Preferences saved automatically"
            : statusText}
        </span>
        <span className="shortcut-hint mono-sm">
          Mini Bar: {settings.floatingHotkey} · Voice:{" "}
          {settings.voiceHotkey ?? "Ctrl+Alt+Space"}
        </span>
      </footer>

      {showSetupWizard && (
        <SetupWizard
          settings={settings}
          models={offlineModels}
          systemSpecs={systemSpecs}
          downloadProgress={downloadProgress}
          onUpdateSettings={persistSettings}
          onRefreshModels={refreshModelPresence}
          onOpenModels={() => setActiveNav("models")}
          onClose={() => setShowSetupWizard(false)}
        />
      )}
    </div>
  );
}
