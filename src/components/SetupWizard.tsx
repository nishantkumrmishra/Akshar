import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import CustomSelect, { SelectOption } from "./CustomSelect";
import { CheckIcon, CopyIcon, MicIcon } from "./WinIcons";
import {
  AppSettings,
  ConversionTask,
  DownloadProgressEvent,
  HotkeyMode,
  isEnglishDictationTask,
  MicrophoneDevice,
  ModelStatus,
  resolveActiveTranslateModelId,
  resolveActiveVoiceModelId,
  resolveFastEnglishVoiceModelId,
  SystemSpecs,
} from "../types";

interface SetupWizardProps {
  settings: AppSettings;
  models: ModelStatus[];
  systemSpecs: SystemSpecs | null;
  downloadProgress: Record<string, DownloadProgressEvent>;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onRefreshModels: () => Promise<void>;
  onOpenModels: () => void;
  onClose: () => void;
}

const STEPS = [
  { id: 0, label: "Preferences" },
  { id: 1, label: "Microphone" },
  { id: 2, label: "Offline Models" },
];

const TASK_LABELS: Record<ConversionTask, string> = {
  "hinglish-to-hindi": "Hinglish → Hindi (Transliterate)",
  "hindi-to-hinglish": "Hindi → Hinglish (Transliterate)",
  "english-to-hindi": "English → Hindi (Translate)",
  "hindi-to-english": "Hindi → English (Translate)",
  "hinglish-to-english": "Hinglish → English (Translate)",
  "english-dictate": "English (Live Dictation · Auto-Punct)",
  "english-dictate-raw": "English (Live Dictation · No Punct)",
};

const VOICE_BAR_LEVELS = [0.22, 0.42, 0.62, 0.8, 0.94];

function formatMbValue(bytes: number): string {
  return (bytes / 1_000_000).toFixed(1);
}

function ShieldIcon() {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.4"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="setup-shield-svg"
    >
      <path d="M8 1.5L13.5 3.7V7.6C13.5 11.1 11.15 13.75 8 14.7C4.85 13.75 2.5 11.1 2.5 7.6V3.7L8 1.5Z" />
    </svg>
  );
}

