use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::voice::capture::{normalize_sensitivity, DEFAULT_MIC_SENSITIVITY};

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
    EnglishDictate,
    EnglishDictateRaw,
}

impl Default for ConversionTask {
    fn default() -> Self {
        Self::HinglishToHindi
    }
}

impl ConversionTask {
    pub fn from_lang(self) -> &'static str {
        match self {
            Self::HinglishToHindi
            | Self::EnglishToHindi
            | Self::HinglishToEnglish
            | Self::EnglishDictate
            | Self::EnglishDictateRaw => "en-IN",
            Self::HindiToHinglish | Self::HindiToEnglish => "hi-IN",
        }
    }

    pub fn to_lang(self) -> &'static str {
        match self {
            Self::HinglishToHindi | Self::EnglishToHindi => "hi-IN",
            Self::HindiToHinglish
            | Self::HindiToEnglish
            | Self::HinglishToEnglish
            | Self::EnglishDictate
            | Self::EnglishDictateRaw => "en-IN",
        }
    }

    pub fn conversion_mode_str(self) -> &'static str {
        match self {
            Self::HinglishToHindi
            | Self::HindiToHinglish
            | Self::EnglishDictate
            | Self::EnglishDictateRaw => "transliterate",
            Self::EnglishToHindi | Self::HindiToEnglish | Self::HinglishToEnglish => "translate",
        }
    }

    #[allow(dead_code)]
    pub fn supports_offline(self) -> bool {
        let _ = self;
        true
    }

    pub fn uses_translate(self) -> bool {
        matches!(
            self,
            Self::EnglishToHindi | Self::HindiToEnglish | Self::HinglishToEnglish
        )
    }

    pub fn is_english_dictation(self) -> bool {
        matches!(self, Self::EnglishDictate | Self::EnglishDictateRaw)
    }

    pub fn effective_auto_punctuation(self, global_auto_punctuation: bool) -> bool {
        match self {
            Self::EnglishDictateRaw => false,
            _ => global_auto_punctuation,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HinglishToHindi => "Hinglish → Hindi",
            Self::HindiToHinglish => "Hindi → Hinglish",
            Self::EnglishToHindi => "English → Hindi",
            Self::HindiToEnglish => "Hindi → English",
            Self::HinglishToEnglish => "Hinglish → English",
            Self::EnglishDictate => "English (Dictate)",
            Self::EnglishDictateRaw => "English (No Punct)",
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

pub fn default_floating_hotkey() -> String {
    "Ctrl+Alt+H".to_string()
}

pub fn default_voice_hotkey() -> String {
    "Ctrl+Alt+Space".to_string()
}

fn default_voice_language() -> String {
    "auto".to_string()
}

fn default_mic_sensitivity() -> f32 {
    DEFAULT_MIC_SENSITIVITY
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub selected_offline_model: Option<String>,
    #[serde(default)]
    pub selected_text_model: Option<String>,
    #[serde(default)]
    pub selected_voice_model: Option<String>,
    #[serde(default)]
    pub selected_en_hi_model: Option<String>,
    #[serde(default)]
    pub selected_hi_en_model: Option<String>,
    #[serde(default = "default_voice_language")]
    pub voice_language: String,
    #[serde(default)]
    pub selected_microphone: Option<String>,
    #[serde(default = "default_mic_sensitivity")]
    pub mic_sensitivity: f32,
    #[serde(default = "default_true")]
    pub auto_punctuation: bool,
    #[serde(default = "default_true")]
    pub continuous_dictation: bool,
    #[serde(default)]
    pub setup_completed: bool,
    #[serde(default)]
    pub task: ConversionTask,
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
    #[serde(default = "default_voice_hotkey")]
    pub voice_hotkey: String,
    #[serde(default)]
    pub hotkey_mode: HotkeyMode,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            selected_offline_model: None,
            selected_text_model: None,
            selected_voice_model: None,
            selected_en_hi_model: None,
            selected_hi_en_model: None,
            voice_language: default_voice_language(),
            selected_microphone: None,
            mic_sensitivity: default_mic_sensitivity(),
            auto_punctuation: true,
            continuous_dictation: true,
            setup_completed: false,
            task: ConversionTask::HinglishToHindi,
            corrections: Vec::new(),
            conversion_mode: default_conversion_mode(),
            from_lang: default_from_lang(),
            to_lang: default_to_lang(),
            theme: ThemePreference::Dark,
            corner_style: CornerStyle::Rounded,
            always_on_top: false,
            auto_convert: false,
            floating_hotkey: default_floating_hotkey(),
            voice_hotkey: default_voice_hotkey(),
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
            if !matches!(parsed.voice_language.as_str(), "auto" | "hi" | "en") {
                parsed.voice_language = default_voice_language();
            }
            parsed.selected_microphone = parsed.selected_microphone.and_then(|s| {
                let trimmed = s.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                }
            });
            parsed.mic_sensitivity = normalize_sensitivity(parsed.mic_sensitivity);
            if parsed.floating_hotkey.trim().is_empty() {
                parsed.floating_hotkey = default_floating_hotkey();
            }
            if parsed.voice_hotkey.trim().is_empty() {
                parsed.voice_hotkey = default_voice_hotkey();
            }
            if parsed
                .floating_hotkey
                .eq_ignore_ascii_case(&parsed.voice_hotkey)
            {
                parsed.voice_hotkey = if parsed
                    .floating_hotkey
                    .eq_ignore_ascii_case(&default_voice_hotkey())
                {
                    default_floating_hotkey()
                } else {
                    default_voice_hotkey()
                };
                if let Ok(updated) = serde_json::to_value(&parsed) {
                    store.set(SETTINGS_KEY, updated);
                    let _ = store.save();
                }
            }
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
    if !matches!(normalized.voice_language.as_str(), "auto" | "hi" | "en") {
        normalized.voice_language = default_voice_language();
    }
    if normalized.floating_hotkey.trim().is_empty() {
        normalized.floating_hotkey = default_floating_hotkey();
    }
    if normalized.voice_hotkey.trim().is_empty() {
        normalized.voice_hotkey = default_voice_hotkey();
    }
    normalized.selected_microphone = normalized.selected_microphone.and_then(|s| {
        let trimmed = s.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });
    normalized.mic_sensitivity = normalize_sensitivity(normalized.mic_sensitivity);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_with_removed_fields_deserialize_cleanly() {
        let legacy_json = r#"{
            "engineMode": "remote",
            "remoteProvider": "legacy",
            "fallbackToOffline": true,
            "translationTone": "casual",
            "voiceMode": "transcribe",
            "selectedOfflineModel": "indic-transliterate-onnx",
            "task": "hindi-to-english",
            "theme": "light",
            "cornerStyle": "sharp",
            "alwaysOnTop": true,
            "autoConvert": true,
            "floatingHotkey": "Ctrl+Alt+H",
            "hotkeyMode": "toggle"
        }"#;
        let parsed: AppSettings =
            serde_json::from_str(legacy_json).expect("legacy settings fields should be ignored");
        assert_eq!(parsed.task, ConversionTask::HindiToEnglish);
        assert_eq!(parsed.theme, ThemePreference::Light);
        assert_eq!(parsed.corner_style, CornerStyle::Sharp);
        assert!(parsed.always_on_top);
        assert!(parsed.auto_convert);
        assert!(parsed.auto_punctuation);
        assert!(parsed.continuous_dictation);
        assert_eq!(parsed.hotkey_mode, HotkeyMode::Toggle);
        assert_eq!(parsed.voice_language, "auto");
        assert_eq!(parsed.voice_hotkey, "Ctrl+Alt+Space");
        assert_eq!(parsed.selected_microphone, None);
        assert_eq!(parsed.mic_sensitivity, 1.0);
        assert!(!parsed.setup_completed);
    }
}
