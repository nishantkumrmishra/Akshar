mod hotkey;
mod migration;
mod models;
mod provider;
mod secrets;
mod settings;
#[cfg(windows)]
mod win32;

use hotkey::{
    parse_hotkey, set_floating_expanded_internal, FloatingBarState, FloatingStateStore,
    HotkeyController, FLOATING_COLLAPSED_HEIGHT, FLOATING_COLLAPSED_WIDTH,
};
use models::{DownloadManager, ModelStatus};
use provider::{
    offline_indic::{OfflineEngineCache, OfflineIndicProvider, INDIC_TRANSLITERATE_ID},
    route_convert,
    sarvam::SarvamProvider,
    ConvertRequest, ConvertResponse, ProviderError, ProviderErrorKind,
};
use settings::{AppSettings, ConversionTask, EngineMode, TranslationTone};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use win32::ForegroundTracker;

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct OpenMainViewPayload {
    view: String,
    tab: Option<String>,
}

#[tauri::command]
fn health_check(app: AppHandle) -> String {
    let Ok(cfg) = settings::load_settings(&app) else {
        return "Sarvam AI (Online)".to_string();
    };
    match cfg.engine_mode {
        EngineMode::Online => "Sarvam AI (Online)".to_string(),
        EngineMode::Offline => {
            if !cfg.task.supports_offline() {
                return "Offline · Translation unavailable".to_string();
            }
            if let Ok(base_dir) = models::models_dir(&app) {
                let probe = OfflineIndicProvider::new(base_dir, OfflineEngineCache::default());
                if probe.is_transliterate_installed() {
                    return "Offline · Indic-Transliterate".to_string();
                }
            }
            "Offline · No model installed".to_string()
        }
    }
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
    mut new_settings: AppSettings,
) -> Result<AppSettings, String> {
    let parsed = parse_hotkey(&new_settings.floating_hotkey)?;
    new_settings.floating_hotkey = parsed.normalized;

    settings::save_settings(&app, &new_settings)?;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_always_on_top(new_settings.always_on_top);
    }

    hotkey_ctrl.reload(
        new_settings.floating_hotkey.clone(),
        new_settings.hotkey_mode,
    );

    new_settings.from_lang = new_settings.task.from_lang().to_string();
    new_settings.to_lang = new_settings.task.to_lang().to_string();
    new_settings.conversion_mode = new_settings.task.conversion_mode_str().to_string();

    let engine_label = match new_settings.engine_mode {
        EngineMode::Online => "Sarvam AI (Online)".to_string(),
        EngineMode::Offline => {
            if !new_settings.task.supports_offline() {
                "Offline · Translation unavailable".to_string()
            } else {
                "Offline · Indic-Transliterate".to_string()
            }
        }
    };
    floating_state.update_and_emit(&app, |s| {
        s.task = new_settings.task;
        s.task_label = new_settings.task.label().to_string();
        s.from_lang = new_settings.from_lang.clone();
        s.to_lang = new_settings.to_lang.clone();
        s.conversion_mode = new_settings.conversion_mode.clone();
        s.hotkey_label = new_settings.floating_hotkey.clone();
        s.hotkey_mode = new_settings.hotkey_mode;
        s.engine_label = engine_label;
    });
    let _ = app.emit("settings-updated", &new_settings);
    Ok(new_settings)
}

#[tauri::command]
fn save_api_key(provider_id: String, api_key: String) -> Result<(), String> {
    secrets::save_api_key(&provider_id, &api_key)
}

#[tauri::command]
fn has_api_key(provider_id: String) -> Result<bool, String> {
    secrets::has_api_key(&provider_id)
}

#[tauri::command]
fn delete_api_key(provider_id: String) -> Result<(), String> {
    secrets::delete_api_key(&provider_id)
}

#[tauri::command]
async fn test_api_key(provider_id: String) -> Result<String, String> {
    let api_key = secrets::get_api_key(&provider_id)?.ok_or_else(|| {
        "No API key stored in Windows Credential Manager. Save a key first.".to_string()
    })?;

    match provider_id.as_str() {
        "sarvam" => SarvamProvider::test_key(&api_key)
            .await
            .map_err(|e| e.message),
        other => Err(format!("Unknown provider: {other}")),
    }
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
    if model_id == INDIC_TRANSLITERATE_ID {
        engine_cache.invalidate_indic();
    }
    models::delete_model(&app, &downloads, &model_id)
}

