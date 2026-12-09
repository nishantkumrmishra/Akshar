# Changelog

## v0.1.0 — First public beta

Initial public beta release of **Akshar** — a 100% offline Windows desktop utility for English, Hinglish, and Hindi transliteration, translation, and voice dictation powered by ONNX Runtime and Tauri 2.

### Added & Achieved
- **100% Offline Architecture**: Removed legacy cloud/API-key code paths; all text processing, translation, and voice recognition run locally on-device with a strict CSP isolating the webview.
- **Complete 5-Way Text & Translation Modes**:
  - Hinglish ↔ Hindi transliteration (`Indic-Transliterate`, `12.8 MB`) with personal word corrections.
  - English → Hindi & Hindi → English offline translation with **IndicTrans2 EN↔HI (int8)** (`Quality`) and **OPUS-MT EN↔HI** (`Fast · Low-End PC`).
  - Hinglish → English chained pipeline (`Indic-Transliterate` + `HI→EN`).
  - Greeting & text normalization (`Hello` → `नमस्ते`), detokenization, and repetition guarding.
- **Real-Time Hands-Free English Dictation (Windows 11 Voice Typing Style)**:
  - Integrated **Moonshine Base EN INT8** (`66.7 MB`, `~245 ms` per 1.5 s phrase on CPU).
  - Added 20 ms-frame [`StreamingVad`](src-tauri/src/voice/dsp.rs) pause detection and dip-based phrase splitting for continuous live typing into any active Windows app or browser without pressing Stop after every sentence.
  - Added **`English (Live)`** and **`English (No Punct)`** options to the Mini Bar dropdown, plus **Auto-Punctuation** and **Continuous Hands-Free Dictation** toggles in **Settings → Voice & Mic**.
- **Multilingual Offline Voice Dictation**:
  - Live `cpal` microphone capture, device selector, sensitivity gain control, and 16 kHz DSP.
  - **Whisper Tiny / Base / Small INT8** engines supporting Hindi, English, and Hinglish dictation.
- **Redesigned Mini Bar & Global Hotkeys**:
  - Compact non-focus-stealing overlay (`WS_EX_NOACTIVATE`) with dynamic 3-bar microphone visualizer, output selector, direct `SendInput` Unicode typing, and customizable shortcuts (`Ctrl+Alt+H` Mini Bar & Convert, `Ctrl+Alt+Space` Voice Dictation).
- **Modern Fluent UI & Onboarding**:
  - Dedicated **Converter**, **Voice Dictation**, **History**, **Offline Models**, **Settings**, and 3-step **Setup Wizard** views.
  - Hardware RAM/CPU spec detection recommending Fast vs. Quality models automatically.
  - **Manrope** typography applied consistently across the entire UI, plus refreshed Akshar application icons.
- **Verified Model Manager**:
  - HTTPS-only resumable downloads (`HTTP Range`), live progress reporting, cancel/delete support, and SHA-256 verification against pinned Hugging Face commits.
