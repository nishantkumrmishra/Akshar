use crate::models::{is_model_installed_in_dir, load_manifest};
use crate::provider::{
    BoxFuture, ConversionMode, ConvertResponse, ProviderError, ProviderErrorKind, TextProvider,
};
use ort::logging::LogLevel;
use ort::session::Session;
use ort::value::Tensor;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use ort::environment::Environment;
use std::sync::{Arc, Mutex, OnceLock};

pub const INDIC_TRANSLITERATE_ID: &str = "indic-transliterate-onnx";
const DEFAULT_BEAM_SIZE: usize = 4;
const DEFAULT_LENGTH_PENALTY: f64 = 1.0;
const WORD_BATCH_LIMIT: usize = 32;
const MAX_DECODE_STEPS: usize = 192;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

#[derive(Debug, Deserialize)]
struct IndicModelSpec {
    max_seq_len: usize,
}

#[derive(Debug, Deserialize)]
struct IndicSpecialTokens {
    bos: i64,
    eos: i64,
    pad: i64,
}

#[derive(Debug, Deserialize)]
struct IndicConfig {
    direction_ids: HashMap<String, i64>,
    special_tokens: IndicSpecialTokens,
    model: IndicModelSpec,
    max_src_len: usize,
    max_new_tokens: usize,
}

#[derive(Debug, Deserialize)]
struct TokenizerModel {
    vocab: HashMap<String, i64>,
}

#[derive(Debug, Deserialize)]
struct TokenizerJson {
    model: TokenizerModel,
}

struct ByteTokenizer {
    byte_to_id: [i64; 256],
    id_to_byte: Vec<Option<u8>>,
    suppress_ids: Vec<usize>,
}

impl ByteTokenizer {
    fn from_file(path: &Path, eos_id: i64) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        let parsed: TokenizerJson = serde_json::from_str(&raw)
            .map_err(|e| format!("Failed to parse {}: {e}", path.display()))?;

        let vocab = &parsed.model.vocab;
        let max_id = vocab.values().copied().max().unwrap_or(277).max(0) as usize;
        let mut id_to_byte = vec![None; max_id + 1];
        let mut byte_to_id = [0i64; 256];

        let mut char_by_byte = ['\0'; 256];
        let mut extra = 0u32;
        for b in 0u16..=255 {
            let byte = b as u8;
            let ch = if (33..=126).contains(&b)
                || (161..=172).contains(&b)
                || (174..=255).contains(&b)
            {
                char::from(byte)
            } else {
                let mapped = char::from_u32(256 + extra).expect("valid byte-level unicode char");
                extra += 1;
                mapped
            };
            char_by_byte[byte as usize] = ch;
        }

        for (byte, ch) in char_by_byte.iter().enumerate() {
            let key = ch.to_string();
            let id = vocab
                .get(&key)
                .copied()
                .ok_or_else(|| format!("Tokenizer vocab missing byte symbol {:?}", key))?;
            byte_to_id[byte] = id;
            if let Some(slot) = id_to_byte.get_mut(id as usize) {
                *slot = Some(byte as u8);
            }
        }

        let mut suppress_ids = Vec::new();
        for (tok, &id) in vocab {
            if tok.starts_with("<|") && id != eos_id && id >= 0 {
                suppress_ids.push(id as usize);
            }
        }
        suppress_ids.sort_unstable();

        Ok(Self {
            byte_to_id,
            id_to_byte,
            suppress_ids,
        })
    }

    fn encode_bytes(&self, text: &str, max_len: usize) -> Vec<i64> {
        text.as_bytes()
            .iter()
            .take(max_len)
            .map(|&b| self.byte_to_id[b as usize])
            .collect()
    }

    fn decode_ids(&self, ids: &[i64]) -> String {
        let mut bytes = Vec::with_capacity(ids.len());
        for &id in ids {
            if id >= 0 {
                if let Some(Some(b)) = self.id_to_byte.get(id as usize) {
                    bytes.push(*b);
                }
            }
        }
        String::from_utf8_lossy(&bytes).trim().to_string()
    }
}

pub struct IndicEngine {
    encoder: Session,
    decoder: Session,
    tokenizer: ByteTokenizer,
    direction_ids: HashMap<String, i64>,
    bos_id: i64,
    eos_id: i64,
    pad_id: i64,
    max_src_len: usize,
    max_new_tokens: usize,
}

