import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import CustomSelect, { SelectOption } from "./CustomSelect";
import {
  AppSettings,
  DownloadProgressEvent,
  isEnglishDictationTask,
  ModelCategory,
  ModelStatus,
  resolveActiveTranslateModelId,
  resolveActiveVoiceModelId,
  resolveFastEnglishVoiceModelId,
  SystemSpecs,
} from "../types";

interface OfflineModelsViewProps {
  settings: AppSettings;
  models: ModelStatus[];
  systemSpecs: SystemSpecs | null;
  onRefreshModels: () => Promise<void>;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
}

interface CategoryConfig {
  id: ModelCategory;
  title: string;
  description: string;
}

const CATEGORIES: CategoryConfig[] = [
  {
    id: "text",
    title: "Text Model",
    description: "Phonetic Hinglish to Devanagari transliteration.",
  },
  {
    id: "voice",
    title: "Voice Model",
    description: "Offline speech recognition for Hindi & English.",
  },
  {
    id: "translate",
    title: "Translate Model",
    description: "Bidirectional English & Hindi sentence translation.",
  },
];

function formatMb(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

function fitBadgeInfo(fit: string): { label: string; className: string } {
  switch (fit) {
    case "recommended":
      return { label: "Recommended for your PC", className: "pill-accent" };
    case "heavy":
      return { label: "Heavy for your PC", className: "pill-warn" };
    default:
      return { label: "Good fit for your PC", className: "pill-muted" };
  }
}

function pickDefaultModelId(
  category: ModelCategory,
  catModels: ModelStatus[],
  settings: AppSettings,
  models: ModelStatus[],
  systemSpecs: SystemSpecs | null,
): string {
  if (catModels.length === 0) return "";

  if (category === "text") {
    if (
      settings.selectedTextModel &&
      catModels.some((m) => m.id === settings.selectedTextModel)
    ) {
      return settings.selectedTextModel;
    }
    return catModels[0].id;
  }

  if (category === "voice") {
    const resolvedId = isEnglishDictationTask(settings.task)
      ? resolveFastEnglishVoiceModelId(settings, models, systemSpecs?.tier)
      : resolveActiveVoiceModelId(settings, models, systemSpecs?.tier);
    if (catModels.some((m) => m.id === resolvedId)) {
      return resolvedId;
    }
    return catModels[0].id;
  }

  const preferredDir: "en-hi" | "hi-en" =
    settings.task === "english-to-hindi" ? "en-hi" : "hi-en";
  const resolvedId = resolveActiveTranslateModelId(
    preferredDir,
    settings,
    models,
    systemSpecs?.tier,
  );
  if (catModels.some((m) => m.id === resolvedId)) {
    return resolvedId;
  }
  const firstInstalled = catModels.find((m) => m.installed);
  return firstInstalled?.id ?? catModels[0].id;
}

export default function OfflineModelsView({
  settings,
  models,
  systemSpecs,
  onRefreshModels,
  onUpdateSettings,
}: OfflineModelsViewProps) {
  const [progressById, setProgressById] = useState<
    Record<string, DownloadProgressEvent>
  >({});
  const [modelErrors, setModelErrors] = useState<Record<string, string>>({});
  const [note, setNote] = useState<string>("");
  const [viewedByCat, setViewedByCat] = useState<
    Partial<Record<ModelCategory, string>>
  >({});
  const [focusedCategory, setFocusedCategory] =
    useState<ModelCategory>("voice");

  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  const refresh = useCallback(async () => {
    try {
      await onRefreshModels();
    } catch (err) {
      setNote(String(err));
    }
  }, [onRefreshModels]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const activateInstalledModel = useCallback(
    async (model: ModelStatus) => {
      const cur = settingsRef.current;
      if (model.category === "text") {
        if (cur.selectedTextModel !== model.id) {
          await onUpdateSettings({ ...cur, selectedTextModel: model.id });
        }
      } else if (model.category === "voice") {
        if (
          model.id !== "moonshine-base-onnx" &&
          cur.selectedVoiceModel !== model.id
        ) {
          await onUpdateSettings({ ...cur, selectedVoiceModel: model.id });
        }
      } else if (model.category === "translate") {
        if (model.direction === "en-hi" && cur.selectedEnHiModel !== model.id) {
          await onUpdateSettings({ ...cur, selectedEnHiModel: model.id });
        } else if (
          model.direction === "hi-en" &&
          cur.selectedHiEnModel !== model.id
        ) {
          await onUpdateSettings({ ...cur, selectedHiEnModel: model.id });
        }
      }
    },
    [onUpdateSettings],
  );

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
        void onRefreshModels();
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
  }, [onRefreshModels]);

  const handleSelectModel = (category: ModelCategory, modelId: string) => {
    setFocusedCategory(category);
    setViewedByCat((prev) => ({ ...prev, [category]: modelId }));
    const chosen = models.find((m) => m.id === modelId);
    if (chosen?.installed) {
      void activateInstalledModel(chosen);
    }
  };

  const handleDownloadModel = async (
    category: ModelCategory,
    model: ModelStatus,
  ) => {
    setFocusedCategory(category);
    setNote("");
    setModelErrors((prev) => {
      const next = { ...prev };
      delete next[model.id];
      return next;
    });
    try {
      await invoke("download_offline_model", { modelId: model.id });
      await onRefreshModels();
      await activateInstalledModel(model);
    } catch (err) {
      const msg = String(err);
      if (msg !== "Download cancelled.") {
        setModelErrors((prev) => ({ ...prev, [model.id]: msg }));
      }
      await onRefreshModels();
    }
  };

  const handleCancelDownload = async (modelId: string) => {
    try {
      await invoke("cancel_offline_download", { modelId });
    } catch (err) {
      setModelErrors((prev) => ({ ...prev, [modelId]: String(err) }));
    }
  };

  const handleDeleteModel = async (
    category: ModelCategory,
    model: ModelStatus,
  ) => {
    setFocusedCategory(category);
    setNote("");
    setModelErrors((prev) => {
      const next = { ...prev };
      delete next[model.id];
      return next;
    });
    try {
      await invoke("delete_offline_model", { modelId: model.id });
      const cur = settingsRef.current;
      const next: AppSettings = { ...cur };
      let changed = false;
      if (cur.selectedTextModel === model.id) {
        next.selectedTextModel = null;
        changed = true;
      }
      if (cur.selectedVoiceModel === model.id) {
        next.selectedVoiceModel = null;
        changed = true;
      }
      if (cur.selectedEnHiModel === model.id) {
        next.selectedEnHiModel = null;
        changed = true;
      }
      if (cur.selectedHiEnModel === model.id) {
        next.selectedHiEnModel = null;
        changed = true;
      }
      if (changed) {
        await onUpdateSettings(next);
      }
      await onRefreshModels();
    } catch (err) {
      setModelErrors((prev) => ({ ...prev, [model.id]: String(err) }));
    }
  };

  const modelsByCategory = useMemo(() => {
    const grouped: Record<ModelCategory, ModelStatus[]> = {
      text: [],
      voice: [],
      translate: [],
    };
    for (const m of models) {
      const cat =
        m.category === "voice" || m.category === "translate"
          ? m.category
          : "text";
      grouped[cat].push(m);
    }
    return grouped;
  }, [models]);

  const selectedByCategory = useMemo(() => {
    const map: Partial<Record<ModelCategory, ModelStatus>> = {};
    for (const cat of CATEGORIES) {
      const catModels = modelsByCategory[cat.id];
      const chosenId = viewedByCat[cat.id];
      map[cat.id] =
        catModels.find((m) => m.id === chosenId) ??
        catModels.find(
          (m) =>
            m.id ===
            pickDefaultModelId(
              cat.id,
              catModels,
              settings,
              models,
              systemSpecs,
            ),
        ) ??
        catModels[0];
    }
    return map;
  }, [modelsByCategory, viewedByCat, settings, models, systemSpecs]);

  const installedBytes = models
    .filter((m) => m.installed)
    .reduce((acc, m) => acc + m.sizeBytes, 0);

  const focusedModel = selectedByCategory[focusedCategory] ?? models[0];
  const focusedError = focusedModel ? modelErrors[focusedModel.id] : undefined;
  const activeDownloads: Array<{
    model: ModelStatus;
    prog?: DownloadProgressEvent;
  }> = models.flatMap((m) => {
    const prog = progressById[m.id];
    const active = Boolean(m.downloading || prog?.state === "downloading");
    return active ? [{ model: m, prog }] : [];
  });

  const preferredDir: "en-hi" | "hi-en" =
    settings.task === "english-to-hindi" ? "en-hi" : "hi-en";
  const activeTranslateId = resolveActiveTranslateModelId(
    preferredDir,
    settings,
    models,
    systemSpecs?.tier,
  );
  const recommendedIt2Id =
    preferredDir === "en-hi"
      ? "indictrans2-en-hi-onnx"
      : "indictrans2-hi-en-onnx";
  const recommendedIt2Model = models.find((m) => m.id === recommendedIt2Id);
  const showIt2UpgradeTip =
    systemSpecs?.tier === "high" &&
    activeTranslateId.startsWith("opus-mt-") &&
    Boolean(recommendedIt2Model) &&
    !recommendedIt2Model?.installed;

  return (
    <section className="shell-view">
      <header className="view-header">
        <div>
          <h2 className="view-title">Offline ONNX Models</h2>
          <p className="view-subtitle">
            Select active local Text, Voice, and Translate models stored on your
            PC.
          </p>
        </div>
        <span className="mono-chip">
          {formatMb(installedBytes)} used · Local
        </span>
      </header>

      {note && <p className="feedback feedback-err">{note}</p>}

      {showIt2UpgradeTip && recommendedIt2Model && (
        <div className="notice-pill notice-subtle">
          <span className="notice-text">
            Tip: Your {Math.round(systemSpecs?.totalRamGb ?? 16)} GB PC can run{" "}
            {recommendedIt2Model.name} ({recommendedIt2Model.sizeLabel}) for
            higher Hindi translation quality than OPUS-MT.
          </span>
          <button
            type="button"
            className="notice-link"
            onClick={() => handleSelectModel("translate", recommendedIt2Model.id)}
          >
            Select {recommendedIt2Model.name} →
          </button>
        </div>
      )}

      <div className="models-grid">
        {CATEGORIES.map((cat) => {
          const catModels = modelsByCategory[cat.id];
          const selected = selectedByCategory[cat.id];
          const options: SelectOption<string>[] = catModels.map((m) => ({
            value: m.id,
            label: m.name,
          }));

          const prog = selected ? progressById[selected.id] : undefined;
          const isDownloading = Boolean(
            selected && (selected.downloading || prog?.state === "downloading"),
          );
          const isFocused = focusedCategory === cat.id;

          return (
            <article
              key={cat.id}
              className={`fluent-card model-card model-category-card ${
                isFocused ? "is-focused" : ""
              }`}
              onClick={() => setFocusedCategory(cat.id)}
            >
              <div className="model-card-head">
                <h3 className="card-title">{cat.title}</h3>
                {selected && (
                  <span
                    className={`pill-badge ${
                      isDownloading
                        ? "pill-warn"
                        : selected.installed
                          ? "pill-accent"
                          : "pill-muted"
                    }`}
                  >
                    {isDownloading
                      ? "Downloading"
                      : selected.installed
                        ? "Ready"
                        : "Not installed"}
                  </span>
                )}
              </div>

              <p className="card-desc">{cat.description}</p>

              {selected && (
                <>
                  <CustomSelect<string>
                    id={`model-category-select-${cat.id}`}
                    ariaLabel={`Select ${cat.title}`}
                    value={selected.id}
                    options={options}
                    onChange={(id) => handleSelectModel(cat.id, id)}
                    className="model-category-select"
                  />

                  <div className="model-card-actions">
                    {isDownloading ? (
                      <button
                        type="button"
                        className="fluent-btn danger-btn"
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleCancelDownload(selected.id);
                        }}
                      >
                        Cancel
                      </button>
                    ) : selected.installed ? (
                      <button
                        type="button"
                        className="fluent-btn danger-btn"
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleDeleteModel(cat.id, selected);
                        }}
                      >
                        Delete
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="fluent-btn"
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleDownloadModel(cat.id, selected);
                        }}
                      >
                        Download Model
                      </button>
                    )}
                  </div>
                </>
              )}
            </article>
          );
        })}
      </div>

      {focusedModel && (
        <article className="fluent-card model-inspector-card">
          <div className="model-inspector-head">
            <div className="model-inspector-title-wrap">
              <h3 className="card-title">{focusedModel.name}</h3>
              <span
                className={`pill-badge ${fitBadgeInfo(focusedModel.fit).className}`}
              >
                {fitBadgeInfo(focusedModel.fit).label}
              </span>
            </div>

            {systemSpecs && (
              <span className="mono-chip">
                {systemSpecs.tierLabel} · {Math.round(systemSpecs.totalRamGb)}{" "}
                GB RAM
              </span>
            )}
          </div>

          <p className="model-inspector-reason">
            {focusedModel.fitReason || focusedModel.summary}
          </p>

          <div className="model-inspector-specs">
            <span className="mono-sm">
              Size: {focusedModel.sizeLabel || formatMb(focusedModel.sizeBytes)}
            </span>
            {focusedModel.ramUsageLabel && (
              <span className="mono-sm">
                Memory: {focusedModel.ramUsageLabel}
              </span>
            )}
            {focusedModel.minRamGb > 0 && (
              <span className="mono-sm">
                Min PC RAM: {focusedModel.minRamGb} GB
              </span>
            )}
            <span className="mono-sm">
              Status:{" "}
              {focusedModel.downloading ||
              progressById[focusedModel.id]?.state === "downloading"
                ? "Downloading"
                : focusedModel.installed
                  ? "Ready locally"
                  : "Not installed"}
            </span>
          </div>

          {focusedError && <div className="model-error">{focusedError}</div>}

          {activeDownloads.length > 0 && (
            <div className="model-inspector-downloads">
              {activeDownloads.map(({ model, prog }) => {
                const dlPct = Math.min(100, Math.max(0, prog?.percent ?? 0));
                return (
                  <div key={model.id} className="model-inspector-dl-row">
                    <div className="model-inspector-dl-head">
                      <span className="model-inspector-dl-name">
                        Downloading {model.name}… {Math.round(dlPct)}%
                      </span>
                      <div className="model-inspector-dl-right">
                        {prog && (
                          <span className="mono-sm">
                            {formatMb(prog.bytesDownloaded)} /{" "}
                            {formatMb(prog.totalBytes)}
                          </span>
                        )}
                        <button
                          type="button"
                          className="fluent-btn danger-btn copy-card-btn"
                          onClick={() => void handleCancelDownload(model.id)}
                        >
                          Cancel
                        </button>
                      </div>
                    </div>
                    <div className="progress-track" aria-hidden="true">
                      <div
                        className="progress-fill"
                        style={{ width: `${dlPct}%` }}
                      />
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </article>
      )}
    </section>
  );
}
