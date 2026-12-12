mod hotkey;
mod migration;
mod models;
mod provider;
mod settings;
mod specs;
mod voice;
mod webview_mem;
#[cfg(windows)]
mod win32;

use std::path::Path;
use std::sync::Mutex;

use hotkey::{
    hide_floating_window_internal, parse_hotkey, set_floating_menu_open_internal,
    show_floating_window_internal, toggle_floating_recording_internal, FloatingBarState,
    FloatingStateStore, HotkeyController, FLOATING_COLLAPSED_HEIGHT, FLOATING_COLLAPSED_WIDTH,
};
use models::{DownloadManager, ModelStatus};
use provider::{
    indictrans2::{INDICTRANS2_EN_HI_ID, INDICTRANS2_HI_EN_ID},
    offline_indic::{
        is_model_installed_at, resolve_fast_english_voice_model, resolve_translate_model,
        resolve_voice_model, secondary_models_for_voice_task, OfflineEngineCache,
        OfflineIndicProvider, INDIC_TRANSLITERATE_ID,
    },
    opus_mt::{OPUS_MT_EN_HI_ID, OPUS_MT_HI_EN_ID},
    route_convert_with_app, ConvertRequest, ConvertResponse, ProviderError, ProviderErrorKind,
};
use settings::{AppSettings, ConversionTask};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use voice::moonshine::MOONSHINE_BASE_ID;
use win32::ForegroundTracker;

#[derive(Default)]
pub struct VoiceRecorderState(pub Mutex<Option<voice::capture::AudioRecorder>>);

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDictationResult {
    pub transcript: String,
    pub converted_text: String,
    pub engine_label: String,
    pub detected_language: Option<String>,
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct OpenMainViewPayload {
    view: String,
    tab: Option<String>,
}

fn resolve_direction_without_dir(cfg: &AppSettings, direction: &str) -> &'static str {
    let (opus_id, it2_id, explicit) = if direction == "en-hi" {
        (
            OPUS_MT_EN_HI_ID,
            INDICTRANS2_EN_HI_ID,
            cfg.selected_en_hi_model.as_deref(),
        )
    } else {
        (
            OPUS_MT_HI_EN_ID,
            INDICTRANS2_HI_EN_ID,
            cfg.selected_hi_en_model.as_deref(),
        )
    };
    if explicit == Some(opus_id) {
        return opus_id;
    }
    if explicit == Some(it2_id) {
        return it2_id;
    }
    if specs::detect_system_specs().tier == "high" {
        it2_id
    } else {
        opus_id
    }
}

pub(crate) fn planned_engine_label_with_dir(cfg: &AppSettings, base_dir: Option<&Path>) -> String {
    match cfg.task {
        ConversionTask::HinglishToHindi | ConversionTask::HindiToHinglish => {
            "Offline · Indic-Transliterate".to_string()
        }
        ConversionTask::HindiToEnglish => {
            let chosen = match base_dir {
                Some(dir) => resolve_translate_model(dir, cfg, "hi-en").0,
                None => resolve_direction_without_dir(cfg, "hi-en"),
            };
            format!(
                "Offline · {}",
                OfflineIndicProvider::model_display_name(chosen)
            )
        }
        ConversionTask::EnglishToHindi => {
            let chosen = match base_dir {
                Some(dir) => resolve_translate_model(dir, cfg, "en-hi").0,
                None => resolve_direction_without_dir(cfg, "en-hi"),
            };
            format!(
                "Offline · {}",
                OfflineIndicProvider::model_display_name(chosen)
            )
        }
        ConversionTask::HinglishToEnglish => {
            let chosen = match base_dir {
                Some(dir) => resolve_translate_model(dir, cfg, "hi-en").0,
                None => resolve_direction_without_dir(cfg, "hi-en"),
            };
            format!(
                "Offline · Indic-Transliterate + {}",
                OfflineIndicProvider::model_display_name(chosen)
            )
        }
        ConversionTask::EnglishDictate | ConversionTask::EnglishDictateRaw => {
            let chosen = match base_dir {
                Some(dir) => resolve_fast_english_voice_model(dir, cfg).0,
                None => MOONSHINE_BASE_ID,
            };
            format!(
                "Offline · {}",
                OfflineIndicProvider::model_display_name(chosen)
            )
        }
    }
}

