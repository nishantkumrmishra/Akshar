# Akshar Process & Architecture Guide (`v0.1.0 — First public beta`)

This document describes the internal execution pipelines, state management, Win32 integration, and data lifecycle inside **Akshar**.

---

## 1. End-to-End Conversion & Voice Pipeline

Every text conversion (`convert_text`) and hotkey/dictation workflow (`hotkey.rs` / `voice/mod.rs`) flows through the unified offline router in `src-tauri/src/provider/mod.rs`, `src-tauri/src/provider/offline_indic.rs`, and `src-tauri/src/voice/mod.rs`.

```text
[ User Input or Microphone Audio + ConversionTask ]
                       |
                       v
    +-----------------------------------------------------------+
    | Tasks 1 & 2 (Transliterate)                               |
    |   Indic-Transliterate (ONNX) + Word Rules                 |
    |                                                           |
    | Tasks 3 & 4 (English <-> Hindi Translation)               |
    |   IndicTrans2 EN<->HI (int8 ONNX) or OPUS-MT EN<->HI      |
    |                                                           |
    | Task 5 (Hinglish -> English)                              |
    |   Step 1: Indic-Transliterate + Word Rules                |
    |   Step 2: IndicTrans2 / OPUS-MT HI->EN                    |
    |                                                           |
    | English (Live) / English (No Punct) Voice Dictation       |
    |   StreamingVad -> Moonshine Base EN INT8 -> SendInput     |
    |                                                           |
    | Hindi / Hinglish / Multilingual Voice Dictation           |
    |   CPAL Capture -> Whisper Tiny/Base/Small INT8 -> Convert |
    +-----------------------------------------------------------+
```

### Key Routing Rules

1. **Empty Input Short-Circuit**: Whitespace-only text immediately returns an empty response with `providerUsed: "none"`.
2. **UTF-8 Safe Chunking**: Texts longer than `1000` characters are split at newline or whitespace boundaries via `chunk_text`, preserving leading/trailing whitespace around each chunk.
3. **Offline-Only Execution**:
   - Tasks `1` (`hinglish-to-hindi`) and `2` (`hindi-to-hinglish`) use `Indic-Transliterate`.
   - Tasks `3` (`english-to-hindi`) and `4` (`hindi-to-english`) use `IndicTrans2` (`Quality`) or `OPUS-MT` (`Fast`), selected automatically from hardware specs or user choice.
   - Task `5` (`hinglish-to-english`) chains Task `1` (`Indic-Transliterate` + personal corrections) into Task `4` (`HI->EN`).
   - `english-dictate` and `english-dictate-raw` route directly to `Moonshine Base EN INT8` when installed (with Whisper fallback) and lock speech recognition to `"en"`.
   - When a required local model is missing or incomplete, the backend returns `ProviderErrorKind::ModelMissing` naming the model(s) and offering a `"Download now"` action in the UI.
4. **Personal Word Corrections**:
   - Applied via `apply_word_corrections` and `run_transliterate_with_corrections`.
   - Word segmentation treats both alphanumeric characters and Devanagari Unicode (`U+0900..=U+097F`, including vowel matras/signs) as word characters so multi-codepoint Hindi words are never split mid-word.
   - Cross-script overrides (e.g., `he -> है`) intercept matching input tokens before calling transliteration so surrounding words remain accurately converted while forced replacements stay exact.

---

## 2. Offline Transliteration (`Indic-Transliterate`)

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

- Loaded ONNX sessions are cached inside `OfflineEngineCache` (`OnceLock`/`Mutex`) and automatically invalidated if the user deletes the model in Offline Models.

---

## 3. Offline Translation (`IndicTrans2` & `OPUS-MT`)

Implemented in `src-tauri/src/provider/indictrans2.rs`, `src-tauri/src/provider/indictrans2_text.rs`, and `src-tauri/src/provider/opus_mt.rs`:

- **Pre-processing**: Splits input into sentences (`।`, `.`, `?`, `!`, newlines), normalizes Devanagari characters, greetings (`Hello` → `नमस्ते` in EN→HI), and punctuation, prepends direction tags (`"hin_Deva eng_Latn "` / `"eng_Latn hin_Deva "`), and clamps BPE token IDs cleanly.
- **Greedy KV-Cache Decoding**: Runs encoder + decoder KV-cache passes with repetition guarding and bounded output length.
- **Post-processing**: Applies English detokenization and reassembles original paragraph/line structure.
- **Memory Lifecycle**: Lazily loaded on first translation request and automatically unloaded by a background idle watchdog after ~5 minutes of inactivity.

