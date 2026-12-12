export type ConversionMode = "transliterate" | "translate";
export type ConversionTask =
  | "hinglish-to-hindi"
  | "hindi-to-hinglish"
  | "english-to-hindi"
  | "hindi-to-english"
  | "hinglish-to-english"
  | "english-dictate"
  | "english-dictate-raw";
export type ThemePreference = "dark" | "light" | "system";
export type CornerStyle = "rounded" | "sharp";
export type HotkeyMode = "hold" | "toggle";
export type SettingsTab = "appearance" | "behavior" | "offline";
export type MainNavView =
  | "converter"
  | "dictation"
  | "history"
  | "models"
  | "settings";
export type FloatingStatus = "idle" | "listening" | "working";
export type LangEndpoint = "hinglish" | "hindi" | "english";
export type ModelCategory = "text" | "voice" | "translate";

export interface HistoryEntry {
  id: string;
  sourceText: string;
  outputText: string;
  task: ConversionTask;
  actionLabel: "Transliterate" | "Translate";
  taskShortLabel: string;
  latencyMs: number;
  createdAt: number;
}

export interface TaskMeta {
  id: ConversionTask;
  label: string;
  shortLabel: string;
  sourceEndpoint: LangEndpoint;
  targetEndpoint: LangEndpoint;
  sourceTag: string;
  targetTag: string;
  actionLabel: "Transliterate" | "Translate";
  example: string;
  placeholder: string;
  usesTranslate: boolean;
  supportsOffline: boolean;
  swapTo: ConversionTask | null;
  dictateOnly?: boolean;
}

export const LANG_ENDPOINTS: { value: LangEndpoint; label: string }[] = [
  { value: "hinglish", label: "Hinglish (Latin)" },
  { value: "hindi", label: "Hindi (Devanagari)" },
  { value: "english", label: "English" },
];

export const TASKS: TaskMeta[] = [
  {
    id: "hinglish-to-hindi",
    label: "1. Hinglish → Hindi (transliterate)",
    shortLabel: "Hinglish → Hindi",
    sourceEndpoint: "hinglish",
    targetEndpoint: "hindi",
    sourceTag: "Hinglish",
    targetTag: "Devanagari",
    actionLabel: "Transliterate",
    example: "mera naam → मेरा नाम",
    placeholder: "Namaste, aaj ka mausam kaisa hai?",
    usesTranslate: false,
    supportsOffline: true,
    swapTo: "hindi-to-hinglish",
  },
  {
    id: "hindi-to-hinglish",
    label: "2. Hindi → Hinglish (transliterate to Roman letters)",
    shortLabel: "Hindi → Hinglish",
    sourceEndpoint: "hindi",
    targetEndpoint: "hinglish",
    sourceTag: "Devanagari",
    targetTag: "Hinglish",
    actionLabel: "Transliterate",
    example: "मेरा नाम → mera naam",
    placeholder: "नमस्ते, आज का मौसम कैसा है?",
    usesTranslate: false,
    supportsOffline: true,
    swapTo: "hinglish-to-hindi",
  },
  {
    id: "english-to-hindi",
    label: "3. English → Hindi (translate meaning)",
    shortLabel: "English → Hindi",
    sourceEndpoint: "english",
    targetEndpoint: "hindi",
    sourceTag: "English",
    targetTag: "Devanagari",
    actionLabel: "Translate",
    example: "my name → मेरा नाम",
    placeholder: "Hello, how is the weather today?",
    usesTranslate: true,
    supportsOffline: true,
    swapTo: "hindi-to-english",
  },
  {
    id: "hindi-to-english",
    label: "4. Hindi → English (translate meaning)",
    shortLabel: "Hindi → English",
    sourceEndpoint: "hindi",
    targetEndpoint: "english",
    sourceTag: "Devanagari",
    targetTag: "English",
    actionLabel: "Translate",
    example: "मेरा नाम → my name",
    placeholder: "नमस्ते, आज का मौसम कैसा है?",
    usesTranslate: true,
    supportsOffline: true,
    swapTo: "english-to-hindi",
  },
  {
    id: "hinglish-to-english",
    label: "5. Hinglish → English (transliterate to Hindi, then translate)",
    shortLabel: "Hinglish → English",
    sourceEndpoint: "hinglish",
    targetEndpoint: "english",
    sourceTag: "Hinglish",
    targetTag: "English",
    actionLabel: "Translate",
    example: "mera naam kya hai → what is my name",
    placeholder: "Aaj ka mausam bahut achha hai",
    usesTranslate: true,
    supportsOffline: true,
    swapTo: null,
  },
  {
    id: "english-dictate",
    label: "6. English (Live Dictation · Auto-Punctuation)",
    shortLabel: "English (Live)",
    sourceEndpoint: "english",
    targetEndpoint: "english",
    sourceTag: "English",
    targetTag: "English",
    actionLabel: "Transliterate",
    example: "speak naturally → Hello, how are you?",
    placeholder: "Speak naturally in English...",
    usesTranslate: false,
    supportsOffline: true,
    swapTo: null,
    dictateOnly: true,
  },
  {
    id: "english-dictate-raw",
    label: "7. English (Live Dictation · No Punctuation)",
    shortLabel: "English (No Punct)",
    sourceEndpoint: "english",
    targetEndpoint: "english",
    sourceTag: "English",
    targetTag: "English",
    actionLabel: "Transliterate",
    example: "speak naturally → hello how are you",
    placeholder: "Speak plain unpunctuated English...",
    usesTranslate: false,
    supportsOffline: true,
    swapTo: null,
    dictateOnly: true,
  },
];

