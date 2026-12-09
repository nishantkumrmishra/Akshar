export type ConversionMode = "transliterate" | "translate";
export type ConversionTask =
  | "hinglish-to-hindi"
  | "hindi-to-hinglish"
  | "english-to-hindi"
  | "hindi-to-english"
  | "hinglish-to-english";
export type TranslationTone = "formal" | "casual";
export type EngineMode = "online" | "offline";
export type ThemePreference = "dark" | "light" | "system";
export type CornerStyle = "rounded" | "sharp";
export type HotkeyMode = "hold" | "toggle";
export type SettingsTab = "appearance" | "behavior" | "online" | "offline";
export type FloatingStatus = "idle" | "listening" | "working";

export interface TaskMeta {
  id: ConversionTask;
  label: string;
  shortLabel: string;
  example: string;
  placeholder: string;
  usesTranslate: boolean;
  supportsOffline: boolean;
  swapTo: ConversionTask | null;
}

export const TASKS: TaskMeta[] = [
  {
    id: "hinglish-to-hindi",
    label: "1. Hinglish → Hindi (transliterate)",
    shortLabel: "Hinglish → Hindi",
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
    example: "my name → मेरा नाम",
    placeholder: "Hello, how is the weather today?",
    usesTranslate: true,
    supportsOffline: false,
    swapTo: "hindi-to-english",
  },
  {
    id: "hindi-to-english",
    label: "4. Hindi → English (translate meaning)",
    shortLabel: "Hindi → English",
    example: "मेरा नाम → my name",
    placeholder: "नमस्ते, आज मौसम कैसा है?",
    usesTranslate: true,
    supportsOffline: false,
    swapTo: "english-to-hindi",
  },
  {
    id: "hinglish-to-english",
    label: "5. Hinglish → English (transliterate to Hindi, then translate)",
    shortLabel: "Hinglish → English",
    example: "mera naam kya hai → what is my name",
    placeholder: "Aaj ka mausam bahut achha hai",
    usesTranslate: true,
    supportsOffline: false,
    swapTo: null,
  },
];

export function getTaskMeta(task: ConversionTask): TaskMeta {
  return TASKS.find((t) => t.id === task) ?? TASKS[0];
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

export const ONLINE_PROVIDERS = [{ id: "sarvam", label: "Sarvam AI" }];

export interface CorrectionRule {
  from: string;
  to: string;
}

export interface AppSettings {
  engineMode: EngineMode;
  onlineProvider: string;
  fallbackToOffline: boolean;
  selectedOfflineModel: string | null;
  task: ConversionTask;
  translationTone: TranslationTone;
  corrections: CorrectionRule[];
  conversionMode: ConversionMode;
  fromLang: string;
  toLang: string;
  theme: ThemePreference;
  cornerStyle: CornerStyle;
  alwaysOnTop: boolean;
  autoConvert: boolean;
  floatingHotkey: string;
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
  usedFallback: boolean;
  targetTitle: string;
  notice?: string | null;
  error?: string | null;
  hotkeyLabel: string;
  hotkeyMode: HotkeyMode;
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

export interface ConvertResponse {
  output: string;
  providerUsed: string;
  chunkCount: number;
  usedFallback: boolean;
  intermediateHindi?: string | null;
}

export interface ProviderError {
  kind: string;
  message: string;
}