fn get_ort_env() -> Result<&'static Environment, String> {
    let res = ORT_ENV.get_or_init(|| {
        ort::init()
            .with_name("Akshar")
            .build()
            .map_err(|e| format!("Failed to initialize ONNX Runtime environment: {e}"))
    });
    match res {
        Ok(env) => Ok(env),
        Err(e) => Err(e.clone()),
    }
}

impl IndicEngine {
    pub fn load(onnx_dir: &Path) -> Result<Self, String> {
        let env = get_ort_env()?;

        let config_path = onnx_dir.join("config.json");
        let config_raw = fs::read_to_string(&config_path)
            .map_err(|e| format!("Failed to read {}: {e}", config_path.display()))?;
        let config: IndicConfig = serde_json::from_str(&config_raw)
            .map_err(|e| format!("Failed to parse {}: {e}", config_path.display()))?;

        let tokenizer =
            ByteTokenizer::from_file(&onnx_dir.join("tokenizer.json"), config.special_tokens.eos)?;

        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4);

        let encoder = Session::builder(env)
            .map_err(|e| format!("ONNX encoder session builder failed: {e}"))?
            .with_intra_threads(threads)
            .map_err(|e| format!("ONNX encoder thread config failed: {e}"))?
            .with_inter_threads(1)
            .map_err(|e| format!("ONNX encoder inter-thread config failed: {e}"))?
            .with_log_level(LogLevel::Error)
            .map_err(|e| format!("ONNX encoder log config failed: {e}"))?
            .commit_from_file(onnx_dir.join("encoder.onnx"))
            .map_err(|e| format!("Failed to load encoder.onnx: {e}"))?;

        let decoder = Session::builder(env)
            .map_err(|e| format!("ONNX decoder session builder failed: {e}"))?
            .with_intra_threads(threads)
            .map_err(|e| format!("ONNX decoder thread config failed: {e}"))?
            .with_inter_threads(1)
            .map_err(|e| format!("ONNX decoder inter-thread config failed: {e}"))?
            .with_log_level(LogLevel::Error)
            .map_err(|e| format!("ONNX decoder log config failed: {e}"))?
            .commit_from_file(onnx_dir.join("decoder.onnx"))
            .map_err(|e| format!("Failed to load decoder.onnx: {e}"))?;

        let model_max = config.model.max_seq_len.max(4);
        let max_src_len = config.max_src_len.min(model_max);
        let max_new_tokens = config
            .max_new_tokens
            .min(model_max.saturating_sub(1))
            .min(MAX_DECODE_STEPS);

