pub mod capture;
pub mod dsp;
pub mod moonshine;
pub mod whisper;

use std::path::{Path, PathBuf};
use std::time::Instant;
use tauri::{AppHandle, Emitter};

use crate::provider::offline_indic::{
    get_ort_env, is_model_installed_at, resolve_fast_english_voice_model, resolve_voice_model,
    CachedMoonshineEngine, CachedWhisperEngine, OfflineEngineCache, OfflineIndicProvider,
    OfflineModelStatusEvent, OFFLINE_MODEL_STATUS_EVENT,
};
use crate::provider::{
    apply_word_corrections, route_convert, route_convert_with_app, BoxFuture, ConvertRequest,
    ProviderError, ProviderErrorKind,
};
use crate::settings::{AppSettings, ConversionTask};
use crate::voice::moonshine::{MoonshineEngine, MOONSHINE_BASE_ID};
use crate::voice::whisper::WhisperEngine;

#[derive(Debug, Clone)]
pub struct SttRequest {
    pub wav_bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct SttResponse {
    pub transcript: String,
    pub detected_language: Option<String>,
    pub provider_used: String,
}

/// Pluggable Speech-to-Text provider interface.
#[allow(dead_code)]
pub trait VoiceProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn transcribe<'a>(
        &'a self,
        req: &'a SttRequest,
    ) -> BoxFuture<'a, Result<SttResponse, ProviderError>>;
}

#[derive(Debug, Clone)]
pub struct VoiceDictationOutcome {
    pub transcript: String,
    pub converted_text: String,
    pub engine_label: String,
    pub detected_language: Option<String>,
}

#[derive(Debug, Clone)]
pub struct VoiceProcessError {
    pub message: String,
    pub transcript: Option<String>,
}

/// Locks the spoken-language prompt to match the active conversion task when the source
/// language is unambiguous, preventing Hindi hallucinations on English speech.
pub fn effective_voice_lang_hint<'a>(
    task: ConversionTask,
    configured_voice_lang: &'a str,
) -> &'a str {
    match task {
        ConversionTask::EnglishToHindi
        | ConversionTask::EnglishDictate
        | ConversionTask::EnglishDictateRaw => "en",
        ConversionTask::HindiToEnglish | ConversionTask::HindiToHinglish => "hi",
        ConversionTask::HinglishToHindi | ConversionTask::HinglishToEnglish => {
            configured_voice_lang
        }
    }
}

pub fn resolve_active_voice_model(base_dir: &Path, settings: &AppSettings) -> (&'static str, bool) {
    if settings.task.is_english_dictation() {
        resolve_fast_english_voice_model(base_dir, settings)
    } else {
        resolve_voice_model(base_dir, settings)
    }
}

pub fn is_blank_or_hallucination(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "[blank_audio]"
            | "(blank audio)"
            | "[inaudible]"
            | "(inaudible)"
            | "[silence]"
            | "(silence)"
            | "[music]"
            | "(music)"
            | "[noise]"
            | "(noise)"
            | "[applause]"
            | "(applause)"
    ) {
        return true;
    }
    if (lower.starts_with('[') && lower.ends_with(']'))
        || (lower.starts_with('(') && lower.ends_with(')'))
    {
        if lower.contains("blank")
            || lower.contains("silence")
            || lower.contains("music")
            || lower.contains("inaudible")
            || lower.contains("noise")
        {
            return true;
        }
    }
    !trimmed.chars().any(|c| c.is_alphanumeric())
}

fn is_edge_punct(ch: char) -> bool {
    matches!(
        ch,
        ',' | '.'
            | '!'
            | '?'
            | ';'
            | ':'
            | '"'
            | '\''
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '—'
            | '–'
            | '…'
            | '।'
            | '`'
    )
}

fn should_preserve_token_case(token: &str) -> bool {
    if token == "I"
        || token.eq_ignore_ascii_case("I'm") && token.starts_with('I')
        || token == "I've"
        || token == "I'll"
        || token == "I'd"
    {
        return true;
    }
    let alpha_count = token.chars().filter(|c| c.is_ascii_alphabetic()).count();
    alpha_count >= 2 && !token.chars().any(|c| c.is_ascii_lowercase())
}

