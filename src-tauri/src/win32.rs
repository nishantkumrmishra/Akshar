use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;
use tauri::WebviewWindow;

use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_IsTextEditPatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId, UIA_ValueIsReadOnlyPropertyId,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, ERROR_ACCESS_DENIED, HANDLE, HGLOBAL, HWND, LPARAM,
    LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThreadId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VK_C, VK_CONTROL, VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MENU, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, EnumChildWindows, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetGUIThreadInfo, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, GUITHREADINFO,
    GUI_CARETBLINKING, GWLP_WNDPROC, GWL_EXSTYLE, GW_OWNER, HWND_TOPMOST, MA_NOACTIVATE,
    SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_MOUSEACTIVATE, WNDPROC, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Clone)]
pub struct InsertOutcome {
    pub method: &'static str,
    pub target_title: String,
}

#[derive(Default)]
pub struct ForegroundTracker {
    last_external_hwnd: AtomicIsize,
}

impl ForegroundTracker {
    pub fn record_if_external(&self) {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(fg, &mut pid);
            if pid == 0 || pid == std::process::id() {
                return;
            }
            let owner = GetWindow(fg, GW_OWNER);
            if !owner.is_null() {
                let mut owner_pid: u32 = 0;
                GetWindowThreadProcessId(owner, &mut owner_pid);
                if owner_pid == std::process::id() {
                    return;
                }
            }
            self.last_external_hwnd.store(fg as isize, Ordering::SeqCst);
        }
    }

    pub fn get_valid_target(&self) -> Option<HWND> {
        self.record_if_external();
        let raw = self.last_external_hwnd.load(Ordering::SeqCst);
        valid_target_hwnd(raw)
    }
}

pub fn valid_target_hwnd(raw: isize) -> Option<HWND> {
    if raw == 0 {
        return None;
    }
    let hwnd = raw as HWND;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        Some(hwnd)
    }
}

pub fn get_foreground_hwnd_raw() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

static SUBCLASSED_PROCS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<isize, isize>>,
> = std::sync::OnceLock::new();

fn subclassed_map() -> &'static std::sync::Mutex<std::collections::HashMap<isize, isize>> {
    SUBCLASSED_PROCS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

unsafe extern "system" fn floating_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    let orig = subclassed_map()
        .lock()
        .ok()
        .and_then(|m| m.get(&(hwnd as isize)).copied())
        .unwrap_or(0);
    if orig != 0 {
        let proc_fn: WNDPROC = Some(std::mem::transmute(orig));
        CallWindowProcW(proc_fn, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe fn install_no_activate_subclass(hwnd: HWND) {
    let key = hwnd as isize;
    let proc_ptr = floating_wnd_proc as *const () as isize;
    if let Ok(map) = subclassed_map().lock() {
        if map.contains_key(&key) {
            return;
        }
    }
    let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc_ptr);
    if prev != 0 && prev != proc_ptr {
        if let Ok(mut map) = subclassed_map().lock() {
            map.insert(key, prev);
        }
    }
}

unsafe extern "system" fn subclass_child_cb(child: HWND, _lparam: LPARAM) -> i32 {
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(child, &mut pid);
    if pid == std::process::id() {
        install_no_activate_subclass(child);
    }
    1
}

pub fn apply_floating_no_activate(window: &WebviewWindow) -> Result<(), String> {
    let hwnd_raw = window
        .hwnd()
        .map_err(|e| format!("Failed to get floating window HWND: {e}"))?;
    let hwnd = hwnd_raw.0 as HWND;
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_ex = (ex & !(WS_EX_APPWINDOW as isize))
            | (WS_EX_NOACTIVATE as isize)
            | (WS_EX_TOOLWINDOW as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);

        install_no_activate_subclass(hwnd);
        EnumChildWindows(hwnd, Some(subclass_child_cb), 0);

        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_NOACTIVATE,
        );
    }
    Ok(())
}

