# Privacy Policy — Akshar (Akshar Hindi & English Assistant)

**Effective Date:** December 12, 2026  
**Publisher:** nishantkumrmishra  
**Application:** Akshar / Akshar Hindi & English Assistant (Microsoft Store ID: `9P1WZ3KDFBP4`)  
**Repository & Support:** [https://github.com/nishantkumrmishra/Akshar](https://github.com/nishantkumrmishra/Akshar)

---

## 1. Overview (100% Offline Processing)

Akshar is built with an **offline-first architecture**. All text transliteration, English ↔ Hindi translation, and voice dictation are executed **locally on your Windows device** using ONNX Runtime.

- **No account required.**
- **No analytics, ads, crash-telemetry uploads, or tracking SDKs.**
- **No cloud servers receive your typed text or voice recordings.**

---

## 2. Information & Permissions Used

### A. Microphone Access (`microphone` capability)
- **Why it is used:** Only when you actively start voice dictation (by clicking **Voice to Text**, clicking the microphone button on the Mini Bar, testing a microphone in Settings, or pressing your configured Voice Dictation hotkey).
- **How it is processed:** Audio is captured in memory (`PCM`) via Windows audio APIs (`WASAPI` / `cpal`) and processed directly in RAM by local ONNX speech models (Moonshine or Whisper).
- **Storage & sharing:** Audio samples are **never saved to disk** as recordings and are **never transmitted** over any network.

### B. Internet Access (`internetClient` capability)
- **Why it is used:** Solely when you explicitly choose to download optional offline AI model packs inside the **Setup Wizard** or **Offline Models** manager.
- **Endpoints contacted:** Official pinned HTTPS URLs on `huggingface.co` listed in [`src-tauri/models.json`](src-tauri/models.json). Downloaded files are verified locally using exact SHA-256 checksums before use.
- **Offline usage:** Once your chosen models are downloaded, Akshar works completely offline without internet access.

### C. Local Data Stored on Your Device
Akshar stores the following data strictly inside your local Windows user profile (`%APPDATA%\com.akshar.desktop\` and local WebView2 storage):
- App preferences (`settings.json`), such as theme, hotkeys, selected microphone, mic sensitivity, and personal word correction rules.
- Downloaded offline ONNX model files (`models\<model-id>\`).
- Local conversion history inside the app (viewable and clearable anytime under **History**).

### D. Clipboard & Active Text Field Interaction
- When you use the global Mini Bar shortcut or direct voice insertion in another Windows app, Akshar reads/writes the clipboard temporarily only when triggered by you to capture selected text or insert converted text, and restores previous clipboard text afterward. Akshar does not log, monitor, or transmit clipboard contents in the background.

---

## 3. Data Retention & Deletion

Because Akshar stores all settings, history, and downloaded models locally:
- You can clear conversion history in the **History** tab at any time.
- You can delete individual offline models in **Offline Models** at any time.
- Uninstalling the Microsoft Store app removes the packaged app and its virtualized local app data container.

---

## 4. Children's Privacy

Akshar does not collect personal data from anyone, including children under 13.

---

## 5. Changes & Contact

If this policy is updated for future releases, the updated version will be published in this repository and inside the application under **Settings → About & Privacy**.

For questions, bug reports, or privacy inquiries, please open an issue at:  
[https://github.com/nishantkumrmishra/Akshar/issues](https://github.com/nishantkumrmishra/Akshar/issues)
