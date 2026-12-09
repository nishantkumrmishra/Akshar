use crate::models;
use crate::provider::offline_indic::OfflineEngineCache;
use crate::provider::{route_convert, ConvertRequest};
use crate::settings::{self, AppSettings, ConversionTask, EngineMode, HotkeyMode};
use crate::win32::{self, ForegroundTracker};
use serde::Serialize;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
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

pub const FLOATING_COLLAPSED_WIDTH: f64 = 436.0;
pub const FLOATING_COLLAPSED_HEIGHT: f64 = 52.0;
pub const FLOATING_EXPANDED_WIDTH: f64 = 436.0;
pub const FLOATING_EXPANDED_HEIGHT: f64 = 276.0;
pub const FLOATING_STATE_EVENT: &str = "floating-state";

const HOTKEY_ID: i32 = 1;
const WM_APP_RELOAD: u32 = WM_APP + 1;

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
    pub used_fallback: bool,
    pub target_title: String,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub hotkey_label: String,
    pub hotkey_mode: HotkeyMode,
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
            engine_label: match cfg.engine_mode {
                EngineMode::Online => "Sarvam AI (Online)".to_string(),
                EngineMode::Offline => {
                    if cfg.task.supports_offline() {
                        "Offline · Indic-Transliterate".to_string()
                    } else {
                        "Offline · Translation unavailable".to_string()
                    }
                }
            },
            used_fallback: false,
            target_title: String::new(),
            notice: None,
            error: None,
            hotkey_label: cfg.floating_hotkey.clone(),
            hotkey_mode: cfg.hotkey_mode,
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
        return Err("Hotkey must include a main key (for example Ctrl+Alt+Space).".to_string());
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
    desired: Arc<Mutex<(String, HotkeyMode)>>,
}