pub fn show_floating_no_activate(window: &WebviewWindow) -> Result<(), String> {
    let hwnd_raw = window
        .hwnd()
        .map_err(|e| format!("Failed to get floating window HWND: {e}"))?;
    let hwnd = hwnd_raw.0 as HWND;
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(())
}

pub fn hide_floating_window(window: &WebviewWindow) -> Result<(), String> {
    let hwnd_raw = window
        .hwnd()
        .map_err(|e| format!("Failed to get floating window HWND: {e}"))?;
    let hwnd = hwnd_raw.0 as HWND;
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
    }
    Ok(())
}

pub fn is_floating_visible(window: &WebviewWindow) -> bool {
    window
        .hwnd()
        .ok()
        .map(|h| unsafe { IsWindowVisible(h.0 as HWND) != 0 })
        .unwrap_or(false)
}

pub fn is_window_foreground(window: &WebviewWindow) -> bool {
    window
        .hwnd()
        .ok()
        .map(|h| unsafe { GetForegroundWindow() == h.0 as HWND })
        .unwrap_or(false)
}

pub fn is_cursor_inside_window(window: &WebviewWindow) -> bool {
    let Ok(hwnd_raw) = window.hwnd() else {
        return false;
    };
    let hwnd = hwnd_raw.0 as HWND;
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return false;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return false;
        }
        pt.x >= rect.left && pt.x <= rect.right && pt.y >= rect.top && pt.y <= rect.bottom
    }
}

pub fn is_left_mouse_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 }
}

