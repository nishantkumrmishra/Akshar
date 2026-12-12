use crate::models;
use crate::provider::offline_indic::{
    resolve_fast_english_voice_model, resolve_voice_model, secondary_models_for_voice_task,
    OfflineEngineCache, OfflineIndicProvider,
};
use crate::provider::{route_convert_with_app, ConvertRequest};
use crate::settings::{self, AppSettings, ConversionTask, HotkeyMode};
use crate::voice;
use crate::voice::capture::{AudioRecorder, CONTINUOUS_MAX_RECORDING_MS, MAX_RECORDING_MS};
use crate::voice::dsp::{self, StreamingVad};
use crate::win32::{self, ForegroundTracker};
use crate::VoiceRecorderState;
use serde::Serialize;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, SetTimer, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY,
    WM_QUIT, WM_TIMER,
};

pub const FLOATING_COLLAPSED_WIDTH: f64 = 456.0;
pub const FLOATING_COLLAPSED_HEIGHT: f64 = 52.0;
pub const FLOATING_MENU_HEIGHT: f64 = 304.0;
pub const FLOATING_STATE_EVENT: &str = "floating-state";

const HOTKEY_CONVERT_ID: i32 = 1;
const HOTKEY_VOICE_ID: i32 = 2;
const WM_APP_RELOAD: u32 = WM_APP + 1;

static VOICE_STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static VOICE_CANCEL_REQUESTED: AtomicBool = AtomicBool::new(false);
static FLOATING_MENU_OPEN: AtomicBool = AtomicBool::new(false);
static FLOATING_MENU_ANCHOR_BOTTOM: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FloatingStatus {
    Idle,
    Listening,
    Working,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FloatingBarState {
    pub status: FloatingStatus,
    pub expanded: bool,
    pub original_text: String,
    pub converted_text: String,
    pub task: ConversionTask,
    pub task_label: String,
    pub from_lang: String,
    pub to_lang: String,
    pub conversion_mode: String,
    pub engine_label: String,
    pub target_title: String,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub hotkey_label: String,
    pub voice_hotkey_label: String,
    pub hotkey_mode: HotkeyMode,
    pub input_level: f32,
}

impl FloatingBarState {
    pub fn from_settings(cfg: &AppSettings) -> Self {
        Self {
            status: FloatingStatus::Idle,
            expanded: false,
            original_text: String::new(),
            converted_text: String::new(),
            task: cfg.task,
            task_label: cfg.task.label().to_string(),
            from_lang: cfg.task.from_lang().to_string(),
            to_lang: cfg.task.to_lang().to_string(),
            conversion_mode: cfg.task.conversion_mode_str().to_string(),
            engine_label: crate::planned_engine_label(cfg),
            target_title: String::new(),
            notice: None,
            error: None,
            hotkey_label: cfg.floating_hotkey.clone(),
            voice_hotkey_label: cfg.voice_hotkey.clone(),
            hotkey_mode: cfg.hotkey_mode,
            input_level: 0.0,
        }
    }
}

#[derive(Clone)]
pub struct FloatingStateStore {
    inner: Arc<Mutex<FloatingBarState>>,
}

impl FloatingStateStore {
    pub fn new(initial: FloatingBarState) -> Self {
        Self {
            inner: Arc::new(Mutex::new(initial)),
        }
    }

    pub fn snapshot(&self) -> FloatingBarState {
        self.inner
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| FloatingBarState::from_settings(&AppSettings::default()))
    }

    pub fn update_and_emit<F>(&self, app: &AppHandle, f: F) -> FloatingBarState
    where
        F: FnOnce(&mut FloatingBarState),
    {
        let next = {
            let mut guard = self.inner.lock().expect("floating state lock");
            f(&mut guard);
            guard.clone()
        };
        let _ = app.emit(FLOATING_STATE_EVENT, &next);
        next
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub vk: u32,
    pub normalized: String,
}

pub fn parse_hotkey(spec: &str) -> Result<ParsedHotkey, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("Hotkey cannot be empty.".to_string());
    }

    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut has_win = false;
    let mut key_vk: Option<(u32, String)> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        let upper = part.to_ascii_uppercase();
        match upper.as_str() {
            "CTRL" | "CONTROL" => has_ctrl = true,
            "ALT" | "MENU" => has_alt = true,
            "SHIFT" => has_shift = true,
            "WIN" | "WINDOWS" | "SUPER" => has_win = true,
            _ => {
                if key_vk.is_some() {
                    return Err(format!("Hotkey has more than one main key: {trimmed}"));
                }
                let (vk, label) = parse_key_token(&upper)?;
                key_vk = Some((vk, label));
            }
        }
    }

    let Some((vk, key_label)) = key_vk else {
        return Err("Hotkey must include a main key (for example Ctrl+Alt+H).".to_string());
    };

    let is_fn_key = (0x70..=0x7B).contains(&vk);
    if !(has_ctrl || has_alt || has_shift || has_win || is_fn_key) {
        return Err(
            "Hotkey must include Ctrl, Alt, Shift, or Win (or be a function key F1–F12)."
                .to_string(),
        );
    }

    if has_ctrl && has_shift && !has_alt && !has_win && vk == ('V' as u32) {
        return Err("Ctrl+Shift+V is reserved and cannot be used.".to_string());
    }

    let mut mods = 0u32;
    let mut parts: Vec<String> = Vec::new();
    if has_ctrl {
        mods |= MOD_CONTROL;
        parts.push("Ctrl".to_string());
    }
    if has_alt {
        mods |= MOD_ALT;
        parts.push("Alt".to_string());
    }
    if has_shift {
        mods |= MOD_SHIFT;
        parts.push("Shift".to_string());
    }
    if has_win {
        mods |= MOD_WIN;
        parts.push("Win".to_string());
    }
    parts.push(key_label);

    Ok(ParsedHotkey {
        modifiers: mods,
        vk,
        normalized: parts.join("+"),
    })
}

