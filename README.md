```text
    _    _        _                
   / \  | | _____| |__   __ _ _ __ 
  / _ \ | |/ / __| '_ \ / _` | '__|
 / ___ \|   <\__ \ | | | (_| | |   
/_/   \_\_|\_\___/_| |_|\__,_|_|   

English / Hinglish <-> Hindi Desktop Utility
```

**Akshar** is a lightweight Windows desktop application built with Tauri 2 (Rust) and React + TypeScript for fast English, Hinglish, and Hindi transliteration and translation — both online via Sarvam AI and offline on-device via ONNX Runtime.

> Architecture and end-to-end data flows are documented in [docs/process.md](docs/process.md).  
> Third-party offline model licenses and pinned Hugging Face commits are listed in [LICENSES.md](LICENSES.md).

---

## Core Capabilities

```text
+-------------------------------------------------------------------+
|                           AKSHAR DESKTOP                          |
+----------------------------------+--------------------------------+
|  Main Converter Window           |  Floating Bar (Always-On-Top)  |
|  - 5 Task Modes (Tasks 1..5)     |  - WS_EX_NOACTIVATE (no focus) |
|  - Formal / Casual Tone Switch   |  - Collapsed / Expanded Card   |
|  - Swap Direction (1<->2, 3<->4) |  - Global Hotkey Capture       |
|  - Auto-Convert & Chunking       |  - Direct Text Insertion       |
+----------------------------------+--------------------------------+
                                   |
           +-----------------------+-----------------------+
           v                                               v
+-------------------------+                     +-------------------------+
|  Online Engine          |                     |  Offline Engine (ONNX)  |
|  Sarvam AI REST API     |                     |  Indic-Transliterate    |
|  - /transliterate (1,2) |<-- fallback (1,2) --|  - Byte-level BPE       |
|  - /translate (3,4)     |                     |  - Beam Search Decoder  |
|  - Chained (5)          |                     |  - No API key required  |
+-------------------------+                     +-------------------------+
           |                                               |
           +-----------------------+-----------------------+
                                   v
         [ Personal Word Corrections ] + [ Credential Manager ]
```

### Supported Conversion Tasks

| # | Task | Mode / Pipeline | Offline Support | Swap |
|---:|---|---|---:|---:|
| 1 | Hinglish -> Hindi | Transliterate (`mera naam` -> `मेरा नाम`) | Yes (`Indic-Transliterate`) | Task 2 |
| 2 | Hindi -> Hinglish | Transliterate (`मेरा नाम` -> `mera naam`) | Yes (`Indic-Transliterate`) | Task 1 |
| 3 | English -> Hindi | Translate (`my name` -> `मेरा नाम`) | Coming soon (Online only) | Task 4 |
| 4 | Hindi -> English | Translate (`मेरा नाम` -> `my name`) | Coming soon (Online only) | Task 3 |
| 5 | Hinglish -> English | Chain: Transliterate -> Translate | Coming soon (Online only) | -- |

- **Translation Tone (Tasks 3-5)**: Switch between **Formal** (`mode: "formal"`) and **Casual** (`mode: "modern-colloquial"`) using Sarvam AI `mayura:v1`.
- **Personal Corrections**: Local word-to-word rules (`from -> to`, e.g. `he -> है`) configured in **Settings -> Behavior & Keys** and applied around transliteration.
- **Offline Fallback Gating**: **Fall back to offline if online fails** applies strictly to tasks supported offline (Tasks 1 and 2). Translation tasks (Tasks 3-5) show a clear prompt when Offline mode is active.

### Floating Bar & Global Hotkey

- **Non-Focus-Stealing Overlay**: Transparent, always-on-top, tool-window bar using Win32 `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`, `SW_SHOWNOACTIVATE`, and `WM_MOUSEACTIVATE` subclassing so clicking buttons never steals cursor focus from Notepad or other editors.
- **Global Hotkey (`Ctrl+Alt+Space` default)**: Customizable in Settings (`Hold to talk` or `Toggle`; `Ctrl+Shift+V` is reserved/blocked). Captures selected text from the active window, runs conversion, and opens the review card.
- **Direct Text Insertion**: Types converted text (including Devanagari Unicode characters) straight into the previously focused window via `SendInput` (`KEYEVENTF_UNICODE`), with automatic clipboard + `Ctrl+V` fallback and clear elevation warnings for Administrator windows.

### Security, Models & Settings

- **Windows Credential Manager**: Sarvam AI subscription keys are stored natively via the `keyring` crate under service `com.akshar.desktop` — never written to `settings.json` or logs.
- **Verified Model Manager**: Streams Hugging Face files into `%APPDATA%\com.akshar.desktop\models\<model-id>\` using `.part` staging files, live progress events, cancel/delete support, and SHA-256 verification against pinned commit hashes.
- **Theming & Window Geometry**: Dark, Light, and System themes, Windows 11 rounded or Windows 10 sharp corners, and Always-on-Top preference persisted automatically in `settings.json`.

---

## Project Structure

```text
.
|-- index.html                          # Window HTML entry (<title>Akshar</title>)
|-- package.json                        # Frontend scripts & dependencies (akshar)
|-- LICENSES.md                         # Offline model card licenses & pinned commits
|-- docs/
|   |-- process.md                      # Detailed architecture & execution pipelines
|   `-- assets/                         # Documentation media assets (empty placeholder)
|-- src/                                # React + TypeScript UI
|   |-- App.tsx                         # Main converter workspace & routing state
|   |-- App.css                         # Dark/light theme tokens & window layout
|   |-- types.ts                        # Shared task, settings & IPC interfaces
|   `-- components/
|       |-- TitleBar.tsx                # Frameless titlebar & caption controls
|       |-- SettingsView.tsx            # Appearance, Keys, Online & Offline tabs
|       |-- FloatingBar.tsx             # Compact bar & expanded review card
|       `-- WinIcons.tsx                # Custom monochrome SVG icon set
`-- src-tauri/                          # Rust backend (Tauri 2)
    |-- Cargo.toml                      # Crate metadata (akshar / akshar_lib)
    |-- tauri.conf.json                 # Window configs & NSIS bundle (com.akshar.desktop)
    |-- models.json                     # Pinned Hugging Face model manifest + SHA-256
    `-- src/
        |-- main.rs                     # Binary entry point -> akshar_lib::run()
        |-- lib.rs                      # Tauri builder, setup & IPC command handlers
        |-- settings.rs                 # Task, tone, corrections & store persistence
        |-- secrets.rs                  # Windows Credential Manager read/write/delete
        |-- migration.rs                # Safe startup migration from legacy app data
        |-- models.rs                   # Streaming downloader & SHA-256 verifier
        |-- hotkey.rs                   # Global hotkey listener & floating state sync
        |-- win32.rs                    # Non-activating styles, focus tracking & SendInput
        `-- provider/
            |-- mod.rs                  # Router, chunking, fallback & word corrections
            |-- sarvam.rs               # Sarvam AI /transliterate & /translate client
            `-- offline_indic.rs        # Local ONNX Runtime Indic-Transliterate engine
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

# Run Rust backend unit tests
cargo test --manifest-path src-tauri\Cargo.toml -- --nocapture

# Launch full desktop app in dev mode
cargo tauri dev

# Build release executable + NSIS installer
cargo tauri build
```

---

## Data Locations (Windows)

```text
App Data & Settings : %APPDATA%\com.akshar.desktop\settings.json
Offline Models      : %APPDATA%\com.akshar.desktop\models\<model-id>\
API Key Storage     : Windows Credential Manager (target service: com.akshar.desktop)
```
