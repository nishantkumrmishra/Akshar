import type React from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  AppSettings,
  DownloadProgressEvent,
  ModelStatus,
  ONLINE_PROVIDERS,
  SettingsTab,
} from "../types";

function formatMb(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}
import {
  CheckCircleIcon,
  ChevronDownIcon,
  ChevronUpIcon,
  CloudIcon,
  DownloadCircleIcon,
  KeyboardIcon,
  MonitorIcon,
  MoonIcon,
  SlidersIcon,
  SunIcon,
} from "./WinIcons";

interface SettingsViewProps {
  settings: AppSettings;
  activeTab: SettingsTab;
  onChangeTab: (tab: SettingsTab) => void;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onKeyStatusChanged: () => void;
  onModelsChanged: () => void;
}

const SIDEBAR_TABS: { id: SettingsTab; label: string }[] = [
  { id: "appearance", label: "Appearance" },
  { id: "behavior", label: "Behavior & Keys" },
  { id: "online", label: "Online Provider" },
  { id: "offline", label: "Offline Models" },
];

export default function SettingsView({
  settings,
  activeTab,
  onChangeTab,
  onUpdateSettings,
  onKeyStatusChanged,
  onModelsChanged,
}: SettingsViewProps) {
  const [apiKeyInput, setApiKeyInput] = useState<string>("");
  const [hasKey, setHasKey] = useState<boolean>(false);
  const [keyAction, setKeyAction] = useState<"save" | "test" | "delete" | null>(
    null,
  );
  const [keyMessage, setKeyMessage] = useState<{
    type: "ok" | "err";
    text: string;
  } | null>(null);
  const [models, setModels] = useState<ModelStatus[]>([]);
  const [modelNote, setModelNote] = useState<string>("");
  const [progressById, setProgressById] = useState<
    Record<string, DownloadProgressEvent>
  >({});
  const [modelErrors, setModelErrors] = useState<Record<string, string>>({});
  const [canScrollUp, setCanScrollUp] = useState<boolean>(false);
  const [canScrollDown, setCanScrollDown] = useState<boolean>(false);
  const [hotkeyInput, setHotkeyInput] = useState<string>(settings.floatingHotkey);
  const [recordingHotkey, setRecordingHotkey] = useState<boolean>(false);
  const [hotkeyMsg, setHotkeyMsg] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [corrFrom, setCorrFrom] = useState<string>("");
  const [corrTo, setCorrTo] = useState<string>("");
  const [corrError, setCorrError] = useState<string | null>(null);

  const scrollRef = useRef<HTMLDivElement>(null);
  const keyBusy = keyAction !== null;

  const updateScrollState = () => {
    const el = scrollRef.current;
    if (!el) return;
    setCanScrollUp(el.scrollTop > 4);
    setCanScrollDown(el.scrollTop + el.clientHeight < el.scrollHeight - 4);
  };

  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = 0;
    const id = requestAnimationFrame(updateScrollState);
    return () => cancelAnimationFrame(id);
  }, [activeTab, settings.engineMode, models.length, settings.corrections.length]);

  useEffect(() => {
    setHotkeyInput(settings.floatingHotkey);
  }, [settings.floatingHotkey]);

  useEffect(() => {
    window.addEventListener("resize", updateScrollState);
    return () => window.removeEventListener("resize", updateScrollState);
  }, []);

  const scrollByStep = (delta: number) => {
    scrollRef.current?.scrollBy({ top: delta, behavior: "smooth" });
  };

  const refreshKeyStatus = async (providerId: string) => {
    try {
      const exists = await invoke<boolean>("has_api_key", { providerId });
      setHasKey(exists);
    } catch (err) {
      setHasKey(false);
      setKeyMessage({ type: "err", text: String(err) });
    }
  };

  const refreshModels = useCallback(async () => {
    try {
      const list = await invoke<ModelStatus[]>("list_offline_models");
      setModels(list);
    } catch (err) {
      setModelNote(String(err));
    }
  }, []);

  useEffect(() => {
    void refreshKeyStatus(settings.onlineProvider);
    void refreshModels();
  }, [settings.onlineProvider, refreshModels]);

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let active = true;
    let unlisten: (() => void) | undefined;

    listen<DownloadProgressEvent>("model-download-progress", (event) => {
      if (!active) return;
      const payload = event.payload;
      if (payload.state === "downloading") {
        setProgressById((prev) => ({ ...prev, [payload.modelId]: payload }));
      } else {
        setProgressById((prev) => {
          const next = { ...prev };
          delete next[payload.modelId];
          return next;
        });
        if (payload.state === "error" && payload.error) {
          setModelErrors((prev) => ({
            ...prev,
            [payload.modelId]: payload.error as string,
          }));
        }
        void refreshModels();
        if (payload.state === "completed") {
          onModelsChanged();
        }
      }
    })
      .then((fn) => {
        if (active) unlisten = fn;
        else fn();
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [refreshModels, onModelsChanged]);

  const handleSaveKey = async () => {
    if (!apiKeyInput.trim()) return;
    setKeyAction("save");
    setKeyMessage(null);
    try {
      await invoke("save_api_key", {
        providerId: settings.onlineProvider,
        apiKey: apiKeyInput,
      });
      setApiKeyInput("");
      setHasKey(true);
      onKeyStatusChanged();
      setKeyMessage({
        type: "ok",
        text: "API key saved in Windows Credential Manager.",
      });
    } catch (err) {
      setKeyMessage({ type: "err", text: String(err) });
    } finally {
      setKeyAction(null);
    }
  };

  const handleDeleteKey = async () => {
    setKeyAction("delete");
    setKeyMessage(null);
    try {
      await invoke("delete_api_key", {
        providerId: settings.onlineProvider,
      });
      setHasKey(false);
      onKeyStatusChanged();
      setKeyMessage({
        type: "ok",
        text: "API key removed from Windows Credential Manager.",
      });
    } catch (err) {
      setKeyMessage({ type: "err", text: String(err) });
    } finally {
      setKeyAction(null);
    }
  };

  const handleTestKey = async () => {
    if (!hasKey && apiKeyInput.trim()) {
      setKeyMessage({
        type: "err",
        text: "Click Save first to store your key in Windows Credential Manager, then click Test key.",
      });
      return;
    }
    setKeyAction("test");
    setKeyMessage(null);
    try {
      const msg = await invoke<string>("test_api_key", {
        providerId: settings.onlineProvider,
      });
      setKeyMessage({ type: "ok", text: msg });
    } catch (err) {
      setKeyMessage({ type: "err", text: String(err) });
    } finally {
      setKeyAction(null);
    }
  };

  const handleDownloadModel = async (modelId: string) => {
    setModelNote("");
    setModelErrors((prev) => {
      const next = { ...prev };
      delete next[modelId];
      return next;
    });
    setModels((prev) =>
      prev.map((m) => (m.id === modelId ? { ...m, downloading: true } : m)),
    );
    try {
      await invoke("download_offline_model", { modelId });
      await refreshModels();
      onModelsChanged();
    } catch (err) {
      const msg = String(err);
      if (msg !== "Download cancelled.") {
        setModelErrors((prev) => ({ ...prev, [modelId]: msg }));
      }
      await refreshModels();
    }
  };

  const handleCancelDownload = async (modelId: string) => {
    try {
      await invoke("cancel_offline_download", { modelId });
    } catch (err) {
      setModelErrors((prev) => ({ ...prev, [modelId]: String(err) }));
    }
  };

  const handleDeleteModel = async (modelId: string) => {
    setModelNote("");
    setModelErrors((prev) => {
      const next = { ...prev };
      delete next[modelId];
      return next;
    });
    try {
      await invoke("delete_offline_model", { modelId });
      await refreshModels();
      onModelsChanged();
    } catch (err) {
      setModelErrors((prev) => ({ ...prev, [modelId]: String(err) }));
    }
  };

  const applyHotkeySpec = async (spec: string) => {
    setHotkeyMsg(null);
    const trimmed = spec.trim();
    if (!trimmed) {
      setHotkeyMsg({ type: "err", text: "Hotkey cannot be empty." });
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
        text: `Active global hotkey set to ${saved.floatingHotkey}.`,
      });
    } catch (err) {
      setHotkeyMsg({ type: "err", text: String(err) });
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

    const modKeys = ["Control", "Alt", "Shift", "Meta"];
    if (modKeys.includes(e.key)) return;

    const parts: string[] = [];
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
    if (e.metaKey) parts.push("Win");

    let mainKey = e.key;
    if (e.code === "Space" || mainKey === " ") mainKey = "Space";
    else if (mainKey.length === 1) mainKey = mainKey.toUpperCase();
    else if (/^F([1-9]|1[0-2])$/i.test(mainKey)) mainKey = mainKey.toUpperCase();

    parts.push(mainKey);
    const combo = parts.join("+");
    setRecordingHotkey(false);
    setHotkeyInput(combo);
    void applyHotkeySpec(combo);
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

  const renderTabIcon = (id: SettingsTab) => {
    switch (id) {
      case "appearance":
        return <SlidersIcon className="win-icon" />;
      case "behavior":
        return <KeyboardIcon className="win-icon" />;
      case "online":
        return <CloudIcon className="win-icon" />;
      case "offline":
        return <DownloadCircleIcon className="win-icon" />;
    }
  };

  return (
    <div className="settings-layout">
      <nav className="settings-sidebar" aria-label="Settings sections">
        {SIDEBAR_TABS.map((tab) => (
          <button
            key={tab.id}
            type="button"
            className={`sidebar-tab ${activeTab === tab.id ? "active" : ""}`}
            onClick={() => onChangeTab(tab.id)}
          >
            {renderTabIcon(tab.id)}
            <span>{tab.label}</span>
          </button>
        ))}
      </nav>

      <section className="settings-panel">
        <div
          ref={scrollRef}
          className="settings-scroll"
          onScroll={updateScrollState}
        >
          {activeTab === "appearance" && (
            <div className="settings-section">
              <div className="section-head">
                <h2>Appearance &amp; Window Geometry</h2>
                <p>Customize dark/light surfaces and Windows 11/10 corner style.</p>
              </div>

              <div className="option-group">
                <span className="group-label">Color Theme</span>
                <div className="choice-grid cols-3">
                  <button
                    type="button"
                    className={`choice-card compact ${
                      settings.theme === "dark" ? "selected" : ""
                    }`}
                    onClick={() =>
                      void onUpdateSettings({ ...settings, theme: "dark" })
                    }
                  >
                    <span className="choice-row">
                      <MoonIcon className="win-icon" />
                      <span>Dark</span>
                    </span>
                    {settings.theme === "dark" && (
                      <CheckCircleIcon className="win-icon choice-check" />
                    )}
                  </button>

                  <button
                    type="button"
                    className={`choice-card compact ${
                      settings.theme === "light" ? "selected" : ""
                    }`}
                    onClick={() =>
                      void onUpdateSettings({ ...settings, theme: "light" })
                    }
                  >
                    <span className="choice-row">
                      <SunIcon className="win-icon" />
                      <span>Light</span>
                    </span>
                    {settings.theme === "light" && (
                      <CheckCircleIcon className="win-icon choice-check" />
                    )}
                  </button>

                  <button
                    type="button"
                    className={`choice-card compact ${
                      settings.theme === "system" ? "selected" : ""
                    }`}
                    onClick={() =>
                      void onUpdateSettings({ ...settings, theme: "system" })
                    }
                  >
                    <span className="choice-row">
                      <MonitorIcon className="win-icon" />
                      <span>System</span>
                    </span>
                    {settings.theme === "system" && (
                      <CheckCircleIcon className="win-icon choice-check" />
                    )}
                  </button>
                </div>
              </div>

              <div className="option-group">
                <span className="group-label">Window Corner Style</span>
                <div className="choice-grid cols-2">
                  <button
                    type="button"
                    className={`choice-card ${
                      settings.cornerStyle === "rounded" ? "selected" : ""
                    }`}
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        cornerStyle: "rounded",
                      })
                    }
                  >
                    <div className="choice-text">
                      <strong>Windows 11 Rounded</strong>
                      <span>Soft 8px–12px corners</span>
                    </div>
                    {settings.cornerStyle === "rounded" && (
                      <CheckCircleIcon className="win-icon choice-check" />
                    )}
                  </button>

                  <button
                    type="button"
                    className={`choice-card ${
                      settings.cornerStyle === "sharp" ? "selected" : ""
                    }`}
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        cornerStyle: "sharp",
                      })
                    }
                  >
                    <div className="choice-text">
                      <strong>Windows 10 Sharp</strong>
                      <span>Crisp 0px square edges</span>
                    </div>
                    {settings.cornerStyle === "sharp" && (
                      <CheckCircleIcon className="win-icon choice-check" />
                    )}
                  </button>
                </div>
              </div>

              <label className="setting-toggle-row">
                <div className="toggle-copy">
                  <strong>Always keep window on top</strong>
                  <span>Pin Akshar above other desktop apps</span>
                </div>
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
              </label>
            </div>
          )}

          {activeTab === "behavior" && (
            <div className="settings-section">
              <div className="section-head">
                <h2>Behavior &amp; Keys</h2>
                <p>Configure automatic conversion, shortcuts, and personal word corrections.</p>
              </div>

              <label className="setting-toggle-row">
                <div className="toggle-copy">
                  <strong>Auto-convert while typing</strong>
                  <span>
                    Convert automatically after a brief pause in typing
                  </span>
                </div>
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
              </label>

              <div className="option-group">
                <span className="group-label">Hotkey Mode</span>
                <div className="segmented-control full-width" role="tablist">
                  <button
                    type="button"
                    className={settings.hotkeyMode === "hold" ? "active" : ""}
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        hotkeyMode: "hold",
                      })
                    }
                  >
                    Hold to talk
                  </button>
                  <button
                    type="button"
                    className={settings.hotkeyMode === "toggle" ? "active" : ""}
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        hotkeyMode: "toggle",
                      })
                    }
                  >
                    Toggle
                  </button>
                </div>
              </div>

              <div className="option-group">
                <span className="group-label">Global Hotkey</span>
                <div className="input-row">
                  <input
                    type="text"
                    readOnly={recordingHotkey}
                    value={recordingHotkey ? "Press shortcut keys (Esc to cancel)..." : hotkeyInput}
                    onChange={(e) => setHotkeyInput(e.target.value)}
                    onKeyDown={handleHotkeyKeyDown}
                    placeholder="Ctrl+Alt+Space"
                  />
                  <button
                    type="button"
                    className="ghost-btn"
                    onClick={() => {
                      setHotkeyMsg(null);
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
                </div>
                <div className="btn-row">
                  <button
                    type="button"
                    className="ghost-btn"
                    onClick={() => {
                      setRecordingHotkey(false);
                      void applyHotkeySpec("Ctrl+Alt+Space");
                    }}
                  >
                    Reset to Ctrl+Alt+Space
                  </button>
                </div>
                {hotkeyMsg && (
                  <p
                    className={`feedback ${
                      hotkeyMsg.type === "ok" ? "feedback-ok" : "feedback-err"
                    }`}
                  >
                    {hotkeyMsg.text}
                  </p>
                )}
              </div>

              <div className="option-group corrections-group">
                <div className="toggle-copy">
                  <strong>Personal Corrections</strong>
                  <span>
                    Word-to-word replacements applied after transliteration and stored locally (e.g. he → है).
                  </span>
                </div>

                <div className="correction-add-row">
                  <input
                    type="text"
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

                {corrError && (
                  <p className="feedback feedback-err">{corrError}</p>
                )}

                {settings.corrections.length > 0 && (
                  <div className="correction-list">
                    {settings.corrections.map((rule, idx) => (
                      <div key={`${rule.from}-${idx}`} className="correction-row">
                        <span className="correction-rule-text">
                          <strong>{rule.from}</strong> → {rule.to}
                        </span>
                        <button
                          type="button"
                          className="ghost-btn danger-btn"
                          onClick={() => handleRemoveCorrection(idx)}
                        >
                          Remove
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </div>
          )}

          {activeTab === "online" && (
            <div className="settings-section">
              <div className="section-head-row">
                <div className="section-head">
                  <h2>Online Provider</h2>
                  <p>
                    {settings.engineMode === "offline"
                      ? "Offline mode is active — no API key is required."
                      : "API keys are stored only in Windows Credential Manager."}
                  </p>
                </div>
                {settings.engineMode === "offline" ? (
                  <span className="badge badge-muted">Offline active</span>
                ) : (
                  <span className={`badge ${hasKey ? "badge-ok" : "badge-warn"}`}>
                    {hasKey ? "Key saved" : "No key saved"}
                  </span>
                )}
              </div>

              <div className="option-group">
                <span className="group-label">Active Engine</span>
                <div className="segmented-control full-width" role="tablist">
                  <button
                    type="button"
                    className={settings.engineMode === "online" ? "active" : ""}
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        engineMode: "online",
                      })
                    }
                  >
                    Online
                  </button>
                  <button
                    type="button"
                    className={
                      settings.engineMode === "offline" ? "active" : ""
                    }
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        engineMode: "offline",
                      })
                    }
                  >
                    Offline
                  </button>
                </div>
              </div>

              {settings.engineMode === "offline" ? (
                <div className="hotkey-box">
                  <div className="toggle-copy">
                    <strong>Running locally in Offline mode</strong>
                    <span>
                      On-device ONNX models do not require an API key.
                    </span>
                  </div>
                  <button
                    type="button"
                    className="ghost-btn"
                    onClick={() => onChangeTab("offline")}
                  >
                    Offline Models →
                  </button>
                </div>
              ) : (
                <>
                  <label className="field">
                    <span>Provider</span>
                    <select
                      value={settings.onlineProvider}
                      onChange={(e) =>
                        void onUpdateSettings({
                          ...settings,
                          onlineProvider: e.target.value,
                        })
                      }
                    >
                      {ONLINE_PROVIDERS.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.label}
                        </option>
                      ))}
                    </select>
                  </label>

                  <label className="field">
                    <span>API Subscription Key</span>
                    <div className="input-row">
                      <input
                        type="password"
                        autoComplete="off"
                        placeholder={
                          hasKey
                            ? "Enter new key to replace stored key..."
                            : "Paste Sarvam AI subscription key..."
                        }
                        value={apiKeyInput}
                        onChange={(e) => setApiKeyInput(e.target.value)}
                      />
                      <button
                        type="button"
                        className="primary-btn compact-btn"
                        disabled={keyBusy || !apiKeyInput.trim()}
                        onClick={() => void handleSaveKey()}
                      >
                        {keyAction === "save" ? "Saving..." : "Save"}
                      </button>
                    </div>
                  </label>

                  <div className="btn-row">
                    <button
                      type="button"
                      className="ghost-btn"
                      disabled={keyBusy}
                      onClick={() => void handleTestKey()}
                    >
                      {keyAction === "test" ? "Testing..." : "Test key"}
                    </button>
                    {hasKey && (
                      <button
                        type="button"
                        className="ghost-btn danger-btn"
                        disabled={keyBusy}
                        onClick={() => void handleDeleteKey()}
                      >
                        {keyAction === "delete" ? "Removing..." : "Remove key"}
                      </button>
                    )}
                  </div>

                  {keyMessage && (
                    <p
                      className={`feedback ${
                        keyMessage.type === "ok" ? "feedback-ok" : "feedback-err"
                      }`}
                    >
                      {keyMessage.text}
                    </p>
                  )}

                  <label className="setting-toggle-row">
                    <div className="toggle-copy">
                      <strong>Fall back to offline if online fails</strong>
                      <span>
                        Automatically try local ONNX engine on network error (for transliteration tasks 1–2 only)
                      </span>
                    </div>
                    <input
                      type="checkbox"
                      className="fluent-switch"
                      checked={settings.fallbackToOffline}
                      onChange={(e) =>
                        void onUpdateSettings({
                          ...settings,
                          fallbackToOffline: e.target.checked,
                        })
                      }
                    />
                  </label>
                </>
              )}
            </div>
          )}

          {activeTab === "offline" && (
            <div className="settings-section">
              <div className="section-head-row">
                <div className="section-head">
                  <h2>Offline Models</h2>
                  <p>
                    Download and verify ONNX models locally from Hugging Face.
                  </p>
                </div>
                <span className="badge badge-ok">Transliteration Ready</span>
              </div>

              <div className="option-group">
                <span className="group-label">Active Engine</span>
                <div className="segmented-control full-width" role="tablist">
                  <button
                    type="button"
                    className={settings.engineMode === "online" ? "active" : ""}
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        engineMode: "online",
                      })
                    }
                  >
                    Online
                  </button>
                  <button
                    type="button"
                    className={
                      settings.engineMode === "offline" ? "active" : ""
                    }
                    onClick={() =>
                      void onUpdateSettings({
                        ...settings,
                        engineMode: "offline",
                      })
                    }
                  >
                    Offline
                  </button>
                </div>
              </div>

              {modelNote && <p className="feedback feedback-err">{modelNote}</p>}

              <div className="model-list">
                {models.map((m) => {
                  const prog = progressById[m.id];
                  const isDownloading =
                    m.downloading || prog?.state === "downloading";
                  const errMsg = modelErrors[m.id];
                  const pct = isDownloading
                    ? Math.min(100, Math.max(0, prog?.percent ?? 0))
                    : m.installed
                      ? 100
                      : 0;

                  return (
                    <div key={m.id} className="model-row">
                      <div className="model-info">
                        <div className="model-name-line">
                          <strong>{m.name}</strong>
                          <span
                            className={`badge ${
                              isDownloading
                                ? "badge-warn"
                                : m.installed
                                  ? "badge-ok"
                                  : "badge-muted"
                            }`}
                          >
                            {isDownloading
                              ? `Downloading ${Math.round(pct)}%`
                              : m.installed
                                ? "Installed"
                                : "Not installed"}
                          </span>
                        </div>
                        <div className="model-meta">
                          <span>{m.task}</span>
                          <span>• {m.languages.join(" ↔ ")}</span>
                          <span>• {m.sizeLabel}</span>
                          <span>• {m.files.length} files</span>
                          <span>• {m.license}</span>
                        </div>
                        <div className="progress-track" aria-hidden="true">
                          <div
                            className="progress-fill"
                            style={{ width: `${pct}%` }}
                          />
                        </div>
                        {isDownloading && prog && (
                          <div className="model-progress-meta">
                            <span>
                              {formatMb(prog.bytesDownloaded)} /{" "}
                              {formatMb(prog.totalBytes)}
                            </span>
                            {prog.currentFile && (
                              <span>
                                • {prog.currentFile} ({prog.fileIndex}/
                                {prog.fileCount})
                              </span>
                            )}
                          </div>
                        )}
                        {errMsg && <div className="model-error">{errMsg}</div>}
                      </div>
                      <div className="model-actions">
                        {isDownloading ? (
                          <button
                            type="button"
                            className="ghost-btn danger-btn"
                            onClick={() => void handleCancelDownload(m.id)}
                          >
                            Cancel
                          </button>
                        ) : m.installed ? (
                          <button
                            type="button"
                            className="ghost-btn danger-btn"
                            onClick={() => void handleDeleteModel(m.id)}
                          >
                            Delete
                          </button>
                        ) : (
                          <button
                            type="button"
                            className="ghost-btn"
                            onClick={() => void handleDownloadModel(m.id)}
                          >
                            Download
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>

              <p className="license-note">
                <strong>Licenses &amp; Attribution:</strong> Models are fetched
                directly from Hugging Face at pinned commits into your local app
                data folder. Indic-Transliterate is Apache-2.0 (trained on
                AI4Bharat Aksharantar). OPUS-MT EN↔HI ONNX weights are converted
                from Helsinki-NLP (Apache-2.0 card; upstream CC-BY-4.0). Full
                card license notices are in <code>LICENSES.md</code>.
              </p>
            </div>
          )}
        </div>

        {(canScrollUp || canScrollDown) && (
          <div className="scroll-controls" aria-label="Scroll options">
            <button
              type="button"
              className="scroll-btn"
              disabled={!canScrollUp}
              onClick={() => scrollByStep(-120)}
              title="Scroll up"
              aria-label="Scroll up"
            >
              <ChevronUpIcon className="win-icon" />
              <span>Scroll up</span>
            </button>
            <button
              type="button"
              className="scroll-btn"
              disabled={!canScrollDown}
              onClick={() => scrollByStep(120)}
              title="Scroll down"
              aria-label="Scroll down"
            >
              <ChevronDownIcon className="win-icon" />
              <span>Scroll down</span>
            </button>
          </div>
        )}
      </section>
    </div>
  );
}