export function isEnglishDictationTask(task: ConversionTask): boolean {
  return task === "english-dictate" || task === "english-dictate-raw";
}

export function getTaskMeta(task: ConversionTask): TaskMeta {
  return TASKS.find((t) => t.id === task) ?? TASKS[0];
}

export function getValidTargetEndpoints(source: LangEndpoint): LangEndpoint[] {
  switch (source) {
    case "hinglish":
      return ["hindi", "english"];
    case "hindi":
      return ["hinglish", "english"];
    case "english":
      return ["hindi", "english"];
  }
}

export function resolveTaskFromEndpoints(
  source: LangEndpoint,
  target: LangEndpoint,
): ConversionTask {
  if (source === "hinglish" && target === "hindi") return "hinglish-to-hindi";
  if (source === "hinglish" && target === "english") return "hinglish-to-english";
  if (source === "hindi" && target === "hinglish") return "hindi-to-hinglish";
  if (source === "hindi" && target === "english") return "hindi-to-english";
  if (source === "english" && target === "hindi") return "english-to-hindi";
  if (source === "english" && target === "english") return "english-dictate";

  const firstValid = getValidTargetEndpoints(source)[0];
  return resolveTaskFromEndpoints(source, firstValid);
}

export function resolveTaskFromAction(
  currentTask: ConversionTask,
  action: ConversionMode,
): ConversionTask {
  const meta = getTaskMeta(currentTask);
  if (action === "transliterate") {
    if (meta.sourceEndpoint === "hindi") return "hindi-to-hinglish";
    if (meta.sourceEndpoint === "english") return "english-dictate";
    return "hinglish-to-hindi";
  }
  if (meta.sourceEndpoint === "english") return "english-to-hindi";
  if (meta.sourceEndpoint === "hindi") return "hindi-to-english";
  return "hinglish-to-english";
}

export const MODEL_SHORT_NAMES: Record<string, string> = {
  "indic-transliterate-onnx": "Indic-Transliterate",
  "moonshine-base-onnx": "Moonshine Base EN INT8",
  "whisper-tiny-onnx": "Whisper Tiny INT8",
  "whisper-base-onnx": "Whisper Base INT8",
  "whisper-small-onnx": "Whisper Small INT8",
  "opus-mt-en-hi-onnx": "OPUS-MT EN → HI",
  "opus-mt-hi-en-onnx": "OPUS-MT HI → EN",
  "indictrans2-en-hi-onnx": "IndicTrans2 EN → HI",
  "indictrans2-hi-en-onnx": "IndicTrans2 HI → EN",
};

export function resolveActiveTranslateModelId(
  direction: "en-hi" | "hi-en",
  settings?: AppSettings,
  models: ModelStatus[] = [],
  systemTier?: string,
): string {
  const opusId =
    direction === "en-hi" ? "opus-mt-en-hi-onnx" : "opus-mt-hi-en-onnx";
  const it2Id =
    direction === "en-hi" ? "indictrans2-en-hi-onnx" : "indictrans2-hi-en-onnx";
  const explicit =
    direction === "en-hi"
      ? settings?.selectedEnHiModel
      : settings?.selectedHiEnModel;

  if (explicit === opusId || explicit === it2Id) {
    return explicit;
  }

  const opusOk = models.some((m) => m.id === opusId && m.installed);
  const it2Ok = models.some((m) => m.id === it2Id && m.installed);
  const preferIt2 = systemTier === "high";

  if (opusOk && it2Ok) {
    return preferIt2 ? it2Id : opusId;
  }
  if (opusOk) return opusId;
  if (it2Ok) return it2Id;
  return preferIt2 ? it2Id : opusId;
}

export function resolveActiveVoiceModelId(
  settings?: AppSettings,
  models: ModelStatus[] = [],
  systemTier?: string,
): string {
  const explicit = settings?.selectedVoiceModel;
  if (
    explicit === "whisper-tiny-onnx" ||
    explicit === "whisper-base-onnx" ||
    explicit === "whisper-small-onnx"
  ) {
    return explicit;
  }

  const preferred =
    systemTier === "low"
      ? ["whisper-tiny-onnx", "whisper-base-onnx", "whisper-small-onnx"]
      : systemTier === "mid"
        ? ["whisper-base-onnx", "whisper-tiny-onnx", "whisper-small-onnx"]
        : ["whisper-small-onnx", "whisper-base-onnx", "whisper-tiny-onnx"];

  for (const id of preferred) {
    if (models.some((m) => m.id === id && m.installed)) {
      return id;
    }
  }
  return preferred[0];
}