fn window_class_name(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn is_known_shell_or_desktop_class(class_lower: &str) -> bool {
    matches!(
        class_lower,
        "progman"
            | "workerw"
            | "shell_traywnd"
            | "shell_secondarytraywnd"
            | "notifyiconoverflowwindow"
            | "tasklistthumbnailwnd"
            | "multitaskingviewframe"
    )
}

fn is_known_edit_class(class_lower: &str) -> bool {
    class_lower == "edit"
        || class_lower.contains("richedit")
        || class_lower.contains("scintilla")
        || class_lower.contains("textbox")
        || class_lower == "tmemo"
        || class_lower == "tedit"
        || class_lower == "tinplaceedit"
        || class_lower == "consolewindowclass"
        || class_lower == "cascadia_hosting_window_class"
        || class_lower == "mintty"
}

struct ComGuard {
    should_uninit: bool,
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn variant_bool(
    elem: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    prop_id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
) -> Option<bool> {
    let val = unsafe { elem.GetCurrentPropertyValue(prop_id).ok()? };
    bool::try_from(&val).ok()
}

fn check_uia_focused_editable(expected_pid: u32) -> bool {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // S_OK (0) or S_FALSE (1) mean we own a COM init reference and should uninitialize on drop.
    let _guard = ComGuard {
        should_uninit: hr.0 == 0 || hr.0 == 1,
    };

    let Ok(uia): windows::core::Result<IUIAutomation> =
        (unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return false;
    };

    let Ok(elem) = (unsafe { uia.GetFocusedElement() }) else {
        return false;
    };

    if expected_pid != 0 {
        if let Ok(elem_pid) = unsafe { elem.CurrentProcessId() } {
            if elem_pid as u32 != expected_pid && elem_pid as u32 == std::process::id() {
                return false;
            }
        }
    }

    let is_read_only = variant_bool(&elem, UIA_ValueIsReadOnlyPropertyId).unwrap_or(false);
    if is_read_only {
        return false;
    }

    if let Ok(ctrl_type) = unsafe { elem.CurrentControlType() } {
        if ctrl_type == UIA_EditControlTypeId {
            return true;
        }
        if ctrl_type == UIA_ComboBoxControlTypeId {
            return variant_bool(&elem, UIA_IsValuePatternAvailablePropertyId).unwrap_or(false);
        }
        if ctrl_type == UIA_DocumentControlTypeId {
            let text_edit =
                variant_bool(&elem, UIA_IsTextEditPatternAvailablePropertyId).unwrap_or(false);
            let writable_val = variant_bool(&elem, UIA_IsValuePatternAvailablePropertyId)
                .unwrap_or(false)
                && variant_bool(&elem, UIA_ValueIsReadOnlyPropertyId) == Some(false);
            return text_edit || writable_val;
        }
    }

    if let Ok(cls) = unsafe { elem.CurrentClassName() } {
        let lower = cls.to_string().to_ascii_lowercase();
        if is_known_edit_class(&lower)
            || lower.contains("textarea")
            || lower.contains("codeeditor")
            || lower.contains("monaco")
        {
            return true;
        }
    }

    false
}

/// Detects whether `target_hwnd` currently has keyboard focus inside an editable text area / input field.
pub fn is_target_in_text_area(target_hwnd: HWND) -> bool {
    if target_hwnd.is_null() || unsafe { IsWindow(target_hwnd) == 0 } {
        return false;
    }

    let top_class = window_class_name(target_hwnd).to_ascii_lowercase();
    if is_known_shell_or_desktop_class(&top_class) {
        return false;
    }

    let mut target_pid: u32 = 0;
    let target_tid = unsafe { GetWindowThreadProcessId(target_hwnd, &mut target_pid) };
    if target_tid == 0 || target_pid == std::process::id() {
        return false;
    }

    unsafe {
        let mut gui: GUITHREADINFO = std::mem::zeroed();
        gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(target_tid, &mut gui) != 0 {
            if !gui.hwndCaret.is_null()
                || (gui.flags & GUI_CARETBLINKING) != 0
                || gui.rcCaret.bottom > gui.rcCaret.top
            {
                return true;
            }

            let focus_hwnd = if !gui.hwndFocus.is_null() {
                gui.hwndFocus
            } else {
                target_hwnd
            };
            let focus_class = window_class_name(focus_hwnd).to_ascii_lowercase();
            if is_known_edit_class(&focus_class) {
                return true;
            }
        }
    }

    if is_known_edit_class(&top_class) {
        return true;
    }

    check_uia_focused_editable(target_pid)
}

pub fn position_floating_default(
    window: &WebviewWindow,
    width_logical: f64,
    height_logical: f64,
) -> Result<(), String> {
    let hwnd_raw = window
        .hwnd()
        .map_err(|e| format!("Failed to get floating window HWND: {e}"))?;
    let hwnd = hwnd_raw.0 as HWND;
    let scale = window.scale_factor().unwrap_or(1.0);
    let w_px = (width_logical * scale).round() as i32;
    let h_px = (height_logical * scale).round() as i32;

    let area = work_area_rect();
    let margin = (18.0 * scale).round() as i32;
    let x = (area.right - w_px - margin).max(area.left + margin);
    let y = (area.bottom - h_px - margin).max(area.top + margin);

    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, w_px, h_px, SWP_NOACTIVATE);
    }
    Ok(())
}

pub fn is_floating_in_lower_half(window: &WebviewWindow) -> bool {
    let pos = window
        .outer_position()
        .map(|p| (p.x, p.y))
        .unwrap_or((100, 100));
    let cur_size = window
        .outer_size()
        .map(|s| (s.width as i32, s.height as i32))
        .unwrap_or((456, 52));
    let area = work_area_rect();
    pos.1 + cur_size.1 / 2 > (area.top + area.bottom) / 2
}