        Ok(Self {
            encoder,
            decoder,
            tokenizer,
            direction_ids: config.direction_ids,
            bos_id: config.special_tokens.bos,
            eos_id: config.special_tokens.eos,
            pad_id: config.special_tokens.pad,
            max_src_len,
            max_new_tokens,
        })
    }

    pub fn transliterate(&mut self, text: &str, direction: &str) -> Result<String, String> {
        let dir = normalize_direction(direction);
        let dir_id = self
            .direction_ids
            .get(&dir)
            .copied()
            .ok_or_else(|| format!("Unsupported offline transliteration direction: {dir}"))?;

        let prepared = if dir.starts_with("en-") {
            text.to_lowercase()
        } else {
            text.to_string()
        };

        let runs = split_text_runs(&prepared);
        let unique_words: Vec<String> = {
            let mut seen = HashSet::new();
            let mut list = Vec::new();
            for (is_word, run) in &runs {
                if *is_word && seen.insert(run.clone()) {
                    list.push(run.clone());
                }
            }
            list
        };

        let mut cache: HashMap<String, String> = HashMap::with_capacity(unique_words.len());
        for chunk in unique_words.chunks(WORD_BATCH_LIMIT) {
            let decoded = self.run_word_batch(chunk, dir_id)?;
            for (src, dst) in chunk.iter().zip(decoded.into_iter()) {
                cache.insert(src.clone(), dst);
            }
        }

        let mut out = String::with_capacity(prepared.len() * 2);
        for (is_word, run) in runs {
            if is_word {
                if let Some(converted) = cache.get(&run) {
                    out.push_str(converted);
                } else {
                    out.push_str(&run);
                }
            } else {
                out.push_str(&run);
            }
        }
        Ok(out)
    }

    fn run_word_batch(&mut self, words: &[String], dir_id: i64) -> Result<Vec<String>, String> {
        if words.is_empty() {
            return Ok(Vec::new());
        }

        let body_limit = self.max_src_len.saturating_sub(2);
        let mut encoded_words = Vec::with_capacity(words.len());
        let mut max_len = 0usize;
        for w in words {
            let body = self.tokenizer.encode_bytes(w, body_limit);
            let mut seq = Vec::with_capacity(body.len() + 2);
            seq.push(dir_id);
            seq.extend(body);
            seq.push(self.eos_id);
            max_len = max_len.max(seq.len());
            encoded_words.push(seq);
        }

        let batch = encoded_words.len();
        let mut src_ids = vec![self.pad_id; batch * max_len];
        let mut src_mask = vec![false; batch * max_len];
        for (row, seq) in encoded_words.iter().enumerate() {
            let offset = row * max_len;
            src_ids[offset..offset + seq.len()].copy_from_slice(seq);
            src_mask[offset..offset + seq.len()].fill(true);
        }

        let src_ids_tensor = Tensor::from_array((vec![batch, max_len], src_ids))
            .map_err(|e| format!("Failed to create encoder src_ids tensor: {e}"))?;
        let src_mask_tensor = Tensor::from_array((vec![batch, max_len], src_mask.clone()))
            .map_err(|e| format!("Failed to create encoder src_mask tensor: {e}"))?;

        let (mem_shape, mem_data) = {
            let outputs = self
                .encoder
                .run(ort::inputs![
                    "src_ids" => src_ids_tensor,
                    "src_mask" => src_mask_tensor
                ])
                .map_err(|e| format!("ONNX encoder inference failed: {e}"))?;
            let (shape, slice) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract encoder memory tensor: {e}"))?;
            let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
            (dims, slice.to_vec())
        };

        if mem_shape.len() != 3 || mem_shape[0] != batch {
            return Err(format!("Unexpected encoder output shape: {:?}", mem_shape));
        }
        let seq_w = mem_shape[1];
        let hidden = mem_shape[2];
        let beams = DEFAULT_BEAM_SIZE;

        let mut rep_memory = Vec::with_capacity(batch * beams * seq_w * hidden);
        let mut rep_mask = Vec::with_capacity(batch * beams * max_len);
        for b in 0..batch {
            let mem_row = &mem_data[b * seq_w * hidden..(b + 1) * seq_w * hidden];
            let mask_row = &src_mask[b * max_len..(b + 1) * max_len];
            for _ in 0..beams {
                rep_memory.extend_from_slice(mem_row);
                rep_mask.extend_from_slice(mask_row);
            }
        }

        let mem_tensor = Tensor::from_array((vec![batch * beams, seq_w, hidden], rep_memory))
            .map_err(|e| format!("Failed to create decoder memory tensor: {e}"))?;
        let cross_mask_tensor = Tensor::from_array((vec![batch * beams, max_len], rep_mask))
            .map_err(|e| format!("Failed to create decoder src_mask tensor: {e}"))?;

        let mut generated = vec![vec![self.bos_id]; batch * beams];
        let mut scores = vec![f32::NEG_INFINITY; batch * beams];
        for b in 0..batch {
            scores[b * beams] = 0.0;
        }
        let mut finished = vec![false; batch * beams];

        for step in 0..self.max_new_tokens {
            let cur_len = step + 1;
            let mut flat_tgt = Vec::with_capacity(batch * beams * cur_len);
            for seq in &generated {
                flat_tgt.extend_from_slice(seq);
            }
            let tgt_tensor = Tensor::from_array((vec![batch * beams, cur_len], flat_tgt))
                .map_err(|e| format!("Failed to create decoder tgt_ids tensor: {e}"))?;

            let (vocab_size, last_step_logits) = {
                let outputs = self
                    .decoder
                    .run(ort::inputs![
                        "tgt_ids" => tgt_tensor,
                        "memory" => &mem_tensor,
                        "src_mask" => &cross_mask_tensor
                    ])
                    .map_err(|e| format!("ONNX decoder inference failed: {e}"))?;
                let (shape, slice) = outputs[0]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("Failed to extract decoder logits tensor: {e}"))?;
                if shape.len() != 3 || shape[0] as usize != batch * beams {
                    return Err(format!("Unexpected decoder logits shape: {:?}", shape));
                }
                let t_len = shape[1] as usize;
                let vocab = shape[2] as usize;
                let mut rows = Vec::with_capacity(batch * beams * vocab);
                for r in 0..(batch * beams) {
                    let start = (r * t_len + (t_len - 1)) * vocab;
                    rows.extend_from_slice(&slice[start..start + vocab]);
                }
                (vocab, rows)
            };

            let mut next_generated = Vec::with_capacity(batch * beams);
            let mut next_scores = vec![f32::NEG_INFINITY; batch * beams];
            let mut next_finished = vec![false; batch * beams];

            let mut row_logits = vec![0.0f32; vocab_size];
            let mut row_log_probs = vec![0.0f32; vocab_size];

            #[derive(Clone, Copy)]
            struct Candidate {
                score: f32,
                frozen: bool,
                source_beam: usize,
                token_id: i64,
            }

            for b in 0..batch {
                let mut candidates = Vec::with_capacity(beams * vocab_size + beams);

                for beam_idx in 0..beams {
                    let row = b * beams + beam_idx;
                    if finished[row] {
                        candidates.push(Candidate {
                            score: scores[row],
                            frozen: true,
                            source_beam: beam_idx,
                            token_id: self.pad_id,
                        });
                        continue;
                    }
                    if !scores[row].is_finite() {
                        continue;
                    }

                    let src_slice = &last_step_logits[row * vocab_size..(row + 1) * vocab_size];
                    row_logits.copy_from_slice(src_slice);
                    for &sup_id in &self.tokenizer.suppress_ids {
                        if sup_id < vocab_size {
                            row_logits[sup_id] = f32::NEG_INFINITY;
                        }
                    }

                    log_softmax_into(&row_logits, &mut row_log_probs);
                    for (tok_id, &lp) in row_log_probs.iter().enumerate() {
                        if lp.is_finite() {
                            candidates.push(Candidate {
                                score: scores[row] + lp,
                                frozen: false,
                                source_beam: beam_idx,
                                token_id: tok_id as i64,
                            });
                        }
                    }
                }

                candidates.sort_by(|a, b_cand| {
                    b_cand
                        .score
                        .partial_cmp(&a.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });

                for out_beam in 0..beams {
                    let dst_row = b * beams + out_beam;
                    if let Some(cand) = candidates.get(out_beam).copied() {
                        let src_row = b * beams + cand.source_beam;
                        let mut seq = generated[src_row].clone();
                        if cand.frozen {
                            seq.push(self.pad_id);
                            next_finished[dst_row] = true;
                        } else {
                            seq.push(cand.token_id);
                            next_finished[dst_row] = cand.token_id == self.eos_id;
                        }
                        next_generated.push(seq);
                        next_scores[dst_row] = cand.score;
                    } else {
                        let mut seq = generated[b * beams].clone();
                        seq.push(self.pad_id);
                        next_generated.push(seq);
                        next_scores[dst_row] = f32::NEG_INFINITY;
                        next_finished[dst_row] = true;
                    }
                }
            }

            generated = next_generated;
            scores = next_scores;
            finished = next_finished;

            if finished.iter().all(|&f| f) {
                break;
            }
        }

        let mut results = Vec::with_capacity(batch);
        for b in 0..batch {
            let mut best_beam = 0usize;
            let mut best_adj = f64::NEG_INFINITY;

            for beam_idx in 0..beams {
                let row = b * beams + beam_idx;
                let seq = &generated[row][1..];
                let eos_pos = seq.iter().position(|&id| id == self.eos_id);
                let len = eos_pos.map(|p| p + 1).unwrap_or(seq.len()).max(1);
                let adj = (scores[row] as f64) / (len as f64).powf(DEFAULT_LENGTH_PENALTY);
                if adj > best_adj {
                    best_adj = adj;
                    best_beam = beam_idx;
                }
            }

            let best_seq = &generated[b * beams + best_beam][1..];
            let end = best_seq
                .iter()
                .position(|&id| id == self.eos_id)
                .unwrap_or(best_seq.len());
            results.push(self.tokenizer.decode_ids(&best_seq[..end]));
        }

        Ok(results)
    }
}