/// Formats ASR output with either preserved auto-punctuation or clean depunctuated plain text.
pub fn format_dictation_punctuation(text: &str, auto_punctuation: bool) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return String::new();
    }

    if auto_punctuation {
        let mut out = String::with_capacity(collapsed.len());
        for ch in collapsed.chars() {
            if matches!(ch, ',' | '.' | '!' | '?' | ';' | ':') && out.ends_with(' ') {
                out.pop();
            }
            out.push(ch);
        }
        return out.trim().to_string();
    }

    let mut out_tokens: Vec<String> = Vec::new();
    for raw_tok in collapsed.split(' ') {
        let cleaned = raw_tok
            .replace(['—', '–', '…'], " ")
            .split_whitespace()
            .filter_map(|sub| {
                let stripped = sub.trim_matches(is_edge_punct);
                if stripped.is_empty() {
                    None
                } else if should_preserve_token_case(stripped) {
                    Some(stripped.to_string())
                } else {
                    Some(stripped.to_lowercase())
                }
            })
            .collect::<Vec<_>>();
        out_tokens.extend(cleaned);
    }

    out_tokens.join(" ")
}

pub struct OfflineWhisperProvider {
    models_base_dir: PathBuf,
    cache: OfflineEngineCache,
    model_id: String,
    lang_hint: String,
    app: Option<AppHandle>,
}

impl OfflineWhisperProvider {
    pub fn new(
        models_base_dir: PathBuf,
        cache: OfflineEngineCache,
        model_id: String,
        lang_hint: String,
        app: Option<AppHandle>,
    ) -> Self {
        Self {
            models_base_dir,
            cache,
            model_id,
            lang_hint,
            app,
        }
    }

    fn emit_status(app: Option<&AppHandle>, model_id: &str, state: &str) {
        if let Some(handle) = app {
            let _ = handle.emit(
                OFFLINE_MODEL_STATUS_EVENT,
                OfflineModelStatusEvent {
                    model_id: model_id.to_string(),
                    state: state.to_string(),
                },
            );
        }
    }
}

pub fn transcribe_moonshine_pcm_16k_sync(
    base_dir: &Path,
    cache: &OfflineEngineCache,
    pcm_16k: &[i16],
    app: Option<&AppHandle>,
) -> Result<SttResponse, ProviderError> {
    if !is_model_installed_at(base_dir, MOONSHINE_BASE_ID) {
        return Err(ProviderError::new(
            ProviderErrorKind::ModelNotInstalled,
            format!(
                "Missing offline voice model: {}. Download it in Offline Models.",
                OfflineIndicProvider::model_display_name(MOONSHINE_BASE_ID)
            ),
        ));
    }

    cache.start_idle_reaper(app.cloned());
    let env = get_ort_env().map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;

    let mut guard = cache.moonshine_slot().lock().map_err(|_| {
        ProviderError::new(
            ProviderErrorKind::Unsupported,
            "Offline Moonshine engine lock poisoned.",
        )
    })?;

    let needs_load = guard
        .as_ref()
        .map(|(loaded_id, _)| loaded_id.as_str() != MOONSHINE_BASE_ID)
        .unwrap_or(true);

    if needs_load {
        *guard = None;
        OfflineWhisperProvider::emit_status(app, MOONSHINE_BASE_ID, "loading");
        let model_dir = base_dir.join(MOONSHINE_BASE_ID);
        match MoonshineEngine::load(&model_dir, env) {
            Ok(engine) => {
                *guard = Some((
                    MOONSHINE_BASE_ID.to_string(),
                    CachedMoonshineEngine {
                        engine,
                        last_used: Instant::now(),
                    },
                ));
                OfflineWhisperProvider::emit_status(app, MOONSHINE_BASE_ID, "ready");
            }
            Err(e) => {
                OfflineWhisperProvider::emit_status(app, MOONSHINE_BASE_ID, "unloaded");
                return Err(ProviderError::new(ProviderErrorKind::Unsupported, e));
            }
        }
    }

    let (_, cached) = guard.as_mut().expect("moonshine engine initialized");
    cached.last_used = Instant::now();
    let transcript = cached
        .engine
        .transcribe_pcm_16k(pcm_16k)
        .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
    cached.last_used = Instant::now();

    Ok(SttResponse {
        transcript,
        detected_language: Some("en".to_string()),
        provider_used: OfflineIndicProvider::model_display_name(MOONSHINE_BASE_ID).to_string(),
    })
}

