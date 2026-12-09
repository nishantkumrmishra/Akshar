# Akshar Process & Architecture Guide

This document describes the internal execution pipelines, state management, Win32 integration, and data lifecycle inside **Akshar**.

---

## 1. End-to-End Conversion Pipeline

Every conversion triggered from the main window (`convert_text`) or the floating bar (`run_capture_and_convert`) flows through the unified router in `src-tauri/src/provider/mod.rs`.

```text
[ User Input + ConversionTask + TranslationTone ]
                       |
                       v
        +-----------------------------+
        |  Engine Mode == Offline ?   |
        +--------------+--------------+
           | Yes                      | No (Online)
           v                          v
+--------------------+     +-------------------------------+
| Task 1 or 2?       |     | Task 1 or 2:                  |
| - Yes -> ONNX      |     |   Sarvam /transliterate       |
| - No  -> Clear Msg |     |   + Personal Corrections      |
|   (Tasks 3..5 need |     |   -- on error & fallback &    |
|    Online mode)    |     |      supports_offline() -->     |
+--------------------+     |      Offline ONNX + Corr.     |
                           |                               |
                           | Task 3 or 4:                  |
                           |   Sarvam /translate           |
                           |   (model: mayura:v1,          |
                           |    mode: formal |             |
                           |          modern-colloquial)   |
                           |                               |
                           | Task 5 (Chained):             |
                           |   Step 1: /transliterate      |
                           |           + Personal Corr.    |
                           |   Step 2: /translate          |
                           |           (hi-IN -> en-IN)    |
                           +-------------------------------+
```

### Key Routing Rules

1. **Empty Input Short-Circuit**: Whitespace-only text immediately returns an empty response with `providerUsed: "none"`.
2. **UTF-8 Safe Chunking**: Texts longer than `1000` characters are split at newline or whitespace boundaries via `chunk_text`, preserving leading/trailing whitespace around each chunk.
3. **Strict Offline Gating**:
   - Tasks `1` (`hinglish-to-hindi`) and `2` (`hindi-to-hinglish`) are supported offline by `Indic-Transliterate`.
   - Tasks `3` (`english-to-hindi`), `4` (`hindi-to-english`), and `5` (`hinglish-to-english`) never fall back to transliteration when offline; they return `"Translation needs Online mode, or the offline English<->Hindi model (coming soon)"`.
4. **Personal Word Corrections**:
   - Applied via `apply_word_corrections` and `run_transliterate_with_corrections`.
   - Word segmentation treats both alphanumeric characters and Devanagari Unicode (`U+0900..=U+097F`, including vowel matras/signs) as word characters so multi-codepoint Hindi words are never split mid-word.
   - Cross-script overrides (e.g., `he -> है`) intercept matching input tokens before calling transliteration so surrounding words remain accurately converted while forced replacements stay exact.

---

## 2. Online Engine (Sarvam AI)

Implemented in `src-tauri/src/provider/sarvam.rs`:

```text
API Key Lookup (secrets.rs -> Windows Credential Manager)
   |
   +--> POST https://api.sarvam.ai/transliterate
   |      Headers: api-subscription-key
   |      Body   : { input, source_language_code, target_language_code }
   |
   +--> POST https://api.sarvam.ai/translate
          Headers: api-subscription-key
          Body   : {
                     input,
                     source_language_code,
                     target_language_code,
                     model: "mayura:v1",
                     mode: "formal" | "modern-colloquial"
                   }
```

- HTTP status `401`/`403` maps to `InvalidApiKey`, `429` maps to `RateLimited`, and connect/timeout errors map to `Offline` (triggering offline fallback only when enabled and supported for the selected task).

---

## 3. Offline Engine (ONNX Runtime / Indic-Transliterate)

Implemented in `src-tauri/src/provider/offline_indic.rs` using `ort = "=2.0.0-rc.15"`:

```text
Input Text
   |
   v
split_text_runs() ---> [non-word punctuation/whitespace] + [word tokens]
                                                               |
                                                               v
                                             Prepend direction tag ("<hi>" / "<en>")
                                                               |
                                                               v
                                             ByteTokenizer -> input_ids (i64)
                                                               |
                                                               v
                                             encoder.onnx -> encoder_hidden_states
                                                               |
                                                               v
                                             decoder.onnx (Beam Search, length penalty)
                                                               |
                                                               v
Reassemble original whitespace/punctuation <---- Decode generated token IDs
```

- Loaded ONNX sessions are cached inside `OfflineEngineCache` (`OnceLock`/`Mutex`) and automatically invalidated if the user deletes the model in Settings.
- If the model directory is missing or incomplete, the engine returns `"Download a model in Settings -> Offline Models."`.

---

## 4. Model Download & Verification Lifecycle

Implemented in `src-tauri/src/models.rs` and `src-tauri/models.json`:

```text
Download Clicked
   |
   v
Register active AtomicBool cancel flag in DownloadManager
   |
   v
For each file in models.json entry (pinned to 40-char commit SHA):
   |-- Stream bytes via reqwest -> <dest>.part
   |-- Update rolling SHA-256 hasher + emit "model-download-progress"
   |-- Abort & delete model dir immediately if cancel flag is set
   |-- Verify exact byte size + SHA-256 hex digest
   `-- Atomic rename: <dest>.part -> <dest>
   |
   v
Installed check on launch: all manifest files exist with exact size & zero .part files
```

---

## 5. Floating Bar, Hotkey & Text Insertion (Windows)

Implemented in `src-tauri/src/hotkey.rs` and `src-tauri/src/win32.rs`:

```text
1. Startup & Focus Safety
   - Window created hidden (visible: false) in tauri.conf.json
   - Applies WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
   - Subclasses main bar + WRY_WEBVIEW + Chrome_WidgetWin_0 (WM_MOUSEACTIVATE -> MA_NOACTIVATE)
   - Shown with SW_SHOWNOACTIVATE so foreground focus stays in user's active app

2. Hotkey Trigger (default: Ctrl+Alt+Space)
   - ForegroundTracker records external target HWND (ignoring own PID / owned popups)
   - Copies selected text cleanly (Ctrl+C via SendInput, restoring clipboard sequence)
   - Runs route_convert() -> expands review card -> emits "floating-state"

3. Insert Action
   - Validates target HWND is still alive and checks elevation (OpenProcess / IsTokenElevated)
   - Primary path: SendInput with KEYEVENTF_UNICODE (handles Latin + Devanagari directly)
   - Fallback path: Clipboard write + simulated Ctrl+V
   - Admin target detection: Returns a clear instruction instead of silently failing
```

---

## 6. Startup Data & Credential Migration

Implemented in `src-tauri/src/migration.rs` and executed at the start of `.setup()` in `src-tauri/src/lib.rs`:

```text
App Launch -> run_startup_migration()
   |
   |-- Filesystem (%APPDATA%\<legacy-id> -> %APPDATA%\com.akshar.desktop)
   |      |-- Copy settings.json only if destination does not exist
   |      |-- Recursively copy missing/changed files under models/ (skip *.part)
   |      `-- Leave legacy folder untouched
   |
   `-- Windows Credential Manager (<legacy-service> -> com.akshar.desktop)
          |-- Read legacy entry ("provider:sarvam") silently
          |-- If present and target has no newer key: write target entry
          |-- Read back target entry to verify exact match
          `-- Delete legacy entry only after confirmation succeeds
```

This migration is safe to run repeatedly and produces no output or errors when there is nothing to migrate.