fn log_softmax_into(logits: &[f32], out: &mut [f32]) {
    let mut max_val = f32::NEG_INFINITY;
    for &x in logits {
        if x > max_val {
            max_val = x;
        }
    }
    if !max_val.is_finite() {
        out.fill(f32::NEG_INFINITY);
        return;
    }

    let mut sum_exp = 0.0f64;
    for &x in logits {
        if x.is_finite() {
            sum_exp += ((x - max_val) as f64).exp();
        }
    }
    let log_z = (max_val as f64) + sum_exp.ln();

    for (dst, &x) in out.iter_mut().zip(logits.iter()) {
        if x.is_finite() {
            *dst = ((x as f64) - log_z) as f32;
        } else {
            *dst = f32::NEG_INFINITY;
        }
    }
}

fn normalize_direction(direction: &str) -> String {
    let trimmed = direction.trim();
    if trimmed.starts_with("<|") && trimmed.ends_with("|>") && trimmed.len() >= 4 {
        trimmed[2..trimmed.len() - 2].to_string()
    } else {
        trimmed.to_string()
    }
}

fn lang_short_code(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

fn is_combining_mark(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x0900..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x0B82..=0x0B83
            | 0x0BBE..=0x0BCD
            | 0x0BD7
            | 0x0C00..=0x0C04
            | 0x0C3E..=0x0C56
            | 0x0C62..=0x0C63
            | 0x0C81..=0x0C83
            | 0x0CBC..=0x0CD6
            | 0x0CE2..=0x0CE3
            | 0x0D00..=0x0D03
            | 0x0D3B..=0x0D4E
            | 0x0D57
            | 0x0D62..=0x0D63
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xA8E0..=0xA8F1
            | 0xFE20..=0xFE2F
    )
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphabetic() || is_combining_mark(ch)
}