fn transcribe_pcm_16k_sync(
    base_dir: &Path,
    cache: &OfflineEngineCache,
    model_id: &str,
    lang_hint: &str,
    pcm_16k: &[i16],
    app: Option<&AppHandle>,
) -> Result<SttResponse, ProviderError> {
    if model_id == MOONSHINE_BASE_ID {
        return transcribe_moonshine_pcm_16k_sync(base_dir, cache, pcm_16k, app);
    }

    if !is_model_installed_at(base_dir, model_id) {
        return Err(ProviderError::new(
            ProviderErrorKind::ModelNotInstalled,
            format!(
                "Missing offline voice model: {}. Download it in Offline Models.",
                OfflineIndicProvider::model_display_name(model_id)
            ),
        ));
    }

    cache.start_idle_reaper(app.cloned());
    let env = get_ort_env().map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;

    let mut guard = cache.whisper_slot().lock().map_err(|_| {
        ProviderError::new(
            ProviderErrorKind::Unsupported,
            "Offline voice engine lock poisoned.",
        )
    })?;

    let needs_load = guard
        .as_ref()
        .map(|(loaded_id, _)| loaded_id.as_str() != model_id)
        .unwrap_or(true);

    if needs_load {
        *guard = None;
        OfflineWhisperProvider::emit_status(app, model_id, "loading");
        let model_dir = base_dir.join(model_id);
        match WhisperEngine::load(&model_dir, env) {
            Ok(engine) => {
                *guard = Some((
                    model_id.to_string(),
                    CachedWhisperEngine {
                        engine,
                        last_used: Instant::now(),
                    },
                ));
                OfflineWhisperProvider::emit_status(app, model_id, "ready");
            }
            Err(e) => {
                OfflineWhisperProvider::emit_status(app, model_id, "unloaded");
                return Err(ProviderError::new(ProviderErrorKind::Unsupported, e));
            }
        }
    }

    let (_, cached) = guard.as_mut().expect("whisper engine initialized");
    cached.last_used = Instant::now();
    let (transcript, detected_lang) = cached
        .engine
        .transcribe_pcm_16k(pcm_16k, lang_hint)
        .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
    cached.last_used = Instant::now();

    Ok(SttResponse {
        transcript,
        detected_language: Some(detected_lang),
        provider_used: OfflineIndicProvider::model_display_name(model_id).to_string(),
    })
}

/// Synchronously ensures the requested voice model is warm in `OfflineEngineCache`.
pub fn warmup_voice_model(
    base_dir: &Path,
    cache: &OfflineEngineCache,
    model_id: &str,
    app: Option<&AppHandle>,
) {
    if !is_model_installed_at(base_dir, model_id) {
        return;
    }
    cache.start_idle_reaper(app.cloned());
    let Ok(env) = get_ort_env() else {
        return;
    };
    if model_id == MOONSHINE_BASE_ID {
        if let Ok(mut guard) = cache.moonshine_slot().lock() {
            let needs_load = guard
                .as_ref()
                .map(|(loaded_id, _)| loaded_id.as_str() != model_id)
                .unwrap_or(true);
            if needs_load {
                *guard = None;
                OfflineWhisperProvider::emit_status(app, model_id, "loading");
                let model_dir = base_dir.join(model_id);
                match MoonshineEngine::load(&model_dir, env) {
                    Ok(engine) => {
                        *guard = Some((
                            model_id.to_string(),
                            CachedMoonshineEngine {
                                engine,
                                last_used: Instant::now(),
                            },
                        ));
                        OfflineWhisperProvider::emit_status(app, model_id, "ready");
                    }
                    Err(_) => {
                        OfflineWhisperProvider::emit_status(app, model_id, "unloaded");
                    }
                }
            }
        }
    } else if let Ok(mut guard) = cache.whisper_slot().lock() {
        let needs_load = guard
            .as_ref()
            .map(|(loaded_id, _)| loaded_id.as_str() != model_id)
            .unwrap_or(true);
        if needs_load {
            *guard = None;
            OfflineWhisperProvider::emit_status(app, model_id, "loading");
            let model_dir = base_dir.join(model_id);
            match WhisperEngine::load(&model_dir, env) {
                Ok(engine) => {
                    *guard = Some((
                        model_id.to_string(),
                        CachedWhisperEngine {
                            engine,
                            last_used: Instant::now(),
                        },
                    ));
                    OfflineWhisperProvider::emit_status(app, model_id, "ready");
                }
                Err(_) => {
                    OfflineWhisperProvider::emit_status(app, model_id, "unloaded");
                }
            }
        }
    }
}

