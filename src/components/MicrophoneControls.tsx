import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import CustomSelect, { SelectOption } from "./CustomSelect";
import { CheckIcon, CopyIcon, MicIcon } from "./WinIcons";
import { MicrophoneDevice } from "../types";

interface MicrophoneControlsProps {
  selectedMicrophone?: string | null;
  micSensitivity?: number;
  onSelectMicrophone: (deviceName: string | null) => void;
  onChangeSensitivity: (sensitivity: number) => void;
  idPrefix?: string;
  variant?: "card" | "rows";
}

export default function MicrophoneControls({
  selectedMicrophone,
  micSensitivity = 1.0,
  onSelectMicrophone,
  onChangeSensitivity,
  idPrefix = "mic",
  variant = "card",
}: MicrophoneControlsProps) {
  const [devices, setDevices] = useState<MicrophoneDevice[]>([]);
  const [loadingDevices, setLoadingDevices] = useState<boolean>(false);
  const [deviceError, setDeviceError] = useState<string>("");

  const [testing, setTesting] = useState<boolean>(false);
  const [testLevel, setTestLevel] = useState<number>(0);
  const [testError, setTestError] = useState<string>("");
  const [copiedErrorKey, setCopiedErrorKey] = useState<"device" | "test" | null>(
    null,
  );

  const [sensitivityDraft, setSensitivityDraft] =
    useState<number>(micSensitivity);

  const testingRef = useRef<boolean>(false);
  testingRef.current = testing;
  const debounceTimerRef = useRef<number | null>(null);

  useEffect(() => {
    setSensitivityDraft(micSensitivity);
  }, [micSensitivity]);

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

  const stopTest = useCallback(async () => {
    if (!testingRef.current) return;
    setTesting(false);
    setTestLevel(0);
    try {
      await invoke("cancel_voice_recording");
    } catch {
      // ignore cancel failures
    }
  }, []);

  const startTest = useCallback(
    async (deviceName: string | null, sensitivity: number) => {
      setTestError("");
      try {
        await invoke("start_mic_test", {
          deviceName,
          sensitivity,
        });
        setTesting(true);
      } catch (err) {
        setTesting(false);
        setTestLevel(0);
        setTestError(String(err));
      }
    },
    [],
  );

  useEffect(() => {
    if (!testing) {
      setTestLevel(0);
      return;
    }

    let active = true;
    const timer = window.setInterval(() => {
      invoke<number>("get_voice_level")
        .then((lvl) => {
          if (active) {
            setTestLevel(Math.min(1, Math.max(0, lvl)));
          }
        })
        .catch((err) => {
          if (!active) return;
          setTestError(String(err));
          setTesting(false);
          setTestLevel(0);
          void invoke("cancel_voice_recording").catch(() => {});
        });
    }, 80);

    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [testing]);

  useEffect(() => {
    return () => {
      if (debounceTimerRef.current !== null) {
        window.clearTimeout(debounceTimerRef.current);
      }
      if (testingRef.current) {
        void invoke("cancel_voice_recording").catch(() => {});
      }
    };
  }, []);

  const copyInlineError = async (key: "device" | "test", text: string) => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setCopiedErrorKey(key);
      window.setTimeout(() => setCopiedErrorKey(null), 1500);
    } catch {
      // ignore clipboard errors
    }
  };

  const currentMicValue = selectedMicrophone ?? "";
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

  const handleMicChange = (val: string) => {
    const nextMic = val ? val : null;
    onSelectMicrophone(nextMic);
    setTestError("");
    if (testing) {
      void startTest(nextMic, sensitivityDraft);
    }
  };

  const handleSensitivityInput = (nextRaw: number) => {
    const next = Math.min(3.0, Math.max(0.25, Math.round(nextRaw * 20) / 20));
    setSensitivityDraft(next);
    if (testing) {
      void invoke("set_voice_sensitivity", { sensitivity: next }).catch(
        () => {},
      );
    }
    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current);
    }
    debounceTimerRef.current = window.setTimeout(() => {
      debounceTimerRef.current = null;
      onChangeSensitivity(next);
    }, 140);
  };

  const handleResetSensitivity = () => {
    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }
    setSensitivityDraft(1.0);
    if (testing) {
      void invoke("set_voice_sensitivity", { sensitivity: 1.0 }).catch(
        () => {},
      );
    }
    onChangeSensitivity(1.0);
  };

  const pctGain = Math.round(sensitivityDraft * 100);
  const meterPct = Math.round(Math.min(1, testLevel * 1.15) * 100);

  if (variant === "rows") {
    return (
      <>
        <div className="settings-row">
          <div className="settings-row-copy">
            <label
              htmlFor={`${idPrefix}-device-select`}
              className="settings-row-title"
            >
              Input Microphone
            </label>
            <small className="settings-row-desc">
              Choose the recording device used for offline speech dictation.
            </small>
            {deviceError && (
              <div className="inline-error-row" role="alert">
                <span className="feedback feedback-err">{deviceError}</span>
                <button
                  type="button"
                  className="inline-copy-err-btn"
                  onClick={() => void copyInlineError("device", deviceError)}
                >
                  {copiedErrorKey === "device" ? (
                    <CheckIcon className="win-icon-sm" />
                  ) : (
                    <CopyIcon className="win-icon-sm" />
                  )}
                  <span>{copiedErrorKey === "device" ? "Copied" : "Copy"}</span>
                </button>
              </div>
            )}
          </div>
          <div className="settings-row-control settings-row-control-wide">
            <div className="input-row">
              <CustomSelect<string>
                id={`${idPrefix}-device-select`}
                ariaLabel="Input Microphone"
                value={currentMicValue}
                options={micOptions}
                onChange={handleMicChange}
                className="settings-select-full mic-select-flex"
              />
              <button
                type="button"
                className="fluent-btn"
                disabled={loadingDevices}
                onClick={() => void refreshDevices()}
                title="Refresh microphone list"
              >
                {loadingDevices ? "..." : "Refresh"}
              </button>
            </div>
          </div>
        </div>

        <div className="settings-row">
          <div className="settings-row-copy">
            <label
              htmlFor={`${idPrefix}-sensitivity`}
              className="settings-row-title"
            >
              Microphone Sensitivity
            </label>
            <small className="settings-row-desc">
              Adjust input gain from 25% (quiet) to 300% (boost).
            </small>
          </div>
          <div className="settings-row-control settings-row-control-wide">
            <div className="mic-row-slider-wrap">
              <input
                id={`${idPrefix}-sensitivity`}
                type="range"
                min={0.25}
                max={3.0}
                step={0.05}
                value={sensitivityDraft}
                onChange={(e) => handleSensitivityInput(Number(e.target.value))}
                className="fluent-range"
              />
              <span className="mono-sm accent-value mic-row-gain-pct">
                {pctGain}%
              </span>
              {Math.abs(sensitivityDraft - 1.0) > 0.01 && (
                <button
                  type="button"
                  className="clear-link-btn"
                  onClick={handleResetSensitivity}
                >
                  Reset
                </button>
              )}
            </div>
          </div>
        </div>

        <div className="settings-row">
          <div className="settings-row-copy">
            <span className="settings-row-title">Microphone Level Test</span>
            <small className="settings-row-desc">
              {testing
                ? "Speak normally — aim for 30%–75% on the meter without clipping."
                : "Test live input levels with your selected microphone and gain."}
            </small>
            {testError && (
              <div className="inline-error-row" role="alert">
                <span className="feedback feedback-err">{testError}</span>
                <button
                  type="button"
                  className="inline-copy-err-btn"
                  onClick={() => void copyInlineError("test", testError)}
                >
                  {copiedErrorKey === "test" ? (
                    <CheckIcon className="win-icon-sm" />
                  ) : (
                    <CopyIcon className="win-icon-sm" />
                  )}
                  <span>{copiedErrorKey === "test" ? "Copied" : "Copy"}</span>
                </button>
              </div>
            )}
          </div>
          <div className="settings-row-control settings-row-control-wide">
            <div className="mic-test-row">
              <button
                type="button"
                className={`fluent-btn ${testing ? "danger-btn" : ""}`}
                onClick={() => {
                  if (testing) {
                    void stopTest();
                  } else {
                    void startTest(selectedMicrophone ?? null, sensitivityDraft);
                  }
                }}
              >
                <MicIcon className="win-icon-sm" />
                <span>{testing ? "Stop Test" : "Test Mic"}</span>
              </button>
              <div
                className="mic-meter-track"
                aria-label="Live microphone input level"
              >
                <div
                  className={`mic-meter-fill ${testing ? "is-active" : ""}`}
                  style={{ width: `${meterPct}%` }}
                />
              </div>
              <span className="mono-sm mic-meter-pct">
                {testing ? `${meterPct}%` : "Idle"}
              </span>
            </div>
          </div>
        </div>
      </>
    );
  }

  return (
    <div className="mic-controls-stack">
      <div className="settings-field">
        <label htmlFor={`${idPrefix}-device-select`} className="card-field-label">
          Input Microphone
        </label>
        <div className="input-row">
          <CustomSelect<string>
            id={`${idPrefix}-device-select`}
            ariaLabel="Input Microphone"
            value={currentMicValue}
            options={micOptions}
            onChange={handleMicChange}
            className="settings-select-full mic-select-flex"
          />
          <button
            type="button"
            className="fluent-btn"
            disabled={loadingDevices}
            onClick={() => void refreshDevices()}
            title="Refresh microphone list"
          >
            {loadingDevices ? "..." : "Refresh"}
          </button>
        </div>
        {deviceError && (
          <div className="inline-error-row" role="alert">
            <span className="feedback feedback-err">{deviceError}</span>
            <button
              type="button"
              className="inline-copy-err-btn"
              onClick={() => void copyInlineError("device", deviceError)}
            >
              {copiedErrorKey === "device" ? (
                <CheckIcon className="win-icon-sm" />
              ) : (
                <CopyIcon className="win-icon-sm" />
              )}
              <span>{copiedErrorKey === "device" ? "Copied" : "Copy"}</span>
            </button>
          </div>
        )}
      </div>

      <div className="settings-field">
        <div className="mic-slider-header">
          <label htmlFor={`${idPrefix}-sensitivity`} className="card-field-label">
            Microphone Sensitivity (Input Gain)
          </label>
          <div className="mic-slider-meta">
            <span className="mono-sm accent-value">{pctGain}%</span>
            {Math.abs(sensitivityDraft - 1.0) > 0.01 && (
              <button
                type="button"
                className="clear-link-btn"
                onClick={handleResetSensitivity}
              >
                Reset
              </button>
            )}
          </div>
        </div>
        <input
          id={`${idPrefix}-sensitivity`}
          type="range"
          min={0.25}
          max={3.0}
          step={0.05}
          value={sensitivityDraft}
          onChange={(e) => handleSensitivityInput(Number(e.target.value))}
          className="fluent-range"
        />
        <div className="mic-slider-scale mono-sm">
          <span>25% (Quiet)</span>
          <span>100%</span>
          <span>300% (Boost)</span>
        </div>
      </div>

      <div className="mic-test-box">
        <div className="mic-test-row">
          <button
            type="button"
            className={`fluent-btn ${testing ? "danger-btn" : ""}`}
            onClick={() => {
              if (testing) {
                void stopTest();
              } else {
                void startTest(selectedMicrophone ?? null, sensitivityDraft);
              }
            }}
          >
            <MicIcon className="win-icon-sm" />
            <span>{testing ? "Stop Mic Test" : "Test Microphone"}</span>
          </button>
          <div className="mic-meter-track" aria-label="Live microphone input level">
            <div
              className={`mic-meter-fill ${testing ? "is-active" : ""}`}
              style={{ width: `${meterPct}%` }}
            />
          </div>
          <span className="mono-sm mic-meter-pct">
            {testing ? `${meterPct}%` : "Idle"}
          </span>
        </div>
        <p className="mic-test-hint">
          {testing
            ? "Speak normally — aim for 30%–75% on the meter without hitting 100%."
            : "Click Test Microphone to verify input levels with your current gain."}
        </p>
        {testError && (
          <div className="inline-error-row" role="alert">
            <span className="feedback feedback-err">{testError}</span>
            <button
              type="button"
              className="inline-copy-err-btn"
              onClick={() => void copyInlineError("test", testError)}
            >
              {copiedErrorKey === "test" ? (
                <CheckIcon className="win-icon-sm" />
              ) : (
                <CopyIcon className="win-icon-sm" />
              )}
              <span>{copiedErrorKey === "test" ? "Copied" : "Copy"}</span>
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