pub(crate) fn planned_engine_label(cfg: &AppSettings) -> String {
    planned_engine_label_with_dir(cfg, None)
}

pub(crate) fn format_provider_label(provider_used: &str) -> String {
    match provider_used {
        "offline-indictrans2" => "Offline · IndicTrans2".to_string(),
        "offline-opus-mt" => "Offline · OPUS-MT".to_string(),
        "offline-hinglish-to-english" => "Offline · Indic-Transliterate + IndicTrans2".to_string(),
        "offline-hinglish-to-english-opus" => "Offline · Indic-Transliterate + OPUS-MT".to_string(),
        "offline-english-dictate" => "Offline · Moonshine Base EN INT8".to_string(),
        _ => "Offline · Indic-Transliterate".to_string(),
    }
}

#[tauri::command]
fn health_check(app: AppHandle) -> String {
    let Ok(cfg) = settings::load_settings(&app) else {
        return "Offline · Ready".to_string();
    };
    if let Ok(base_dir) = models::models_dir(&app) {
        let ready = match cfg.task {
            ConversionTask::HinglishToHindi | ConversionTask::HindiToHinglish => {
                is_model_installed_at(&base_dir, INDIC_TRANSLITERATE_ID)
            }
            ConversionTask::HindiToEnglish => resolve_translate_model(&base_dir, &cfg, "hi-en").1,
            ConversionTask::EnglishToHindi => resolve_translate_model(&base_dir, &cfg, "en-hi").1,
            ConversionTask::HinglishToEnglish => {
                is_model_installed_at(&base_dir, INDIC_TRANSLITERATE_ID)
                    && resolve_translate_model(&base_dir, &cfg, "hi-en").1
            }
            ConversionTask::EnglishDictate | ConversionTask::EnglishDictateRaw => {
                resolve_fast_english_voice_model(&base_dir, &cfg).1
            }
        };
        if ready {
            return planned_engine_label_with_dir(&cfg, Some(&base_dir));
        }
    }
    "Offline · Model not installed".to_string()
}

#[tauri::command]
fn get_system_specs() -> specs::SystemSpecs {
    specs::detect_system_specs()
}

#[tauri::command]
fn list_microphones() -> Result<Vec<voice::capture::MicrophoneDevice>, String> {
    voice::capture::list_input_devices()
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Result<AppSettings, String> {
    settings::load_settings(&app)
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    hotkey_ctrl: State<'_, HotkeyController>,
    floating_state: State<'_, FloatingStateStore>,
    voice_state: State<'_, VoiceRecorderState>,
    mut new_settings: AppSettings,
) -> Result<AppSettings, String> {
    let parsed_floating = parse_hotkey(&new_settings.floating_hotkey)?;
    let voice_spec = if new_settings.voice_hotkey.trim().is_empty() {
        settings::default_voice_hotkey()
    } else {
        new_settings.voice_hotkey.clone()
    };
    let parsed_voice = parse_hotkey(&voice_spec)?;
    if parsed_floating.vk == parsed_voice.vk && parsed_floating.modifiers == parsed_voice.modifiers
    {
        return Err(format!(
            "Mini Bar hotkey and Voice Dictation hotkey cannot both be '{}'.",
            parsed_floating.normalized
        ));
    }
    new_settings.floating_hotkey = parsed_floating.normalized;
    new_settings.voice_hotkey = parsed_voice.normalized;
    new_settings.mic_sensitivity =
        voice::capture::normalize_sensitivity(new_settings.mic_sensitivity);
    new_settings.selected_microphone = new_settings.selected_microphone.and_then(|s| {
        let trimmed = s.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });

    settings::save_settings(&app, &new_settings)?;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_always_on_top(new_settings.always_on_top);
    }

    if let Ok(guard) = voice_state.0.lock() {
        if let Some(rec) = guard.as_ref() {
            rec.set_sensitivity(new_settings.mic_sensitivity);
        }
    }

    hotkey_ctrl.reload(
        new_settings.floating_hotkey.clone(),
        new_settings.voice_hotkey.clone(),
        new_settings.hotkey_mode,
    );

    new_settings.from_lang = new_settings.task.from_lang().to_string();
    new_settings.to_lang = new_settings.task.to_lang().to_string();
    new_settings.conversion_mode = new_settings.task.conversion_mode_str().to_string();

    let base_dir = models::models_dir(&app).ok();
    let engine_label = planned_engine_label_with_dir(&new_settings, base_dir.as_deref());
    floating_state.update_and_emit(&app, |s| {
        s.task = new_settings.task;
        s.task_label = new_settings.task.label().to_string();
        s.from_lang = new_settings.from_lang.clone();
        s.to_lang = new_settings.to_lang.clone();
        s.conversion_mode = new_settings.conversion_mode.clone();
        s.hotkey_label = new_settings.floating_hotkey.clone();
        s.voice_hotkey_label = new_settings.voice_hotkey.clone();
        s.hotkey_mode = new_settings.hotkey_mode;
        s.engine_label = engine_label;
    });
    let _ = app.emit("settings-updated", &new_settings);
    Ok(new_settings)
}

