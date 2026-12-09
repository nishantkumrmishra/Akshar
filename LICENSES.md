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

## 2. `Xenova/opus-mt-en-hi` (English → Hindi)
* **Model URL:** https://huggingface.co/Xenova/opus-mt-en-hi
* **Pinned Commit:** `7aad72006a1588a9c3485ed6203aed99eebbc872`
* **Exact Hugging Face card (`README.md`) lines:**
  ```yaml
  base_model: Helsinki-NLP/opus-mt-en-hi
  library_name: transformers.js
  pipeline_tag: translation
  ```
  ```markdown
  https://huggingface.co/Helsinki-NLP/opus-mt-en-hi with ONNX weights to be compatible with Transformers.js.
  ```
* **Exact upstream base model (`Helsinki-NLP/opus-mt-en-hi`) `README.md` license lines:**
  ```yaml
  license: apache-2.0
  ```
  *(Upstream Tatoeba-Challenge / OPUS-MT weights and training corpora also carry CC-BY-4.0 attribution terms.)*

---

## 3. `Xenova/opus-mt-hi-en` (Hindi → English)
* **Model URL:** https://huggingface.co/Xenova/opus-mt-hi-en
* **Pinned Commit:** `99853100ed9d932987a6816e8cf7b1b6742a6116`
* **Exact Hugging Face card (`README.md`) lines:**
  ```yaml
  base_model: Helsinki-NLP/opus-mt-hi-en
  library_name: transformers.js
  pipeline_tag: translation
  ```
  ```markdown
  https://huggingface.co/Helsinki-NLP/opus-mt-hi-en with ONNX weights to be compatible with Transformers.js.
  ```
* **Exact upstream base model (`Helsinki-NLP/opus-mt-hi-en`) `README.md` license lines:**
  ```yaml
  license: apache-2.0
  ```
  *(Upstream OPUS-MT weights and training corpora also carry CC-BY-4.0 attribution terms.)*