fn parse_key_token(upper: &str) -> Result<(u32, String), String> {
    if upper == "SPACE" || upper == "SPACEBAR" {
        return Ok((VK_SPACE as u32, "Space".to_string()));
    }
    if upper == "ENTER" || upper == "RETURN" {
        return Ok((VK_RETURN as u32, "Enter".to_string()));
    }
    if upper == "TAB" {
        return Ok((VK_TAB as u32, "Tab".to_string()));
    }
    if upper.len() == 1 {
        let ch = upper.chars().next().unwrap();
        if ch.is_ascii_alphabetic() || ch.is_ascii_digit() {
            return Ok((ch as u32, ch.to_string()));
        }
    }
    if let Some(rest) = upper.strip_prefix('F') {
        if let Ok(num) = rest.parse::<u32>() {
            if (1..=12).contains(&num) {
                return Ok((0x70 + (num - 1), format!("F{num}")));
            }
        }
    }
    Err(format!(
        "Unsupported key '{upper}'. Use Space, A–Z, 0–9, or F1–F12."
    ))
}

#[derive(Clone)]
pub struct HotkeyController {
    thread_id: Arc<AtomicU32>,
    desired: Arc<Mutex<(String, String, HotkeyMode)>>,
}

impl HotkeyController {
    pub fn start(
        app: AppHandle,
        initial_hotkey: String,
        initial_voice_hotkey: String,
        initial_mode: HotkeyMode,
    ) -> Self {
        let thread_id = Arc::new(AtomicU32::new(0));
        let desired = Arc::new(Mutex::new((
            initial_hotkey,
            initial_voice_hotkey,
            initial_mode,
        )));

        let tid_ref = Arc::clone(&thread_id);
        let desired_ref = Arc::clone(&desired);

        std::thread::Builder::new()
            .name("akshar-hotkey".to_string())
            .spawn(move || {
                run_hotkey_loop(app, tid_ref, desired_ref);
            })
            .expect("spawn hotkey thread");

        Self { thread_id, desired }
    }

    pub fn reload(&self, hotkey: String, voice_hotkey: String, mode: HotkeyMode) {
        if let Ok(mut guard) = self.desired.lock() {
            *guard = (hotkey, voice_hotkey, mode);
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_APP_RELOAD, 0, 0);
            }
        }
    }
}

fn run_hotkey_loop(
    app: AppHandle,
    thread_id: Arc<AtomicU32>,
    desired: Arc<Mutex<(String, String, HotkeyMode)>>,
) {
    unsafe {
        let mut dummy: MSG = std::mem::zeroed();
        PeekMessageW(&mut dummy, null_mut(), 0, 0, PM_NOREMOVE);
        let tid = GetCurrentThreadId();
        thread_id.store(tid, Ordering::SeqCst);

        let mut convert_registered = false;
        let mut active_vk = 'H' as u32;
        let mut active_mods = MOD_CONTROL | MOD_ALT;

        let mut voice_registered = false;
        let mut voice_vk = VK_SPACE as u32;
        let mut voice_mods = MOD_CONTROL | MOD_ALT;

        let register_all = |conv_reg: &mut bool,
                            act_vk: &mut u32,
                            act_mods: &mut u32,
                            v_reg: &mut bool,
                            v_vk: &mut u32,
                            v_mods: &mut u32| {
            if *conv_reg {
                UnregisterHotKey(null_mut(), HOTKEY_CONVERT_ID);
                *conv_reg = false;
            }
            if *v_reg {
                UnregisterHotKey(null_mut(), HOTKEY_VOICE_ID);
                *v_reg = false;
            }

            let (spec, voice_spec, mode) = desired.lock().map(|g| g.clone()).unwrap_or_else(|_| {
                (
                    settings::default_floating_hotkey(),
                    settings::default_voice_hotkey(),
                    HotkeyMode::Hold,
                )
            });

            let mut hotkey_err: Option<String> = None;
            let mut normalized_convert = spec.clone();
            let mut normalized_voice = voice_spec.clone();

            match parse_hotkey(&spec) {
                Ok(parsed) => {
                    let ok = RegisterHotKey(
                        null_mut(),
                        HOTKEY_CONVERT_ID,
                        parsed.modifiers | MOD_NOREPEAT,
                        parsed.vk,
                    );
                    if ok != 0 {
                        *conv_reg = true;
                        *act_vk = parsed.vk;
                        *act_mods = parsed.modifiers;
                        normalized_convert = parsed.normalized;
                    } else {
                        normalized_convert = parsed.normalized.clone();
                        hotkey_err = Some(format!(
                            "Could not register Mini Bar hotkey '{}' (another app may be using it). Change it in Settings → Shortcuts.",
                            parsed.normalized
                        ));
                    }
                }
                Err(err) => {
                    hotkey_err = Some(err);
                }
            }

            match parse_hotkey(&voice_spec) {
                Ok(parsed) => {
                    if *conv_reg && parsed.vk == *act_vk && parsed.modifiers == *act_mods {
                        normalized_voice = parsed.normalized.clone();
                        if hotkey_err.is_none() {
                            hotkey_err = Some(format!(
                                "Voice hotkey '{}' matches Mini Bar hotkey. Choose a distinct shortcut in Settings → Shortcuts.",
                                parsed.normalized
                            ));
                        }
                    } else {
                        let ok = RegisterHotKey(
                            null_mut(),
                            HOTKEY_VOICE_ID,
                            parsed.modifiers | MOD_NOREPEAT,
                            parsed.vk,
                        );
                        if ok != 0 {
                            *v_reg = true;
                            *v_vk = parsed.vk;
                            *v_mods = parsed.modifiers;
                            normalized_voice = parsed.normalized;
                        } else {
                            normalized_voice = parsed.normalized.clone();
                            if hotkey_err.is_none() {
                                hotkey_err = Some(format!(
                                    "Could not register voice hotkey '{}' (another app may be using it).",
                                    parsed.normalized
                                ));
                            }
                        }
                    }
                }
                Err(err) => {
                    if hotkey_err.is_none() {
                        hotkey_err = Some(err);
                    }
                }
            }

            let store = app.state::<FloatingStateStore>();
            store.update_and_emit(&app, |s| {
                s.hotkey_label = normalized_convert;
                s.voice_hotkey_label = normalized_voice;
                s.hotkey_mode = mode;
                if let Some(msg) = hotkey_err {
                    s.error = Some(msg);
                } else if s
                    .error
                    .as_deref()
                    .map(|e| e.contains("hotkey"))
                    .unwrap_or(false)
                {
                    s.error = None;
                }
            });
        };

        register_all(
            &mut convert_registered,
            &mut active_vk,
            &mut active_mods,
            &mut voice_registered,
            &mut voice_vk,
            &mut voice_mods,
        );

        SetTimer(null_mut(), 1, 100, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            match msg.message {
                WM_TIMER => {
                    let tracker = app.state::<ForegroundTracker>();
                    tracker.record_if_external();

                    if FLOATING_MENU_OPEN.load(Ordering::SeqCst) && win32::is_left_mouse_down() {
                        if let Some(win) = app.get_webview_window("floating") {
                            if !win32::is_cursor_inside_window(&win) {
                                set_floating_menu_open_internal(&app, false);
                                let _ = app.emit("floating-menu-close", ());
                            }
                        }
                    }
                }
                WM_APP_RELOAD => {
                    register_all(
                        &mut convert_registered,
                        &mut active_vk,
                        &mut active_mods,
                        &mut voice_registered,
                        &mut voice_vk,
                        &mut voice_mods,
                    );
                }
                WM_HOTKEY => match msg.wParam as i32 {
                    HOTKEY_CONVERT_ID => {
                        let tracker = app.state::<ForegroundTracker>();
                        tracker.record_if_external();
                        let mode = desired.lock().map(|g| g.2).unwrap_or(HotkeyMode::Hold);
                        handle_convert_hotkey_press(app.clone(), mode, active_vk, active_mods);
                    }
                    HOTKEY_VOICE_ID => {
                        let tracker = app.state::<ForegroundTracker>();
                        tracker.record_if_external();
                        handle_voice_hotkey_press(app.clone(), voice_vk, voice_mods);
                    }
                    _ => {}
                },
                WM_QUIT => break,
                _ => {}
            }
        }

        if convert_registered {
            UnregisterHotKey(null_mut(), HOTKEY_CONVERT_ID);
        }
        if voice_registered {
            UnregisterHotKey(null_mut(), HOTKEY_VOICE_ID);
        }
    }
}