#[tauri::command]
fn list_offline_models(
    app: AppHandle,
    downloads: State<'_, DownloadManager>,
) -> Result<Vec<ModelStatus>, String> {
    models::list_models(&app, &downloads)
}

#[tauri::command]
async fn download_offline_model(
    app: AppHandle,
    downloads: State<'_, DownloadManager>,
    model_id: String,
) -> Result<(), String> {
    models::download_model(app, &downloads, model_id).await
}

#[tauri::command]
fn cancel_offline_download(
    downloads: State<'_, DownloadManager>,
    model_id: String,
) -> Result<bool, String> {
    downloads.cancel(&model_id)
}

#[tauri::command]
fn delete_offline_model(
    app: AppHandle,
    downloads: State<'_, DownloadManager>,
    engine_cache: State<'_, OfflineEngineCache>,
    model_id: String,
) -> Result<(), String> {
    engine_cache.invalidate_model(&model_id);
    models::delete_model(&app, &downloads, &model_id)
}

#[tauri::command]
async fn convert_text(
    app: AppHandle,
    engine_cache: State<'_, OfflineEngineCache>,
    floating_state: State<'_, FloatingStateStore>,
    text: String,
    task: ConversionTask,
) -> Result<ConvertResponse, ProviderError> {
    let cfg = settings::load_settings(&app)
        .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
    let base_dir = models::models_dir(&app)
        .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;

    let original = text.clone();
    let res = route_convert_with_app(
        &base_dir,
        &engine_cache,
        &cfg,
        ConvertRequest { text, task },
        Some(app.clone()),
    )
    .await?;

    let engine_label = format_provider_label(&res.provider_used);

    floating_state.update_and_emit(&app, |s| {
        s.original_text = original;
        s.converted_text = res.output.clone();
        s.task = task;
        s.task_label = task.label().to_string();
        s.from_lang = task.from_lang().to_string();
        s.to_lang = task.to_lang().to_string();
        s.conversion_mode = task.conversion_mode_str().to_string();
        s.engine_label = engine_label;
        s.input_level = 0.0;
        s.error = None;
        s.notice = if res.contains_url_or_email {
            Some("Note: URLs or email addresses may be altered in offline translation.".to_string())
        } else {
            None
        };
    });

    Ok(res)
}