export default function SetupWizard({
  settings,
  models,
  systemSpecs,
  downloadProgress,
  onUpdateSettings,
  onRefreshModels,
  onOpenModels,
  onClose,
}: SetupWizardProps) {
  const [step, setStep] = useState<number>(0);

  // Step 2: Microphone & sensitivity state
  const [devices, setDevices] = useState<MicrophoneDevice[]>([]);
  const [loadingDevices, setLoadingDevices] = useState<boolean>(false);
  const [deviceError, setDeviceError] = useState<string>("");
  const [testingMic, setTestingMic] = useState<boolean>(false);
  const [micLevel, setMicLevel] = useState<number>(0);
  const [micError, setMicError] = useState<string>("");
  const [sensitivityDraft, setSensitivityDraft] = useState<number>(
    settings.micSensitivity ?? 1.0,
  );
  const [copiedErrorKey, setCopiedErrorKey] = useState<
    "device" | "mic" | "download" | null
  >(null);

  const testingMicRef = useRef<boolean>(false);
  testingMicRef.current = testingMic;
  const sensTimerRef = useRef<number | null>(null);

  // Step 3: Model selection & batch download state
  const defaultTranslateDir: "en-hi" | "hi-en" =
    settings.task === "hindi-to-english" || settings.task === "hinglish-to-english"
      ? "hi-en"
      : "en-hi";
  const resolvedDefaultTranslateId = resolveActiveTranslateModelId(
    defaultTranslateDir,
    settings,
    models,
    systemSpecs?.tier,
  );
  const [chosenTranslateId, setChosenTranslateId] = useState<string>(
    resolvedDefaultTranslateId,
  );
  const [userPickedTranslate, setUserPickedTranslate] = useState<boolean>(false);

  const [downloadingBatch, setDownloadingBatch] = useState<boolean>(false);
  const [batchQueue, setBatchQueue] = useState<{
    ids: string[];
    totalBytes: number;
    completedBytes: number;
    startedAt: number;
  } | null>(null);
  const [dlError, setDlError] = useState<string>("");
  const cancelBatchRef = useRef<boolean>(false);

  useEffect(() => {
    setSensitivityDraft(settings.micSensitivity ?? 1.0);
  }, [settings.micSensitivity]);

  useEffect(() => {
    if (!userPickedTranslate) {
      setChosenTranslateId(resolvedDefaultTranslateId);
      return;
    }
    const stillExists = models.some(
      (m) => m.category === "translate" && m.id === chosenTranslateId,
    );
    if (!stillExists) {
      setChosenTranslateId(resolvedDefaultTranslateId);
    }
  }, [models, chosenTranslateId, resolvedDefaultTranslateId, userPickedTranslate]);

  const refreshDevices = useCallback(async () => {
    setLoadingDevices(true);
    setDeviceError("");
    try {
      const list = await invoke<MicrophoneDevice[]>("list_microphones");
      setDevices(list);
    } catch (err) {
      setDeviceError(String(err));
      setDevices([]);
    } finally {
      setLoadingDevices(false);
    }
  }, []);

  useEffect(() => {
    void refreshDevices();
  }, [refreshDevices]);

  const stopMicTest = useCallback(async () => {
    if (!testingMicRef.current) return;
    setTestingMic(false);
    setMicLevel(0);
    try {
      await invoke("cancel_voice_recording");
    } catch {
      // ignore cancel errors
    }
  }, []);

  const startMicTest = useCallback(
    async (deviceName: string | null, sensitivity: number) => {
      setMicError("");
      try {
        await invoke("start_mic_test", { deviceName, sensitivity });
        setTestingMic(true);
      } catch (err) {
        setTestingMic(false);
        setMicLevel(0);
        setMicError(String(err));
      }
    },
    [],
  );

  useEffect(() => {
    if (!testingMic) {
      setMicLevel(0);
      return;
    }
    let active = true;
    const timer = window.setInterval(() => {
      invoke<number>("get_voice_level")
        .then((lvl) => {
          if (active) setMicLevel(Math.min(1, Math.max(0, lvl)));
        })
        .catch((err) => {
          if (!active) return;
          setMicError(String(err));
          setTestingMic(false);
          setMicLevel(0);
          void invoke("cancel_voice_recording").catch(() => {});
        });
    }, 80);

    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [testingMic]);

  // Stop mic test when leaving step 1 or unmounting
  useEffect(() => {
    if (step !== 1 && testingMicRef.current) {
      void stopMicTest();
    }
  }, [step, stopMicTest]);

  useEffect(() => {
    return () => {
      if (sensTimerRef.current !== null) {
        window.clearTimeout(sensTimerRef.current);
      }
      if (testingMicRef.current) {
        void invoke("cancel_voice_recording").catch(() => {});
      }
    };
  }, []);

  const isEnglishDictate = isEnglishDictationTask(settings.task);
  const textModels = useMemo(
    () => models.filter((m) => m.category === "text"),
    [models],
  );
  const voiceModels = useMemo(
    () =>
      models.filter(
        (m) =>
          m.category === "voice" &&
          (isEnglishDictate || m.id !== "moonshine-base-onnx"),
      ),
    [models, isEnglishDictate],
  );
  const translateModels = useMemo(
    () => models.filter((m) => m.category === "translate"),
    [models],
  );

  const selectedTextId =
    settings.selectedTextModel &&
    textModels.some((m) => m.id === settings.selectedTextModel)
      ? settings.selectedTextModel
      : textModels[0]?.id ?? "indic-transliterate-onnx";

  const selectedVoiceId = isEnglishDictate
    ? resolveFastEnglishVoiceModelId(settings, models, systemSpecs?.tier)
    : resolveActiveVoiceModelId(settings, models, systemSpecs?.tier);

  const selectedTextModel = textModels.find((m) => m.id === selectedTextId);
  const selectedVoiceModel = voiceModels.find((m) => m.id === selectedVoiceId);
  const selectedTranslateModel = translateModels.find(
    (m) => m.id === chosenTranslateId,
  );

  const selectedModelsList = [
    selectedTextModel,
    selectedVoiceModel,
    selectedTranslateModel,
  ].filter((m): m is ModelStatus => Boolean(m));

  const totalSelectedBytes = selectedModelsList.reduce(
    (sum, m) => sum + m.sizeBytes,
    0,
  );
  const missingSelectedModels = selectedModelsList.filter((m) => !m.installed);
  const missingBytes = missingSelectedModels.reduce(
    (sum, m) => sum + m.sizeBytes,
    0,
  );

  // Active download telemetry (either batch or single in-flight)
  const activeProg = useMemo(() => {
    for (const m of selectedModelsList) {
      const p = downloadProgress[m.id];
      if (p?.state === "downloading") return p;
    }
    const anyActive = Object.values(downloadProgress).find(
      (p) => p?.state === "downloading",
    );
    return anyActive ?? null;
  }, [selectedModelsList, downloadProgress]);

  const activeDownloadingModel = activeProg
    ? models.find((m) => m.id === activeProg.modelId)
    : null;

  const isAnyDownloading =
    downloadingBatch ||
    Boolean(activeProg) ||
    selectedModelsList.some((m) => m.downloading);

  let batchDoneBytes = 0;
  let batchTotalBytes = missingBytes;
  if (batchQueue) {
    const activeBytes = activeProg ? activeProg.bytesDownloaded : 0;
    batchDoneBytes = Math.min(
      batchQueue.totalBytes,
      batchQueue.completedBytes + activeBytes,
    );
    batchTotalBytes = batchQueue.totalBytes;
  } else if (activeProg) {
    batchDoneBytes = activeProg.bytesDownloaded;
    batchTotalBytes = activeProg.totalBytes || activeDownloadingModel?.sizeBytes || 0;
  }

  const batchPct =
    batchTotalBytes > 0
      ? Math.min(100, Math.round((batchDoneBytes / batchTotalBytes) * 100))
      : activeProg
        ? Math.round(activeProg.percent)
        : 0;

  let speedLabel = "";
  let etaLabel = "";
  if (batchQueue && batchDoneBytes > 0 && batchTotalBytes > batchDoneBytes) {
    const elapsedSec = Math.max(0.25, (Date.now() - batchQueue.startedAt) / 1000);
    const bytesPerSec = batchDoneBytes / elapsedSec;
    const mbPerSec = bytesPerSec / 1_000_000;
    if (mbPerSec >= 0.05) {
      speedLabel = `${mbPerSec.toFixed(1)} MB/s`;
      const remSec = Math.max(
        1,
        Math.round((batchTotalBytes - batchDoneBytes) / bytesPerSec),
      );
      etaLabel =
        remSec >= 60
          ? `~${Math.ceil(remSec / 60)}m remaining`
          : `~${remSec}s remaining`;
    }
  }

  const buildFinishedSettings = (includeTranslateChoice: boolean): AppSettings => {
    const next: AppSettings = {
      ...settings,
      setupCompleted: true,
    };
    if (includeTranslateChoice && chosenTranslateId) {
      if (chosenTranslateId.includes("en-hi")) {
        next.selectedEnHiModel = chosenTranslateId;
      } else if (chosenTranslateId.includes("hi-en")) {
        next.selectedHiEnModel = chosenTranslateId;
      }
    }
    return next;
  };

  const handleFinish = async (openModelsAfter = false) => {
    if (testingMicRef.current) {
      await stopMicTest();
    }
    if (downloadingBatch && activeProg) {
      cancelBatchRef.current = true;
      await invoke("cancel_offline_download", {
        modelId: activeProg.modelId,
      }).catch(() => {});
    }
    await onUpdateSettings(
      buildFinishedSettings(Boolean(selectedTranslateModel?.installed)),
    );
    onClose();
    if (openModelsAfter) {
      onOpenModels();
    }
  };

  const handleDownloadAndFinish = async () => {
    if (isAnyDownloading) return;
    if (missingSelectedModels.length === 0) {
      await handleFinish(false);
      return;
    }
    cancelBatchRef.current = false;
    setDlError("");
    setCopiedErrorKey(null);
    setDownloadingBatch(true);

    const queueIds = missingSelectedModels.map((m) => m.id);
    const totalBytes = missingSelectedModels.reduce(
      (sum, m) => sum + m.sizeBytes,
      0,
    );
    let completed = 0;
    setBatchQueue({
      ids: queueIds,
      totalBytes,
      completedBytes: 0,
      startedAt: Date.now(),
    });

    let allOk = true;
    for (const model of missingSelectedModels) {
      if (cancelBatchRef.current) {
        allOk = false;
        break;
      }
      try {
        await invoke("download_offline_model", { modelId: model.id });
        completed += model.sizeBytes;
        setBatchQueue((prev) =>
          prev ? { ...prev, completedBytes: completed } : prev,
        );
        await onRefreshModels();
      } catch (err) {
        allOk = false;
        const msg = String(err);
        if (!msg.toLowerCase().includes("cancel")) {
          setDlError(msg);
        }
        await onRefreshModels();
        break;
      }
    }

    setDownloadingBatch(false);
    setBatchQueue(null);

    if (allOk && !cancelBatchRef.current) {
      await onUpdateSettings(buildFinishedSettings(true));
      onClose();
    }
  };

  const handleCopyError = async (
    key: "device" | "mic" | "download",
    text: string,
  ) => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setCopiedErrorKey(key);
      window.setTimeout(() => setCopiedErrorKey(null), 1500);
    } catch {
      // ignore clipboard errors
    }
  };

  // Microphone options
  const currentMicValue = settings.selectedMicrophone ?? "";
  const defaultDevice = devices.find((d) => d.isDefault);
  const micOptions: SelectOption<string>[] = [
    {
      value: "",
      label: defaultDevice
        ? `System Default (${defaultDevice.name})`
        : "System Default",
      hint: "Auto",
    },
    ...devices.map((d) => ({
      value: d.name,
      label: d.name,
      hint: d.isDefault ? "Default" : undefined,
    })),
  ];
  if (
    currentMicValue &&
    !devices.some((d) => d.name === currentMicValue)
  ) {
    micOptions.push({
      value: currentMicValue,
      label: currentMicValue,
      hint: "Disconnected",
    });
  }

  const handleSelectTranslateModel = (id: string) => {
    setUserPickedTranslate(true);
    setChosenTranslateId(id);
    if (id.includes("en-hi")) {
      void onUpdateSettings({ ...settings, selectedEnHiModel: id });
    } else if (id.includes("hi-en")) {
      void onUpdateSettings({ ...settings, selectedHiEnModel: id });
    }
  };

  const handleSensitivityChange = (nextRaw: number) => {
    const next = Math.min(3.0, Math.max(0.25, Math.round(nextRaw * 20) / 20));
    setSensitivityDraft(next);
    if (testingMic) {
      void invoke("set_voice_sensitivity", { sensitivity: next }).catch(
        () => {},
      );
    }
    if (sensTimerRef.current !== null) {
      window.clearTimeout(sensTimerRef.current);
    }
    sensTimerRef.current = window.setTimeout(() => {
      sensTimerRef.current = null;
      void onUpdateSettings({ ...settings, micSensitivity: next });
    }, 140);
  };

  const isLightSelected = settings.theme !== "dark";
  const ramSummary = systemSpecs
    ? `${Math.round(systemSpecs.totalRamGb)} GB RAM · Ready`
    : "Local Runtime · Ready";
  const pctGain = Math.round(sensitivityDraft * 100);
  const meterPct = Math.round(Math.min(1, micLevel * 1.15) * 100);
  const voiceHotkey = settings.voiceHotkey?.trim() || "Ctrl+Alt+Space";

  const lockedVoiceLang: "en" | "hi" | null =
    settings.task === "english-to-hindi" || isEnglishDictate
      ? "en"
      : settings.task === "hindi-to-english" ||
          settings.task === "hindi-to-hinglish"
        ? "hi"
        : null;
  const effectiveVoiceLang = lockedVoiceLang ?? (settings.voiceLanguage ?? "auto");
  const voiceLangOptions: SelectOption<string>[] = lockedVoiceLang
    ? [
        {
          value: lockedVoiceLang,
          label:
            lockedVoiceLang === "en"
              ? `English (from ${TASK_LABELS[settings.task]})`
              : "Hindi (from Hindi source mode)",
        },
      ]
    : [
        {
          value: "auto",
          label: "Auto-detect (Hinglish / Hindi / English)",
        },
        { value: "hi", label: "Hindi" },
        { value: "en", label: "English" },
      ];

  return (
    <div
      className="setup-overlay"
      role="dialog"
      aria-modal="true"
      aria-labelledby="setup-wizard-title"
    >
      <div className="fluent-card setup-dialog">
        {/* Left Navigation Sidebar */}
        <aside className="setup-sidebar">
          <div className="setup-brand">
            <h2 id="setup-wizard-title" className="setup-brand-title">
              Akshar
            </h2>
            <p className="setup-brand-sub">First-time setup</p>
          </div>

          <nav className="setup-nav" aria-label="Setup steps">
            {STEPS.map((s) => {
              const isActive = step === s.id;
              return (
                <button
                  key={s.id}
                  type="button"
                  disabled={isAnyDownloading}
                  className={`setup-nav-btn ${isActive ? "is-active" : ""}`}
                  onClick={() => setStep(s.id)}
                >
                  <span className="setup-nav-bar" aria-hidden="true" />
                  <span className="setup-nav-num">{s.id + 1}</span>
                  <span className="setup-nav-label">{s.label}</span>
                </button>
              );
            })}
          </nav>

          <div className="setup-sidebar-foot">
            <div className="setup-privacy-head">
              <ShieldIcon />
              <span>100% Local &amp; Private</span>
            </div>
            <p className="setup-privacy-desc">
              Runs offline on ONNX after initial model download.
            </p>
            <div className="setup-ram-line mono-sm">{ramSummary}</div>
          </div>
        </aside>

        {/* Right Content & Footer */}
        <div className="setup-main">
          <div className="setup-content">
            {step === 0 && (
              <div className="setup-step-panel">
                <div className="setup-step-head">
                  <h3 className="setup-step-title">Choose your preferences</h3>
                  <p className="setup-step-sub">
                    You can change these anytime in Settings.
                  </p>
                </div>

                <div className="setup-field">
                  <span className="setup-field-label">Appearance</span>
                  <div className="setup-theme-grid">
                    <button
                      type="button"
                      className={`setup-theme-card ${isLightSelected ? "is-selected" : ""}`}
                      onClick={() =>
                        void onUpdateSettings({ ...settings, theme: "light" })
                      }
                    >
                      <span
                        className="setup-theme-thumb is-light"
                        aria-hidden="true"
                      >
                        <span className="thumb-accent" />
                        <span className="thumb-line" />
                      </span>
                      <span className="setup-theme-copy">
                        <strong>Light</strong>
                        <small>Neutral white</small>
                      </span>
                    </button>

                    <button
                      type="button"
                      className={`setup-theme-card ${!isLightSelected ? "is-selected" : ""}`}
                      onClick={() =>
                        void onUpdateSettings({ ...settings, theme: "dark" })
                      }
                    >
                      <span
                        className="setup-theme-thumb is-dark"
                        aria-hidden="true"
                      >
                        <span className="thumb-accent" />
                        <span className="thumb-line" />
                      </span>
                      <span className="setup-theme-copy">
                        <strong>Dark</strong>
                        <small>Charcoal gray</small>
                      </span>
                    </button>
                  </div>
                </div>

                <div className="setup-field">
                  <label
                    htmlFor="wizard-task-select"
                    className="setup-field-label"
                  >
                    Default Conversion Mode
                  </label>
                  <CustomSelect<ConversionTask>
                    id="wizard-task-select"
                    ariaLabel="Default Conversion Mode"
                    value={settings.task}
                    options={(Object.keys(TASK_LABELS) as ConversionTask[]).map(
                      (id) => ({
                        value: id,
                        label: TASK_LABELS[id],
                      }),
                    )}
                    onChange={(task) =>
                      void onUpdateSettings({ ...settings, task })
                    }
                    className="settings-select-full"
                  />
                </div>

                <div className="setup-field">
                  <label
                    htmlFor="wizard-hotkey-mode"
                    className="setup-field-label"
                  >
                    Global Shortcut Mode ({voiceHotkey})
                  </label>
                  <CustomSelect<HotkeyMode>
                    id="wizard-hotkey-mode"
                    ariaLabel="Global Shortcut Mode"
                    value={settings.hotkeyMode}
                    options={[
                      { value: "hold", label: "Hold to trigger" },
                      { value: "toggle", label: "Press to toggle on / off" },
                    ]}
                    onChange={(hotkeyMode) =>
                      void onUpdateSettings({ ...settings, hotkeyMode })
                    }
                    className="settings-select-full"
                  />
                </div>
              </div>
            )}

            {step === 1 && (
              <div className="setup-step-panel">
                <div className="setup-step-head">
                  <h3 className="setup-step-title">Set up voice dictation</h3>
                  <p className="setup-step-sub">
                    Select your microphone and verify your input level.
                  </p>
                </div>

                <div className="setup-field">
                  <div className="setup-label-row">
                    <label
                      htmlFor="wizard-mic-select"
                      className="setup-field-label"
                    >
                      Input Device
                    </label>
                    <button
                      type="button"
                      className="clear-link-btn"
                      disabled={loadingDevices}
                      onClick={() => void refreshDevices()}
                    >
                      {loadingDevices ? "Refreshing..." : "Refresh"}
                    </button>
                  </div>
                  <CustomSelect<string>
                    id="wizard-mic-select"
                    ariaLabel="Input Device"
                    value={currentMicValue}
                    options={micOptions}
                    onChange={(val) => {
                      const nextMic = val ? val : null;
                      void onUpdateSettings({
                        ...settings,
                        selectedMicrophone: nextMic,
                      });
                      setMicError("");
                      if (testingMic) {
                        void startMicTest(nextMic, sensitivityDraft);
                      }
                    }}
                    className="settings-select-full"
                  />
                  {deviceError && (
                    <div className="inline-error-row" role="alert">
                      <span className="feedback feedback-err">
                        {deviceError}
                      </span>
                      <button
                        type="button"
                        className="inline-copy-err-btn"
                        onClick={() =>
                          void handleCopyError("device", deviceError)
                        }
                      >
                        {copiedErrorKey === "device" ? (
                          <CheckIcon className="win-icon-sm" />
                        ) : (
                          <CopyIcon className="win-icon-sm" />
                        )}
                        <span>
                          {copiedErrorKey === "device" ? "Copied" : "Copy"}
                        </span>
                      </button>
                    </div>
                  )}
                </div>

                <div className="setup-field">
                  <label
                    htmlFor="wizard-voice-lang"
                    className="setup-field-label"
                  >
                    Spoken Language
                  </label>
                  <CustomSelect<string>
                    id="wizard-voice-lang"
                    ariaLabel="Spoken Language"
                    value={effectiveVoiceLang}
                    disabled={Boolean(lockedVoiceLang)}
                    options={voiceLangOptions}
                    onChange={(voiceLanguage) =>
                      void onUpdateSettings({ ...settings, voiceLanguage })
                    }
                    className="settings-select-full"
                  />
                </div>

                <div className="setup-mic-test-card">
                  <div className="setup-mic-test-left">
                    <button
                      type="button"
                      className={`setup-test-mic-btn ${
                        testingMic ? "is-active" : ""
                      }`}
                      onClick={() => {
                        if (testingMic) {
                          void stopMicTest();
                        } else {
                          void startMicTest(
                            settings.selectedMicrophone ?? null,
                            sensitivityDraft,
                          );
                        }
                      }}
                    >
                      <MicIcon className="win-icon-sm" />
                      <span>{testingMic ? "Stop Test" : "Test Mic"}</span>
                    </button>
                    <span className="setup-mic-test-hint">
                      {testingMic
                        ? `Speak normally · ${meterPct}%`
                        : "Click to check input level"}
                    </span>
                  </div>

                  <div
                    className="setup-mic-eq"
                    aria-label="Live microphone input level"
                  >
                    {VOICE_BAR_LEVELS.map((threshold, idx) => {
                      const active = testingMic && micLevel * 1.2 >= threshold;
                      const heightPx =
                        idx === 2 ? 18 : idx === 1 || idx === 3 ? 13 : 8;
                      return (
                        <span
                          key={idx}
                          className={`setup-mic-eq-bar ${
                            active || (!testingMic && idx < 3) ? "is-lit" : ""
                          } ${!testingMic ? "is-idle" : ""}`}
                          style={{ height: `${heightPx}px` }}
                        />
                      );
                    })}
                  </div>
                </div>

                <div className="setup-sens-row">
                  <label
                    htmlFor="wizard-mic-sensitivity"
                    className="setup-field-label"
                  >
                    Sensitivity
                  </label>
                  <input
                    id="wizard-mic-sensitivity"
                    type="range"
                    min={0.25}
                    max={3.0}
                    step={0.05}
                    value={sensitivityDraft}
                    onChange={(e) =>
                      handleSensitivityChange(Number(e.target.value))
                    }
                    className="fluent-range"
                  />
                  <span className="mono-sm accent-value setup-sens-pct">
                    {pctGain}%
                  </span>
                  {Math.abs(sensitivityDraft - 1.0) > 0.01 && (
                    <button
                      type="button"
                      className="clear-link-btn"
                      onClick={() => handleSensitivityChange(1.0)}
                    >
                      Reset
                    </button>
                  )}
                </div>

                {micError && (
                  <div className="inline-error-row" role="alert">
                    <span className="feedback feedback-err">{micError}</span>
                    <button
                      type="button"
                      className="inline-copy-err-btn"
                      onClick={() => void handleCopyError("mic", micError)}
                    >
                      {copiedErrorKey === "mic" ? (
                        <CheckIcon className="win-icon-sm" />
                      ) : (
                        <CopyIcon className="win-icon-sm" />
                      )}
                      <span>{copiedErrorKey === "mic" ? "Copied" : "Copy"}</span>
                    </button>
                  </div>
                )}
              </div>
            )}

            {step === 2 && (
              <div className="setup-step-panel">
                <div className="setup-models-top">
                  <div className="setup-step-head">
                    <h3 className="setup-step-title">
                      Select &amp; download models
                    </h3>
                    <p className="setup-step-sub">
                      Choose the local ONNX models to download for your PC.
                    </p>
                  </div>
                  <span className="mono-chip setup-total-chip">
                    {formatMbValue(totalSelectedBytes)} MB total
                  </span>
                </div>

                <div className="setup-models-table">
                  {selectedTextModel && (
                    <div className="setup-model-pick-row">
                      <div className="setup-model-pick-copy">
                        <span className="setup-model-pick-title">
                          Text Model
                        </span>
                        <small className="setup-model-pick-desc">
                          Hinglish to Devanagari transliteration
                        </small>
                      </div>
                      <CustomSelect<string>
                        id="wizard-text-model"
                        ariaLabel="Text Model"
                        value={selectedTextId}
                        menuAlign="right"
                        options={textModels.map((m) => ({
                          value: m.id,
                          label: `${m.name} (${m.sizeLabel})`,
                          hint: m.installed ? "Ready" : undefined,
                        }))}
                        onChange={(id) =>
                          void onUpdateSettings({
                            ...settings,
                            selectedTextModel: id,
                          })
                        }
                        className="setup-model-select"
                      />
                    </div>
                  )}

                  {selectedVoiceModel && (
                    <div className="setup-model-pick-row">
                      <div className="setup-model-pick-copy">
                        <span className="setup-model-pick-title">
                          Voice Model
                        </span>
                        <small className="setup-model-pick-desc">
                          {isEnglishDictate
                            ? "Fast offline English speech recognition"
                            : "Offline Hindi & English speech recognition"}
                        </small>
                      </div>
                      <CustomSelect<string>
                        id="wizard-voice-model"
                        ariaLabel="Voice Model"
                        value={selectedVoiceId}
                        menuAlign="right"
                        options={voiceModels.map((m) => ({
                          value: m.id,
                          label: `${m.name} (${m.sizeLabel})`,
                          hint: m.installed
                            ? "Ready"
                            : m.fit === "recommended"
                              ? "Recommended"
                              : undefined,
                        }))}
                        onChange={(id) => {
                          if (id !== "moonshine-base-onnx") {
                            void onUpdateSettings({
                              ...settings,
                              selectedVoiceModel: id,
                            });
                          }
                        }}
                        className="setup-model-select"
                      />
                    </div>
                  )}

                  {selectedTranslateModel && (
                    <div className="setup-model-pick-row">
                      <div className="setup-model-pick-copy">
                        <span className="setup-model-pick-title">
                          Translate Model
                        </span>
                        <small className="setup-model-pick-desc">
                          English &amp; Hindi sentence translation
                        </small>
                      </div>
                      <CustomSelect<string>
                        id="wizard-translate-model"
                        ariaLabel="Translate Model"
                        value={chosenTranslateId}
                        menuAlign="right"
                        options={translateModels.map((m) => ({
                          value: m.id,
                          label: `${m.name} (${m.sizeLabel})`,
                          hint: m.installed
                            ? "Ready"
                            : m.fit === "recommended"
                              ? "Recommended"
                              : undefined,
                        }))}
                        onChange={handleSelectTranslateModel}
                        className="setup-model-select"
                      />
                    </div>
                  )}
                </div>

                {isAnyDownloading ? (
                  <div className="setup-dl-card">
                    <div className="setup-dl-head">
                      <span className="setup-dl-title">
                        Downloading{" "}
                        {activeDownloadingModel?.name ?? "offline model"}…
                      </span>
                      <span className="mono-sm accent-value">
                        {batchPct}%
                      </span>
                    </div>
                    <div className="progress-track">
                      <div
                        className="progress-fill"
                        style={{ width: `${batchPct}%` }}
                      />
                    </div>
                    <div className="setup-dl-meta mono-sm">
                      <span>
                        {formatMbValue(batchDoneBytes)} /{" "}
                        {formatMbValue(batchTotalBytes)} MB
                        {speedLabel ? ` · ${speedLabel}` : ""}
                      </span>
                      <span>{etaLabel || "Downloading…"}</span>
                    </div>
                  </div>
                ) : missingSelectedModels.length > 0 ? (
                  <div className="setup-dl-card is-idle">
                    <div className="setup-dl-head">
                      <span className="setup-dl-title">
                        Ready to download {missingSelectedModels.length}{" "}
                        model{missingSelectedModels.length === 1 ? "" : "s"}
                      </span>
                      <span className="mono-sm">
                        {formatMbValue(missingBytes)} MB
                      </span>
                    </div>
                    <p className="setup-dl-sub">
                      {missingSelectedModels.map((m) => m.name).join(" · ")}
                    </p>
                  </div>
                ) : (
                  <div className="setup-dl-card is-ready">
                    <div className="setup-dl-head">
                      <span className="setup-dl-title">
                        All selected models are installed and ready offline.
                      </span>
                      <button
                        type="button"
                        className="clear-link-btn"
                        onClick={() => void handleFinish(true)}
                      >
                        Manage Models →
                      </button>
                    </div>
                  </div>
                )}

                {dlError && (
                  <div className="voice-error-box" role="alert">
                    <span className="voice-error-inline" title={dlError}>
                      {dlError}
                    </span>
                    <button
                      type="button"
                      className="inline-copy-err-btn"
                      onClick={() => void handleCopyError("download", dlError)}
                    >
                      {copiedErrorKey === "download" ? (
                        <CheckIcon className="win-icon-sm" />
                      ) : (
                        <CopyIcon className="win-icon-sm" />
                      )}
                      <span>
                        {copiedErrorKey === "download" ? "Copied" : "Copy Error"}
                      </span>
                    </button>
                  </div>
                )}
              </div>
            )}
          </div>

          <footer className="setup-footer">
            <button
              type="button"
              className="fluent-btn"
              onClick={() => void handleFinish(false)}
            >
              Skip Setup
            </button>

            <div className="setup-footer-nav">
              {step > 0 && (
                <button
                  type="button"
                  className="fluent-btn"
                  disabled={isAnyDownloading}
                  onClick={() => setStep((s) => Math.max(0, s - 1))}
                >
                  Back
                </button>
              )}

              {step < STEPS.length - 1 ? (
                <button
                  type="button"
                  className="primary-btn compact-btn"
                  onClick={() =>
                    setStep((s) => Math.min(STEPS.length - 1, s + 1))
                  }
                >
                  Next →
                </button>
              ) : missingSelectedModels.length > 0 ? (
                <button
                  type="button"
                  className="primary-btn compact-btn"
                  disabled={isAnyDownloading}
                  onClick={() => void handleDownloadAndFinish()}
                >
                  {isAnyDownloading ? "Downloading..." : "Download & Finish"}
                </button>
              ) : (
                <button
                  type="button"
                  className="primary-btn compact-btn"
                  onClick={() => void handleFinish(false)}
                >
                  Finish Setup
                </button>
              )}
            </div>
          </footer>
        </div>
      </div>
    </div>
  );
}
