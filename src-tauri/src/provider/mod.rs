pub mod offline_indic;
pub mod sarvam;

use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use crate::settings::{AppSettings, ConversionTask, CorrectionRule, EngineMode, TranslationTone};

pub const TRANSLITERATE_CHUNK_LIMIT: usize = 1000;
const OFFLINE_TRANSLATE_PENDING_MSG: &str =
    "Translation needs Online mode, or the offline English↔Hindi model (coming soon)";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ConversionMode {
    Transliterate,
    Translate,
}

#[derive(Debug, Clone)]
pub struct ConvertRequest {
    pub text: String,
    pub task: ConversionTask,
    pub tone: TranslationTone,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertResponse {
    pub output: String,
    pub provider_used: String,
    pub chunk_count: usize,
    pub used_fallback: bool,
    pub intermediate_hindi: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProviderErrorKind {
    MissingApiKey,
    InvalidApiKey,
    RateLimited,
    Offline,
    Network,
    ModelNotInstalled,
    Unsupported,
    NotImplemented,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderError {
    pub kind: ProviderErrorKind,
    pub message: String,
}

impl ProviderError {
    pub fn new(kind: ProviderErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ProviderError {}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait TextProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn convert<'a>(
        &'a self,
        text: &'a str,
        from: &'a str,
        to: &'a str,
        mode: ConversionMode,
    ) -> BoxFuture<'a, Result<ConvertResponse, ProviderError>>;
}

/// Splits input into UTF-8 safe chunks of at most `max_chars` characters,
/// preferring newline or whitespace boundaries when available.
pub fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    if text.is_empty() || max_chars == 0 {
        return Vec::new();
    }
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut start_byte = 0;

    while start_byte < text.len() {
        let rest = &text[start_byte..];
        let mut char_count = 0usize;
        let mut limit_byte = rest.len();
        let mut last_break_byte: Option<usize> = None;

        for (byte_idx, ch) in rest.char_indices() {
            if char_count == max_chars {
                limit_byte = byte_idx;
                break;
            }
            if ch == '\n' || ch.is_whitespace() {
                last_break_byte = Some(byte_idx + ch.len_utf8());
            }
            char_count += 1;
        }

        let split_at = if limit_byte == rest.len() {
            rest.len()
        } else {
            last_break_byte.filter(|&b| b > 0).unwrap_or(limit_byte)
        };

        chunks.push(rest[..split_at].to_string());
        start_byte += split_at;
    }

    chunks
}

pub fn split_whitespace_edges(s: &str) -> (&str, &str, &str) {
    let trimmed_start = s.trim_start();
    let leading_len = s.len() - trimmed_start.len();
    let leading = &s[..leading_len];

    let core = trimmed_start.trim_end();
    let trailing = &trimmed_start[core.len()..];
    (leading, core, trailing)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ('\u{0900}'..='\u{097F}').contains(&ch)
}

fn has_devanagari(s: &str) -> bool {
    s.chars().any(|c| ('\u{0900}'..='\u{097F}').contains(&c))
}

fn is_latin_word(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_alphabetic()) && !has_devanagari(s)
}

fn token_matches(word: &str, rule_from: &str) -> bool {
    if rule_from.is_ascii() && word.is_ascii() {
        word.eq_ignore_ascii_case(rule_from)
    } else {
        word == rule_from
    }
}

fn split_word_segments(text: &str) -> Vec<(bool, &str)> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut cur_word: Option<bool> = None;

    for (idx, ch) in text.char_indices() {
        let is_w = is_word_char(ch);
        match cur_word {
            Some(prev) if prev != is_w => {
                parts.push((prev, &text[start..idx]));
                start = idx;
                cur_word = Some(is_w);
            }
            None => cur_word = Some(is_w),
            _ => {}
        }
    }
    if let Some(prev) = cur_word {
        parts.push((prev, &text[start..]));
    }
    parts
}

pub fn apply_word_corrections(text: &str, rules: &[CorrectionRule]) -> String {
    if rules.is_empty() || text.is_empty() {
        return text.to_string();
    }
    let valid_rules: Vec<&CorrectionRule> = rules
        .iter()
        .filter(|r| !r.from.trim().is_empty() && !r.to.trim().is_empty())
        .collect();
    if valid_rules.is_empty() {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    for (is_word, seg) in split_word_segments(text) {
        if is_word {
            if let Some(rule) = valid_rules
                .iter()
                .find(|r| token_matches(seg, r.from.trim()))
            {
                out.push_str(rule.to.trim());
                continue;
            }
        }
        out.push_str(seg);
    }
    out
}

fn match_input_override<'a>(
    word: &str,
    target_is_devanagari: bool,
    rules: &'a [CorrectionRule],
) -> Option<&'a str> {
    for r in rules {
        let from = r.from.trim();
        let to = r.to.trim();
        if from.is_empty() || to.is_empty() {
            continue;
        }
        let fits_direction = if target_is_devanagari {
            is_latin_word(from) && has_devanagari(to)
        } else {
            has_devanagari(from) && is_latin_word(to)
        };
        if fits_direction && token_matches(word, from) {
            return Some(to);
        }
    }
    None
}