pub fn split_text_runs(text: &str) -> Vec<(bool, String)> {
    if text.is_empty() {
        return Vec::new();
    }

    let mut raw_runs: Vec<(bool, String)> = Vec::new();
    let mut chars = text.char_indices();
    let (_, first) = chars.next().expect("non-empty");
    let mut current = is_word_char(first);
    let mut start = 0usize;

    for (idx, ch) in chars {
        let word = is_word_char(ch);
        if word != current {
            raw_runs.push((current, text[start..idx].to_string()));
            start = idx;
            current = word;
        }
    }
    raw_runs.push((current, text[start..].to_string()));

    let mut cleaned: Vec<(bool, String)> = Vec::with_capacity(raw_runs.len());
    for (is_word, run) in raw_runs {
        let keep_word = is_word && run.chars().any(char::is_alphabetic);
        if let Some(last) = cleaned.last_mut() {
            if last.0 == keep_word {
                last.1.push_str(&run);
                continue;
            }
        }
        cleaned.push((keep_word, run));
    }
    cleaned
}

#[derive(Default, Clone)]
pub struct OfflineEngineCache {
    indic: Arc<Mutex<Option<IndicEngine>>>,
}

impl OfflineEngineCache {
    pub fn invalidate_indic(&self) {
        if let Ok(mut guard) = self.indic.lock() {
            *guard = None;
        }
    }
}

pub struct OfflineIndicProvider {
    models_base_dir: PathBuf,
    cache: OfflineEngineCache,
}

impl OfflineIndicProvider {
    pub fn new(models_base_dir: PathBuf, cache: OfflineEngineCache) -> Self {
        Self {
            models_base_dir,
            cache,
        }
    }

    pub fn is_transliterate_installed(&self) -> bool {
        let Ok(manifest) = load_manifest() else {
            return false;
        };
        let Some(entry) = manifest
            .into_iter()
            .find(|m| m.id == INDIC_TRANSLITERATE_ID)
        else {
            return false;
        };
        is_model_installed_in_dir(&self.models_base_dir.join(INDIC_TRANSLITERATE_ID), &entry)
    }

    fn any_model_installed(&self) -> bool {
        let Ok(manifest) = load_manifest() else {
            return false;
        };
        manifest
            .into_iter()
            .any(|m| is_model_installed_in_dir(&self.models_base_dir.join(&m.id), &m))
    }

    fn convert_sync(
        &self,
        text: &str,
        from: &str,
        to: &str,
        mode: ConversionMode,
    ) -> Result<ConvertResponse, ProviderError> {
        match mode {
            ConversionMode::Translate => {
                if !self.any_model_installed() {
                    return Err(ProviderError::new(
                        ProviderErrorKind::ModelNotInstalled,
                        "Download a model in Settings → Offline Models.",
                    ));
                }
                Err(ProviderError::new(
                    ProviderErrorKind::NotImplemented,
                    "Offline translation (OPUS-MT) is not implemented yet. Switch to Transliterate or Online mode.",
                ))
            }
            ConversionMode::Transliterate => {
                if !self.is_transliterate_installed() {
                    return Err(ProviderError::new(
                        ProviderErrorKind::ModelNotInstalled,
                        "Download a model in Settings → Offline Models.",
                    ));
                }

                let direction = format!("{}-{}", lang_short_code(from), lang_short_code(to));
                let onnx_dir = self
                    .models_base_dir
                    .join(INDIC_TRANSLITERATE_ID)
                    .join("onnx_model");

                let mut guard = self.cache.indic.lock().map_err(|_| {
                    ProviderError::new(
                        ProviderErrorKind::Unsupported,
                        "Offline engine lock poisoned.",
                    )
                })?;

                if guard.is_none() {
                    let engine = IndicEngine::load(&onnx_dir)
                        .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
                    *guard = Some(engine);
                }

                let engine = guard.as_mut().expect("engine initialized above");
                let output = engine
                    .transliterate(text, &direction)
                    .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;

                Ok(ConvertResponse {
                    output,
                    provider_used: "offline-indic-transliterate".to_string(),
                    chunk_count: 1,
                    used_fallback: false,
                    intermediate_hindi: None,
                })
            }
        }
    }
}