fn is_vk_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

fn is_hotkey_still_held(vk: u32, mods: u32) -> bool {
    if !is_vk_down(vk as i32) {
        return false;
    }
    if (mods & MOD_CONTROL) != 0 && !is_vk_down(VK_CONTROL as i32) {
        return false;
    }
    if (mods & MOD_ALT) != 0 && !is_vk_down(VK_MENU as i32) {
        return false;
    }
    if (mods & MOD_SHIFT) != 0 && !is_vk_down(VK_SHIFT as i32) {
        return false;
    }
    true
}

pub fn set_floating_menu_open_internal(app: &AppHandle, open: bool) -> &'static str {
    let Some(win) = app.get_webview_window("floating") else {
        FLOATING_MENU_OPEN.store(false, Ordering::SeqCst);
        return "up";
    };

    if open {
        let anchor_bottom = if FLOATING_MENU_OPEN.load(Ordering::SeqCst) {
            FLOATING_MENU_ANCHOR_BOTTOM.load(Ordering::SeqCst)
        } else {
            win32::is_floating_in_lower_half(&win)
        };
        FLOATING_MENU_ANCHOR_BOTTOM.store(anchor_bottom, Ordering::SeqCst);
        FLOATING_MENU_OPEN.store(true, Ordering::SeqCst);
        let _ = win32::resize_floating_anchored(
            &win,
            FLOATING_COLLAPSED_WIDTH,
            FLOATING_MENU_HEIGHT,
            anchor_bottom,
        );
        if anchor_bottom {
            "up"
        } else {
            "down"
        }
    } else {
        let was_open = FLOATING_MENU_OPEN.swap(false, Ordering::SeqCst);
        let anchor_bottom = FLOATING_MENU_ANCHOR_BOTTOM.load(Ordering::SeqCst);
        if was_open {
            let _ = win32::resize_floating_anchored(
                &win,
                FLOATING_COLLAPSED_WIDTH,
                FLOATING_COLLAPSED_HEIGHT,
                anchor_bottom,
            );
        }
        if anchor_bottom {
            "up"
        } else {
            "down"
        }
    }
}

pub fn show_floating_window_internal(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("floating") {
        crate::webview_mem::set_webview_background_mode(&win, false);
        let _ = win32::apply_floating_no_activate(&win);
        let _ = win32::show_floating_no_activate(&win);
        if let Some(store) = app.try_state::<FloatingStateStore>() {
            let _ = app.emit(FLOATING_STATE_EVENT, store.snapshot());
        }
        if let Ok(cfg) = settings::load_settings(app) {
            let _ = app.emit("settings-updated", &cfg);
        }
    }
}

pub fn hide_floating_window_internal(app: &AppHandle) {
    VOICE_CANCEL_REQUESTED.store(true, Ordering::SeqCst);
    VOICE_STOP_REQUESTED.store(true, Ordering::SeqCst);

    if let Some(voice_state) = app.try_state::<VoiceRecorderState>() {
        if let Ok(mut guard) = voice_state.0.lock() {
            *guard = None;
        }
    }

    let was_menu_open = FLOATING_MENU_OPEN.swap(false, Ordering::SeqCst);
    let anchor_bottom = FLOATING_MENU_ANCHOR_BOTTOM.load(Ordering::SeqCst);

    let store = app.state::<FloatingStateStore>();
    store.update_and_emit(app, |s| {
        s.status = FloatingStatus::Idle;
        s.expanded = false;
        s.input_level = 0.0;
        s.notice = None;
        s.error = None;
    });

    if let Some(win) = app.get_webview_window("floating") {
        if was_menu_open {
            let _ = win32::resize_floating_anchored(
                &win,
                FLOATING_COLLAPSED_WIDTH,
                FLOATING_COLLAPSED_HEIGHT,
                anchor_bottom,
            );
            let _ = app.emit("floating-menu-close", ());
        } else {
            let _ = win32::resize_floating_no_activate(
                &win,
                FLOATING_COLLAPSED_WIDTH,
                FLOATING_COLLAPSED_HEIGHT,
            );
        }
        let _ = win32::hide_floating_window(&win);
        crate::webview_mem::set_webview_background_mode(&win, true);
    }
}