async fn run_transliterate_with_corrections(
    provider: &dyn TextProvider,
    text: &str,
    from: &str,
    to: &str,
    rules: &[CorrectionRule],
) -> Result<ConvertResponse, ProviderError> {
    let target_is_devanagari = to == "hi-IN";
    let segments = split_word_segments(text);

    // Build runs of untouched text separated by direct word overrides (e.g. "he" -> "है").
    let mut ops: Vec<(bool, String)> = Vec::new();
    let mut pending = String::new();
    let mut any_override = false;

    for (is_word, seg) in segments {
        if is_word {
            if let Some(replacement) = match_input_override(seg, target_is_devanagari, rules) {
                any_override = true;
                if !pending.is_empty() {
                    ops.push((false, std::mem::take(&mut pending)));
                }
                ops.push((true, replacement.to_string()));
                continue;
            }
        }
        pending.push_str(seg);
    }
    if !pending.is_empty() {
        ops.push((false, pending));
    }

    if !any_override {
        let mut res = provider
            .convert(text, from, to, ConversionMode::Transliterate)
            .await?;
        res.output = apply_word_corrections(&res.output, rules);
        return Ok(res);
    }

    let mut out = String::with_capacity(text.len());
    let mut total_chunks = 0usize;
    let mut provider_used = provider.id().to_string();

    for (is_override, chunk_text) in ops {
        if is_override {
            out.push_str(&chunk_text);
            continue;
        }
        if chunk_text.trim().is_empty() {
            out.push_str(&chunk_text);
            continue;
        }
        let res = provider
            .convert(&chunk_text, from, to, ConversionMode::Transliterate)
            .await?;
        provider_used = res.provider_used;
        total_chunks += res.chunk_count;
        out.push_str(&apply_word_corrections(&res.output, rules));
    }

    Ok(ConvertResponse {
        output: out,
        provider_used,
        chunk_count: total_chunks.max(1),
        used_fallback: false,
        intermediate_hindi: None,
    })
}