impl TextProvider for OfflineIndicProvider {
    fn id(&self) -> &'static str {
        "offline-indic-transliterate"
    }

    fn convert<'a>(
        &'a self,
        text: &'a str,
        from: &'a str,
        to: &'a str,
        mode: ConversionMode,
    ) -> BoxFuture<'a, Result<ConvertResponse, ProviderError>> {
        let base_dir = self.models_base_dir.clone();
        let cache = self.cache.clone();
        let text_owned = text.to_string();
        let from_owned = from.to_string();
        let to_owned = to.to_string();
        Box::pin(async move {
            tauri::async_runtime::spawn_blocking(move || {
                let provider = OfflineIndicProvider::new(base_dir, cache);
                provider.convert_sync(&text_owned, &from_owned, &to_owned, mode)
            })
            .await
            .map_err(|e| {
                ProviderError::new(
                    ProviderErrorKind::Unsupported,
                    format!("Offline inference task failed: {e}"),
                )
            })?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed_indic_dir() -> PathBuf {
        let app_data = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .expect("APPDATA env var should exist on Windows");
        let dir = app_data
            .join("com.akshar.desktop")
            .join("models")
            .join(INDIC_TRANSLITERATE_ID);
        let manifest = load_manifest().unwrap();
        let entry = manifest
            .into_iter()
            .find(|m| m.id == INDIC_TRANSLITERATE_ID)
            .unwrap();
        assert!(
            is_model_installed_in_dir(&dir, &entry),
            "Indic-Transliterate must be downloaded at {} to run offline inference tests",
            dir.display()
        );
        dir.join("onnx_model")
    }

    #[test]
    fn split_text_runs_preserves_devanagari_virama_and_punctuation() {
        let runs = split_text_runs("Namaste, नमस्ते! kaise ho?");
        let words: Vec<&str> = runs
            .iter()
            .filter(|(w, _)| *w)
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(words, vec!["Namaste", "नमस्ते", "kaise", "ho"]);
        let reconstructed: String = runs.into_iter().map(|(_, s)| s).collect();
        assert_eq!(reconstructed, "Namaste, नमस्ते! kaise ho?");
    }

    #[test]
    fn missing_model_returns_download_prompt() {
        let temp_empty = std::env::temp_dir().join("akshar_no_models_test");
        let _ = fs::create_dir_all(&temp_empty);
        let provider = OfflineIndicProvider::new(temp_empty.clone(), OfflineEngineCache::default());
        let err = provider
            .convert_sync("kaise ho", "en-IN", "hi-IN", ConversionMode::Transliterate)
            .unwrap_err();
        assert_eq!(
            err.message,
            "Download a model in Settings → Offline Models."
        );
        let _ = fs::remove_dir_all(&temp_empty);
    }

    #[test]
    fn indic_transliterate_hinglish_and_reverse_samples() {
        let onnx_dir = installed_indic_dir();
        let mut engine = IndicEngine::load(&onnx_dir).expect("IndicEngine should load ONNX");

        let samples = [
            ("kaise ho", "en-hi"),
            ("mujhe chai chahiye", "en-hi"),
            ("namaste", "en-hi"),
            ("hello", "en-hi"),
            ("नमस्ते", "hi-en"),
        ];

        for (input, dir) in samples {
            let out = engine
                .transliterate(input, dir)
                .expect("transliteration should succeed");
            println!("INDIC_SAMPLE | {dir} | {input} -> {out}");
            assert!(!out.trim().is_empty(), "empty output for {input}");
            assert_ne!(out, input, "output unchanged for {input}");
        }
    }
}