pub fn resize_floating_anchored(
    window: &WebviewWindow,
    width_logical: f64,
    height_logical: f64,
    anchor_bottom: bool,
) -> Result<(), String> {
    let hwnd_raw = window
        .hwnd()
        .map_err(|e| format!("Failed to get floating window HWND: {e}"))?;
    let hwnd = hwnd_raw.0 as HWND;
    let scale = window.scale_factor().unwrap_or(1.0);
    let w_px = (width_logical * scale).round() as i32;
    let h_px = (height_logical * scale).round() as i32;

    let pos = window
        .outer_position()
        .map(|p| (p.x, p.y))
        .unwrap_or((100, 100));
    let cur_size = window
        .outer_size()
        .map(|s| (s.width as i32, s.height as i32))
        .unwrap_or((w_px, h_px));

    let area = work_area_rect();
    let mut x = pos.0;
    let mut y = if anchor_bottom {
        (pos.1 + cur_size.1) - h_px
    } else {
        pos.1
    };

    if x + w_px > area.right {
        x = area.right - w_px;
    }
    if x < area.left {
        x = area.left;
    }
    if y + h_px > area.bottom {
        y = area.bottom - h_px;
    }
    if y < area.top {
        y = area.top;
    }

    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, w_px, h_px, SWP_NOACTIVATE);
    }
    Ok(())
}

pub fn resize_floating_no_activate(
    window: &WebviewWindow,
    width_logical: f64,
    height_logical: f64,
) -> Result<(), String> {
    let anchor_bottom = is_floating_in_lower_half(window);
    resize_floating_anchored(window, width_logical, height_logical, anchor_bottom)
}

pub fn move_floating_no_activate(
    window: &WebviewWindow,
    x_px: i32,
    y_px: i32,
) -> Result<(), String> {
    let hwnd_raw = window
        .hwnd()
        .map_err(|e| format!("Failed to get floating window HWND: {e}"))?;
    let hwnd = hwnd_raw.0 as HWND;
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x_px,
            y_px,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    Ok(())
}

fn work_area_rect() -> RECT {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rect as *mut RECT as *mut c_void, 0);
    }
    rect
}

pub fn window_title(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return "target window".to_string();
    }
    let title = String::from_utf16_lossy(&buf[..len as usize])
        .trim()
        .to_string();
    if title.is_empty() {
        "target window".to_string()
    } else {
        title
    }
}

fn is_token_elevated(token: HANDLE) -> Result<bool, String> {
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut ret_len: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut TOKEN_ELEVATION as *mut c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    };
    if ok == 0 {
        return Err(format!("GetTokenInformation failed (code {})", unsafe {
            GetLastError()
        }));
    }
    Ok(elevation.TokenIsElevated != 0)
}

fn is_current_process_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let res = is_token_elevated(token).unwrap_or(false);
        CloseHandle(token);
        res
    }
}

pub fn check_target_elevation(target_hwnd: HWND) -> Result<(), String> {
    if is_current_process_elevated() {
        return Ok(());
    }
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(target_hwnd, &mut pid);
        if pid == 0 {
            return Ok(());
        }
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc_handle.is_null() {
            let err = GetLastError();
            if err == ERROR_ACCESS_DENIED {
                return Err(
                    "Target app is running as Administrator. Windows blocks text insertion from standard apps — copy and paste manually, or run Akshar as Administrator."
                        .to_string(),
                );
            }
            return Ok(());
        }
        let mut token: HANDLE = null_mut();
        let token_ok = OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token);
        if token_ok == 0 {
            let err = GetLastError();
            CloseHandle(proc_handle);
            if err == ERROR_ACCESS_DENIED {
                return Err(
                    "Target app is running as Administrator. Windows blocks text insertion from standard apps — copy and paste manually, or run Akshar as Administrator."
                        .to_string(),
                );
            }
            return Ok(());
        }
        let elevated = is_token_elevated(token).unwrap_or(false);
        CloseHandle(token);
        CloseHandle(proc_handle);
        if elevated {
            return Err(
                "Target app is running as Administrator. Windows blocks text insertion from standard apps — copy and paste manually, or run Akshar as Administrator."
                    .to_string(),
            );
        }
    }
    Ok(())
}