fn handle_convert_hotkey_press(app: AppHandle, _mode: HotkeyMode, vk: u32, mods: u32) {
    let store = app.state::<FloatingStateStore>();
    let current = store.snapshot();
    if current.status == FloatingStatus::Working {
        return;
    }
    if current.status == FloatingStatus::Listening {
        VOICE_STOP_REQUESTED.store(true, Ordering::SeqCst);
        return;
    }

    let app_clone = app.clone();
    std::thread::spawn(move || {
        let tracker = app_clone.state::<ForegroundTracker>();
        let target_hwnd = tracker.get_valid_target();
        let already_visible = app_clone
            .get_webview_window("floating")
            .map(|w| win32::is_floating_visible(&w))
            .unwrap_or(false);

        let in_text_area = target_hwnd
            .map(win32::is_target_in_text_area)
            .unwrap_or(false);

        if !already_visible && !in_text_area {
            return;
        }

        if already_visible && !in_text_area {
            hide_floating_window_internal(&app_clone);
            return;
        }

        // Wait briefly for modifier keys to release so Ctrl+C is not polluted by held shortcut keys
        std::thread::sleep(Duration::from_millis(35));
        let mut waited_ms = 35u32;
        while is_hotkey_still_held(vk, mods) && waited_ms < 800 {
            std::thread::sleep(Duration::from_millis(25));
            waited_ms += 25;
        }

        run_capture_or_summon(app_clone, already_visible);
    });
}

fn handle_voice_hotkey_press(app: AppHandle, voice_vk: u32, voice_mods: u32) {
    let store = app.state::<FloatingStateStore>();
    let current = store.snapshot();
    if current.status == FloatingStatus::Working {
        return;
    }
    if current.status == FloatingStatus::Listening {
        VOICE_STOP_REQUESTED.store(true, Ordering::SeqCst);
        return;
    }

    let app_clone = app.clone();
    std::thread::spawn(move || {
        let tracker = app_clone.state::<ForegroundTracker>();
        tracker.record_if_external();
        let target_hwnd = tracker.get_valid_target();
        let already_visible = app_clone
            .get_webview_window("floating")
            .map(|w| win32::is_floating_visible(&w))
            .unwrap_or(false);
        let in_text_area = target_hwnd
            .map(win32::is_target_in_text_area)
            .unwrap_or(false);

        if !already_visible && !in_text_area {
            return;
        }

        let target_hwnd_raw = target_hwnd.map(|h| h as isize);
        let target_title = target_hwnd.map(win32::window_title).unwrap_or_default();
        start_floating_dictation(
            app_clone,
            target_hwnd_raw,
            target_title,
            Some((voice_vk, voice_mods)),
        );
    });
}

pub fn toggle_floating_recording_internal(app: AppHandle) {
    let store = app.state::<FloatingStateStore>();
    let current = store.snapshot();
    if current.status == FloatingStatus::Working {
        return;
    }
    if current.status == FloatingStatus::Listening {
        VOICE_STOP_REQUESTED.store(true, Ordering::SeqCst);
        return;
    }

    std::thread::spawn(move || {
        let tracker = app.state::<ForegroundTracker>();
        tracker.record_if_external();
        let target_hwnd = tracker.get_valid_target();
        let target_hwnd_raw = target_hwnd.map(|h| h as isize);
        let target_title = target_hwnd.map(win32::window_title).unwrap_or_default();
        start_floating_dictation(app, target_hwnd_raw, target_title, None);
    });
}

fn starts_with_attached_punctuation(chunk: &str) -> bool {
    chunk
        .chars()
        .next()
        .map(|c| matches!(c, ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']' | '}'))
        .unwrap_or(false)
}