---

## 4. Offline Voice Dictation (`Moonshine Base EN` & `Whisper INT8`)

Implemented in `src-tauri/src/voice/`:

- **Audio Capture (`capture.rs`)**: Uses `cpal` to capture live microphone audio in memory, downmixes to mono, applies user-configured mic sensitivity gain with soft limiting, and emits live input levels to drive the Mini Bar 3-bar equalizer.
- **DSP & Streaming VAD (`dsp.rs`)**: Resamples to 16 kHz PCM, computes 80-bin Whisper log-mel spectrograms, and provides `StreamingVad` (20 ms frames, ~280 ms pre-roll, ~480 ms pause flush, 4.0–5.5 s dip-based splitting) for hands-free continuous dictation.
- **Moonshine Base EN INT8 (`moonshine.rs`)**: Encoder + merged KV-cache decoder for fast low-latency English speech recognition (`~245 ms` on 1.5 s phrases on CPU).
- **Whisper INT8 (`whisper.rs`)**: Multilingual speech recognition (`whisper-tiny`, `whisper-base`, `whisper-small`) for Hindi, English, and Hinglish dictation.
- **Punctuation Formatting (`voice/mod.rs`)**: `format_dictation_punctuation` preserves natural punctuation when **Auto-Punctuation** is enabled (`English (Live)`) or strips sentence punctuation cleanly while preserving contractions, decimals, acronyms, and `"I"`/`"I'm"` (`English (No Punct)` or Auto-Punctuation off).

---

## 5. Model Download & Verification Lifecycle

Implemented in `src-tauri/src/models.rs` and `src-tauri/models.json`:

```text
Download Clicked
   |
   v
Verify URL uses HTTPS and matches an entry in models.json
   |
   v
Register active AtomicBool cancel flag in DownloadManager
   |
   v
For each file in models.json entry (pinned to 40-char commit SHA):
   |-- Stream bytes via reqwest (https_only + HTTPS-only redirect policy) -> <dest>.part
   |-- Resume partial downloads automatically via HTTP Range when safe
   |-- Update rolling SHA-256 hasher + emit "model-download-progress"
   |-- Abort & delete model dir immediately if cancel flag is set
   |-- Verify exact byte size + SHA-256 hex digest
   `-- Atomic rename: <dest>.part -> <dest>
   |
   v
Installed check on launch: all manifest files exist with exact size & zero .part files
```

- `tauri.conf.json` enforces a strict Content-Security-Policy (`connect-src ipc: http://ipc.localhost`) so the webview itself cannot perform outbound network requests.

---

## 6. Mini Bar, Global Hotkeys & Insertion (Windows)

Implemented in `src-tauri/src/hotkey.rs` and `src-tauri/src/win32.rs`:

```text
1. Startup & Focus Safety
   - Floating Mini Bar created hidden (visible: false) in tauri.conf.json
   - Applies WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
   - Subclasses main bar + WRY_WEBVIEW + Chrome_WidgetWin_0 (WM_MOUSEACTIVATE -> MA_NOACTIVATE)
   - Shown with SW_SHOWNOACTIVATE so foreground focus stays in user's active app

2. Global Hotkeys
   - Mini Bar / Convert hotkey (default: Ctrl+Alt+H): shows Mini Bar or converts selected text
   - Voice Dictation hotkey (default: Ctrl+Alt+Space, Hold or Toggle): starts/stops recording
   - In continuous English mode, completed StreamingVad phrases are transcribed and typed live

3. Direct Text Insertion
   - Validates target HWND is still alive and checks elevation (OpenProcess / IsTokenElevated)
   - Primary path: SendInput with KEYEVENTF_UNICODE (handles Latin + Devanagari directly)
   - Fallback path: Clipboard write + simulated Ctrl+V
   - Admin target detection: Returns a clear instruction instead of silently failing
```

---

## 7. Startup Data Migration

Implemented in `src-tauri/src/migration.rs` and executed at the start of `.setup()` in `src-tauri/src/lib.rs`:

```text
App Launch -> run_startup_migration()
   |
   `-- Filesystem (%APPDATA%\<legacy-id> -> %APPDATA%\com.akshar.desktop)
          |-- Copy settings.json only if destination does not exist
          |-- Recursively copy missing/changed files under models/ (skip *.part)
          `-- Leave legacy folder untouched
```

This migration is safe to run repeatedly and produces no output or errors when there is nothing to migrate.
