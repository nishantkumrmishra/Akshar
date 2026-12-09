import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import CustomSelect, { SelectOption } from "./CustomSelect";
import { CheckIcon, CopyIcon, MicIcon } from "./WinIcons";
import {
  AppSettings,
  getTaskMeta,
  HotkeyMode,
  isEnglishDictationTask,
  MicrophoneDevice,
  MODEL_SHORT_NAMES,
  ModelStatus,
  resolveActiveVoiceModelId,
  resolveFastEnglishVoiceModelId,
  SystemSpecs,
  VoiceDictationResult,
} from "../types";

interface VoiceDictationViewProps {
  settings: AppSettings;
  models: ModelStatus[];
  systemSpecs: SystemSpecs | null;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onOpenSettings: () => void;
  onOpenModels: () => void;
  onUseInConverter: (transcript: string, convertedText: string) => void;
}

type RecordingState = "idle" | "recording" | "transcribing";

const BAR_WEIGHTS = [0.4, 0.72, 1.0, 0.56, 0.84, 0.42];
const IDLE_BAR_HEIGHTS = [7, 13, 19, 10, 15, 7];

export default function VoiceDictationView({
  settings,
  models,
  systemSpecs,
  onUpdateSettings,
  onOpenModels,
  onUseInConverter,
}: VoiceDictationViewProps) {
  const [recState, setRecState] = useState<RecordingState>("idle");
  const [audioLevel, setAudioLevel] = useState<number>(0);
  const [errorText, setErrorText] = useState<string>("");
  const [copiedError, setCopiedError] = useState<boolean>(false);
  const [result, setResult] = useState<VoiceDictationResult | null>(null);
  const [elapsedMs, setElapsedMs] = useState<number | null>(null);
  const [copied, setCopied] = useState<boolean>(false);
  const [devices, setDevices] = useState<MicrophoneDevice[]>([]);

  const recStateRef = useRef<RecordingState>(recState);
  recStateRef.current = recState;

  useEffect(() => {
    setCopiedError(false);
  }, [errorText]);

  const loadDevices = useCallback(async () => {
    try {
      const list = await invoke<MicrophoneDevice[]>("list_microphones");
      setDevices(list);
    } catch {
      setDevices([]);
    }
  }, []);

  useEffect(() => {
    void loadDevices();
  }, [loadDevices]);

  const isEnglishDictate = isEnglishDictationTask(settings.task);
  const activeVoiceId = isEnglishDictate
    ? resolveFastEnglishVoiceModelId(settings, models, systemSpecs?.tier)
    : resolveActiveVoiceModelId(settings, models, systemSpecs?.tier);
  const activeVoiceModel = models.find((m) => m.id === activeVoiceId);
  const voiceInstalled = Boolean(activeVoiceModel?.installed);
  const voiceModelName =
    MODEL_SHORT_NAMES[activeVoiceId] ??
    activeVoiceModel?.name ??
    (isEnglishDictate ? "Moonshine Base EN INT8" : "Whisper INT8");
  const currentTask = getTaskMeta(settings.task);
  const voiceLang = settings.voiceLanguage ?? "auto";
  const lockedVoiceLang: "en" | "hi" | null =
    settings.task === "english-to-hindi" || isEnglishDictate
      ? "en"
      : settings.task === "hindi-to-english" ||
          settings.task === "hindi-to-hinglish"
        ? "hi"
        : null;
  const effectiveVoiceLang = lockedVoiceLang ?? voiceLang;
  const shouldConvertAfterStt =
    currentTask.usesTranslate || settings.task === "hindi-to-hinglish";
  const voiceHotkey = settings.voiceHotkey?.trim() || "Ctrl+Alt+Space";
  const effectiveAutoPunct =
    settings.task === "english-dictate-raw"
      ? false
      : (settings.autoPunctuation ?? true);

  useEffect(() => {
    if (recState !== "recording") {
      setAudioLevel(0);
      return;
    }

    let active = true;
    const timer = window.setInterval(() => {
      invoke<number>("get_voice_level")
        .then((lvl) => {
          if (active) {
            setAudioLevel(Math.min(1, Math.max(0, lvl)));
          }
        })
        .catch((err) => {
          if (!active) return;
          setErrorText(String(err));
          setRecState("idle");
          void invoke("cancel_voice_recording").catch(() => {});
        });
    }, 80);

    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [recState]);

  useEffect(() => {
    return () => {
      if (recStateRef.current === "recording") {
        void invoke("cancel_voice_recording").catch(() => {});
      }
    };
  }, []);

  const handleToggleMic = async () => {
    if (recState === "transcribing") return;

    if (recState === "idle") {
      setErrorText("");
      try {
        await invoke("start_voice_recording");
        setRecState("recording");
      } catch (err) {
        setErrorText(String(err));
      }
      return;
    }

    setRecState("transcribing");
    setAudioLevel(0);
    const t0 = performance.now();
    try {
      const res = await invoke<VoiceDictationResult>(
        "stop_voice_recording_and_transcribe",
        {
          langHint: effectiveVoiceLang,
          translateWithTask: shouldConvertAfterStt,
        },
      );
      const elapsed = Math.max(1, Math.round(performance.now() - t0));
      setResult(res);
      setElapsedMs(elapsed);
      if (!res.transcript.trim()) {
        setErrorText("No speech detected. Speak clearly and try again.");
      }
    } catch (err) {
      setErrorText(String(err));
    } finally {
      setRecState("idle");
    }
  };

  const handleCancel = async () => {
    if (recState !== "recording") return;
    try {
      await invoke("cancel_voice_recording");
    } catch {
      // ignore cancel failures
    }
    setRecState("idle");
    setAudioLevel(0);
  };

  const outputToCopy =
    result?.convertedText?.trim() || result?.transcript?.trim() || "";

  const handleCopy = async () => {
    if (!outputToCopy) return;
    try {
      await navigator.clipboard.writeText(outputToCopy);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      setErrorText("Clipboard copy failed.");
    }
  };

  const handleCopyError = async () => {
    if (!errorText) return;
    try {
      await navigator.clipboard.writeText(errorText);
      setCopiedError(true);
      setTimeout(() => setCopiedError(false), 1500);
    } catch {
      // ignore clipboard failures
    }
  };

  const currentMicValue = settings.selectedMicrophone ?? "";
  const defaultDevice = devices.find((d) => d.isDefault);
  const micOptions: SelectOption<string>[] = [
    {
      value: "",
      label: defaultDevice
        ? defaultDevice.name
        : "System Default Microphone",
      hint: "Default",
    },
    ...devices
      .filter((d) => !d.isDefault)
      .map((d) => ({
        value: d.name,
        label: d.name,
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

  const voiceLangOptions: SelectOption<string>[] = lockedVoiceLang
    ? [
        {
          value: lockedVoiceLang,
          label:
            lockedVoiceLang === "en"
              ? `English (from ${currentTask.shortLabel})`
              : `Hindi (from ${currentTask.shortLabel})`,
        },
      ]
    : [
        { value: "auto", label: "Auto-detect (Hinglish / Hindi / EN)" },
        { value: "hi", label: "Hindi" },
        { value: "en", label: "English" },
      ];

  const statusBadgeClass = !voiceInstalled
    ? "pill-muted"
    : recState === "recording" || recState === "transcribing"
      ? "pill-warn"
      : "pill-accent";

  const statusBadgeText = !voiceInstalled
    ? "Voice model not installed"
    : recState === "recording"
      ? "Listening..."
      : recState === "transcribing"
        ? "Transcribing..."
        : `${voiceModelName} · Ready`;

  const headerTag =
    isEnglishDictate || result?.detectedLanguage?.toLowerCase().startsWith("en")
      ? "LIVE TRANSCRIPT · ENGLISH"
      : "LIVE TRANSCRIPT · DEVANAGARI";

  const latencyLabel =
    elapsedMs !== null
      ? `Local ONNX · ${(elapsedMs / 1000).toFixed(1)}s`
      : "Local ONNX · Ready";

  return (
    <section className="shell-view">
      <header className="view-header">
        <div>
          <h2 className="view-title">Voice Dictation</h2>
          <p className="view-subtitle">
            {isEnglishDictate
              ? "Fast offline English speech recognition powered by Moonshine ONNX."
              : "Speak naturally in Hindi, English, or Hinglish with instant Devanagari output."}
          </p>
        </div>
        <span className={`pill-badge ${statusBadgeClass}`}>
          <span className="pill-dot" aria-hidden="true" />
          {statusBadgeText}
        </span>
      </header>

      <div className="voice-meta-bar">
        <CustomSelect<string>
          id="voice-language-select"
          ariaLabel="Speech language"
          value={effectiveVoiceLang}
          disabled={Boolean(lockedVoiceLang)}
          options={voiceLangOptions}
          onChange={(nextLang) =>
            void onUpdateSettings({ ...settings, voiceLanguage: nextLang })
          }
          className="voice-meta-select voice-meta-lang"
        />

        <CustomSelect<string>
          id="voice-device-select"
          ariaLabel="Input microphone"
          value={currentMicValue}
          options={micOptions}
          onChange={(val) =>
            void onUpdateSettings({
              ...settings,
              selectedMicrophone: val ? val : null,
            })
          }
          className="voice-meta-select voice-meta-mic"
        />

        <CustomSelect<HotkeyMode>
          id="voice-hotkey-mode-select"
          ariaLabel="Global dictation shortcut mode"
          value={settings.hotkeyMode}
          options={[
            { value: "toggle", label: `Toggle (${voiceHotkey})` },
            { value: "hold", label: `Hold (${voiceHotkey})` },
          ]}
          onChange={(hotkeyMode) =>
            void onUpdateSettings({ ...settings, hotkeyMode })
          }
          className="voice-meta-select voice-meta-mode"
        />
      </div>

      <div className="voice-studio-grid">
        <article className="fluent-card voice-studio-card">
          <button
            type="button"
            className={`voice-mic-circle ${
              recState === "recording" ? "is-recording" : ""
            }`}
            aria-label={
              recState === "recording"
                ? "Stop recording and transcribe"
                : recState === "transcribing"
                  ? "Transcribing audio"
                  : "Start offline voice dictation"
            }
            disabled={recState === "transcribing"}
            onClick={() => void handleToggleMic()}
          >
            <MicIcon className="voice-mic-svg" />
          </button>

          <div className="voice-studio-copy">
            <h3 className="card-title">
              {recState === "recording"
                ? "Listening..."
                : recState === "transcribing"
                  ? "Transcribing..."
                  : voiceInstalled
                    ? "Ready to listen"
                    : "Voice model required"}
            </h3>
            <p className="card-desc">
              {recState === "recording"
                ? "Speak into your microphone, then click again to transcribe offline."
                : recState === "transcribing"
                  ? `Running local ${voiceModelName} inference on your PC...`
                  : voiceInstalled
                    ? `Click the mic or press ${voiceHotkey} in any text area on Windows.`
                    : "Download Moonshine or Whisper INT8 in Offline Models to enable speech recognition."}
            </p>
          </div>

          <div
            className={`voice-bars ${recState === "recording" ? "is-active" : ""}`}
            aria-hidden="true"
          >
            {BAR_WEIGHTS.map((weight, idx) => {
              const px =
                recState === "recording"
                  ? Math.round(6 + Math.min(1, audioLevel * 3.5) * weight * 18)
                  : IDLE_BAR_HEIGHTS[idx];
              const isLit =
                recState === "recording" || idx === 1 || idx === 2 || idx === 4;
              return (
                <span
                  key={idx}
                  className={isLit ? "is-lit" : ""}
                  style={{ height: `${px}px` }}
                />
              );
            })}
          </div>

          {errorText && (
            <div className="voice-error-box" role="alert">
              <span className="voice-error-inline" title={errorText}>
                {errorText}
              </span>
              <button
                type="button"
                className="inline-copy-err-btn"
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
            </div>
          )}

          {(recState === "recording" || !voiceInstalled) && (
            <div className="voice-studio-actions">
              {recState === "recording" ? (
                <>
                  <button
                    type="button"
                    className="primary-btn compact-btn"
                    onClick={() => void handleToggleMic()}
                  >
                    Stop &amp; Transcribe
                  </button>
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => void handleCancel()}
                  >
                    Cancel
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="primary-btn compact-btn"
                  onClick={onOpenModels}
                >
                  Open Offline Models →
                </button>
              )}
            </div>
          )}
        </article>

        <article className="fluent-card pane-card">
          <header className="pane-card-header">
            <span className="pane-header-title">{headerTag}</span>
            <div className="voice-footer-actions">
              {result?.transcript?.trim() && (
                <button
                  type="button"
                  className="fluent-btn copy-card-btn"
                  onClick={() =>
                    onUseInConverter(result.transcript, result.convertedText)
                  }
                >
                  Use in Converter →
                </button>
              )}
              <button
                type="button"
                className="fluent-btn copy-card-btn"
                disabled={!outputToCopy}
                onClick={() => void handleCopy()}
              >
                {copied ? (
                  <CheckIcon className="win-icon-sm" />
                ) : (
                  <CopyIcon className="win-icon-sm" />
                )}
                <span>{copied ? "Copied" : "Copy"}</span>
              </button>
            </div>
          </header>

          <div className="voice-transcript-body">
            {result ? (
              <>
                <div className="voice-transcript-text">
                  {result.transcript || "No speech detected."}
                </div>

                {shouldConvertAfterStt && result.convertedText && (
                  <div className="voice-result-block">
                    <span className="voice-result-label">
                      {currentTask.usesTranslate ? "TRANSLATED" : "CONVERTED"} (
                      {currentTask.targetTag.toUpperCase()})
                    </span>
                    <div className="voice-result-text">
                      {result.convertedText}
                    </div>
                  </div>
                )}
              </>
            ) : (
              <p className="voice-transcript-placeholder">
                Dictated text will appear here. Click the microphone button or
                press <kbd className="inline-kbd">{voiceHotkey}</kbd> in any
                text area on Windows to speak and transcribe offline.
              </p>
            )}
          </div>

          <footer className="pane-card-footer">
            <span>
              {effectiveAutoPunct
                ? "Auto-punctuation enabled"
                : "Auto-punctuation off (plain text)"}
            </span>
            <span className="mono-sm">{latencyLabel}</span>
          </footer>
        </article>
      </div>
    </section>
  );
}