fn start_floating_dictation(
    app: AppHandle,
    target_hwnd_raw: Option<isize>,
    target_title: String,
    hold_hotkey: Option<(u32, u32)>,
) {
    let store = app.state::<FloatingStateStore>();

    let cfg = settings::load_settings(&app).unwrap_or_default();
    let base_dir = match models::models_dir(&app) {
        Ok(dir) => dir,
        Err(err) => {
            show_floating_window_internal(&app);
            store.update_and_emit(&app, |s| {
                s.status = FloatingStatus::Idle;
                s.expanded = false;
                s.input_level = 0.0;
                s.target_title = target_title;
                s.notice = None;
                s.error = Some(err);
            });
            return;
        }
    };

    let (voice_model_id, voice_installed) = if cfg.task.is_english_dictation() {
        resolve_fast_english_voice_model(&base_dir, &cfg)
    } else {
        resolve_voice_model(&base_dir, &cfg)
    };
    if !voice_installed {
        let model_name = OfflineIndicProvider::model_display_name(voice_model_id);
        show_floating_window_internal(&app);
        store.update_and_emit(&app, |s| {
            s.status = FloatingStatus::Idle;
            s.expanded = false;
            s.input_level = 0.0;
            s.target_title = target_title;
            s.notice = None;
            s.error = Some(format!(
                "Missing offline voice model: {model_name}. Open Offline Models to download."
            ));
        });
        return;
    }

    {
        let voice_state = app.state::<VoiceRecorderState>();
        let mut guard = match voice_state.0.lock() {
            Ok(g) => g,
            Err(_) => {
                show_floating_window_internal(&app);
                store.update_and_emit(&app, |s| {
                    s.status = FloatingStatus::Idle;
                    s.expanded = false;
                    s.error = Some("Voice recorder lock poisoned.".to_string());
                    s.notice = None;
                });
                return;
            }
        };
        if guard.is_some() {
            *guard = None;
        }
        match AudioRecorder::start_with_options(
            cfg.selected_microphone.as_deref(),
            cfg.mic_sensitivity,
        ) {
            Ok(recorder) => {
                *guard = Some(recorder);
            }
            Err(err) => {
                show_floating_window_internal(&app);
                store.update_and_emit(&app, |s| {
                    s.status = FloatingStatus::Idle;
                    s.expanded = false;
                    s.input_level = 0.0;
                    s.target_title = target_title;
                    s.notice = None;
                    s.error = Some(err);
                });
                return;
            }
        }
    }

    let is_continuous_live = cfg.continuous_dictation && cfg.task.is_english_dictation();
    let planned_engine = format!(
        "Offline · {}",
        OfflineIndicProvider::model_display_name(voice_model_id)
    );

    if !is_continuous_live {
        let engine_cache = app.state::<OfflineEngineCache>();
        let secondary = secondary_models_for_voice_task(&base_dir, &cfg);
        engine_cache.prewarm_for_voice(
            base_dir.clone(),
            voice_model_id.to_string(),
            secondary,
            Some(app.clone()),
        );
    }

    VOICE_STOP_REQUESTED.store(false, Ordering::SeqCst);
    VOICE_CANCEL_REQUESTED.store(false, Ordering::SeqCst);

    show_floating_window_internal(&app);
    store.update_and_emit(&app, |s| {
        s.status = FloatingStatus::Listening;
        s.expanded = false;
        s.input_level = 0.0;
        s.original_text.clear();
        s.converted_text.clear();
        s.task = cfg.task;
        s.task_label = cfg.task.label().to_string();
        s.from_lang = cfg.task.from_lang().to_string();
        s.to_lang = cfg.task.to_lang().to_string();
        s.conversion_mode = cfg.task.conversion_mode_str().to_string();
        s.engine_label = planned_engine;
        s.target_title = target_title.clone();
        s.error = None;
        s.notice = Some(if is_continuous_live {
            "Live dictation...".to_string()
        } else {
            "Listening...".to_string()
        });
    });

    let app_clone = app.clone();
    std::thread::Builder::new()
        .name("akshar-voice-hotkey".to_string())
        .spawn(move || {
            let started = Instant::now();
            std::thread::sleep(Duration::from_millis(220));
            let hold_active = cfg.hotkey_mode == HotkeyMode::Hold
                && hold_hotkey
                    .map(|(vk, mods)| is_hotkey_still_held(vk, mods))
                    .unwrap_or(false);

            if is_continuous_live {
                let (seg_tx, seg_rx) = std::sync::mpsc::channel::<Vec<i16>>();
                let worker_app = app_clone.clone();
                let worker_base_dir = base_dir.clone();
                let worker_model_id = voice_model_id.to_string();
                let worker_cfg = cfg.clone();
                let worker_target_title = target_title.clone();

                let worker = std::thread::Builder::new()
                    .name("akshar-live-dictate".to_string())
                    .spawn(move || {
                        let cache = worker_app.state::<OfflineEngineCache>();
                        voice::warmup_voice_model(
                            &worker_base_dir,
                            &cache,
                            &worker_model_id,
                            Some(&worker_app),
                        );

                        let mut full_transcript = String::new();
                        while let Ok(pcm_16k) = seg_rx.recv() {
                            if VOICE_CANCEL_REQUESTED.load(Ordering::SeqCst) {
                                break;
                            }
                            let latest_cfg = settings::load_settings(&worker_app)
                                .unwrap_or_else(|_| worker_cfg.clone());
                            match voice::transcribe_voice_segment_16k_sync(
                                &worker_base_dir,
                                &cache,
                                &latest_cfg,
                                &pcm_16k,
                                Some(&worker_app),
                            ) {
                                Ok(outcome) => {
                                    let phrase = outcome.converted_text.trim();
                                    if phrase.is_empty() {
                                        continue;
                                    }
                                    if VOICE_CANCEL_REQUESTED.load(Ordering::SeqCst) {
                                        break;
                                    }

                                    let chunk_to_insert = if !full_transcript.is_empty()
                                        && !full_transcript.ends_with(char::is_whitespace)
                                        && !starts_with_attached_punctuation(phrase)
                                    {
                                        format!(" {phrase}")
                                    } else {
                                        phrase.to_string()
                                    };

                                    let tracker = worker_app.state::<ForegroundTracker>();
                                    let hwnd_res = tracker
                                        .get_valid_target()
                                        .or_else(|| target_hwnd_raw.and_then(win32::valid_target_hwnd))
                                        .ok_or_else(|| {
                                            "No target window found. Click inside a text area first, then dictate."
                                                .to_string()
                                        });

                                    let insert_res = hwnd_res.and_then(|hwnd| {
                                        win32::insert_text_to_target(hwnd, &chunk_to_insert, false)
                                    });

                                    full_transcript.push_str(&chunk_to_insert);
                                    let engine_label =
                                        format!("Offline · {}", outcome.engine_label);
                                    let store = worker_app.state::<FloatingStateStore>();
                                    match insert_res {
                                        Ok(inserted) => {
                                            let msg = if inserted.method == "clipboard-ctrl-v" {
                                                format!(
                                                    "Live · {} (Ctrl+V)",
                                                    inserted.target_title
                                                )
                                            } else {
                                                format!("Live · {}", inserted.target_title)
                                            };
                                            store.update_and_emit(&worker_app, |s| {
                                                s.original_text = full_transcript.clone();
                                                s.converted_text = full_transcript.clone();
                                                s.task = latest_cfg.task;
                                                s.task_label = latest_cfg.task.label().to_string();
                                                s.from_lang = latest_cfg.task.from_lang().to_string();
                                                s.to_lang = latest_cfg.task.to_lang().to_string();
                                                s.conversion_mode =
                                                    latest_cfg.task.conversion_mode_str().to_string();
                                                s.engine_label = engine_label;
                                                s.target_title = inserted.target_title;
                                                s.notice = Some(msg);
                                                s.error = None;
                                            });
                                        }
                                        Err(err) => {
                                            store.update_and_emit(&worker_app, |s| {
                                                s.original_text = full_transcript.clone();
                                                s.converted_text = full_transcript.clone();
                                                s.engine_label = engine_label;
                                                s.target_title = worker_target_title.clone();
                                                s.error = Some(err);
                                            });
                                        }
                                    }
                                }
                                Err(err) => {
                                    let store = worker_app.state::<FloatingStateStore>();
                                    store.update_and_emit(&worker_app, |s| {
                                        s.error = Some(err.message);
                                    });
                                }
                            }
                        }
                    })
                    .expect("spawn live dictate worker");

                let mut drain_cursor = 0usize;
                let mut vad = StreamingVad::new();
                let mut last_emit = Instant::now();

                while started.elapsed() < Duration::from_millis(CONTINUOUS_MAX_RECORDING_MS) {
                    if VOICE_STOP_REQUESTED.load(Ordering::SeqCst)
                        || VOICE_CANCEL_REQUESTED.load(Ordering::SeqCst)
                    {
                        break;
                    }
                    if hold_active {
                        if let Some((vk, mods)) = hold_hotkey {
                            if !is_hotkey_still_held(vk, mods) {
                                break;
                            }
                        }
                    }

                    let mut stream_err: Option<String> = None;
                    let mut level = 0.0f32;
                    let mut drained: Option<(Vec<f32>, u32)> = None;
                    let mut active = true;
                    {
                        let voice_state = app_clone.state::<VoiceRecorderState>();
                        if let Ok(guard) = voice_state.0.lock() {
                            if let Some(rec) = guard.as_ref() {
                                stream_err = rec.stream_error();
                                level = rec.current_level();
                                drained = rec.drain_new_mono_since(&mut drain_cursor);
                            } else {
                                active = false;
                            }
                        };
                    }
                    if !active {
                        break;
                    }
                    if let Some(err) = stream_err {
                        if let Ok(mut guard) = app_clone.state::<VoiceRecorderState>().0.lock() {
                            *guard = None;
                        }
                        drop(seg_tx);
                        let _ = worker.join();
                        let store = app_clone.state::<FloatingStateStore>();
                        store.update_and_emit(&app_clone, |s| {
                            s.status = FloatingStatus::Idle;
                            s.expanded = false;
                            s.input_level = 0.0;
                            s.notice = None;
                            s.error = Some(err);
                        });
                        return;
                    }

                    if let Some((mono, src_rate)) = drained {
                        let pcm_16k = dsp::resample_to_16khz_mono(&mono, src_rate);
                        for seg in vad.push_16khz(&pcm_16k) {
                            let _ = seg_tx.send(seg);
                        }
                    }

                    if last_emit.elapsed() >= Duration::from_millis(55) {
                        let store = app_clone.state::<FloatingStateStore>();
                        store.update_and_emit(&app_clone, |s| {
                            s.input_level = level;
                        });
                        last_emit = Instant::now();
                    }

                    std::thread::sleep(Duration::from_millis(35));
                }

                let recorder_opt = {
                    let voice_state = app_clone.state::<VoiceRecorderState>();
                    voice_state.0.lock().ok().and_then(|mut g| g.take())
                };

                if VOICE_CANCEL_REQUESTED.load(Ordering::SeqCst) {
                    drop(recorder_opt);
                    drop(seg_tx);
                    let _ = worker.join();
                    return;
                }

                let store = app_clone.state::<FloatingStateStore>();
                store.update_and_emit(&app_clone, |s| {
                    s.status = FloatingStatus::Working;
                    s.expanded = false;
                    s.input_level = 0.0;
                    s.notice = Some("Finishing dictation...".to_string());
                });

                if let Some(recorder) = recorder_opt {
                    match recorder.stop_and_drain_since(&mut drain_cursor) {
                        Ok(Some((mono, src_rate))) => {
                            let pcm_16k = dsp::resample_to_16khz_mono(&mono, src_rate);
                            for seg in vad.push_16khz(&pcm_16k) {
                                let _ = seg_tx.send(seg);
                            }
                        }
                        Ok(None) => {}
                        Err(err) => {
                            store.update_and_emit(&app_clone, |s| {
                                s.error = Some(err);
                            });
                        }
                    }
                }
                if let Some(last_seg) = vad.flush_remaining() {
                    let _ = seg_tx.send(last_seg);
                }

                drop(seg_tx);
                let _ = worker.join();

                if !VOICE_CANCEL_REQUESTED.load(Ordering::SeqCst) {
                    store.update_and_emit(&app_clone, |s| {
                        s.status = FloatingStatus::Idle;
                        s.expanded = false;
                        s.input_level = 0.0;
                        if s.converted_text.trim().is_empty() && s.error.is_none() {
                            s.notice = None;
                        }
                    });
                }
                return;
            }

            let mut last_emit = Instant::now();
            while started.elapsed() < Duration::from_millis(MAX_RECORDING_MS) {
                if VOICE_STOP_REQUESTED.load(Ordering::SeqCst)
                    || VOICE_CANCEL_REQUESTED.load(Ordering::SeqCst)
                {
                    break;
                }
                if hold_active {
                    if let Some((vk, mods)) = hold_hotkey {
                        if !is_hotkey_still_held(vk, mods) {
                            break;
                        }
                    }
                }

                let mut stream_err: Option<String> = None;
                let mut level = 0.0f32;
                let mut active = true;
                {
                    let voice_state = app_clone.state::<VoiceRecorderState>();
                    let lock_res = voice_state.0.lock();
                    if let Ok(guard) = lock_res {
                        if let Some(rec) = guard.as_ref() {
                            stream_err = rec.stream_error();
                            level = rec.current_level();
                        } else {
                            active = false;
                        }
                    }
                }
                if !active {
                    break;
                }
                if let Some(err) = stream_err {
                    {
                        let voice_state = app_clone.state::<VoiceRecorderState>();
                        let lock_res = voice_state.0.lock();
                        if let Ok(mut guard) = lock_res {
                            *guard = None;
                        }
                    }
                    let store = app_clone.state::<FloatingStateStore>();
                    store.update_and_emit(&app_clone, |s| {
                        s.status = FloatingStatus::Idle;
                        s.expanded = false;
                        s.input_level = 0.0;
                        s.notice = None;
                        s.error = Some(err);
                    });
                    return;
                }

                if last_emit.elapsed() >= Duration::from_millis(55) {
                    let store = app_clone.state::<FloatingStateStore>();
                    store.update_and_emit(&app_clone, |s| {
                        s.input_level = level;
                    });
                    last_emit = Instant::now();
                }

                std::thread::sleep(Duration::from_millis(35));
            }

            if VOICE_CANCEL_REQUESTED.load(Ordering::SeqCst) {
                let voice_state = app_clone.state::<VoiceRecorderState>();
                if let Ok(mut g) = voice_state.0.lock() {
                    *g = None;
                }
                return;
            }

            let store = app_clone.state::<FloatingStateStore>();
            store.update_and_emit(&app_clone, |s| {
                s.status = FloatingStatus::Working;
                s.expanded = false;
                s.input_level = 0.0;
                s.error = None;
                s.notice = Some("Converting & inserting...".to_string());
            });

            let recorder_opt = {
                let voice_state = app_clone.state::<VoiceRecorderState>();
                voice_state.0.lock().ok().and_then(|mut g| g.take())
            };
            let Some(recorder) = recorder_opt else {
                store.update_and_emit(&app_clone, |s| {
                    s.status = FloatingStatus::Idle;
                    s.expanded = false;
                    s.notice = None;
                });
                return;
            };

            let captured = match recorder.finish_in_memory() {
                Ok(c) => c,
                Err(err) => {
                    store.update_and_emit(&app_clone, |s| {
                        s.status = FloatingStatus::Idle;
                        s.expanded = false;
                        s.input_level = 0.0;
                        s.notice = None;
                        s.error = Some(err);
                    });
                    return;
                }
            };

            let app_async = app_clone.clone();
            tauri::async_runtime::spawn(async move {
                let final_cfg = settings::load_settings(&app_async).unwrap_or(cfg);
                let cache = app_async.state::<OfflineEngineCache>();
                let res = voice::process_voice_dictation(
                    &base_dir,
                    &cache,
                    &final_cfg,
                    captured.wav_bytes,
                    Some(app_async.clone()),
                )
                .await;

                match res {
                    Ok(outcome) => {
                        let engine_label = format!("Offline · {}", outcome.engine_label);
                        if outcome.converted_text.trim().is_empty() {
                            let store = app_async.state::<FloatingStateStore>();
                            store.update_and_emit(&app_async, |s| {
                                s.status = FloatingStatus::Idle;
                                s.expanded = false;
                                s.input_level = 0.0;
                                s.original_text.clear();
                                s.converted_text.clear();
                                s.engine_label = engine_label;
                                s.target_title = target_title;
                                s.notice = None;
                                s.error = None;
                            });
                            return;
                        }

                        let text_to_insert = outcome.converted_text.clone();
                        let app_insert = app_async.clone();
                        let insert_res = tauri::async_runtime::spawn_blocking(move || {
                            let tracker = app_insert.state::<ForegroundTracker>();
                            let hwnd = target_hwnd_raw
                                .and_then(win32::valid_target_hwnd)
                                .or_else(|| tracker.get_valid_target())
                                .ok_or_else(|| {
                                    "No target window found. Click inside a text area first, then dictate."
                                        .to_string()
                                })?;
                            win32::insert_text_to_target(hwnd, &text_to_insert, false)
                        })
                        .await
                        .map_err(|e| format!("Insert task failed: {e}"))
                        .and_then(|r| r);

                        let store = app_async.state::<FloatingStateStore>();
                        match insert_res {
                            Ok(inserted) => {
                                let msg = if inserted.method == "clipboard-ctrl-v" {
                                    format!(
                                        "Inserted into {} (Ctrl+V fallback)",
                                        inserted.target_title
                                    )
                                } else {
                                    format!("Inserted into {}", inserted.target_title)
                                };
                                store.update_and_emit(&app_async, |s| {
                                    s.status = FloatingStatus::Idle;
                                    s.expanded = false;
                                    s.input_level = 0.0;
                                    s.original_text = outcome.transcript;
                                    s.converted_text = outcome.converted_text;
                                    s.task = final_cfg.task;
                                    s.task_label = final_cfg.task.label().to_string();
                                    s.from_lang = final_cfg.task.from_lang().to_string();
                                    s.to_lang = final_cfg.task.to_lang().to_string();
                                    s.conversion_mode =
                                        final_cfg.task.conversion_mode_str().to_string();
                                    s.engine_label = engine_label;
                                    s.target_title = inserted.target_title;
                                    s.notice = Some(msg);
                                    s.error = None;
                                });
                            }
                            Err(err) => {
                                store.update_and_emit(&app_async, |s| {
                                    s.status = FloatingStatus::Idle;
                                    s.expanded = false;
                                    s.input_level = 0.0;
                                    s.original_text = outcome.transcript;
                                    s.converted_text = outcome.converted_text;
                                    s.engine_label = engine_label;
                                    s.target_title = target_title;
                                    s.notice = None;
                                    s.error = Some(err);
                                });
                            }
                        }
                    }
                    Err(err) => {
                        let store = app_async.state::<FloatingStateStore>();
                        store.update_and_emit(&app_async, |s| {
                            s.status = FloatingStatus::Idle;
                            s.expanded = false;
                            s.input_level = 0.0;
                            if let Some(tr) = err.transcript {
                                s.original_text = tr;
                            }
                            s.target_title = target_title;
                            s.notice = None;
                            s.error = Some(err.message);
                        });
                    }
                }
            });
        })
        .expect("spawn voice hotkey thread");
}

