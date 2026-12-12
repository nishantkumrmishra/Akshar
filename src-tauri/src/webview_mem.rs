#[cfg(windows)]
pub fn set_webview_background_mode(window: &tauri::WebviewWindow, background: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use webview2_com::TrySuspendCompletedHandler;
    use windows::core::Interface;

    let _ = window.with_webview(move |webview| unsafe {
        let controller = webview.controller();
        let Ok(core) = controller.CoreWebView2() else {
            return;
        };

        if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
            let level = if background {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            let _ = wv19.SetMemoryUsageTargetLevel(level);
        }

        if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
            if background {
                let _ = controller.SetIsVisible(false);
                let handler = TrySuspendCompletedHandler::create(Box::new(|_res, _ok| Ok(())));
                let _ = wv3.TrySuspend(&handler);
            } else {
                let _ = wv3.Resume();
                let _ = controller.SetIsVisible(true);
            }
        }
    });
}

#[cfg(not(windows))]
pub fn set_webview_background_mode(_window: &tauri::WebviewWindow, _background: bool) {}