/// Synchronous fast STT + punctuation/correction formatting for live continuous English phrase streaming.
pub fn transcribe_voice_segment_16k_sync(
    models_base_dir: &Path,
    engine_cache: &OfflineEngineCache,
    settings: &AppSettings,
    pcm_16k: &[i16],
    app: Option<&AppHandle>,
) -> Result<VoiceDictationOutcome, VoiceProcessError> {
    let (model_id, installed) = resolve_active_voice_model(models_base_dir, settings);
    if !installed {
        return Err(VoiceProcessError {
            message: format!(
                "Missing offline voice model: {}. Download it in Offline Models to use dictation.",
                OfflineIndicProvider::model_display_name(model_id)
            ),
            transcript: None,
        });
    }

    let lang_hint = effective_voice_lang_hint(settings.task, &settings.voice_language);
    let stt = transcribe_pcm_16k_sync(
        models_base_dir,
        engine_cache,
        model_id,
        lang_hint,
        pcm_16k,
        app,
    )
    .map_err(|e| VoiceProcessError {
        message: e.message,
        transcript: None,
    })?;

    if is_blank_or_hallucination(&stt.transcript) {
        return Ok(VoiceDictationOutcome {
            transcript: String::new(),
            converted_text: String::new(),
            engine_label: stt.provider_used,
            detected_language: stt.detected_language,
        });
    }

    let use_punct = settings
        .task
        .effective_auto_punctuation(settings.auto_punctuation);
    let formatted = format_dictation_punctuation(&stt.transcript, use_punct);
    let corrected = apply_word_corrections(&formatted, &settings.corrections);

    Ok(VoiceDictationOutcome {
        transcript: formatted,
        converted_text: corrected,
        engine_label: stt.provider_used,
        detected_language: stt.detected_language,
    })
}

impl VoiceProvider for OfflineWhisperProvider {
    fn id(&self) -> &'static str {
        "offline-whisper"
    }

    fn transcribe<'a>(
        &'a self,
        req: &'a SttRequest,
    ) -> BoxFuture<'a, Result<SttResponse, ProviderError>> {
        let base_dir = self.models_base_dir.clone();
        let cache = self.cache.clone();
        let model_id = self.model_id.clone();
        let lang_hint = self.lang_hint.clone();
        let app = self.app.clone();
        let wav_bytes = req.wav_bytes.clone();

        Box::pin(async move {
            tauri::async_runtime::spawn_blocking(move || {
                let pcm_16k = dsp::decode_wav_pcm_i16(&wav_bytes)
                    .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
                transcribe_pcm_16k_sync(
                    &base_dir,
                    &cache,
                    &model_id,
                    &lang_hint,
                    &pcm_16k,
                    app.as_ref(),
                )
            })
            .await
            .map_err(|e| {
                ProviderError::new(
                    ProviderErrorKind::Unsupported,
                    format!("Offline voice task failed: {e}"),
                )
            })?
        })
    }
}

#[allow(dead_code)]
pub async fn process_voice_live_pcm_16k(
    models_base_dir: &Path,
    engine_cache: &OfflineEngineCache,
    settings: &AppSettings,
    pcm_16k: Vec<i16>,
    app: Option<AppHandle>,
) -> Result<VoiceDictationOutcome, VoiceProcessError> {
    let (model_id, installed) = resolve_active_voice_model(models_base_dir, settings);
    if !installed {
        return Err(VoiceProcessError {
            message: format!(
                "Missing offline voice model: {}. Download it in Offline Models to use dictation.",
                OfflineIndicProvider::model_display_name(model_id)
            ),
            transcript: None,
        });
    }

    let base_dir_owned = models_base_dir.to_path_buf();
    let cache_owned = engine_cache.clone();
    let model_id_owned = model_id.to_string();
    let lang_hint = effective_voice_lang_hint(settings.task, &settings.voice_language).to_string();
    let app_clone = app.clone();

    let stt = tauri::async_runtime::spawn_blocking(move || {
        transcribe_pcm_16k_sync(
            &base_dir_owned,
            &cache_owned,
            &model_id_owned,
            &lang_hint,
            &pcm_16k,
            app_clone.as_ref(),
        )
    })
    .await
    .map_err(|e| VoiceProcessError {
        message: format!("Live voice preview task failed: {e}"),
        transcript: None,
    })?
    .map_err(|e| VoiceProcessError {
        message: e.message,
        transcript: None,
    })?;

    finalize_stt_with_task(stt, models_base_dir, engine_cache, settings, app).await
}