pub fn run_capture_or_summon(app: AppHandle, was_already_visible: bool) {
    let store = app.state::<FloatingStateStore>();
    let tracker = app.state::<ForegroundTracker>();

    let target_hwnd = tracker.get_valid_target();
    let target_hwnd_raw = target_hwnd.map(|h| h as isize);
    let target_title = target_hwnd.map(win32::window_title).unwrap_or_default();

    let capture_res = match target_hwnd {
        Some(hwnd) => win32::capture_selected_text(hwnd),
        None => Ok(None),
    };

    let cfg = settings::load_settings(&app).unwrap_or_default();

    match capture_res {
        Err(err) => {
            show_floating_window_internal(&app);
            store.update_and_emit(&app, |s| {
                s.status = FloatingStatus::Idle;
                s.expanded = false;
                s.input_level = 0.0;
                s.target_title = target_title;
                s.notice = None;
                s.error = Some(err);
            });
        }
        Ok(None) => {
            if was_already_visible {
                hide_floating_window_internal(&app);
                return;
            }
            show_floating_window_internal(&app);
            store.update_and_emit(&app, |s| {
                s.status = FloatingStatus::Idle;
                s.expanded = false;
                s.input_level = 0.0;
                s.target_title = target_title.clone();
                s.error = None;
                s.notice = None;
            });
        }
        Ok(Some(selected)) => {
            if selected.trim().is_empty() {
                if was_already_visible {
                    hide_floating_window_internal(&app);
                    return;
                }
                show_floating_window_internal(&app);
                store.update_and_emit(&app, |s| {
                    s.status = FloatingStatus::Idle;
                    s.expanded = false;
                    s.input_level = 0.0;
                    s.target_title = target_title.clone();
                    s.error = None;
                    s.notice = None;
                });
                return;
            }

            show_floating_window_internal(&app);
            store.update_and_emit(&app, |s| {
                s.status = FloatingStatus::Working;
                s.expanded = false;
                s.input_level = 0.0;
                s.error = None;
                s.notice = Some("Converting & inserting...".to_string());
            });

            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let base_dir = match models::models_dir(&app_handle) {
                    Ok(d) => d,
                    Err(e) => {
                        let store = app_handle.state::<FloatingStateStore>();
                        store.update_and_emit(&app_handle, |s| {
                            s.status = FloatingStatus::Idle;
                            s.expanded = false;
                            s.input_level = 0.0;
                            s.error = Some(e);
                            s.notice = None;
                        });
                        return;
                    }
                };
                let cache = app_handle.state::<OfflineEngineCache>();
                let res = route_convert_with_app(
                    &base_dir,
                    &cache,
                    &cfg,
                    ConvertRequest {
                        text: selected.clone(),
                        task: cfg.task,
                    },
                    Some(app_handle.clone()),
                )
                .await;

                match res {
                    Ok(conv) => {
                        let engine_label = crate::format_provider_label(&conv.provider_used);
                        let output_to_insert = conv.output.clone();
                        let app_insert = app_handle.clone();
                        let insert_res = tauri::async_runtime::spawn_blocking(move || {
                            let tracker = app_insert.state::<ForegroundTracker>();
                            let hwnd = target_hwnd_raw
                                .and_then(win32::valid_target_hwnd)
                                .or_else(|| tracker.get_valid_target())
                                .ok_or_else(|| {
                                    "No target window found. Click inside a text area first."
                                        .to_string()
                                })?;
                            win32::insert_text_to_target(hwnd, &output_to_insert, false)
                        })
                        .await
                        .map_err(|e| format!("Insert task failed: {e}"))
                        .and_then(|r| r);

                        let store = app_handle.state::<FloatingStateStore>();
                        match insert_res {
                            Ok(inserted) => {
                                let msg = if inserted.method == "clipboard-ctrl-v" {
                                    format!(
                                        "Inserted into {} (Ctrl+V fallback)",
                                        inserted.target_title
                                    )
                                } else {
                                    format!("Inserted into {}", inserted.target_title)
                                };
                                store.update_and_emit(&app_handle, |s| {
                                    s.status = FloatingStatus::Idle;
                                    s.expanded = false;
                                    s.input_level = 0.0;
                                    s.original_text = selected;
                                    s.converted_text = conv.output;
                                    s.task = cfg.task;
                                    s.task_label = cfg.task.label().to_string();
                                    s.from_lang = cfg.task.from_lang().to_string();
                                    s.to_lang = cfg.task.to_lang().to_string();
                                    s.conversion_mode = cfg.task.conversion_mode_str().to_string();
                                    s.engine_label = engine_label;
                                    s.target_title = inserted.target_title;
                                    s.notice = Some(msg);
                                    s.error = None;
                                });
                            }
                            Err(err) => {
                                store.update_and_emit(&app_handle, |s| {
                                    s.status = FloatingStatus::Idle;
                                    s.expanded = false;
                                    s.input_level = 0.0;
                                    s.original_text = selected;
                                    s.converted_text = conv.output;
                                    s.engine_label = engine_label;
                                    s.target_title = target_title;
                                    s.notice = None;
                                    s.error = Some(err);
                                });
                            }
                        }
                    }
                    Err(err) => {
                        let store = app_handle.state::<FloatingStateStore>();
                        store.update_and_emit(&app_handle, |s| {
                            s.status = FloatingStatus::Idle;
                            s.expanded = false;
                            s.input_level = 0.0;
                            s.original_text = selected;
                            s.task = cfg.task;
                            s.task_label = cfg.task.label().to_string();
                            s.from_lang = cfg.task.from_lang().to_string();
                            s.to_lang = cfg.task.to_lang().to_string();
                            s.conversion_mode = cfg.task.conversion_mode_str().to_string();
                            s.target_title = target_title;
                            s.notice = None;
                            s.error = Some(err.message);
                        });
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_and_custom_hotkeys_and_blocks_ctrl_shift_v() {
        let p = parse_hotkey("Ctrl+Alt+H").unwrap();
        assert_eq!(p.normalized, "Ctrl+Alt+H");
        assert_eq!(p.modifiers, MOD_CONTROL | MOD_ALT);
        assert_eq!(p.vk, 'H' as u32);

        let voice = parse_hotkey("Ctrl+Alt+Space").unwrap();
        assert_eq!(voice.normalized, "Ctrl+Alt+Space");
        assert_eq!(voice.modifiers, MOD_CONTROL | MOD_ALT);
        assert_eq!(voice.vk, VK_SPACE as u32);

        let f9 = parse_hotkey("f9").unwrap();
        assert_eq!(f9.normalized, "F9");
        assert_eq!(f9.vk, 0x78);

        let err = parse_hotkey("Ctrl+Shift+V").unwrap_err();
        assert!(err.contains("reserved"));
    }
}