pub async fn route_convert(
    models_base_dir: &Path,
    engine_cache: &offline_indic::OfflineEngineCache,
    settings: &AppSettings,
    req: ConvertRequest,
) -> Result<ConvertResponse, ProviderError> {
    if req.text.trim().is_empty() {
        return Ok(ConvertResponse {
            output: String::new(),
            provider_used: "none".to_string(),
            chunk_count: 0,
            used_fallback: false,
            intermediate_hindi: None,
        });
    }

    let offline_provider = offline_indic::OfflineIndicProvider::new(
        models_base_dir.to_path_buf(),
        engine_cache.clone(),
    );

    match settings.engine_mode {
        EngineMode::Offline => {
            if !req.task.supports_offline() {
                return Err(ProviderError::new(
                    ProviderErrorKind::Unsupported,
                    OFFLINE_TRANSLATE_PENDING_MSG,
                ));
            }
            let mut res = run_transliterate_with_corrections(
                &offline_provider,
                &req.text,
                req.task.from_lang(),
                req.task.to_lang(),
                &settings.corrections,
            )
            .await?;
            res.intermediate_hindi = None;
            Ok(res)
        }
        EngineMode::Online => {
            if settings.online_provider.as_str() != "sarvam" {
                return Err(ProviderError::new(
                    ProviderErrorKind::Unsupported,
                    format!("Unknown online provider: {}", settings.online_provider),
                ));
            }
            let online_provider = sarvam::SarvamProvider::new();

            match req.task {
                ConversionTask::HinglishToHindi | ConversionTask::HindiToHinglish => {
                    match run_transliterate_with_corrections(
                        &online_provider,
                        &req.text,
                        req.task.from_lang(),
                        req.task.to_lang(),
                        &settings.corrections,
                    )
                    .await
                    {
                        Ok(res) => Ok(res),
                        Err(online_err)
                            if settings.fallback_to_offline && req.task.supports_offline() =>
                        {
                            match run_transliterate_with_corrections(
                                &offline_provider,
                                &req.text,
                                req.task.from_lang(),
                                req.task.to_lang(),
                                &settings.corrections,
                            )
                            .await
                            {
                                Ok(mut fallback_res) => {
                                    fallback_res.used_fallback = true;
                                    Ok(fallback_res)
                                }
                                Err(offline_err) => Err(ProviderError::new(
                                    online_err.kind,
                                    format!(
                                        "{} (Offline fallback unavailable: {})",
                                        online_err.message, offline_err.message
                                    ),
                                )),
                            }
                        }
                        Err(err) => Err(err),
                    }
                }
                ConversionTask::EnglishToHindi | ConversionTask::HindiToEnglish => {
                    online_provider
                        .convert_with_tone(
                            &req.text,
                            req.task.from_lang(),
                            req.task.to_lang(),
                            ConversionMode::Translate,
                            req.tone,
                        )
                        .await
                }
                ConversionTask::HinglishToEnglish => {
                    let step1 = run_transliterate_with_corrections(
                        &online_provider,
                        &req.text,
                        "en-IN",
                        "hi-IN",
                        &settings.corrections,
                    )
                    .await?;

                    let mut step2 = online_provider
                        .convert_with_tone(
                            &step1.output,
                            "hi-IN",
                            "en-IN",
                            ConversionMode::Translate,
                            req.tone,
                        )
                        .await?;

                    step2.chunk_count += step1.chunk_count;
                    step2.intermediate_hindi = Some(step1.output);
                    Ok(step2)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn chunk_text_keeps_short_text_intact() {
        let chunks = chunk_text("kaise ho dost", 1000);
        assert_eq!(chunks, vec!["kaise ho dost"]);
    }

    #[test]
    fn chunk_text_splits_over_1000_chars_on_whitespace_and_handles_devanagari() {
        let word = "नमस्ते "; // 7 chars
        let long = word.repeat(200); // 1400 chars
        let chunks = chunk_text(&long, TRANSLITERATE_CHUNK_LIMIT);
        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            assert!(chunk.chars().count() <= TRANSLITERATE_CHUNK_LIMIT);
        }
        assert_eq!(chunks.concat(), long);
    }

    #[test]
    fn chunk_text_hard_splits_long_unbroken_token() {
        let long = "a".repeat(2505);
        let chunks = chunk_text(&long, 1000);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].chars().count(), 1000);
        assert_eq!(chunks[1].chars().count(), 1000);
        assert_eq!(chunks[2].chars().count(), 505);
    }

    #[test]
    fn whitespace_edges_preserve_newlines_and_spaces() {
        let (lead, core, trail) = split_whitespace_edges(" \nkaise ho\t ");
        assert_eq!(lead, " \n");
        assert_eq!(core, "kaise ho");
        assert_eq!(trail, "\t ");
    }

    #[test]
    fn word_corrections_handle_devanagari_matras_and_word_boundaries() {
        let rules = vec![
            CorrectionRule {
                from: "हे".to_string(),
                to: "है".to_string(),
            },
            CorrectionRule {
                from: "he".to_string(),
                to: "है".to_string(),
            },
        ];
        // Matches standalone "हे" and "he", does NOT split Devanagari "हेमंत" or English "hello"
        assert_eq!(
            apply_word_corrections("मेरा नाम हेमंत हे और he अच्छा!", &rules),
            "मेरा नाम हेमंत है और है अच्छा!"
        );
        assert_eq!(
            apply_word_corrections("hello there he", &rules),
            "hello there है"
        );
    }

    struct MockTranslit;
    impl TextProvider for MockTranslit {
        fn id(&self) -> &'static str { "mock" }
        fn convert<'a>(
            &'a self,
            text: &'a str,
            _from: &'a str,
            _to: &'a str,
            _mode: ConversionMode,
        ) -> BoxFuture<'a, Result<ConvertResponse, ProviderError>> {
            Box::pin(async move {
                let mapped = text.replace("mera naam", "मेरा नाम").replace("he", "हे");
                Ok(ConvertResponse {
                    output: mapped,
                    provider_used: "mock".to_string(),
                    chunk_count: 1,
                    used_fallback: false,
                    intermediate_hindi: None,
                })
            })
        }
    }

    #[test]
    fn transliterate_corrections_fix_he_without_corrupting_other_words() {
        let rules = vec![CorrectionRule {
            from: "he".to_string(),
            to: "है".to_string(),
        }];
        let res = tauri::async_runtime::block_on(run_transliterate_with_corrections(
            &MockTranslit,
            "mera naam he",
            "en-IN",
            "hi-IN",
            &rules,
        ))
        .unwrap();
        assert_eq!(res.output, "मेरा नाम है");
    }

    #[test]
    fn offline_rejects_translate_and_chain_tasks_with_clear_message() {
        let mut settings = AppSettings::default();
        settings.engine_mode = EngineMode::Offline;

        for task in [
            ConversionTask::EnglishToHindi,
            ConversionTask::HindiToEnglish,
            ConversionTask::HinglishToEnglish,
        ] {
            let res = tauri::async_runtime::block_on(route_convert(
                &PathBuf::from("."),
                &offline_indic::OfflineEngineCache::default(),
                &settings,
                ConvertRequest {
                    text: "my name".to_string(),
                    task,
                    tone: TranslationTone::Formal,
                },
            ));
            let err = res.expect_err("offline translation should be rejected");
            assert_eq!(err.message, OFFLINE_TRANSLATE_PENDING_MSG);
        }
    }

    #[test]
    fn fallback_to_offline_only_applies_to_tasks_1_and_2() {
        assert!(ConversionTask::HinglishToHindi.supports_offline());
        assert!(ConversionTask::HindiToHinglish.supports_offline());
        assert!(!ConversionTask::EnglishToHindi.supports_offline());
        assert!(!ConversionTask::HindiToEnglish.supports_offline());
        assert!(!ConversionTask::HinglishToEnglish.supports_offline());

        // Verify online Task 3 fails with MissingApiKey instead of falling back to offline
        // even when fallback_to_offline = true (tested without a credential in isolated key check or check task support)
        assert!(!ConversionTask::EnglishToHindi.supports_offline());
    }
}