pub async fn process_voice_dictation(
    models_base_dir: &Path,
    engine_cache: &OfflineEngineCache,
    settings: &AppSettings,
    wav_bytes: Vec<u8>,
    app: Option<AppHandle>,
) -> Result<VoiceDictationOutcome, VoiceProcessError> {
    let (model_id, installed) = resolve_active_voice_model(models_base_dir, settings);
    if !installed {
        return Err(VoiceProcessError {
            message: format!(
                "Missing offline voice model: {}. Download it in Offline Models to use dictation.",
                OfflineIndicProvider::model_display_name(model_id)
            ),
            transcript: None,
        });
    }

    let lang_hint = effective_voice_lang_hint(settings.task, &settings.voice_language).to_string();
    let provider = OfflineWhisperProvider::new(
        models_base_dir.to_path_buf(),
        engine_cache.clone(),
        model_id.to_string(),
        lang_hint,
        app.clone(),
    );

    process_voice_with_provider(
        &provider,
        models_base_dir,
        engine_cache,
        settings,
        wav_bytes,
        app,
    )
    .await
}

pub async fn process_voice_with_provider(
    provider: &dyn VoiceProvider,
    models_base_dir: &Path,
    engine_cache: &OfflineEngineCache,
    settings: &AppSettings,
    wav_bytes: Vec<u8>,
    app: Option<AppHandle>,
) -> Result<VoiceDictationOutcome, VoiceProcessError> {
    let stt = provider
        .transcribe(&SttRequest { wav_bytes })
        .await
        .map_err(|e| VoiceProcessError {
            message: e.message,
            transcript: None,
        })?;

    finalize_stt_with_task(stt, models_base_dir, engine_cache, settings, app).await
}

