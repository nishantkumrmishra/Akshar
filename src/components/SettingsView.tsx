import type React from "react";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import CustomSelect from "./CustomSelect";
import MicrophoneControls from "./MicrophoneControls";
import { CheckIcon, CopyIcon } from "./WinIcons";
import {
  AppSettings,
  CornerStyle,
  HotkeyMode,
  ModelStatus,
  ThemePreference,
} from "../types";

type SettingsSectionTab =
  | "general"
  | "voice"
  | "engine"
  | "shortcuts"
  | "corrections"
  | "about";

interface SettingsViewProps {
  settings: AppSettings;
  models: ModelStatus[];
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onOpenModels: () => void;
  onOpenSetupWizard: () => void;
}

const SECTION_TABS: { id: SettingsSectionTab; label: string }[] = [
  { id: "general", label: "General" },
  { id: "voice", label: "Voice & Mic" },
  { id: "engine", label: "Local Engine" },
  { id: "shortcuts", label: "Shortcuts" },
  { id: "corrections", label: "Corrections" },
  { id: "about", label: "About & Privacy" },
];

const PRIVACY_POLICY_URL =
  "https://github.com/nishantkumrmishra/Akshar/blob/main/PRIVACY.md";

function formatMb(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

function buildShortcutComboFromEvent(
  e: React.KeyboardEvent<HTMLInputElement>,
): string | null {
  const modKeys = ["Control", "Alt", "Shift", "Meta"];
  if (modKeys.includes(e.key)) return null;

  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Win");

  let mainKey = e.key;
  if (e.code === "Space" || mainKey === " ") mainKey = "Space";
  else if (mainKey.length === 1) mainKey = mainKey.toUpperCase();
  else if (/^F([1-9]|1[0-2])$/i.test(mainKey))
    mainKey = mainKey.toUpperCase();

  parts.push(mainKey);
  return parts.join("+");
}

export default function SettingsView({
  settings,
  models,
  onUpdateSettings,
  onOpenModels,
  onOpenSetupWizard,
}: SettingsViewProps) {
  const [activeTab, setActiveTab] = useState<SettingsSectionTab>("general");
  const [hotkeyInput, setHotkeyInput] = useState<string>(
    settings.floatingHotkey,
  );
  const [recordingHotkey, setRecordingHotkey] = useState<boolean>(false);
  const [hotkeyMsg, setHotkeyMsg] = useState<{
    type: "ok" | "err";
    text: string;
  } | null>(null);
  const [copiedHotkeyErr, setCopiedHotkeyErr] = useState<boolean>(false);

  const [voiceHotkeyInput, setVoiceHotkeyInput] = useState<string>(
    settings.voiceHotkey ?? "Ctrl+Alt+Space",
  );
  const [recordingVoiceHotkey, setRecordingVoiceHotkey] =
    useState<boolean>(false);
  const [voiceHotkeyMsg, setVoiceHotkeyMsg] = useState<{
    type: "ok" | "err";
    text: string;
  } | null>(null);
  const [copiedVoiceHotkeyErr, setCopiedVoiceHotkeyErr] =
    useState<boolean>(false);

  const [corrFrom, setCorrFrom] = useState<string>("");
  const [corrTo, setCorrTo] = useState<string>("");
  const [corrError, setCorrError] = useState<string | null>(null);
  const [copiedPrivacyUrl, setCopiedPrivacyUrl] = useState<boolean>(false);

  useEffect(() => {
    setHotkeyInput(settings.floatingHotkey);
  }, [settings.floatingHotkey]);

  useEffect(() => {
    setVoiceHotkeyInput(settings.voiceHotkey ?? "Ctrl+Alt+Space");
  }, [settings.voiceHotkey]);

  const applyHotkeySpec = async (spec: string) => {
    setHotkeyMsg(null);
    setCopiedHotkeyErr(false);
    const trimmed = spec.trim();
    if (!trimmed) {
      setHotkeyMsg({ type: "err", text: "Mini Bar hotkey cannot be empty." });
      return;
    }
    try {
      const saved = await invoke<AppSettings>("save_settings", {
        newSettings: { ...settings, floatingHotkey: trimmed },
      });
      await onUpdateSettings(saved);
      setHotkeyInput(saved.floatingHotkey);
      setHotkeyMsg({
        type: "ok",
        text: `Mini Bar hotkey set to ${saved.floatingHotkey}.`,
      });
    } catch (err) {
      setHotkeyMsg({ type: "err", text: String(err) });
    }
  };

  const applyVoiceHotkeySpec = async (spec: string) => {
    setVoiceHotkeyMsg(null);
    setCopiedVoiceHotkeyErr(false);
    const trimmed = spec.trim();
    if (!trimmed) {
      setVoiceHotkeyMsg({
        type: "err",
        text: "Voice Dictation hotkey cannot be empty.",
      });
      return;
    }
    try {
      const saved = await invoke<AppSettings>("save_settings", {
        newSettings: { ...settings, voiceHotkey: trimmed },
      });
      await onUpdateSettings(saved);
      setVoiceHotkeyInput(saved.voiceHotkey ?? trimmed);
      setVoiceHotkeyMsg({
        type: "ok",
        text: `Voice Dictation hotkey set to ${saved.voiceHotkey ?? trimmed}.`,
      });
    } catch (err) {
      setVoiceHotkeyMsg({ type: "err", text: String(err) });
    }
  };

  const handleHotkeyKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (!recordingHotkey) return;
    e.preventDefault();
    e.stopPropagation();

    if (e.key === "Escape") {
      setRecordingHotkey(false);
      setHotkeyInput(settings.floatingHotkey);
      return;
    }

    const combo = buildShortcutComboFromEvent(e);
    if (!combo) return;
    setRecordingHotkey(false);
    setHotkeyInput(combo);
    void applyHotkeySpec(combo);
  };

  const handleVoiceHotkeyKeyDown = (
    e: React.KeyboardEvent<HTMLInputElement>,
  ) => {
    if (!recordingVoiceHotkey) return;
    e.preventDefault();
    e.stopPropagation();

    if (e.key === "Escape") {
      setRecordingVoiceHotkey(false);
      setVoiceHotkeyInput(settings.voiceHotkey ?? "Ctrl+Alt+Space");
      return;
    }

    const combo = buildShortcutComboFromEvent(e);
    if (!combo) return;
    setRecordingVoiceHotkey(false);
    setVoiceHotkeyInput(combo);
    void applyVoiceHotkeySpec(combo);
  };

  const handleAddCorrection = () => {
    const from = corrFrom.trim();
    const to = corrTo.trim();
    if (!from || !to) {
      setCorrError("Enter both the word to replace and its replacement.");
      return;
    }
    if (
      settings.corrections.some(
        (rule) => rule.from.toLowerCase() === from.toLowerCase(),
      )
    ) {
      setCorrError(`A correction rule for "${from}" already exists.`);
      return;
    }
    setCorrError(null);
    setCorrFrom("");
    setCorrTo("");
    void onUpdateSettings({
      ...settings,
      corrections: [...settings.corrections, { from, to }],
    });
  };

  const handleRemoveCorrection = (index: number) => {
    setCorrError(null);
    void onUpdateSettings({
      ...settings,
      corrections: settings.corrections.filter((_, i) => i !== index),
    });
  };

  const installedModels = models.filter((m) => m.installed);
  const installedBytes = installedModels.reduce(
    (acc, m) => acc + m.sizeBytes,
    0,
  );
  const bundleNames =
    installedModels.length > 0
      ? installedModels.map((m) => m.name).join(" · ")
      : "No local models downloaded yet";

  return (
    <section className="shell-view settings-view">
      <header className="view-header settings-view-header">
        <div>
          <h2 className="view-title">Settings &amp; Preferences</h2>
          <p className="view-subtitle">
            Configure appearance, voice input, local ONNX engine, shortcuts, and
            corrections.
          </p>
        </div>

        <div
          className="settings-segmented"
          role="tablist"
          aria-label="Settings categories"
        >
          {SECTION_TABS.map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={activeTab === tab.id}
              className={`settings-seg-btn ${
                activeTab === tab.id ? "is-active" : ""
              }`}
              onClick={() => setActiveTab(tab.id)}
            >
              {tab.label}
            </button>
          ))}
        </div>
      </header>

      <div className="fluent-card settings-list-card" role="tabpanel">
        {activeTab === "general" && (
          <>
            <div className="settings-row">
              <div className="settings-row-copy">
                <label
                  htmlFor="shell-settings-theme"
                  className="settings-row-title"
                >
                  Color Theme
                </label>
                <small className="settings-row-desc">
                  Switch between Light Neutral, Dark Charcoal, or System
                  appearance.
                </small>
              </div>
              <div className="settings-row-control">
                <CustomSelect<ThemePreference>
                  id="shell-settings-theme"
                  ariaLabel="Color Theme"
                  value={settings.theme}
                  options={[
                    { value: "light", label: "Light (Neutral)" },
                    { value: "dark", label: "Dark (Charcoal)" },
                    { value: "system", label: "System Default" },
                  ]}
                  onChange={(theme) =>
                    void onUpdateSettings({ ...settings, theme })
                  }
                  className="settings-row-select"
                />
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-copy">
                <label
                  htmlFor="shell-settings-corners"
                  className="settings-row-title"
                >
                  Window Corner Style
                </label>
                <small className="settings-row-desc">
                  Choose Windows 11 rounded corners or Windows 10 sharp
                  surfaces.
                </small>
              </div>
              <div className="settings-row-control">
                <CustomSelect<CornerStyle>
                  id="shell-settings-corners"
                  ariaLabel="Window Corner Style"
                  value={settings.cornerStyle}
                  options={[
                    { value: "rounded", label: "Windows 11 Rounded" },
                    { value: "sharp", label: "Windows 10 Sharp" },
                  ]}
                  onChange={(cornerStyle) =>
                    void onUpdateSettings({ ...settings, cornerStyle })
                  }
                  className="settings-row-select"
                />
              </div>
            </div>

            <label className="settings-row settings-row-clickable">
              <div className="settings-row-copy">
                <span className="settings-row-title">
                  Always Keep Window on Top
                </span>
                <small className="settings-row-desc">
                  Pin Akshar above other desktop applications.
                </small>
              </div>
              <div className="settings-row-control">
                <input
                  type="checkbox"
                  className="fluent-switch"
                  checked={settings.alwaysOnTop}
                  onChange={(e) =>
                    void onUpdateSettings({
                      ...settings,
                      alwaysOnTop: e.target.checked,
                    })
                  }
                />
              </div>
            </label>

            <label className="settings-row settings-row-clickable">
              <div className="settings-row-copy">
                <span className="settings-row-title">
                  Auto-Convert While Typing
                </span>
                <small className="settings-row-desc">
                  Convert automatically after a brief pause in the Converter
                  pane.
                </small>
              </div>
              <div className="settings-row-control">
                <input
                  type="checkbox"
                  className="fluent-switch"
                  checked={settings.autoConvert}
                  onChange={(e) =>
                    void onUpdateSettings({
                      ...settings,
                      autoConvert: e.target.checked,
                    })
                  }
                />
              </div>
            </label>

            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">Setup Wizard</span>
                <small className="settings-row-desc">
                  Re-run first-time setup to check offline models and test your
                  microphone.
                </small>
              </div>
              <div className="settings-row-control">
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={onOpenSetupWizard}
                >
                  Run Setup Wizard…
                </button>
              </div>
            </div>
          </>
        )}

        {activeTab === "voice" && (
          <>
            <div className="settings-row">
              <div className="settings-row-copy">
                <label
                  htmlFor="shell-settings-voice-lang"
                  className="settings-row-title"
                >
                  Voice Recognition Language
                </label>
                <small className="settings-row-desc">
                  Hint local Whisper speech recognition toward Hindi, English,
                  or auto-detect.
                </small>
              </div>
              <div className="settings-row-control">
                <CustomSelect<string>
                  id="shell-settings-voice-lang"
                  ariaLabel="Voice Recognition Language"
                  value={settings.voiceLanguage ?? "auto"}
                  options={[
                    { value: "auto", label: "Auto-detect" },
                    { value: "hi", label: "Hindi" },
                    { value: "en", label: "English" },
                  ]}
                  onChange={(voiceLanguage) =>
                    void onUpdateSettings({ ...settings, voiceLanguage })
                  }
                  className="settings-row-select"
                />
              </div>
            </div>

            <label className="settings-row settings-row-clickable">
              <div className="settings-row-copy">
                <span className="settings-row-title">Auto-Punctuation</span>
                <small className="settings-row-desc">
                  Automatically add commas, periods, and capitalization during
                  English dictation. Turn off for plain lowercase text.
                </small>
              </div>
              <div className="settings-row-control">
                <input
                  type="checkbox"
                  className="fluent-switch"
                  checked={settings.autoPunctuation ?? true}
                  onChange={(e) =>
                    void onUpdateSettings({
                      ...settings,
                      autoPunctuation: e.target.checked,
                    })
                  }
                />
              </div>
            </label>

            <label className="settings-row settings-row-clickable">
              <div className="settings-row-copy">
                <span className="settings-row-title">
                  Continuous Hands-Free Dictation
                </span>
                <small className="settings-row-desc">
                  Stream phrases live into the active Windows app as you speak
                  in English (Live) without pressing Stop after every sentence.
                </small>
              </div>
              <div className="settings-row-control">
                <input
                  type="checkbox"
                  className="fluent-switch"
                  checked={settings.continuousDictation ?? true}
                  onChange={(e) =>
                    void onUpdateSettings({
                      ...settings,
                      continuousDictation: e.target.checked,
                    })
                  }
                />
              </div>
            </label>

            <MicrophoneControls
              idPrefix="settings-mic"
              variant="rows"
              selectedMicrophone={settings.selectedMicrophone}
              micSensitivity={settings.micSensitivity ?? 1.0}
              onSelectMicrophone={(selectedMicrophone) =>
                void onUpdateSettings({ ...settings, selectedMicrophone })
              }
              onChangeSensitivity={(micSensitivity) =>
                void onUpdateSettings({ ...settings, micSensitivity })
              }
            />
          </>
        )}

        {activeTab === "engine" && (
          <>
            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">Active Local Models</span>
                <small className="settings-row-desc">
                  {bundleNames} ({formatMb(installedBytes)} on disk)
                </small>
              </div>
              <div className="settings-row-control">
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={onOpenModels}
                >
                  Manage Offline Models →
                </button>
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">Idle Memory Unload</span>
                <small className="settings-row-desc">
                  Automatically releases local ONNX sessions ~5 min after
                  translation to save RAM.
                </small>
              </div>
              <div className="settings-row-control">
                <span className="pill-badge pill-accent">Enabled</span>
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">Offline Execution</span>
                <small className="settings-row-desc">
                  Akshar converts and dictates offline. Internet is used only to
                  download models.
                </small>
              </div>
              <div className="settings-row-control">
                <span className="mono-chip">100% Local ONNX</span>
              </div>
            </div>
          </>
        )}

        {activeTab === "shortcuts" && (
          <>
            <div className="settings-row">
              <div className="settings-row-copy">
                <label
                  htmlFor="shell-settings-hotkey-mode"
                  className="settings-row-title"
                >
                  Dictation Hotkey Mode
                </label>
                <small className="settings-row-desc">
                  Choose whether holding or tapping the voice shortcut controls
                  dictation.
                </small>
              </div>
              <div className="settings-row-control">
                <CustomSelect<HotkeyMode>
                  id="shell-settings-hotkey-mode"
                  ariaLabel="Hotkey Mode"
                  value={settings.hotkeyMode}
                  options={[
                    { value: "hold", label: "Hold" },
                    { value: "toggle", label: "Toggle" },
                  ]}
                  onChange={(hotkeyMode) =>
                    void onUpdateSettings({ ...settings, hotkeyMode })
                  }
                  className="settings-row-select"
                />
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">
                  Mini Bar &amp; Convert Hotkey
                </span>
                <small className="settings-row-desc">
                  Global shortcut (inside any text area) to toggle the Mini Bar
                  or convert highlighted text.
                </small>
                {hotkeyMsg && (
                  <div className="inline-error-row">
                    <span
                      className={`feedback ${
                        hotkeyMsg.type === "ok" ? "feedback-ok" : "feedback-err"
                      }`}
                    >
                      {hotkeyMsg.text}
                    </span>
                    {hotkeyMsg.type === "err" && (
                      <button
                        type="button"
                        className="inline-copy-err-btn"
                        onClick={() => {
                          void navigator.clipboard
                            .writeText(hotkeyMsg.text)
                            .then(() => {
                              setCopiedHotkeyErr(true);
                              window.setTimeout(
                                () => setCopiedHotkeyErr(false),
                                1500,
                              );
                            })
                            .catch(() => {});
                        }}
                      >
                        {copiedHotkeyErr ? (
                          <CheckIcon className="win-icon-sm" />
                        ) : (
                          <CopyIcon className="win-icon-sm" />
                        )}
                        <span>{copiedHotkeyErr ? "Copied" : "Copy"}</span>
                      </button>
                    )}
                  </div>
                )}
              </div>
              <div className="settings-row-control settings-row-control-wide">
                <div className="input-row">
                  <input
                    type="text"
                    className="fluent-input mono-input"
                    readOnly={recordingHotkey}
                    value={
                      recordingHotkey
                        ? "Press shortcut keys (Esc to cancel)..."
                        : hotkeyInput
                    }
                    onChange={(e) => setHotkeyInput(e.target.value)}
                    onKeyDown={handleHotkeyKeyDown}
                    placeholder="Ctrl+Alt+H"
                  />
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => {
                      setHotkeyMsg(null);
                      setRecordingVoiceHotkey(false);
                      setRecordingHotkey((r) => !r);
                    }}
                  >
                    {recordingHotkey ? "Cancel" : "Record"}
                  </button>
                  <button
                    type="button"
                    className="primary-btn compact-btn"
                    disabled={recordingHotkey || !hotkeyInput.trim()}
                    onClick={() => void applyHotkeySpec(hotkeyInput)}
                  >
                    Apply
                  </button>
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => {
                      setRecordingHotkey(false);
                      void applyHotkeySpec("Ctrl+Alt+H");
                    }}
                  >
                    Reset
                  </button>
                </div>
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">
                  Voice Dictation Hotkey
                </span>
                <small className="settings-row-desc">
                  Global shortcut (inside any text area, or when Mini Bar is
                  open) to start/stop live offline speech dictation.
                </small>
                {voiceHotkeyMsg && (
                  <div className="inline-error-row">
                    <span
                      className={`feedback ${
                        voiceHotkeyMsg.type === "ok"
                          ? "feedback-ok"
                          : "feedback-err"
                      }`}
                    >
                      {voiceHotkeyMsg.text}
                    </span>
                    {voiceHotkeyMsg.type === "err" && (
                      <button
                        type="button"
                        className="inline-copy-err-btn"
                        onClick={() => {
                          void navigator.clipboard
                            .writeText(voiceHotkeyMsg.text)
                            .then(() => {
                              setCopiedVoiceHotkeyErr(true);
                              window.setTimeout(
                                () => setCopiedVoiceHotkeyErr(false),
                                1500,
                              );
                            })
                            .catch(() => {});
                        }}
                      >
                        {copiedVoiceHotkeyErr ? (
                          <CheckIcon className="win-icon-sm" />
                        ) : (
                          <CopyIcon className="win-icon-sm" />
                        )}
                        <span>{copiedVoiceHotkeyErr ? "Copied" : "Copy"}</span>
                      </button>
                    )}
                  </div>
                )}
              </div>
              <div className="settings-row-control settings-row-control-wide">
                <div className="input-row">
                  <input
                    type="text"
                    className="fluent-input mono-input"
                    readOnly={recordingVoiceHotkey}
                    value={
                      recordingVoiceHotkey
                        ? "Press shortcut keys (Esc to cancel)..."
                        : voiceHotkeyInput
                    }
                    onChange={(e) => setVoiceHotkeyInput(e.target.value)}
                    onKeyDown={handleVoiceHotkeyKeyDown}
                    placeholder="Ctrl+Alt+Space"
                  />
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => {
                      setVoiceHotkeyMsg(null);
                      setRecordingHotkey(false);
                      setRecordingVoiceHotkey((r) => !r);
                    }}
                  >
                    {recordingVoiceHotkey ? "Cancel" : "Record"}
                  </button>
                  <button
                    type="button"
                    className="primary-btn compact-btn"
                    disabled={
                      recordingVoiceHotkey || !voiceHotkeyInput.trim()
                    }
                    onClick={() =>
                      void applyVoiceHotkeySpec(voiceHotkeyInput)
                    }
                  >
                    Apply
                  </button>
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => {
                      setRecordingVoiceHotkey(false);
                      void applyVoiceHotkeySpec("Ctrl+Alt+Space");
                    }}
                  >
                    Reset
                  </button>
                </div>
              </div>
            </div>
          </>
        )}

        {activeTab === "corrections" && (
          <>
            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">Personal Corrections</span>
                <small className="settings-row-desc">
                  Word-to-word replacements stored locally (e.g. he → है).
                </small>
                {corrError && (
                  <p className="feedback feedback-err">{corrError}</p>
                )}
              </div>
              <div className="settings-row-control settings-row-control-wide">
                <div className="correction-add-row">
                  <input
                    type="text"
                    className="fluent-input"
                    aria-label="Word to replace"
                    placeholder="From word (e.g. he)"
                    value={corrFrom}
                    onChange={(e) => {
                      setCorrFrom(e.target.value);
                      if (corrError) setCorrError(null);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        handleAddCorrection();
                      }
                    }}
                  />
                  <span className="correction-arrow" aria-hidden="true">
                    →
                  </span>
                  <input
                    type="text"
                    className="fluent-input"
                    aria-label="Replacement word"
                    placeholder="To word (e.g. है)"
                    value={corrTo}
                    onChange={(e) => {
                      setCorrTo(e.target.value);
                      if (corrError) setCorrError(null);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        handleAddCorrection();
                      }
                    }}
                  />
                  <button
                    type="button"
                    className="primary-btn compact-btn"
                    disabled={!corrFrom.trim() || !corrTo.trim()}
                    onClick={handleAddCorrection}
                  >
                    Add
                  </button>
                </div>
              </div>
            </div>

            {settings.corrections.length === 0 ? (
              <div className="settings-row">
                <div className="settings-row-copy">
                  <span className="correction-empty">
                    No correction rules added yet.
                  </span>
                </div>
              </div>
            ) : (
              settings.corrections.map((rule, idx) => (
                <div key={`${rule.from}-${idx}`} className="settings-row">
                  <div className="settings-row-copy">
                    <span className="correction-rule-text">
                      <strong>{rule.from}</strong> → {rule.to}
                    </span>
                  </div>
                  <div className="settings-row-control">
                    <button
                      type="button"
                      className="fluent-btn danger-btn"
                      onClick={() => handleRemoveCorrection(idx)}
                    >
                      Remove
                    </button>
                  </div>
                </div>
              ))
            )}
          </>
        )}

        {activeTab === "about" && (
          <>
            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">
                  Akshar (Akshar Hindi &amp; English Assistant)
                </span>
                <small className="settings-row-desc">
                  Version 0.1.0 · Publisher: nishantkumrmishra · 100% offline ONNX
                  Runtime execution.
                </small>
              </div>
              <div className="settings-row-control">
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={() =>
                    window.open(
                      "https://github.com/nishantkumrmishra/Akshar",
                      "_blank",
                      "noopener,noreferrer",
                    )
                  }
                >
                  GitHub Repository
                </button>
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">Privacy Policy</span>
                <small className="settings-row-desc">
                  All voice dictation, text transliteration, and translation run
                  locally on your device. Microphone audio stays in RAM only and
                  is never saved to disk or uploaded. Internet access is used
                  strictly when downloading optional SHA-256 verified ONNX model
                  packs from Hugging Face.
                </small>
                <div className="inline-error-row">
                  <span className="feedback feedback-ok">
                    {PRIVACY_POLICY_URL}
                  </span>
                </div>
              </div>
              <div className="settings-row-control">
                <div className="input-row">
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => {
                      void navigator.clipboard
                        .writeText(PRIVACY_POLICY_URL)
                        .then(() => {
                          setCopiedPrivacyUrl(true);
                          window.setTimeout(
                            () => setCopiedPrivacyUrl(false),
                            1500,
                          );
                        })
                        .catch(() => {});
                    }}
                  >
                    {copiedPrivacyUrl ? "Copied URL" : "Copy Policy URL"}
                  </button>
                  <button
                    type="button"
                    className="primary-btn compact-btn"
                    onClick={() =>
                      window.open(
                        PRIVACY_POLICY_URL,
                        "_blank",
                        "noopener,noreferrer",
                      )
                    }
                  >
                    Open Online
                  </button>
                </div>
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-copy">
                <span className="settings-row-title">
                  Permissions &amp; Local Storage Summary
                </span>
                <small className="settings-row-desc">
                  Microphone: active only while recording voice dictation ·
                  Clipboard: accessed only during Mini Bar capture/paste with
                  automatic restore · Local files: settings, history, and
                  downloaded model weights remain on your PC.
                </small>
              </div>
            </div>
          </>
        )}
      </div>
    </section>
  );
}
