# Microsoft Store Listing Guide — Akshar Hindi & English Assistant

- **Store Display Name:** `Akshar Hindi & English Assistant`
- **Store Product ID:** `9P1WZ3KDFBP4`
- **Package Identity Name:** `nishantkumrmishra.AksharHindiEnglishAssistant`
- **Privacy Policy URL:** `https://nishantkumrmishra.github.io/Akshar/privacy.html` (or `https://github.com/nishantkumrmishra/Akshar/blob/main/PRIVACY.md`)
- **Support / Website URL:** `https://nishantkumrmishra.github.io/Akshar/` (GitHub Repo: `https://github.com/nishantkumrmishra/Akshar`)

---

## 1. Uploadable Desktop Screenshots (`docs/store/screenshots/`, clean uncaptioned PNGs) & Captions

Upload in order inside **Store listings → Screenshots → Desktop** and paste the matching caption into each image's caption box:

1. **`01-converter-dark.png`**  
   *Caption:* `100% Offline English, Hindi & Hinglish workspace — transliterate and translate on-device via ONNX Runtime.`
2. **`02-voice-dictation-dark.png`**  
   *Caption:* `Hands-free offline voice dictation using Moonshine Base EN INT8 and Whisper Hindi/English models.`
3. **`03-minibar-overlay.png`**  
   *Caption:* `Non-focus-stealing Mini Bar (Ctrl+Space) — dictate or convert text directly inside browsers and desktop apps.`
4. **`04-offline-models-light.png`**  
   *Caption:* `Hardware-aware local ONNX Model Manager with PC tier recommendations and SHA-256 verified downloads.`
5. **`05-history-light.png`**  
   *Caption:* `Searchable local conversion history with one-click copy and quick reload into the Converter.`
6. **`06-settings-dark.png`**  
   *Caption:* `Customizable global hotkeys, Hold/Toggle mic modes, personal word rules, and system tray controls.`
7. **`07-converter-light.png`**  
   *Caption:* `Clean Windows 11 Light and Dark Fluent themes with auto-copy output and optional auto-convert.`
8. **`08-offline-models-dark.png`**  
   *Caption:* `Choose lightweight OPUS-MT / Whisper Tiny or high-accuracy IndicTrans2 / Whisper Small offline packs.`

---

## 2. Store Logos & Promotional Art (`docs/store/logos/`)

- **`StoreLogo-300x300-transparent.png`** (300×300, transparent background — recommended App Tile / Store Listing Icon)
- **`StoreLogo-300x300-dark.png`** (300×300, dark slate background variation)
- **`StoreLogo-300x300-light.png`** (300×300, light neutral background variation)
- **`BoxArt-1080x1080.png`** (1080×1080, 1:1 Box Art)
- **`PosterArt-720x1080.png`** (720×1080, 2:3 Poster Art)
- **`HeroBanner-1920x1080.png`** (1920×1080, 16:9 Promotional / Branded Key Art)

All MSIX visual asset scale & target-size variations (`StoreLogo`, `Square44x44Logo` plated & unplated, `Square71x71Logo`, `Square150x150Logo`, `Wide310x150Logo`, `LargeTile`) are in `src-tauri/msix/Assets/` and bundled automatically by `scripts/build-msix.ps1`.

---

## 3. Store Description & Metadata

### Short Description
> 100% offline English, Hinglish, and Hindi transliteration, translation, and live voice dictation on Windows via ONNX Runtime.

### Full Description
> **Akshar** is a fast, lightweight Windows desktop assistant for offline **English, Hinglish, and Hindi** typing, translation, and voice dictation. Everything runs locally on your PC using **ONNX Runtime** — no cloud accounts, no subscriptions, and no text or voice recordings ever leave your device.
>
> **Key Features:**
> - **5-Way Offline Text & Translation:** Hinglish ↔ Hindi phonetic transliteration (`Indic-Transliterate`), English ↔ Hindi neural translation (`OPUS-MT` & `IndicTrans2`), and chained Hinglish → English conversion.
> - **Real-Time Live English Dictation:** Windows 11–style hands-free dictation powered by `Moonshine Base EN INT8` with optional auto-punctuation or plain depunctuated mode.
> - **Multi-Language Offline Voice Dictation:** Hindi, English, and Hinglish speech recognition via `Whisper Tiny / Base / Small INT8` with microphone selection and sensitivity control.
> - **Floating Mini Bar (`Ctrl+Space`):** Non-focus-stealing overlay that captures highlighted text or dictates straight into browsers, editors, and messaging apps.
> - **Hardware-Aware Model Manager:** Automatically recommends Fast or Quality model packs based on your RAM & CPU, downloaded directly with exact SHA-256 verification.
> - **System Tray & Memory Efficiency:** Stays ready in the Windows System Tray while suspending background WebView memory and unloading idle ONNX models automatically.
> - **Privacy First:** Internet is used only when you download optional offline AI models.

### Search Terms (Max 7)
`hindi`, `hinglish`, `transliteration`, `translation`, `voice dictation`, `speech to text`, `offline`

### Release / Reviewer Notes
> - Optional offline ONNX model packs (~13 MB – 309 MB) are downloaded on demand inside the Setup Wizard or Offline Models tab from verified Hugging Face URLs. All conversion and speech features work completely offline afterward.
> - `runFullTrust` is used strictly for global keyboard shortcuts, the non-focus-stealing Mini Bar, and typing converted/dictated text into other Windows applications via `SendInput`.
