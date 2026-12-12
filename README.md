```text
    _    _        _                
   / \  | | _____| |__   __ _ _ __ 
  / _ \ | |/ / __| '_ \ / _` | '__|
 / ___ \|   <\__ \ | | | (_| | |   
/_/   \_\_|\_\___/_| |_|\__,_|_|   

English / Hinglish <-> Hindi Offline Desktop Utility — v0.1.0 (First public beta)
```

**Akshar** is a lightweight Windows desktop application built with Tauri 2 (Rust) and React + TypeScript for fast, completely offline English, Hinglish, and Hindi transliteration, translation, and voice dictation on-device via ONNX Runtime. The internet is used only when you choose to download local models in the Model Manager or Setup Wizard.

> Website: [nishantkumrmishra.github.io/Akshar](https://nishantkumrmishra.github.io/Akshar/) · Architecture: [docs/process.md](docs/process.md) · Changes: [CHANGELOG.md](CHANGELOG.md) · Licenses: [LICENSES.md](LICENSES.md) · Privacy Policy: [PRIVACY.md](PRIVACY.md)

---

## Download (v0.1.0 — First public beta)

[![Download Akshar for Windows (x64)](https://img.shields.io/badge/Download_for_Windows-v0.1.0_Beta-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/nishantkumrmishra/Akshar/releases/latest/download/Akshar_0.1.0_x64-setup.exe)
&nbsp;
[![Website & Screenshots](https://img.shields.io/badge/Website-GitHub_Pages-0f172a?style=for-the-badge&logo=githubpages&logoColor=white)](https://nishantkumrmishra.github.io/Akshar/)
&nbsp;
[![Microsoft Store Listing](https://img.shields.io/badge/Microsoft_Store-9P1WZ3KDFBP4-175DDC?style=for-the-badge&logo=microsoft&logoColor=white)](https://apps.microsoft.com/detail/9P1WZ3KDFBP4)
&nbsp;
[![Privacy Policy](https://img.shields.io/badge/Privacy_Policy-Offline_First-16a34a?style=for-the-badge)](https://nishantkumrmishra.github.io/Akshar/privacy.html)

> **Windows 10 / 11 (x64)** · Requires Microsoft Edge WebView2 Runtime.  
> Beta installers from GitHub are not yet code-signed — if Windows SmartScreen appears on first launch, click **More info → Run anyway**.

![Akshar Converter — Dark Mode](docs/assets/akshar-converter-dark.png)

---

## Screenshots & Highlights

| Converter (Light Mode) | Voice Dictation (Dark Mode) |
| :---: | :---: |
| ![Akshar Converter Light Mode](docs/assets/akshar-converter-light.png) | ![Akshar Voice Dictation Dark Mode](docs/assets/akshar-voice-dark.png) |

| Floating Mini Bar Overlay | Offline ONNX Model Manager |
| :---: | :---: |
| ![Akshar Floating Mini Bar](docs/assets/akshar-minibar-dark.png) | ![Akshar Offline ONNX Models Light](docs/assets/akshar-models-light.png) |

| Conversion History | Settings & Preferences |
| :---: | :---: |
| ![Akshar Conversion History](docs/assets/akshar-history-light.png) | ![Akshar Settings Dark Mode](docs/assets/akshar-settings-dark.png) |

<details>
<summary>Additional Light & Dark Theme Views</summary>

| Voice Dictation (Light Mode) | Offline ONNX Models (Dark Mode) |
| :---: | :---: |
| ![Akshar Voice Dictation Light Mode](docs/assets/akshar-voice-light.png) | ![Akshar Offline ONNX Models Dark Mode](docs/assets/akshar-models-dark.png) |

</details>

---

## Latest Progress (Post–v0.1.0 & Microsoft Store Readiness)

- **Windows System Tray & Background Memory Optimization**: Closing the main window (`X`) hides Akshar to the System Tray (*Show hidden icons*) instead of terminating background hotkeys, applies WebView2 `LOW` memory usage + `TrySuspend` while hidden, and trims ONNX idle model retention to `120 s` ([webview_mem.rs](src-tauri/src/webview_mem.rs), [lib.rs](src-tauri/src/lib.rs)).
- **English Dictation Routing Fix**: Fixed Converter `Voice to Text` when `English → English` (`Dictate`) is active so Moonshine Base EN INT8 transcribes English directly without falling back to Hindi mode, and preserved `English → English` in the target language menu ([types.ts](src/types.ts), [App.tsx](src/App.tsx)).
- **GitHub Pages Site & Microsoft Store Packaging**: Published a clean product & screenshot showcase site ([docs/index.html](docs/index.html)) linked to [docs/privacy.html](docs/privacy.html), Partner Center [AppxManifest.xml](src-tauri/msix/AppxManifest.xml) + 36 scale/target-size MSIX icons, Store listing captions & promo art ([docs/store/STORE_LISTING.md](docs/store/STORE_LISTING.md)), and automated `.msix` packing via [`scripts/build-msix.ps1`](scripts/build-msix.ps1).

---

## v0.1.0 — First public beta Highlights

- **100% Offline ONNX Execution**: Removed all cloud/API-key dependencies; text conversion, translation, and voice dictation run locally in memory.
- **Complete 5-Way Text & Translation Pipeline**: Added offline English → Hindi (`IndicTrans2 EN→HI` & `OPUS-MT EN→HI`), Hindi → English (`IndicTrans2 HI→EN` & `OPUS-MT HI→EN`), Hinglish ↔ Hindi (`Indic-Transliterate`), and chained Hinglish → English conversion.
- **Real-Time Hands-Free English Dictation**: Powered by **Moonshine Base EN INT8** (`66.7 MB`, `~245 ms` per 1.5 s phrase on CPU) with 20 ms stateful pause-based [`StreamingVad`](src-tauri/src/voice/dsp.rs) — speak naturally and watch English text type live into any active Windows app without pressing Stop after every sentence.
- **Multi-Language Offline Voice Dictation**: Supports Hindi, English, and Hinglish speech recognition via **Whisper Tiny / Base / Small INT8** (`43.3 MB` – `251.6 MB`) with live microphone device selection and sensitivity control.
- **Auto-Punctuation & Depunctuation Controls**: Switch between **`English (Live)`** and **`English (No Punct)`** directly in the Mini Bar dropdown, or toggle **Auto-Punctuation** and **Continuous Hands-Free Dictation** in **Settings → Voice & Mic**.
- **Redesigned Non-Focus-Stealing Mini Bar**: Compact Windows 11–style floating overlay (`WS_EX_NOACTIVATE`) with dynamic 3-bar audio visualizer, mode switcher, configurable global hotkeys, and direct `SendInput` Unicode insertion.
- **Hardware-Aware Setup Wizard & Model Manager**: Automatically recommends Fast (`OPUS-MT` / `Whisper Tiny`) or Quality (`IndicTrans2` / `Whisper Base/Small`) bundles based on detected PC RAM and CPU specs, with SHA-256 verified resumable downloads.
- **Modern Fluent Desktop UI**: Manrope typography across all views, Converter, Voice Dictation, History, Offline Models, Settings, Light/Dark/System themes, and refreshed Akshar application icons.

---

## Core Capabilities

```text
+-----------------------------------------------------------------------+
|                            AKSHAR DESKTOP                             |
+-----------------------------------+-----------------------------------+
|  Main Workspace                   |  Floating Mini Bar                |
|  - Converter (Tasks 1..5)         |  - WS_EX_NOACTIVATE (no focus)    |
|  - Voice Dictation View           |  - 3-Bar Live Mic Equalizer       |
|  - History & Offline Models       |  - Output & Punctuation Selector  |
|  - First-Time Setup Wizard        |  - Direct SendInput Auto-Insert   |
+-----------------------------------+-----------------------------------+
                                    |
                                    v
        +-----------------------------------------------------------+
        |               Offline Engine (ONNX Runtime)               |
        |  - Indic-Transliterate (Hinglish <-> Hindi, 12.8 MB)      |
        |  - OPUS-MT EN<->HI (Fast/Low-End) & IndicTrans2 (Quality) |
        |  - Moonshine Base EN INT8 (Live Hands-Free English ASR)   |
        |  - Whisper Tiny / Base / Small INT8 (Hindi/EN/Hinglish)   |
        +-----------------------------------------------------------+
                                    |
                                    v
        [ Personal Word Corrections ] + [ Model Manager ] + [ VAD ]
```

### Supported Tasks & Voice Modes

| Task / Mode | Mode / Pipeline | Offline Model(s) | Mini Bar |
|---|---|---|---|
| Hinglish → Hindi | Transliterate (`mera naam` → `मेरा नाम`) | `Indic-Transliterate (12.8 MB)` | Yes |
| Hindi → Hinglish | Transliterate (`मेरा नाम` → `mera naam`) | `Indic-Transliterate (12.8 MB)` | Yes |
| English → Hindi | Translate (`my name` → `मेरा नाम`) | `IndicTrans2 EN→HI` or `OPUS-MT EN→HI` | Yes |
| Hindi → English | Translate (`मेरा नाम` → `my name`) | `IndicTrans2 HI→EN` or `OPUS-MT HI→EN` | Yes |
| Hinglish → English | Chain: Transliterate → Translate | `Indic-Transliterate` + `HI→EN` | Yes |
| English (Live) | Continuous Hands-Free English Dictation | `Moonshine Base EN INT8 (66.7 MB)` | Yes |
| English (No Punct) | Live English Dictation (Plain Lowercase) | `Moonshine Base EN INT8 (66.7 MB)` | Yes |

- **Personal Corrections**: Local word-to-word rules (`from → to`, e.g. `he → है`) configured in **Settings → Personal Corrections** and applied around transliteration.
- **Lazy Loading & Idle Unload**: ONNX sessions load on demand (`Loading model...`) and automatically unload after ~2 idle minutes to free RAM; hidden windows suspend WebView2 background memory (`TrySuspend` + `LOW` target level).

### Mini Bar & Global Hotkeys

- **Non-Focus-Stealing Overlay**: Transparent, always-on-top bar using Win32 `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`, `SW_SHOWNOACTIVATE`, and `WM_MOUSEACTIVATE` subclassing so clicking controls never steals cursor focus from browsers, Notepad, or other editors.
- **Global Hotkeys (Customizable in Settings)**:
  - **Mini Bar & Convert** (`Ctrl+Alt+H` default): Toggle the Mini Bar inside any text area or convert highlighted text.
  - **Voice Dictation** (`Ctrl+Alt+Space` default): Start/stop dictation in `Hold` or `Toggle` mode (`Ctrl+Shift+V` is reserved/blocked).
- **Direct Text Insertion**: Types converted or live-dictated text (including Devanagari Unicode characters) straight into the focused window via `SendInput` (`KEYEVENTF_UNICODE`), with automatic clipboard + `Ctrl+V` fallback and clear elevation warnings for Administrator windows.

### Security, Models & Settings

- **Offline-First Network Isolation**: Strict Content-Security-Policy in `tauri.conf.json` blocks outbound webview requests (`connect-src ipc: http://ipc.localhost`). Model downloads enforce HTTPS-only URLs from `models.json` and HTTPS-only redirects.
- **Verified Model Manager**: Streams pinned Hugging Face commits into `%APPDATA%\com.akshar.desktop\models\<model-id>\` using `.part` staging files, HTTP `Range` resume support, live progress events, cancel/delete actions, and exact SHA-256 verification.
- **Theming & Window Geometry**: Dark, Light, and System themes, Windows 11 rounded or Windows 10 sharp corners, Manrope font everywhere, and Always-on-Top persistence in `settings.json`.

---

## Project Structure

```text
.
|-- index.html                          # Window HTML entry (<title>Akshar</title>)
|-- package.json                        # Frontend scripts & dependencies (akshar)
|-- CHANGELOG.md                        # Release highlights & version history
|-- LICENSES.md                         # Offline model card licenses & pinned commits
|-- PRIVACY.md                          # Offline-first privacy policy (Store & GitHub)
|-- scripts/
|   `-- build-msix.ps1                  # Automated release build + MakeAppx MSIX packager
|-- docs/
|   |-- .nojekyll                       # Static GitHub Pages marker
|   |-- index.html                      # GitHub Pages landing page & screenshot gallery
|   |-- privacy.html                    # Standalone HTML privacy policy (linked from site)
|   |-- process.md                      # Detailed architecture & execution pipelines
|   |-- assets/                         # Light & Dark desktop screenshots & app icon
|   `-- store/
|       |-- STORE_LISTING.md            # Partner Center captions & listing metadata
|       |-- logos/                      # 300x300, 1080x1080, 720x1080 & 1920x1080 logos
|       `-- screenshots/                # Clean uncaptioned desktop Microsoft Store photos
|-- src/                                # React + TypeScript UI
|   |-- App.tsx                         # Main workspace, routing & settings state
|   |-- App.css                         # Fluent Dark/Light theme tokens & layout
|   |-- floating.css                    # Mini Bar overlay styles & equalizer bars
|   |-- setup.css                       # First-time setup wizard styles
|   |-- types.ts                        # Shared task, model, voice & IPC types
|   `-- components/
|       |-- CustomSelect.tsx            # Theme-aware dropdown selector
|       |-- TitleBar.tsx                # Frameless titlebar, search & window controls
|       |-- FloatingBar.tsx             # Compact Mini Bar with live English dictation
|       |-- VoiceDictationView.tsx      # Dedicated voice dictation workspace
|       |-- HistoryView.tsx             # Local conversion & dictation history
|       |-- OfflineModelsView.tsx       # Offline model manager & hardware tiers
|       |-- MicrophoneControls.tsx      # Microphone device & gain/test controls
|       |-- SetupWizard.tsx             # 3-step first-time setup flow
|       |-- SettingsView.tsx            # General, Voice & Mic, Engine, Shortcuts, Corrections
|       `-- WinIcons.tsx                # Custom monochrome SVG icon set
`-- src-tauri/                          # Rust backend (Tauri 2)
    |-- Cargo.toml                      # Crate metadata (akshar / akshar_lib)
    |-- tauri.conf.json                 # Window configs, CSP & NSIS bundle (com.akshar.desktop)
    |-- models.json                     # Pinned Hugging Face model manifest + SHA-256
    `-- src/
        |-- main.rs                     # Binary entry point -> akshar_lib::run()
        |-- lib.rs                      # Tauri builder, setup & IPC command handlers
        |-- settings.rs                 # Task, hotkey, voice & corrections persistence
        |-- specs.rs                    # Windows CPU/RAM spec detection & tier recommendation
        |-- migration.rs                # Safe startup migration from legacy app data
        |-- models.rs                   # HTTPS-only resumable downloader & SHA-256 verifier
        |-- hotkey.rs                   # Global hotkeys, Mini Bar & continuous VAD loop
        |-- win32.rs                    # Non-activating styles, focus tracking & SendInput
        |-- voice/
        |   |-- mod.rs                  # Voice pipeline, model routing & punctuation formatter
        |   |-- capture.rs              # CPAL microphone audio capture & gain normalization
        |   |-- dsp.rs                  # Resampling, log-mel DSP, WAV & StreamingVad
        |   |-- moonshine.rs            # Local ONNX Moonshine Base EN INT8 engine
        |   `-- whisper.rs              # Local ONNX Whisper Tiny/Base/Small INT8 engine
        `-- provider/
            |-- mod.rs                  # TextProvider trait, chunking & word corrections
            |-- offline_indic.rs        # Local ONNX Indic-Transliterate & task routing
            |-- indictrans2.rs          # Local ONNX IndicTrans2 int8 KV-cache decoder
            |-- indictrans2_text.rs     # Sentence splitting, normalization & detokenization
            `-- opus_mt.rs              # Lightweight ONNX OPUS-MT EN<->HI translator
```

---

## Development & Build

### Prerequisites

- Node.js (with `npm.cmd`)
- Rust toolchain (`cargo`, MSVC build tools on Windows)
- Windows 10/11 WebView2 Runtime

### Commands

```powershell
# Install frontend dependencies
npm.cmd install

# Run frontend TypeScript check + production bundle
npm.cmd run build

# Run Rust backend unit & offline inference tests
cargo test --manifest-path src-tauri\Cargo.toml --no-default-features -- --nocapture

# Launch full desktop app in dev mode
cargo tauri dev

# Build release executable + NSIS installer
cargo tauri build

# Build upload-ready Microsoft Store .msix package
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-msix.ps1
```

---

## Data Locations (Windows)

```text
App Data & Settings : %APPDATA%\com.akshar.desktop\settings.json
Offline Models      : %APPDATA%\com.akshar.desktop\models\<model-id>\
```