#[tauri::command]
fn start_voice_recording(
    app: AppHandle,
    engine_cache: State<'_, OfflineEngineCache>,
    voice_state: State<'_, VoiceRecorderState>,
) -> Result<(), String> {
    let cfg = settings::load_settings(&app).unwrap_or_default();
    let base_dir = models::models_dir(&app)?;
    let (model_id, installed) = if cfg.task.is_english_dictation() {
        resolve_fast_english_voice_model(&base_dir, &cfg)
    } else {
        resolve_voice_model(&base_dir, &cfg)
    };
    if !installed {
        return Err(format!(
            "Missing offline voice model: {}. Download it in Offline Models to use dictation.",
            OfflineIndicProvider::model_display_name(model_id)
        ));
    }

    let mut guard = voice_state
        .0
        .lock()
        .map_err(|_| "Voice recorder lock poisoned.".to_string())?;
    if guard.is_some() {
        return Err("Microphone recording is already active.".to_string());
    }

    let recorder = voice::capture::AudioRecorder::start_with_options(
        cfg.selected_microphone.as_deref(),
        cfg.mic_sensitivity,
    )?;
    *guard = Some(recorder);

    let secondary = secondary_models_for_voice_task(&base_dir, &cfg);
    engine_cache.prewarm_for_voice(base_dir, model_id.to_string(), secondary, Some(app));

    Ok(())
}

#[tauri::command]
fn start_mic_test(
    app: AppHandle,
    voice_state: State<'_, VoiceRecorderState>,
    device_name: Option<String>,
    sensitivity: Option<f32>,
) -> Result<(), String> {
    let cfg = settings::load_settings(&app).unwrap_or_default();
    let sens = sensitivity.unwrap_or(cfg.mic_sensitivity);

    let mut guard = voice_state
        .0
        .lock()
        .map_err(|_| "Voice recorder lock poisoned.".to_string())?;
    *guard = None;

    let recorder = voice::capture::AudioRecorder::start_with_options(device_name.as_deref(), sens)?;
    *guard = Some(recorder);
    Ok(())
}

#[tauri::command]
fn set_voice_sensitivity(
    voice_state: State<'_, VoiceRecorderState>,
    sensitivity: f32,
) -> Result<(), String> {
    let guard = voice_state
        .0
        .lock()
        .map_err(|_| "Voice recorder lock poisoned.".to_string())?;
    if let Some(rec) = guard.as_ref() {
        rec.set_sensitivity(sensitivity);
    }
    Ok(())
}

#[tauri::command]
fn get_voice_level(voice_state: State<'_, VoiceRecorderState>) -> Result<f32, String> {
    let guard = voice_state
        .0
        .lock()
        .map_err(|_| "Voice recorder lock poisoned.".to_string())?;
    if let Some(rec) = guard.as_ref() {
        if let Some(err) = rec.stream_error() {
            return Err(err);
        }
        Ok(rec.current_level())
    } else {
        Ok(0.0)
    }
}

#[tauri::command]
fn cancel_voice_recording(voice_state: State<'_, VoiceRecorderState>) -> Result<(), String> {
    let mut guard = voice_state
        .0
        .lock()
        .map_err(|_| "Voice recorder lock poisoned.".to_string())?;
    *guard = None;
    Ok(())
}

#[tauri::command]
async fn stop_voice_recording_and_transcribe(
    app: AppHandle,
    engine_cache: State<'_, OfflineEngineCache>,
    voice_state: State<'_, VoiceRecorderState>,
    lang_hint: Option<String>,
    translate_with_task: Option<bool>,
) -> Result<VoiceDictationResult, String> {
    let recorder = {
        let mut guard = voice_state
            .0
            .lock()
            .map_err(|_| "Voice recorder lock poisoned.".to_string())?;
        guard
            .take()
            .ok_or_else(|| "No active voice recording.".to_string())?
    };

    let captured = tauri::async_runtime::spawn_blocking(move || recorder.finish_in_memory())
        .await
        .map_err(|e| format!("Voice capture finish failed: {e}"))??;

    let mut cfg = settings::load_settings(&app).unwrap_or_default();
    if let Some(hint) = lang_hint {
        if matches!(hint.as_str(), "auto" | "hi" | "en") {
            cfg.voice_language = hint;
        }
    }
    if translate_with_task == Some(false) && !cfg.task.is_english_dictation() {
        cfg.task = ConversionTask::HinglishToHindi;
    }

    let base_dir = models::models_dir(&app)?;
    let outcome = voice::process_voice_dictation(
        &base_dir,
        &engine_cache,
        &cfg,
        captured.wav_bytes,
        Some(app),
    )
    .await
    .map_err(|e| e.message)?;

    Ok(VoiceDictationResult {
        transcript: outcome.transcript,
        converted_text: outcome.converted_text,
        engine_label: outcome.engine_label,
        detected_language: outcome.detected_language,
    })
}