pub fn restore_focus_if_needed(target_hwnd: HWND) {
    unsafe {
        if GetForegroundWindow() == target_hwnd {
            return;
        }
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let target_tid = GetWindowThreadProcessId(target_hwnd, null_mut());
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, null_mut())
        } else {
            0
        };

        if fg_tid != 0 && fg_tid != cur_tid {
            AttachThreadInput(cur_tid, fg_tid, 1);
        }
        if target_tid != 0 && target_tid != cur_tid {
            AttachThreadInput(cur_tid, target_tid, 1);
        }
        SetForegroundWindow(target_hwnd);
        if target_tid != 0 && target_tid != cur_tid {
            AttachThreadInput(cur_tid, target_tid, 0);
        }
        if fg_tid != 0 && fg_tid != cur_tid {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
    std::thread::sleep(Duration::from_millis(35));
}

pub fn wait_modifiers_released(max_wait_ms: u64) {
    let modifier_vks = [
        VK_CONTROL as i32,
        VK_LCONTROL as i32,
        VK_RCONTROL as i32,
        VK_MENU as i32,
        VK_LMENU as i32,
        VK_RMENU as i32,
        VK_SHIFT as i32,
        VK_LSHIFT as i32,
        VK_RSHIFT as i32,
        VK_LWIN as i32,
        VK_RWIN as i32,
    ];
    let steps = (max_wait_ms / 15).max(1);
    for _ in 0..steps {
        let any_down = unsafe {
            modifier_vks
                .iter()
                .any(|&vk| (GetAsyncKeyState(vk) as u16 & 0x8000) != 0)
        };
        if !any_down {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub fn release_stuck_modifiers() {
    let vks = [
        VK_LMENU,
        VK_RMENU,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LSHIFT,
        VK_RSHIFT,
    ];
    let mut inputs = Vec::new();
    for vk in vks {
        let down = unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 };
        if down {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
    }
    if !inputs.is_empty() {
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn build_unicode_inputs(text: &str) -> Vec<INPUT> {
    let mut inputs = Vec::with_capacity(text.len() * 2);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
            push_vk_press(&mut inputs, VK_RETURN);
            continue;
        }
        if ch == '\n' || ch == '\r' {
            push_vk_press(&mut inputs, VK_RETURN);
            continue;
        }
        let mut buf = [0u16; 2];
        for &unit in ch.encode_utf16(&mut buf).iter() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
    }
    inputs
}

fn push_vk_press(inputs: &mut Vec<INPUT>, vk: u16) {
    inputs.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: 0,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    });
    inputs.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    });
}

fn send_key_combo(mod_vk: u16, key_vk: u16) -> Result<(), String> {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: mod_vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key_vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key_vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: mod_vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err("Windows blocked simulated keystrokes.".to_string());
    }
    Ok(())
}

fn open_clipboard_retry() -> Result<(), String> {
    for _ in 0..8 {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    Err("Clipboard is currently in use by another app.".to_string())
}

pub fn read_clipboard_text() -> Result<Option<String>, String> {
    open_clipboard_retry()?;
    let res = unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            Ok(None)
        } else {
            let ptr = GlobalLock(handle as HGLOBAL) as *const u16;
            if ptr.is_null() {
                Ok(None)
            } else {
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                GlobalUnlock(handle as HGLOBAL);
                Ok(Some(text))
            }
        }
    };
    unsafe {
        CloseClipboard();
    }
    res
}

pub fn write_clipboard_text(text: &str) -> Result<(), String> {
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    open_clipboard_retry()?;
    let res = unsafe {
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err("Failed to clear Windows clipboard.".to_string());
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            CloseClipboard();
            return Err("Failed to allocate clipboard memory.".to_string());
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("Failed to lock clipboard memory.".to_string());
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
        GlobalUnlock(hmem);

        if SetClipboardData(CF_UNICODETEXT, hmem as HANDLE).is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("Failed to write text to Windows clipboard.".to_string());
        }
        Ok(())
    };
    unsafe {
        CloseClipboard();
    }
    res
}