export function resolveFastEnglishVoiceModelId(
  settings?: AppSettings,
  models: ModelStatus[] = [],
  systemTier?: string,
): string {
  if (models.some((m) => m.id === "moonshine-base-onnx" && m.installed)) {
    return "moonshine-base-onnx";
  }
  const fallback = resolveActiveVoiceModelId(settings, models, systemTier);
  if (models.some((m) => m.id === fallback && m.installed)) {
    return fallback;
  }
  return "moonshine-base-onnx";
}

export function getRequiredModelIds(
  task: ConversionTask,
  settings?: AppSettings,
  models: ModelStatus[] = [],
  systemTier?: string,
): string[] {
  switch (task) {
    case "hinglish-to-hindi":
    case "hindi-to-hinglish":
      return ["indic-transliterate-onnx"];
    case "english-to-hindi":
      return [
        resolveActiveTranslateModelId("en-hi", settings, models, systemTier),
      ];
    case "hindi-to-english":
      return [
        resolveActiveTranslateModelId("hi-en", settings, models, systemTier),
      ];
    case "hinglish-to-english":
      return [
        "indic-transliterate-onnx",
        resolveActiveTranslateModelId("hi-en", settings, models, systemTier),
      ];
    case "english-dictate":
    case "english-dictate-raw":
      return [resolveFastEnglishVoiceModelId(settings, models, systemTier)];
  }
}

export function getAutoModelName(
  task: ConversionTask,
  settings?: AppSettings,
  models: ModelStatus[] = [],
  systemTier?: string,
): string {
  return getRequiredModelIds(task, settings, models, systemTier)
    .map((id) => MODEL_SHORT_NAMES[id] ?? id)
    .join(" + ");
}

export interface LanguageOption {
  code: string;
  label: string;
  shortLabel: string;
}

export const LANGUAGES: LanguageOption[] = [
  { code: "en-IN", label: "English / Hinglish", shortLabel: "Hinglish" },
  { code: "hi-IN", label: "Hindi (Devanagari)", shortLabel: "Devanagari" },
];

export interface CorrectionRule {
  from: string;
  to: string;
}

export interface MicrophoneDevice {
  name: string;
  isDefault: boolean;
}

export interface AppSettings {
  selectedOfflineModel: string | null;
  selectedTextModel?: string | null;
  selectedVoiceModel?: string | null;
  selectedEnHiModel?: string | null;
  selectedHiEnModel?: string | null;
  voiceLanguage?: string;
  selectedMicrophone?: string | null;
  micSensitivity?: number;
  setupCompleted?: boolean;
  task: ConversionTask;
  corrections: CorrectionRule[];
  conversionMode: ConversionMode;
  fromLang: string;
  toLang: string;
  theme: ThemePreference;
  cornerStyle: CornerStyle;
  alwaysOnTop: boolean;
  autoConvert: boolean;
  autoPunctuation?: boolean;
  continuousDictation?: boolean;
  floatingHotkey: string;
  voiceHotkey?: string;
  hotkeyMode: HotkeyMode;
}

export interface FloatingBarState {
  status: FloatingStatus;
  expanded: boolean;
  originalText: string;
  convertedText: string;
  task: ConversionTask;
  taskLabel: string;
  fromLang: string;
  toLang: string;
  conversionMode: string;
  engineLabel: string;
  targetTitle: string;
  notice?: string | null;
  error?: string | null;
  hotkeyLabel: string;
  voiceHotkeyLabel?: string;
  hotkeyMode: HotkeyMode;
  inputLevel: number;
}

export interface ModelFileSpec {
  path: string;
  url: string;
  sizeBytes: number;
  sha256: string;
}

export interface ModelStatus {
  id: string;
  name: string;
  category: string;
  direction: string;
  edition: string;
  tier: string;
  minRamGb: number;
  ramUsageLabel: string;
  summary: string;
  task: string;
  languages: string[];
  sizeBytes: number;
  sizeLabel: string;
  license: string;
  repo: string;
  revision: string;
  files: ModelFileSpec[];
  installed: boolean;
  downloading: boolean;
  stubbed: boolean;
  fit: string;
  fitReason: string;
}

export interface SystemSpecs {
  cpuName: string;
  physicalCores: number;
  logicalCores: number;
  totalRamGb: number;
  availableRamGb: number;
  tier: string;
  tierLabel: string;
  summary: string;
}

export interface VoiceDictationResult {
  transcript: string;
  convertedText: string;
  engineLabel: string;
  detectedLanguage?: string | null;
}

export interface DownloadProgressEvent {
  modelId: string;
  state: "downloading" | "completed" | "cancelled" | "error";
  bytesDownloaded: number;
  totalBytes: number;
  percent: number;
  currentFile: string;
  fileIndex: number;
  fileCount: number;
  error?: string | null;
}

export interface OfflineModelStatusEvent {
  modelId: string;
  state: "loading" | "ready" | "unloaded";
}

export interface ConvertResponse {
  output: string;
  providerUsed: string;
  chunkCount: number;
  intermediateHindi?: string | null;
  containsUrlOrEmail?: boolean;
}

export interface ProviderError {
  kind: string;
  message: string;
}