#[tauri::command]
fn get_floating_state(floating_state: State<'_, FloatingStateStore>) -> FloatingBarState {
    floating_state.snapshot()
}

#[tauri::command]
fn set_floating_menu_open(app: AppHandle, open: bool) -> &'static str {
    set_floating_menu_open_internal(&app, open)
}

#[tauri::command]
fn hide_floating_window(app: AppHandle) {
    hide_floating_window_internal(&app);
}

#[tauri::command]
fn toggle_floating_recording(app: AppHandle) {
    toggle_floating_recording_internal(app);
}

#[tauri::command]
fn get_floating_position(app: AppHandle) -> Result<(i32, i32), String> {
    let win = app
        .get_webview_window("floating")
        .ok_or_else(|| "Floating window not found.".to_string())?;
    let pos = win
        .outer_position()
        .map_err(|e| format!("Failed to read floating window position: {e}"))?;
    Ok((pos.x, pos.y))
}

#[tauri::command]
fn move_floating_window(
    app: AppHandle,
    start_x: i32,
    start_y: i32,
    dx_logical: f64,
    dy_logical: f64,
) -> Result<(), String> {
    let win = app
        .get_webview_window("floating")
        .ok_or_else(|| "Floating window not found.".to_string())?;
    let scale = win.scale_factor().unwrap_or(1.0);
    let nx = start_x + (dx_logical * scale).round() as i32;
    let ny = start_y + (dy_logical * scale).round() as i32;
    win32::move_floating_no_activate(&win, nx, ny)
}

fn restore_main_window_internal(
    app: &AppHandle,
    payload: Option<OpenMainViewPayload>,
) -> Result<(), String> {
    let main_win = app
        .get_webview_window("main")
        .ok_or_else(|| "Main window not found.".to_string())?;
    webview_mem::set_webview_background_mode(&main_win, false);
    let _ = main_win.unminimize();
    let _ = main_win.show();
    let _ = main_win.set_focus();

    if let Some(p) = payload {
        let _ = app.emit("open-main-view", p);
    }
    Ok(())
}

#[tauri::command]
fn open_main_window(app: AppHandle, tab: Option<String>) -> Result<(), String> {
    let payload = if let Some(t) = tab {
        OpenMainViewPayload {
            view: "settings".to_string(),
            tab: Some(t),
        }
    } else {
        OpenMainViewPayload {
            view: "main".to_string(),
            tab: None,
        }
    };
    restore_main_window_internal(&app, Some(payload))
}

