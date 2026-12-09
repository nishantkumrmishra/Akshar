use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const STORE_FILE: &str = "settings.json";
const SETTINGS_KEY: &str = "app_settings";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ConversionTask {
    HinglishToHindi,
    HindiToHinglish,
    EnglishToHindi,
    HindiToEnglish,
    HinglishToEnglish,
}

impl Default for ConversionTask {
    fn default() -> Self {
        Self::HinglishToHindi
    }
}

impl ConversionTask {
    pub fn from_lang(self) -> &'static str {
        match self {
            Self::HinglishToHindi | Self::EnglishToHindi | Self::HinglishToEnglish => "en-IN",
            Self::HindiToHinglish | Self::HindiToEnglish => "hi-IN",
        }
    }

    pub fn to_lang(self) -> &'static str {
        match self {
            Self::HinglishToHindi | Self::EnglishToHindi => "hi-IN",
            Self::HindiToHinglish | Self::HindiToEnglish | Self::HinglishToEnglish => "en-IN",
        }
    }

    pub fn conversion_mode_str(self) -> &'static str {
        match self {
            Self::HinglishToHindi | Self::HindiToHinglish => "transliterate",
            Self::EnglishToHindi | Self::HindiToEnglish | Self::HinglishToEnglish => "translate",
        }
    }

    pub fn supports_offline(self) -> bool {
        matches!(self, Self::HinglishToHindi | Self::HindiToHinglish)
    }

    pub fn uses_translate(self) -> bool {
        matches!(
            self,
            Self::EnglishToHindi | Self::HindiToEnglish | Self::HinglishToEnglish
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HinglishToHindi => "Hinglish → Hindi",
            Self::HindiToHinglish => "Hindi → Hinglish",
            Self::EnglishToHindi => "English → Hindi",
            Self::HindiToEnglish => "Hindi → English",
            Self::HinglishToEnglish => "Hinglish → English",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TranslationTone {
    Formal,
    Casual,
}

impl Default for TranslationTone {
    fn default() -> Self {
        Self::Formal
    }
}

impl TranslationTone {
    pub fn sarvam_mode(self) -> &'static str {
        match self {
            Self::Formal => "formal",
            Self::Casual => "modern-colloquial",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CorrectionRule {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EngineMode {
    Online,
    Offline,
}

impl Default for EngineMode {
    fn default() -> Self {
        Self::Online
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    Dark,
    Light,
    System,
}

impl Default for ThemePreference {
    fn default() -> Self {
        Self::Dark
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CornerStyle {
    Rounded,
    Sharp,
}

impl Default for CornerStyle {
    fn default() -> Self {
        Self::Rounded
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyMode {
    Hold,
    Toggle,
}

impl Default for HotkeyMode {
    fn default() -> Self {
        Self::Hold
    }
}

fn default_conversion_mode() -> String {
    "transliterate".to_string()
}

fn default_from_lang() -> String {
    "en-IN".to_string()
}

fn default_to_lang() -> String {
    "hi-IN".to_string()
}

fn default_online_provider() -> String {
    "sarvam".to_string()
}

fn default_floating_hotkey() -> String {
    "Ctrl+Alt+Space".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub engine_mode: EngineMode,
    #[serde(default = "default_online_provider")]
    pub online_provider: String,
    #[serde(default)]
    pub fallback_to_offline: bool,
    #[serde(default)]
    pub selected_offline_model: Option<String>,
    #[serde(default)]
    pub task: ConversionTask,
    #[serde(default)]
    pub translation_tone: TranslationTone,
    #[serde(default)]
    pub corrections: Vec<CorrectionRule>,
    #[serde(default = "default_conversion_mode")]
    pub conversion_mode: String,
    #[serde(default = "default_from_lang")]
    pub from_lang: String,
    #[serde(default = "default_to_lang")]
    pub to_lang: String,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub corner_style: CornerStyle,
    #[serde(default)]
    pub always_on_top: bool,
    #[serde(default)]
    pub auto_convert: bool,
    #[serde(default = "default_floating_hotkey")]
    pub floating_hotkey: String,
    #[serde(default)]
    pub hotkey_mode: HotkeyMode,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            engine_mode: EngineMode::Online,
            online_provider: default_online_provider(),
            fallback_to_offline: false,
            selected_offline_model: None,
            task: ConversionTask::HinglishToHindi,
            translation_tone: TranslationTone::Formal,
            corrections: Vec::new(),
            conversion_mode: default_conversion_mode(),
            from_lang: default_from_lang(),
            to_lang: default_to_lang(),
            theme: ThemePreference::Dark,
            corner_style: CornerStyle::Rounded,
            always_on_top: false,
            auto_convert: false,
            floating_hotkey: default_floating_hotkey(),
            hotkey_mode: HotkeyMode::Hold,
        }
    }
}

pub fn load_settings(app: &AppHandle) -> Result<AppSettings, String> {
    let store = app
        .store(STORE_FILE)
        .map_err(|e| format!("Failed to open settings store: {e}"))?;

    match store.get(SETTINGS_KEY) {
        Some(value) => {
            let has_task = value.get("task").is_some();
            let mut parsed = serde_json::from_value::<AppSettings>(value)
                .map_err(|e| format!("Failed to parse saved settings: {e}"))?;
            if !has_task {
                parsed.task = match (
                    parsed.conversion_mode.as_str(),
                    parsed.from_lang.as_str(),
                    parsed.to_lang.as_str(),
                ) {
                    ("translate", "hi-IN", "en-IN") => ConversionTask::HindiToEnglish,
                    ("translate", _, _) => ConversionTask::EnglishToHindi,
                    (_, "hi-IN", "en-IN") => ConversionTask::HindiToHinglish,
                    _ => ConversionTask::HinglishToHindi,
                };
            }
            parsed.from_lang = parsed.task.from_lang().to_string();
            parsed.to_lang = parsed.task.to_lang().to_string();
            parsed.conversion_mode = parsed.task.conversion_mode_str().to_string();
            Ok(parsed)
        }
        None => Ok(AppSettings::default()),
    }
}

pub fn save_settings(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let mut normalized = settings.clone();
    normalized.from_lang = normalized.task.from_lang().to_string();
    normalized.to_lang = normalized.task.to_lang().to_string();
    normalized.conversion_mode = normalized.task.conversion_mode_str().to_string();
    normalized.corrections = normalized
        .corrections
        .into_iter()
        .filter_map(|r| {
            let from = r.from.trim().to_string();
            let to = r.to.trim().to_string();
            if from.is_empty() || to.is_empty() {
                None
            } else {
                Some(CorrectionRule { from, to })
            }
        })
        .collect();

    let store = app
        .store(STORE_FILE)
        .map_err(|e| format!("Failed to open settings store: {e}"))?;

    let value = serde_json::to_value(&normalized)
        .map_err(|e| format!("Failed to serialize settings: {e}"))?;
    store.set(SETTINGS_KEY, value);
    store
        .save()
        .map_err(|e| format!("Failed to persist settings: {e}"))
}