impl HotkeyController {
    pub fn start(
        app: AppHandle,
        initial_hotkey: String,
        initial_mode: HotkeyMode,
    ) -> Self {
        let thread_id = Arc::new(AtomicU32::new(0));
        let desired = Arc::new(Mutex::new((initial_hotkey, initial_mode)));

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

    pub fn reload(&self, hotkey: String, mode: HotkeyMode) {
        if let Ok(mut guard) = self.desired.lock() {
            *guard = (hotkey, mode);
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
    desired: Arc<Mutex<(String, HotkeyMode)>>,
) {
    unsafe {
        let mut dummy: MSG = std::mem::zeroed();
        PeekMessageW(&mut dummy, null_mut(), 0, 0, PM_NOREMOVE);
        let tid = GetCurrentThreadId();
        thread_id.store(tid, Ordering::SeqCst);

        let mut registered = false;
        let mut active_spec = String::new();
        let mut active_vk = VK_SPACE as u32;
        let mut active_mods = MOD_CONTROL | MOD_ALT;

        let register_current = |registered: &mut bool,
                                active_spec: &mut String,
                                active_vk: &mut u32,
                                active_mods: &mut u32| {
            if *registered {
                UnregisterHotKey(null_mut(), HOTKEY_ID);
                *registered = false;
            }
            let (spec, mode) = desired
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| ("Ctrl+Alt+Space".to_string(), HotkeyMode::Hold));

            match parse_hotkey(&spec) {
                Ok(parsed) => {
                    let ok = RegisterHotKey(
                        null_mut(),
                        HOTKEY_ID,
                        parsed.modifiers | MOD_NOREPEAT,
                        parsed.vk,
                    );
                    if ok != 0 {
                        *registered = true;
                        *active_spec = parsed.normalized.clone();
                        *active_vk = parsed.vk;
                        *active_mods = parsed.modifiers;
                        let store = app.state::<FloatingStateStore>();
                        store.update_and_emit(&app, |s| {
                            s.hotkey_label = parsed.normalized;
                            s.hotkey_mode = mode;
                            if s.error
                                .as_deref()
                                .map(|e| e.contains("hotkey"))
                                .unwrap_or(false)
                            {
                                s.error = None;
                            }
                        });
                    } else {
                        let store = app.state::<FloatingStateStore>();
                        let msg = format!(
                            "Could not register hotkey '{}' (another app may be using it). Change it in Settings → Behavior & Keys.",
                            parsed.normalized
                        );
                        store.update_and_emit(&app, |s| {
                            s.hotkey_label = parsed.normalized;
                            s.hotkey_mode = mode;
                            s.error = Some(msg);
                        });
                    }
                }
                Err(err) => {
                    let store = app.state::<FloatingStateStore>();
                    store.update_and_emit(&app, |s| {
                        s.hotkey_label = spec;
                        s.hotkey_mode = mode;
                        s.error = Some(err);
                    });
                }
            }
        };

        register_current(
            &mut registered,
            &mut active_spec,
            &mut active_vk,
            &mut active_mods,
        );

        SetTimer(null_mut(), 1, 100, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            match msg.message {
                WM_TIMER => {
                    let tracker = app.state::<ForegroundTracker>();
                    tracker.record_if_external();
                }
                WM_APP_RELOAD => {
                    register_current(
                        &mut registered,
                        &mut active_spec,
                        &mut active_vk,
                        &mut active_mods,
                    );
                }
                WM_HOTKEY => {
                    if msg.wParam as i32 == HOTKEY_ID {
                        let tracker = app.state::<ForegroundTracker>();
                        tracker.record_if_external();
                        let mode = desired
                            .lock()
                            .map(|g| g.1)
                            .unwrap_or(HotkeyMode::Hold);
                        handle_hotkey_press(app.clone(), mode, active_vk, active_mods);
                    }
                }
                WM_QUIT => break,
                _ => {}
            }
        }

        if registered {
            UnregisterHotKey(null_mut(), HOTKEY_ID);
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

fn handle_hotkey_press(app: AppHandle, mode: HotkeyMode, vk: u32, mods: u32) {
    let store = app.state::<FloatingStateStore>();
    let current = store.snapshot();

    match mode {
        HotkeyMode::Hold => {
            if current.status != FloatingStatus::Idle {
                return;
            }
            store.update_and_emit(&app, |s| {
                s.status = FloatingStatus::Listening;
                s.error = None;
                s.notice = Some("Listening (hold) — release to capture & convert...".to_string());
            });
            let app_clone = app.clone();
            std::thread::spawn(move || {
                // Wait a tiny beat then wait until key/modifiers are released
                std::thread::sleep(Duration::from_millis(35));
                while is_hotkey_still_held(vk, mods) {
                    std::thread::sleep(Duration::from_millis(25));
                }
                run_capture_and_convert(app_clone);
            });
        }
        HotkeyMode::Toggle => match current.status {
            FloatingStatus::Idle => {
                store.update_and_emit(&app, |s| {
                    s.status = FloatingStatus::Listening;
                    s.error = None;
                    s.notice =
                        Some("Listening (toggle) — press hotkey again to convert...".to_string());
                });
            }
            FloatingStatus::Listening => {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    run_capture_and_convert(app_clone);
                });
            }
            FloatingStatus::Working => {}
        },
    }
}

pub fn set_floating_expanded_internal(app: &AppHandle, expanded: bool) {
    let store = app.state::<FloatingStateStore>();
    store.update_and_emit(app, |s| {
        s.expanded = expanded;
    });
    if let Some(win) = app.get_webview_window("floating") {
        let (w, h) = if expanded {
            (FLOATING_EXPANDED_WIDTH, FLOATING_EXPANDED_HEIGHT)
        } else {
            (FLOATING_COLLAPSED_WIDTH, FLOATING_COLLAPSED_HEIGHT)
        };
        let _ = win32::resize_floating_no_activate(&win, w, h);
    }
}

pub fn run_capture_and_convert(app: AppHandle) {
    let store = app.state::<FloatingStateStore>();
    let tracker = app.state::<ForegroundTracker>();

    store.update_and_emit(&app, |s| {
        s.status = FloatingStatus::Working;
        s.error = None;
        s.notice = Some("Capturing & converting...".to_string());
    });

    let target_hwnd = tracker.get_valid_target();
    let target_title = target_hwnd
        .map(win32::window_title)
        .unwrap_or_default();

    let capture_res = match target_hwnd {
        Some(hwnd) => win32::capture_selected_text(hwnd),
        None => Ok(None),
    };

    let cfg = settings::load_settings(&app).unwrap_or_default();

    match capture_res {
        Err(err) => {
            store.update_and_emit(&app, |s| {
                s.status = FloatingStatus::Idle;
                s.expanded = true;
                s.target_title = target_title;
                s.notice = None;
                s.error = Some(err);
            });
            set_floating_expanded_internal(&app, true);
        }
        Ok(None) => {
            store.update_and_emit(&app, |s| {
                s.status = FloatingStatus::Idle;
                s.expanded = true;
                s.target_title = target_title;
                s.error = None;
                s.notice = Some(
                    "No text selected in target app. Highlight text first, then trigger the hotkey."
                        .to_string(),
                );
            });
            set_floating_expanded_internal(&app, true);
        }
        Ok(Some(selected)) => {
            if selected.trim().is_empty() {
                store.update_and_emit(&app, |s| {
                    s.status = FloatingStatus::Idle;
                    s.expanded = true;
                    s.target_title = target_title;
                    s.error = None;
                    s.notice = Some(
                        "Selected text was empty. Highlight text first, then trigger the hotkey."
                            .to_string(),
                    );
                });
                set_floating_expanded_internal(&app, true);
                return;
            }

            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let base_dir = match models::models_dir(&app_handle) {
                    Ok(d) => d,
                    Err(e) => {
                        let store = app_handle.state::<FloatingStateStore>();
                        store.update_and_emit(&app_handle, |s| {
                            s.status = FloatingStatus::Idle;
                            s.expanded = true;
                            s.error = Some(e);
                            s.notice = None;
                        });
                        set_floating_expanded_internal(&app_handle, true);
                        return;
                    }
                };
                let cache = app_handle.state::<OfflineEngineCache>();
                let res = route_convert(
                    &base_dir,
                    &cache,
                    &cfg,
                    ConvertRequest {
                        text: selected.clone(),
                        task: cfg.task,
                        tone: cfg.translation_tone,
                    },
                )
                .await;

                let store = app_handle.state::<FloatingStateStore>();
                match res {
                    Ok(conv) => {
                        let engine_label = if conv.used_fallback {
                            "Offline · Indic-Transliterate (fallback)".to_string()
                        } else if conv.provider_used == "offline-indic-transliterate" {
                            "Offline · Indic-Transliterate".to_string()
                        } else {
                            "Sarvam AI (Online)".to_string()
                        };
                        store.update_and_emit(&app_handle, |s| {
                            s.status = FloatingStatus::Idle;
                            s.expanded = true;
                            s.original_text = selected;
                            s.converted_text = conv.output;
                            s.task = cfg.task;
                            s.task_label = cfg.task.label().to_string();
                            s.from_lang = cfg.task.from_lang().to_string();
                            s.to_lang = cfg.task.to_lang().to_string();
                            s.conversion_mode = cfg.task.conversion_mode_str().to_string();
                            s.engine_label = engine_label;
                            s.used_fallback = conv.used_fallback;
                            s.target_title = target_title;
                            s.notice = None;
                            s.error = None;
                        });
                    }
                    Err(err) => {
                        store.update_and_emit(&app_handle, |s| {
                            s.status = FloatingStatus::Idle;
                            s.expanded = true;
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
                set_floating_expanded_internal(&app_handle, true);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_and_custom_hotkeys_and_blocks_ctrl_shift_v() {
        let p = parse_hotkey("Ctrl+Alt+Space").unwrap();
        assert_eq!(p.normalized, "Ctrl+Alt+Space");
        assert_eq!(p.modifiers, MOD_CONTROL | MOD_ALT);
        assert_eq!(p.vk, VK_SPACE as u32);

        let f9 = parse_hotkey("f9").unwrap();
        assert_eq!(f9.normalized, "F9");
        assert_eq!(f9.vk, 0x78);

        let err = parse_hotkey("Ctrl+Shift+V").unwrap_err();
        assert!(err.contains("reserved"));
    }
}