async fn finalize_stt_with_task(
    stt: SttResponse,
    models_base_dir: &Path,
    engine_cache: &OfflineEngineCache,
    settings: &AppSettings,
    app: Option<AppHandle>,
) -> Result<VoiceDictationOutcome, VoiceProcessError> {
    if is_blank_or_hallucination(&stt.transcript) {
        return Ok(VoiceDictationOutcome {
            transcript: String::new(),
            converted_text: String::new(),
            engine_label: stt.provider_used,
            detected_language: stt.detected_language,
        });
    }

    let use_punct = settings
        .task
        .effective_auto_punctuation(settings.auto_punctuation);

    let should_convert =
        settings.task.uses_translate() || matches!(settings.task, ConversionTask::HindiToHinglish);
    if !should_convert {
        let formatted = if settings.task.is_english_dictation() || !use_punct {
            format_dictation_punctuation(&stt.transcript, use_punct)
        } else {
            stt.transcript.clone()
        };
        let output = apply_word_corrections(&formatted, &settings.corrections);
        return Ok(VoiceDictationOutcome {
            transcript: formatted,
            converted_text: output,
            engine_label: stt.provider_used,
            detected_language: stt.detected_language,
        });
    }

    let req = ConvertRequest {
        text: stt.transcript.clone(),
        task: settings.task,
    };

    let translated = if app.is_some() {
        route_convert_with_app(models_base_dir, engine_cache, settings, req, app).await
    } else {
        route_convert(models_base_dir, engine_cache, settings, req).await
    }
    .map_err(|e| VoiceProcessError {
        message: e.message,
        transcript: Some(stt.transcript.clone()),
    })?;

    let step2_label = match translated.provider_used.as_str() {
        "offline-indic-transliterate" => "Indic-Transliterate (Offline)",
        "offline-indictrans2" => "IndicTrans2 (Offline)",
        "offline-opus-mt" => "OPUS-MT (Offline)",
        "offline-hinglish-to-english" => "Indic-Transliterate + IndicTrans2 (Offline)",
        "offline-hinglish-to-english-opus" => "Indic-Transliterate + OPUS-MT (Offline)",
        _ => "Offline",
    };
    let engine_label = format!("{} → {}", stt.provider_used, step2_label);
    let final_output = if use_punct {
        translated.output
    } else {
        format_dictation_punctuation(&translated.output, false)
    };

    Ok(VoiceDictationOutcome {
        transcript: stt.transcript,
        converted_text: final_output,
        engine_label,
        detected_language: stt.detected_language,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockVoiceProvider {
        transcript: &'static str,
    }

    impl VoiceProvider for MockVoiceProvider {
        fn id(&self) -> &'static str {
            "mock-voice"
        }

        fn transcribe<'a>(
            &'a self,
            _req: &'a SttRequest,
        ) -> BoxFuture<'a, Result<SttResponse, ProviderError>> {
            let text = self.transcript.to_string();
            Box::pin(async move {
                Ok(SttResponse {
                    transcript: text,
                    detected_language: Some("hi-IN".to_string()),
                    provider_used: "Mock Offline Voice".to_string(),
                })
            })
        }
    }

    #[test]
    fn effective_voice_lang_hint_matches_unambiguous_tasks() {
        assert_eq!(
            effective_voice_lang_hint(ConversionTask::EnglishToHindi, "hi"),
            "en"
        );
        assert_eq!(
            effective_voice_lang_hint(ConversionTask::EnglishDictate, "hi"),
            "en"
        );
        assert_eq!(
            effective_voice_lang_hint(ConversionTask::EnglishDictateRaw, "auto"),
            "en"
        );
        assert_eq!(
            effective_voice_lang_hint(ConversionTask::HindiToEnglish, "en"),
            "hi"
        );
        assert_eq!(
            effective_voice_lang_hint(ConversionTask::HindiToHinglish, "auto"),
            "hi"
        );
        assert_eq!(
            effective_voice_lang_hint(ConversionTask::HinglishToHindi, "auto"),
            "auto"
        );
        assert_eq!(
            effective_voice_lang_hint(ConversionTask::HinglishToEnglish, "en"),
            "en"
        );
    }

    #[test]
    fn punctuation_formatter_strips_cleanly_while_preserving_contractions_decimals_and_acronyms() {
        assert_eq!(
            format_dictation_punctuation("  Hello ,  world !  How are you ? ", true),
            "Hello, world! How are you?"
        );
        assert_eq!(
            format_dictation_punctuation("Hello, world! How are you?", false),
            "hello world how are you"
        );
        assert_eq!(
            format_dictation_punctuation(
                "I'm testing API 2.0 on Windows, isn't it 3.14x faster?",
                false
            ),
            "I'm testing API 2.0 on windows isn't it 3.14x faster"
        );
        assert_eq!(
            format_dictation_punctuation("Wait... really?! — Yes.", false),
            "wait really yes"
        );
        assert!(is_blank_or_hallucination("[BLANK_AUDIO]"));
        assert!(is_blank_or_hallucination("  ...  "));
        assert!(!is_blank_or_hallucination("Okay"));
    }

    #[test]
    fn voice_does_not_run_hinglish_to_hindi_on_transcript() {
        let mut settings = AppSettings::default();
        settings.task = ConversionTask::HinglishToHindi;
        let provider = MockVoiceProvider {
            transcript: "kal meeting hai at 5 pm",
        };

        let out = tauri::async_runtime::block_on(process_voice_with_provider(
            &provider,
            &PathBuf::from("."),
            &OfflineEngineCache::default(),
            &settings,
            vec![1, 2, 3],
            None,
        ))
        .unwrap();

        assert_eq!(out.transcript, "kal meeting hai at 5 pm");
        assert_eq!(out.converted_text, "kal meeting hai at 5 pm");
        assert_eq!(out.engine_label, "Mock Offline Voice");
    }

    #[test]
    fn voice_preserves_transcript_if_second_step_translation_fails_offline() {
        let mut settings = AppSettings::default();
        settings.task = ConversionTask::HindiToEnglish;
        let provider = MockVoiceProvider {
            transcript: "मेरा नाम निशांत है",
        };
        let empty_dir = std::env::temp_dir().join("akshar_voice_empty_models");
        let _ = std::fs::create_dir_all(&empty_dir);

        let err = tauri::async_runtime::block_on(process_voice_with_provider(
            &provider,
            &empty_dir,
            &OfflineEngineCache::default(),
            &settings,
            vec![1, 2, 3],
            None,
        ))
        .unwrap_err();

        let _ = std::fs::remove_dir_all(&empty_dir);

        assert_eq!(err.transcript.as_deref(), Some("मेरा नाम निशांत है"));
        assert!(
            err.message.contains("IndicTrans2 HI → EN") || err.message.contains("OPUS-MT HI → EN"),
            "unexpected error message: {}",
            err.message
        );
    }
}