pub fn capture_selected_text(target_hwnd: HWND) -> Result<Option<String>, String> {
    if target_hwnd.is_null() || unsafe { IsWindow(target_hwnd) == 0 } {
        return Ok(None);
    }
    check_target_elevation(target_hwnd)?;
    restore_focus_if_needed(target_hwnd);
    wait_modifiers_released(250);
    release_stuck_modifiers();

    let prev_clip = read_clipboard_text().ok().flatten();
    let _ = write_clipboard_text("");

    if send_key_combo(VK_CONTROL, VK_C).is_err() {
        if let Some(prev) = prev_clip {
            let _ = write_clipboard_text(&prev);
        }
        return Ok(None);
    }

    let mut captured: Option<String> = None;
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(20));
        if let Ok(Some(cur)) = read_clipboard_text() {
            if !cur.is_empty() {
                captured = Some(cur);
                break;
            }
        }
    }

    if let Some(prev) = prev_clip {
        let _ = write_clipboard_text(&prev);
    }

    Ok(captured)
}

pub fn insert_text_to_target(
    target_hwnd: HWND,
    text: &str,
    force_clipboard_fallback: bool,
) -> Result<InsertOutcome, String> {
    if text.is_empty() {
        return Err("Nothing to insert yet.".to_string());
    }
    if target_hwnd.is_null() || unsafe { IsWindow(target_hwnd) == 0 } {
        return Err(
            "No target window found. Click inside an app like Notepad first, then dictate."
                .to_string(),
        );
    }

    check_target_elevation(target_hwnd)?;
    let title = window_title(target_hwnd);
    restore_focus_if_needed(target_hwnd);
    wait_modifiers_released(200);
    release_stuck_modifiers();

    if !force_clipboard_fallback {
        let inputs = build_unicode_inputs(text);
        let mut all_ok = true;
        for chunk in inputs.chunks(64) {
            let sent = unsafe {
                SendInput(
                    chunk.len() as u32,
                    chunk.as_ptr(),
                    std::mem::size_of::<INPUT>() as i32,
                )
            };
            if sent as usize != chunk.len() {
                all_ok = false;
                break;
            }
            if inputs.len() > 64 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        if all_ok {
            return Ok(InsertOutcome {
                method: "unicode",
                target_title: title,
            });
        }
    }

    // Fallback: clipboard + Ctrl+V (restoring previous clipboard afterwards)
    let prev_clip = read_clipboard_text().ok().flatten();
    write_clipboard_text(text)?;
    let paste_res = send_key_combo(VK_CONTROL, VK_V);
    std::thread::sleep(Duration::from_millis(140));
    if let Some(prev) = prev_clip {
        let _ = write_clipboard_text(&prev);
    }
    paste_res?;

    Ok(InsertOutcome {
        method: "clipboard-ctrl-v",
        target_title: title,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_inputs_encode_devanagari_and_newlines() {
        let inputs = build_unicode_inputs("कैसे\nहो");
        // "कैसे" = 4 UTF-16 units (8 inputs), '\n' = VK_RETURN (2 inputs), "हो" = 2 UTF-16 units (4 inputs)
        assert_eq!(inputs.len(), 14);
        unsafe {
            assert_eq!(inputs[0].Anonymous.ki.wScan, 'क' as u16);
            assert_eq!(inputs[0].Anonymous.ki.dwFlags, KEYEVENTF_UNICODE);
            assert_eq!(
                inputs[1].Anonymous.ki.dwFlags,
                KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
            );
            assert_eq!(inputs[8].Anonymous.ki.wVk, VK_RETURN);
            assert_eq!(inputs[9].Anonymous.ki.wVk, VK_RETURN);
            assert_eq!(inputs[9].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
        }
    }

    #[test]
    fn edit_and_shell_class_heuristics_classify_cleanly() {
        assert!(is_known_shell_or_desktop_class("progman"));
        assert!(is_known_shell_or_desktop_class("shell_traywnd"));
        assert!(!is_known_shell_or_desktop_class("notepad"));
        assert!(is_known_edit_class("edit"));
        assert!(is_known_edit_class("richeditd2dpt"));
        assert!(is_known_edit_class("scintilla"));
        assert!(!is_known_edit_class("chrome_renderwidgethosthwnd"));
    }
}