#[tauri::command]
fn get_foreground_debug(tracker: State<'_, ForegroundTracker>) -> (isize, isize, String) {
    let fg = win32::get_foreground_hwnd_raw();
    let tracked = tracker.get_valid_target();
    let title = tracked.map(win32::window_title).unwrap_or_default();
    (fg, tracked.map(|h| h as isize).unwrap_or(0), title)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(DownloadManager::default())
        .manage(OfflineEngineCache::default())
        .manage(ForegroundTracker::default())
        .manage(VoiceRecorderState::default())
        .plugin(tauri_plugin_store::Builder::default().build())
        .setup(|app| {
            migration::run_startup_migration(app.handle());
            let cfg = settings::load_settings(app.handle()).unwrap_or_default();
            if cfg.always_on_top {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_always_on_top(true);
                }
            }

            let mut initial_floating = FloatingBarState::from_settings(&cfg);
            if let Ok(base_dir) = models::models_dir(app.handle()) {
                initial_floating.engine_label =
                    planned_engine_label_with_dir(&cfg, Some(&base_dir));
            }
            app.manage(FloatingStateStore::new(initial_floating));

            let tracker = app.state::<ForegroundTracker>();
            tracker.record_if_external();

            let hotkey_ctrl = HotkeyController::start(
                app.handle().clone(),
                cfg.floating_hotkey.clone(),
                cfg.voice_hotkey.clone(),
                cfg.hotkey_mode,
            );
            app.manage(hotkey_ctrl);

            let open_item = MenuItem::with_id(app, "open_main", "Open Akshar", true, None::<&str>)?;
            let toggle_bar_item =
                MenuItem::with_id(app, "toggle_mini_bar", "Toggle Mini Bar", true, None::<&str>)?;
            let settings_item =
                MenuItem::with_id(app, "open_settings", "Settings", true, None::<&str>)?;
            let separator = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Akshar", true, None::<&str>)?;
            let tray_menu = Menu::with_items(
                app,
                &[
                    &open_item,
                    &toggle_bar_item,
                    &settings_item,
                    &separator,
                    &quit_item,
                ],
            )?;

            let mut tray_builder = TrayIconBuilder::with_id("akshar-tray")
                .menu(&tray_menu)
                .tooltip("Akshar — Offline Hindi & English Assistant")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open_main" => {
                        let _ = restore_main_window_internal(app, None);
                    }
                    "toggle_mini_bar" => {
                        if let Some(win) = app.get_webview_window("floating") {
                            if win32::is_floating_visible(&win) {
                                hide_floating_window_internal(app);
                            } else {
                                show_floating_window_internal(app);
                            }
                        }
                    }
                    "open_settings" => {
                        let _ = restore_main_window_internal(
                            app,
                            Some(OpenMainViewPayload {
                                view: "settings".to_string(),
                                tab: Some("general".to_string()),
                            }),
                        );
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let _ = restore_main_window_internal(tray.app_handle(), None);
                    }
                });
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            tray_builder.build(app)?;

            if let Some(floating) = app.get_webview_window("floating") {
                let _ = win32::apply_floating_no_activate(&floating);
                let _ = win32::position_floating_default(
                    &floating,
                    FLOATING_COLLAPSED_WIDTH,
                    FLOATING_COLLAPSED_HEIGHT,
                );
                // Keep Floating Bar hidden until summoned via shortcut inside a text area.
                let _ = win32::hide_floating_window(&floating);

                let app_handle = app.handle().clone();
                let floating_clone = floating.clone();
                floating.on_window_event(move |event| {
                    if let WindowEvent::Focused(true) = event {
                        let _ = win32::apply_floating_no_activate(&floating_clone);
                        if win32::is_window_foreground(&floating_clone) {
                            let tracker = app_handle.state::<ForegroundTracker>();
                            if let Some(target) = tracker.get_valid_target() {
                                win32::restore_focus_if_needed(target);
                            }
                        }
                    }
                });
            }

            if let Some(main_win) = app.get_webview_window("main") {
                let main_win_clone = main_win.clone();
                main_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = main_win_clone.hide();
                        webview_mem::set_webview_background_mode(&main_win_clone, true);
                    }
                });
            }

            Ok(())
        })
        .on_page_load(|webview, _| {
            if webview.label() == "floating" {
                if let Some(win) = webview.app_handle().get_webview_window("floating") {
                    let _ = win32::apply_floating_no_activate(&win);
                    if !win32::is_floating_visible(&win) {
                        webview_mem::set_webview_background_mode(&win, true);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            health_check,
            get_system_specs,
            list_microphones,
            get_settings,
            save_settings,
            list_offline_models,
            download_offline_model,
            cancel_offline_download,
            delete_offline_model,
            convert_text,
            start_voice_recording,
            start_mic_test,
            set_voice_sensitivity,
            get_voice_level,
            cancel_voice_recording,
            stop_voice_recording_and_transcribe,
            get_floating_state,
            set_floating_menu_open,
            hide_floating_window,
            toggle_floating_recording,
            get_floating_position,
            move_floating_window,
            open_main_window,
            get_foreground_debug,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