#[tauri::command]
async fn convert_text(
    app: AppHandle,
    engine_cache: State<'_, OfflineEngineCache>,
    floating_state: State<'_, FloatingStateStore>,
    text: String,
    task: ConversionTask,
    tone: Option<TranslationTone>,
) -> Result<ConvertResponse, ProviderError> {
    let cfg = settings::load_settings(&app)
        .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
    let base_dir = models::models_dir(&app)
        .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;

    let original = text.clone();
    let effective_tone = tone.unwrap_or(cfg.translation_tone);
    let res = route_convert(
        &base_dir,
        &engine_cache,
        &cfg,
        ConvertRequest {
            text,
            task,
            tone: effective_tone,
        },
    )
    .await?;

    let engine_label = if res.used_fallback {
        "Offline · Indic-Transliterate (fallback)".to_string()
    } else if res.provider_used == "offline-indic-transliterate" {
        "Offline · Indic-Transliterate".to_string()
    } else {
        "Sarvam AI (Online)".to_string()
    };

    floating_state.update_and_emit(&app, |s| {
        s.original_text = original;
        s.converted_text = res.output.clone();
        s.task = task;
        s.task_label = task.label().to_string();
        s.from_lang = task.from_lang().to_string();
        s.to_lang = task.to_lang().to_string();
        s.conversion_mode = task.conversion_mode_str().to_string();
        s.engine_label = engine_label;
        s.used_fallback = res.used_fallback;
        s.error = None;
        s.notice = None;
    });

    Ok(res)
}

#[tauri::command]
fn get_floating_state(floating_state: State<'_, FloatingStateStore>) -> FloatingBarState {
    floating_state.snapshot()
}

#[tauri::command]
fn set_floating_expanded(app: AppHandle, expanded: bool) {
    set_floating_expanded_internal(&app, expanded);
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

#[tauri::command]
async fn insert_floating_text(
    app: AppHandle,
    floating_state: State<'_, FloatingStateStore>,
) -> Result<String, String> {
    let snap = floating_state.snapshot();
    let text = snap.converted_text;
    if text.trim().is_empty() {
        let msg = "No converted text to insert yet.".to_string();
        floating_state.update_and_emit(&app, |s| {
            s.error = Some(msg.clone());
            s.notice = None;
        });
        return Err(msg);
    }

    let app_for_task = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let tracker = app_for_task.state::<ForegroundTracker>();
        let hwnd = tracker.get_valid_target().ok_or_else(|| {
            "No target window found. Click inside an app like Notepad first, then click Insert."
                .to_string()
        })?;
        win32::insert_text_to_target(hwnd, &text, false)
    })
    .await
    .map_err(|e| format!("Insert task failed: {e}"))?;

    match res {
        Ok(outcome) => {
            let msg = if outcome.method == "clipboard-ctrl-v" {
                format!("Inserted into {} (Ctrl+V fallback)", outcome.target_title)
            } else {
                format!("Inserted into {}", outcome.target_title)
            };
            floating_state.update_and_emit(&app, |s| {
                s.target_title = outcome.target_title;
                s.notice = Some(msg.clone());
                s.error = None;
            });
            Ok(msg)
        }
        Err(err) => {
            floating_state.update_and_emit(&app, |s| {
                s.error = Some(err.clone());
                s.notice = None;
            });
            Err(err)
        }
    }
}

#[tauri::command]
fn open_main_window(app: AppHandle, tab: Option<String>) -> Result<(), String> {
    let main_win = app
        .get_webview_window("main")
        .ok_or_else(|| "Main window not found.".to_string())?;
    let _ = main_win.unminimize();
    let _ = main_win.show();
    let _ = main_win.set_focus();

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
    let _ = app.emit("open-main-view", payload);
    Ok(())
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
        .plugin(tauri_plugin_store::Builder::default().build())
        .setup(|app| {
            migration::run_startup_migration(app.handle());
            let cfg = settings::load_settings(app.handle()).unwrap_or_default();
            if cfg.always_on_top {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_always_on_top(true);
                }
            }

            let initial_floating = FloatingBarState::from_settings(&cfg);
            app.manage(FloatingStateStore::new(initial_floating));

            let tracker = app.state::<ForegroundTracker>();
            tracker.record_if_external();

            let hotkey_ctrl = HotkeyController::start(
                app.handle().clone(),
                cfg.floating_hotkey.clone(),
                cfg.hotkey_mode,
            );
            app.manage(hotkey_ctrl);

            if let Some(floating) = app.get_webview_window("floating") {
                let _ = win32::apply_floating_no_activate(&floating);
                let _ = win32::position_floating_default(
                    &floating,
                    FLOATING_COLLAPSED_WIDTH,
                    FLOATING_COLLAPSED_HEIGHT,
                );
                let _ = win32::show_floating_no_activate(&floating);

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
                let app_handle = app.handle().clone();
                main_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { .. } = event {
                        app_handle.exit(0);
                    }
                });
            }

            Ok(())
        })
        .on_page_load(|webview, _| {
            if webview.label() == "floating" {
                if let Some(win) = webview.app_handle().get_webview_window("floating") {
                    let _ = win32::apply_floating_no_activate(&win);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            health_check,
            get_settings,
            save_settings,
            save_api_key,
            has_api_key,
            delete_api_key,
            test_api_key,
            list_offline_models,
            download_offline_model,
            cancel_offline_download,
            delete_offline_model,
            convert_text,
            get_floating_state,
            set_floating_expanded,
            get_floating_position,
            move_floating_window,
            insert_floating_text,
            open_main_window,
            get_foreground_debug,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
