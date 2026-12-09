# Third-Party Offline Model Licenses & Attribution

Akshar can download optional offline ONNX models into the local application data directory (`models/<model-id>/`). None of these model weights are bundled in the Akshar installer.

Below are the exact license lines and provenance metadata from each Hugging Face model card.

---

## 1. `harshitv804/Indic-Transliterate`
* **Model URL:** https://huggingface.co/harshitv804/Indic-Transliterate
* **Pinned Commit:** `68485c072f25dff0ebe65cf295d1dfaf6de46f2f`
* **Exact Hugging Face card (`README.md`) license lines:**
  ```yaml
  license: apache-2.0
  datasets:
    - ai4bharat/Aksharantar
  ```
  ```markdown
  ## License
  Apache 2.0 — see [LICENSE](LICENSE).

  ## Acknowledgements
  Trained on the [AI4Bharat Aksharantar](https://huggingface.co/datasets/ai4bharat/Aksharantar)
  dataset by AI4Bharat, IIT Madras.
  ```

---

## 2. `hari31416/indictrans2-indic-en-dist-200M-ONNX-int8` (Hindi → English)
* **Model URL:** https://huggingface.co/hari31416/indictrans2-indic-en-dist-200M-ONNX-int8
* **Pinned Commit:** `a7ecdc0ba73148c6e1d051ca372332471d8aff4f`
* **Exact Hugging Face card (`README.md`) license lines:**
  ```yaml
  license: mit
  pipeline_tag: translation
  library_name: onnx
  base_model: ai4bharat/indictrans2-indic-en-dist-200M
  ```
  ```markdown
  ## License
  MIT (preserved from upstream AI4Bharat).
  ```
* **Upstream Base Model:** [`ai4bharat/indictrans2-indic-en-dist-200M`](https://huggingface.co/ai4bharat/indictrans2-indic-en-dist-200M) (MIT License; IndicTrans2 by AI4Bharat, Gala et al., TMLR 2023).

---

## 3. `hari31416/indictrans2-en-indic-dist-200M-ONNX-int8` (English → Hindi)
* **Model URL:** https://huggingface.co/hari31416/indictrans2-en-indic-dist-200M-ONNX-int8
* **Pinned Commit:** `1eaa43a3fb76f382f1b22c76e56f6ab4926ad68b`
* **Exact Hugging Face card (`README.md`) license lines:**
  ```yaml
  license: mit
  pipeline_tag: translation
  library_name: onnx
  base_model: ai4bharat/indictrans2-en-indic-dist-200M
  ```
  ```markdown
  ## License
  MIT (preserved from upstream AI4Bharat).
  ```
* **Upstream Base Model:** [`ai4bharat/indictrans2-en-indic-dist-200M`](https://huggingface.co/ai4bharat/indictrans2-en-indic-dist-200M) (MIT License; IndicTrans2 by AI4Bharat, Gala et al., TMLR 2023).

---

## 4. `Xenova/opus-mt-en-hi` & `Xenova/opus-mt-hi-en` (Lightweight English ↔ Hindi)
* **Model URLs:**
  * https://huggingface.co/Xenova/opus-mt-en-hi (Pinned Commit: `7aad72006a1588a9c3485ed6203aed99eebbc872`)
  * https://huggingface.co/Xenova/opus-mt-hi-en (Pinned Commit: `99853100ed9d932987a6816e8cf7b1b6742a6116`)
* **Hugging Face Card Provenance:**
  ```yaml
  base_model: Helsinki-NLP/opus-mt-en-hi # (and Helsinki-NLP/opus-mt-hi-en)
  library_name: transformers.js
  pipeline_tag: translation
  ```
* **Upstream License:** [`Helsinki-NLP/opus-mt-en-hi`](https://huggingface.co/Helsinki-NLP/opus-mt-en-hi) and [`Helsinki-NLP/opus-mt-hi-en`](https://huggingface.co/Helsinki-NLP/opus-mt-hi-en) are published under Apache-2.0 (model weights/code; trained on OPUS parallel corpora, CC-BY-4.0 dataset attribution). ONNX conversion exported via Hugging Face Optimum for Transformers.js (`Apache-2.0`).

---

## 5. `onnx-community/whisper-tiny`, `whisper-base`, & `whisper-small` (Offline Voice Dictation)
* **Model URLs & Pinned Commits:**
  * https://huggingface.co/onnx-community/whisper-tiny (`ff4177021cc41f7db950912b73ea4fdf7d01d8e7`)
  * https://huggingface.co/onnx-community/whisper-base (`27a07b4b52b3a4c5886134bb4320e93e1a4bbc7c`)
  * https://huggingface.co/onnx-community/whisper-small (`36050c46d777d46dc4b5f43f6d90574fc38f8732`)
* **Hugging Face Card Provenance:**
  ```yaml
  base_model: openai/whisper-tiny # (whisper-base / whisper-small)
  library_name: transformers.js
  ```
* **Upstream License:** OpenAI Whisper models (`openai/whisper-tiny`, `openai/whisper-base`, `openai/whisper-small`) are released under the MIT / Apache-2.0 family (Hugging Face model card specifies `apache-2.0` on `openai/whisper-*`). INT8 ONNX exports by `onnx-community` via Hugging Face Optimum.

---

## 6. `onnx-community/moonshine-base-ONNX` (Real-Time English Voice Dictation)
* **Model URL:** https://huggingface.co/onnx-community/moonshine-base-ONNX
* **Pinned Commit:** `b1e9b6aae3c3c7298f10c3798393fdf38e8fbbad`
* **Exact Hugging Face card (`README.md`) license lines:**
  ```yaml
  license: mit
  base_model:
  - UsefulSensors/moonshine-base
  library_name: transformers.js
  pipeline_tag: automatic-speech-recognition
  ```
* **Upstream Base Model:** [`UsefulSensors/moonshine-base`](https://huggingface.co/UsefulSensors/moonshine-base) (MIT License; Moonshine by Useful Sensors). INT8 ONNX export by `onnx-community`.
