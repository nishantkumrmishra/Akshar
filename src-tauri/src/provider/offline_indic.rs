use crate::models::{is_model_installed_in_dir, load_manifest};
use crate::provider::indictrans2::{IndicTransEngine, INDICTRANS2_EN_HI_ID, INDICTRANS2_HI_EN_ID};
use crate::provider::indictrans2_text;
use crate::provider::opus_mt::{OpusMtEngine, OPUS_MT_EN_HI_ID, OPUS_MT_HI_EN_ID};
use crate::provider::{
    BoxFuture, ConversionMode, ConvertResponse, ProviderError, ProviderErrorKind, TextProvider,
};
use crate::settings::{AppSettings, ConversionTask};
use crate::specs::detect_system_specs;
use crate::voice::moonshine::{MoonshineEngine, MOONSHINE_BASE_ID};
use crate::voice::whisper::{WhisperEngine, WHISPER_BASE_ID, WHISPER_SMALL_ID, WHISPER_TINY_ID};
use ort::environment::Environment;
use ort::logging::LogLevel;
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

pub const INDIC_TRANSLITERATE_ID: &str = "indic-transliterate-onnx";
pub const OFFLINE_MODEL_STATUS_EVENT: &str = "offline-model-status";
const IDLE_UNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const IDLE_REAPER_INTERVAL: Duration = Duration::from_secs(30);

const DEFAULT_BEAM_SIZE: usize = 4;
const DEFAULT_LENGTH_PENALTY: f64 = 1.0;
const WORD_BATCH_LIMIT: usize = 32;
const MAX_DECODE_STEPS: usize = 192;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineModelStatusEvent {
    pub model_id: String,
    pub state: String,
}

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

pub fn get_ort_env() -> Result<&'static Environment, String> {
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

fn emit_model_status_handle(app: Option<&AppHandle>, model_id: &str, state: &str) {
    if let Some(handle) = app {
        let _ = handle.emit(
            OFFLINE_MODEL_STATUS_EVENT,
            OfflineModelStatusEvent {
                model_id: model_id.to_string(),
                state: state.to_string(),
            },
        );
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

struct CachedIndicEngine {
    engine: IndicEngine,
    last_used: Instant,
}

struct CachedIndicTransEngine {
    engine: IndicTransEngine,
    last_used: Instant,
}

struct CachedOpusMtEngine {
    engine: OpusMtEngine,
    last_used: Instant,
}

pub struct CachedWhisperEngine {
    pub engine: WhisperEngine,
    pub last_used: Instant,
}

pub struct CachedMoonshineEngine {
    pub engine: MoonshineEngine,
    pub last_used: Instant,
}

#[derive(Default, Clone)]
pub struct OfflineEngineCache {
    indic: Arc<Mutex<Option<CachedIndicEngine>>>,
    indic_hi_en: Arc<Mutex<Option<CachedIndicTransEngine>>>,
    indic_en_hi: Arc<Mutex<Option<CachedIndicTransEngine>>>,
    opus_hi_en: Arc<Mutex<Option<CachedOpusMtEngine>>>,
    opus_en_hi: Arc<Mutex<Option<CachedOpusMtEngine>>>,
    whisper: Arc<Mutex<Option<(String, CachedWhisperEngine)>>>,
    moonshine: Arc<Mutex<Option<(String, CachedMoonshineEngine)>>>,
    reaper_started: Arc<AtomicBool>,
}

impl OfflineEngineCache {
    pub fn whisper_slot(&self) -> &Arc<Mutex<Option<(String, CachedWhisperEngine)>>> {
        &self.whisper
    }

    pub fn moonshine_slot(&self) -> &Arc<Mutex<Option<(String, CachedMoonshineEngine)>>> {
        &self.moonshine
    }

    pub fn invalidate_model(&self, model_id: &str) {
        match model_id {
            INDIC_TRANSLITERATE_ID => {
                if let Ok(mut guard) = self.indic.lock() {
                    *guard = None;
                }
            }
            INDICTRANS2_HI_EN_ID => {
                if let Ok(mut guard) = self.indic_hi_en.lock() {
                    *guard = None;
                }
            }
            INDICTRANS2_EN_HI_ID => {
                if let Ok(mut guard) = self.indic_en_hi.lock() {
                    *guard = None;
                }
            }
            OPUS_MT_HI_EN_ID => {
                if let Ok(mut guard) = self.opus_hi_en.lock() {
                    *guard = None;
                }
            }
            OPUS_MT_EN_HI_ID => {
                if let Ok(mut guard) = self.opus_en_hi.lock() {
                    *guard = None;
                }
            }
            WHISPER_TINY_ID | WHISPER_BASE_ID | WHISPER_SMALL_ID => {
                if let Ok(mut guard) = self.whisper.lock() {
                    if guard.as_ref().map(|(id, _)| id.as_str()) == Some(model_id) {
                        *guard = None;
                    }
                }
            }
            MOONSHINE_BASE_ID => {
                if let Ok(mut guard) = self.moonshine.lock() {
                    if guard.as_ref().map(|(id, _)| id.as_str()) == Some(model_id) {
                        *guard = None;
                    }
                }
            }
            _ => {}
        }
    }

    /// Pre-loads Whisper (and any active post-STT translation/transliteration model) on a
    /// background thread while the user is speaking so post-stop transcription feels immediate.
    pub fn prewarm_for_voice(
        &self,
        base_dir: PathBuf,
        voice_model_id: String,
        secondary_model_ids: Vec<String>,
        app: Option<AppHandle>,
    ) {
        self.start_idle_reaper(app.clone());
        let cache = self.clone();
        let _ = std::thread::Builder::new()
            .name("akshar-voice-prewarm".to_string())
            .spawn(move || {
                let Ok(env) = get_ort_env() else {
                    return;
                };

                if is_model_installed_at(&base_dir, &voice_model_id) {
                    if voice_model_id == MOONSHINE_BASE_ID {
                        if let Ok(mut guard) = cache.moonshine.lock() {
                            let needs_load = guard
                                .as_ref()
                                .map(|(loaded_id, _)| loaded_id.as_str() != voice_model_id)
                                .unwrap_or(true);
                            if needs_load {
                                *guard = None;
                                emit_model_status_handle(app.as_ref(), &voice_model_id, "loading");
                                let model_dir = base_dir.join(&voice_model_id);
                                match MoonshineEngine::load(&model_dir, env) {
                                    Ok(engine) => {
                                        *guard = Some((
                                            voice_model_id.clone(),
                                            CachedMoonshineEngine {
                                                engine,
                                                last_used: Instant::now(),
                                            },
                                        ));
                                        emit_model_status_handle(
                                            app.as_ref(),
                                            &voice_model_id,
                                            "ready",
                                        );
                                    }
                                    Err(_) => {
                                        emit_model_status_handle(
                                            app.as_ref(),
                                            &voice_model_id,
                                            "unloaded",
                                        );
                                    }
                                }
                            }
                        }
                    } else if let Ok(mut guard) = cache.whisper.lock() {
                        let needs_load = guard
                            .as_ref()
                            .map(|(loaded_id, _)| loaded_id.as_str() != voice_model_id)
                            .unwrap_or(true);
                        if needs_load {
                            *guard = None;
                            emit_model_status_handle(app.as_ref(), &voice_model_id, "loading");
                            let model_dir = base_dir.join(&voice_model_id);
                            match WhisperEngine::load(&model_dir, env) {
                                Ok(engine) => {
                                    *guard = Some((
                                        voice_model_id.clone(),
                                        CachedWhisperEngine {
                                            engine,
                                            last_used: Instant::now(),
                                        },
                                    ));
                                    emit_model_status_handle(
                                        app.as_ref(),
                                        &voice_model_id,
                                        "ready",
                                    );
                                }
                                Err(_) => {
                                    emit_model_status_handle(
                                        app.as_ref(),
                                        &voice_model_id,
                                        "unloaded",
                                    );
                                }
                            }
                        }
                    }
                }

                for model_id in secondary_model_ids {
                    if !is_model_installed_at(&base_dir, &model_id) {
                        continue;
                    }
                    let model_dir = base_dir.join(&model_id);
                    match model_id.as_str() {
                        INDIC_TRANSLITERATE_ID => {
                            if let Ok(mut guard) = cache.indic.lock() {
                                if guard.is_none() {
                                    emit_model_status_handle(app.as_ref(), &model_id, "loading");
                                    match IndicEngine::load(&model_dir.join("onnx_model")) {
                                        Ok(engine) => {
                                            *guard = Some(CachedIndicEngine {
                                                engine,
                                                last_used: Instant::now(),
                                            });
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "ready",
                                            );
                                        }
                                        Err(_) => {
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "unloaded",
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        INDICTRANS2_HI_EN_ID => {
                            if let Ok(mut guard) = cache.indic_hi_en.lock() {
                                if guard.is_none() {
                                    emit_model_status_handle(app.as_ref(), &model_id, "loading");
                                    match IndicTransEngine::load(&model_dir, env) {
                                        Ok(engine) => {
                                            *guard = Some(CachedIndicTransEngine {
                                                engine,
                                                last_used: Instant::now(),
                                            });
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "ready",
                                            );
                                        }
                                        Err(_) => {
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "unloaded",
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        INDICTRANS2_EN_HI_ID => {
                            if let Ok(mut guard) = cache.indic_en_hi.lock() {
                                if guard.is_none() {
                                    emit_model_status_handle(app.as_ref(), &model_id, "loading");
                                    match IndicTransEngine::load(&model_dir, env) {
                                        Ok(engine) => {
                                            *guard = Some(CachedIndicTransEngine {
                                                engine,
                                                last_used: Instant::now(),
                                            });
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "ready",
                                            );
                                        }
                                        Err(_) => {
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "unloaded",
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        OPUS_MT_HI_EN_ID => {
                            if let Ok(mut guard) = cache.opus_hi_en.lock() {
                                if guard.is_none() {
                                    emit_model_status_handle(app.as_ref(), &model_id, "loading");
                                    match OpusMtEngine::load(&model_dir, env) {
                                        Ok(engine) => {
                                            *guard = Some(CachedOpusMtEngine {
                                                engine,
                                                last_used: Instant::now(),
                                            });
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "ready",
                                            );
                                        }
                                        Err(_) => {
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "unloaded",
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        OPUS_MT_EN_HI_ID => {
                            if let Ok(mut guard) = cache.opus_en_hi.lock() {
                                if guard.is_none() {
                                    emit_model_status_handle(app.as_ref(), &model_id, "loading");
                                    match OpusMtEngine::load(&model_dir, env) {
                                        Ok(engine) => {
                                            *guard = Some(CachedOpusMtEngine {
                                                engine,
                                                last_used: Instant::now(),
                                            });
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "ready",
                                            );
                                        }
                                        Err(_) => {
                                            emit_model_status_handle(
                                                app.as_ref(),
                                                &model_id,
                                                "unloaded",
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            });
    }

    pub fn evict_if_idle(&self, max_idle: Duration) -> Vec<String> {
        let mut unloaded = Vec::new();

        macro_rules! check_slot {
            ($slot:expr, $id:expr) => {
                if let Ok(mut guard) = $slot.try_lock() {
                    if let Some(cached) = guard.as_ref() {
                        if cached.last_used.elapsed() >= max_idle {
                            *guard = None;
                            unloaded.push($id.to_string());
                        }
                    }
                }
            };
        }

        check_slot!(self.indic, INDIC_TRANSLITERATE_ID);
        check_slot!(self.indic_hi_en, INDICTRANS2_HI_EN_ID);
        check_slot!(self.indic_en_hi, INDICTRANS2_EN_HI_ID);
        check_slot!(self.opus_hi_en, OPUS_MT_HI_EN_ID);
        check_slot!(self.opus_en_hi, OPUS_MT_EN_HI_ID);

        if let Ok(mut guard) = self.whisper.try_lock() {
            if let Some((id, cached)) = guard.as_ref() {
                if cached.last_used.elapsed() >= max_idle {
                    let evicted_id = id.clone();
                    *guard = None;
                    unloaded.push(evicted_id);
                }
            }
        }

        if let Ok(mut guard) = self.moonshine.try_lock() {
            if let Some((id, cached)) = guard.as_ref() {
                if cached.last_used.elapsed() >= max_idle {
                    let evicted_id = id.clone();
                    *guard = None;
                    unloaded.push(evicted_id);
                }
            }
        }

        unloaded
    }

    pub fn start_idle_reaper(&self, app: Option<AppHandle>) {
        if self
            .reaper_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let cache = self.clone();
        let _ = std::thread::Builder::new()
            .name("akshar-idle-unload".to_string())
            .spawn(move || loop {
                std::thread::sleep(IDLE_REAPER_INTERVAL);
                let unloaded = cache.evict_if_idle(IDLE_UNLOAD_TIMEOUT);
                if let Some(ref handle) = app {
                    for model_id in unloaded {
                        let _ = handle.emit(
                            OFFLINE_MODEL_STATUS_EVENT,
                            OfflineModelStatusEvent {
                                model_id,
                                state: "unloaded".to_string(),
                            },
                        );
                    }
                }
            });
    }
}

pub fn secondary_models_for_voice_task(base_dir: &Path, settings: &AppSettings) -> Vec<String> {
    match settings.task {
        ConversionTask::EnglishToHindi => {
            vec![resolve_translate_model(base_dir, settings, "en-hi")
                .0
                .to_string()]
        }
        ConversionTask::HindiToEnglish => {
            vec![resolve_translate_model(base_dir, settings, "hi-en")
                .0
                .to_string()]
        }
        ConversionTask::HindiToHinglish => vec![INDIC_TRANSLITERATE_ID.to_string()],
        ConversionTask::HinglishToEnglish => vec![
            INDIC_TRANSLITERATE_ID.to_string(),
            resolve_translate_model(base_dir, settings, "hi-en")
                .0
                .to_string(),
        ],
        ConversionTask::HinglishToHindi
        | ConversionTask::EnglishDictate
        | ConversionTask::EnglishDictateRaw => Vec::new(),
    }
}

pub fn is_model_installed_at(base_dir: &Path, model_id: &str) -> bool {
    let Ok(manifest) = load_manifest() else {
        return false;
    };
    let Some(entry) = manifest.into_iter().find(|m| m.id == model_id) else {
        return false;
    };
    is_model_installed_in_dir(&base_dir.join(model_id), &entry)
}

pub fn resolve_translate_model(
    base_dir: &Path,
    settings: &AppSettings,
    direction: &str,
) -> (&'static str, bool) {
    let (opus_id, it2_id, explicit) = if direction == "en-hi" {
        (
            OPUS_MT_EN_HI_ID,
            INDICTRANS2_EN_HI_ID,
            settings.selected_en_hi_model.as_deref(),
        )
    } else {
        (
            OPUS_MT_HI_EN_ID,
            INDICTRANS2_HI_EN_ID,
            settings.selected_hi_en_model.as_deref(),
        )
    };

    if let Some(sel) = explicit {
        if sel == opus_id {
            return (opus_id, is_model_installed_at(base_dir, opus_id));
        }
        if sel == it2_id {
            return (it2_id, is_model_installed_at(base_dir, it2_id));
        }
    }

    let opus_ok = is_model_installed_at(base_dir, opus_id);
    let it2_ok = is_model_installed_at(base_dir, it2_id);
    let prefer_it2 = detect_system_specs().tier == "high";

    if opus_ok && it2_ok {
        let chosen = if prefer_it2 { it2_id } else { opus_id };
        (chosen, true)
    } else if opus_ok {
        (opus_id, true)
    } else if it2_ok {
        (it2_id, true)
    } else {
        let chosen = if prefer_it2 { it2_id } else { opus_id };
        (chosen, false)
    }
}

pub fn resolve_voice_model(base_dir: &Path, settings: &AppSettings) -> (&'static str, bool) {
    let selected_id = settings
        .selected_voice_model
        .as_deref()
        .and_then(|sel| match sel {
            WHISPER_TINY_ID => Some(WHISPER_TINY_ID),
            WHISPER_BASE_ID => Some(WHISPER_BASE_ID),
            WHISPER_SMALL_ID => Some(WHISPER_SMALL_ID),
            _ => None,
        });
    if let Some(id) = selected_id {
        if is_model_installed_at(base_dir, id) {
            return (id, true);
        }
    }

    let specs = detect_system_specs();
    let preferred: [&'static str; 3] = match specs.tier.as_str() {
        "low" => [WHISPER_TINY_ID, WHISPER_BASE_ID, WHISPER_SMALL_ID],
        "mid" => [WHISPER_BASE_ID, WHISPER_TINY_ID, WHISPER_SMALL_ID],
        _ => [WHISPER_SMALL_ID, WHISPER_BASE_ID, WHISPER_TINY_ID],
    };

    for &id in &preferred {
        if is_model_installed_at(base_dir, id) {
            return (id, true);
        }
    }

    (selected_id.unwrap_or(preferred[0]), false)
}

pub fn resolve_fast_english_voice_model(base_dir: &Path, settings: &AppSettings) -> (&'static str, bool) {
    if is_model_installed_at(base_dir, MOONSHINE_BASE_ID) {
        return (MOONSHINE_BASE_ID, true);
    }
    let (whisper_id, whisper_ok) = resolve_voice_model(base_dir, settings);
    if whisper_ok {
        return (whisper_id, true);
    }
    (MOONSHINE_BASE_ID, false)
}

pub struct OfflineIndicProvider {
    models_base_dir: PathBuf,
    cache: OfflineEngineCache,
    app: Option<AppHandle>,
}

impl OfflineIndicProvider {
    pub fn new(models_base_dir: PathBuf, cache: OfflineEngineCache) -> Self {
        Self {
            models_base_dir,
            cache,
            app: None,
        }
    }

    pub fn with_app(mut self, app: Option<AppHandle>) -> Self {
        self.app = app;
        self
    }

    pub fn is_model_installed(&self, model_id: &str) -> bool {
        is_model_installed_at(&self.models_base_dir, model_id)
    }

    pub fn is_transliterate_installed(&self) -> bool {
        self.is_model_installed(INDIC_TRANSLITERATE_ID)
    }

    pub fn model_display_name(model_id: &str) -> &'static str {
        match model_id {
            INDIC_TRANSLITERATE_ID => "Indic-Transliterate",
            INDICTRANS2_HI_EN_ID => "IndicTrans2 HI → EN",
            INDICTRANS2_EN_HI_ID => "IndicTrans2 EN → HI",
            OPUS_MT_HI_EN_ID => "OPUS-MT HI → EN",
            OPUS_MT_EN_HI_ID => "OPUS-MT EN → HI",
            WHISPER_TINY_ID => "Whisper Tiny INT8",
            WHISPER_BASE_ID => "Whisper Base INT8",
            WHISPER_SMALL_ID => "Whisper Small INT8",
            MOONSHINE_BASE_ID => "Moonshine Base EN INT8",
            _ => "Offline Model",
        }
    }

    fn emit_model_status(&self, model_id: &str, state: &str) {
        emit_model_status_handle(self.app.as_ref(), model_id, state);
    }

    fn transliterate_sync(
        &self,
        text: &str,
        from: &str,
        to: &str,
    ) -> Result<ConvertResponse, ProviderError> {
        if !self.is_transliterate_installed() {
            return Err(ProviderError::new(
                ProviderErrorKind::ModelNotInstalled,
                format!(
                    "Missing offline model: {}. Download it to use offline transliteration.",
                    Self::model_display_name(INDIC_TRANSLITERATE_ID)
                ),
            ));
        }

        self.cache.start_idle_reaper(self.app.clone());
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
            self.emit_model_status(INDIC_TRANSLITERATE_ID, "loading");
            match IndicEngine::load(&onnx_dir) {
                Ok(engine) => {
                    *guard = Some(CachedIndicEngine {
                        engine,
                        last_used: Instant::now(),
                    });
                    self.emit_model_status(INDIC_TRANSLITERATE_ID, "ready");
                }
                Err(e) => {
                    self.emit_model_status(INDIC_TRANSLITERATE_ID, "unloaded");
                    return Err(ProviderError::new(ProviderErrorKind::Unsupported, e));
                }
            }
        }

        let cached = guard.as_mut().expect("engine initialized above");
        cached.last_used = Instant::now();
        let output = cached
            .engine
            .transliterate(text, &direction)
            .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
        cached.last_used = Instant::now();

        Ok(ConvertResponse {
            output,
            provider_used: "offline-indic-transliterate".to_string(),
            chunk_count: 1,
            intermediate_hindi: None,
            contains_url_or_email: false,
        })
    }

    fn translate_with_model_sync(
        &self,
        text: &str,
        direction: &str,
        model_id: &str,
    ) -> Result<ConvertResponse, ProviderError> {
        let dir_label = if direction == "en-hi" {
            "English → Hindi"
        } else {
            "Hindi → English"
        };

        if !self.is_model_installed(model_id) {
            return Err(ProviderError::new(
                ProviderErrorKind::ModelNotInstalled,
                format!(
                    "Missing offline model: {}. Download it to use offline {dir_label} translation.",
                    Self::model_display_name(model_id)
                ),
            ));
        }

        self.cache.start_idle_reaper(self.app.clone());
        let model_dir = self.models_base_dir.join(model_id);
        let env =
            get_ort_env().map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;

        let (raw_output, chunk_count, provider_used) = match model_id {
            INDICTRANS2_HI_EN_ID => {
                let mut guard = self.cache.indic_hi_en.lock().map_err(|_| {
                    ProviderError::new(
                        ProviderErrorKind::Unsupported,
                        "Offline translation engine lock poisoned.",
                    )
                })?;
                if guard.is_none() {
                    self.emit_model_status(INDICTRANS2_HI_EN_ID, "loading");
                    match IndicTransEngine::load(&model_dir, env) {
                        Ok(engine) => {
                            *guard = Some(CachedIndicTransEngine {
                                engine,
                                last_used: Instant::now(),
                            });
                            self.emit_model_status(INDICTRANS2_HI_EN_ID, "ready");
                        }
                        Err(e) => {
                            self.emit_model_status(INDICTRANS2_HI_EN_ID, "unloaded");
                            return Err(ProviderError::new(ProviderErrorKind::Unsupported, e));
                        }
                    }
                }
                let cached = guard.as_mut().expect("engine initialized");
                cached.last_used = Instant::now();
                let (out, chunks) = cached
                    .engine
                    .translate(text, "hin_Deva", "eng_Latn")
                    .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
                cached.last_used = Instant::now();
                (out, chunks, "offline-indictrans2")
            }
            INDICTRANS2_EN_HI_ID => {
                let mut guard = self.cache.indic_en_hi.lock().map_err(|_| {
                    ProviderError::new(
                        ProviderErrorKind::Unsupported,
                        "Offline translation engine lock poisoned.",
                    )
                })?;
                if guard.is_none() {
                    self.emit_model_status(INDICTRANS2_EN_HI_ID, "loading");
                    match IndicTransEngine::load(&model_dir, env) {
                        Ok(engine) => {
                            *guard = Some(CachedIndicTransEngine {
                                engine,
                                last_used: Instant::now(),
                            });
                            self.emit_model_status(INDICTRANS2_EN_HI_ID, "ready");
                        }
                        Err(e) => {
                            self.emit_model_status(INDICTRANS2_EN_HI_ID, "unloaded");
                            return Err(ProviderError::new(ProviderErrorKind::Unsupported, e));
                        }
                    }
                }
                let cached = guard.as_mut().expect("engine initialized");
                cached.last_used = Instant::now();
                let (out, chunks) = cached
                    .engine
                    .translate(text, "eng_Latn", "hin_Deva")
                    .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
                cached.last_used = Instant::now();
                (out, chunks, "offline-indictrans2")
            }
            OPUS_MT_HI_EN_ID => {
                let mut guard = self.cache.opus_hi_en.lock().map_err(|_| {
                    ProviderError::new(
                        ProviderErrorKind::Unsupported,
                        "Offline OPUS-MT HI->EN engine lock poisoned.",
                    )
                })?;
                if guard.is_none() {
                    self.emit_model_status(OPUS_MT_HI_EN_ID, "loading");
                    match OpusMtEngine::load(&model_dir, env) {
                        Ok(engine) => {
                            *guard = Some(CachedOpusMtEngine {
                                engine,
                                last_used: Instant::now(),
                            });
                            self.emit_model_status(OPUS_MT_HI_EN_ID, "ready");
                        }
                        Err(e) => {
                            self.emit_model_status(OPUS_MT_HI_EN_ID, "unloaded");
                            return Err(ProviderError::new(ProviderErrorKind::Unsupported, e));
                        }
                    }
                }
                let cached = guard.as_mut().expect("engine initialized");
                cached.last_used = Instant::now();
                let (out, chunks) = cached
                    .engine
                    .translate(text)
                    .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
                cached.last_used = Instant::now();
                (out, chunks, "offline-opus-mt")
            }
            OPUS_MT_EN_HI_ID => {
                let mut guard = self.cache.opus_en_hi.lock().map_err(|_| {
                    ProviderError::new(
                        ProviderErrorKind::Unsupported,
                        "Offline OPUS-MT EN->HI engine lock poisoned.",
                    )
                })?;
                if guard.is_none() {
                    self.emit_model_status(OPUS_MT_EN_HI_ID, "loading");
                    match OpusMtEngine::load(&model_dir, env) {
                        Ok(engine) => {
                            *guard = Some(CachedOpusMtEngine {
                                engine,
                                last_used: Instant::now(),
                            });
                            self.emit_model_status(OPUS_MT_EN_HI_ID, "ready");
                        }
                        Err(e) => {
                            self.emit_model_status(OPUS_MT_EN_HI_ID, "unloaded");
                            return Err(ProviderError::new(ProviderErrorKind::Unsupported, e));
                        }
                    }
                }
                let cached = guard.as_mut().expect("engine initialized");
                cached.last_used = Instant::now();
                let (out, chunks) = cached
                    .engine
                    .translate(text)
                    .map_err(|e| ProviderError::new(ProviderErrorKind::Unsupported, e))?;
                cached.last_used = Instant::now();
                (out, chunks, "offline-opus-mt")
            }
            other => {
                return Err(ProviderError::new(
                    ProviderErrorKind::Unsupported,
                    format!("Unsupported translation model: {other}"),
                ));
            }
        };

        let output = if direction == "en-hi" {
            indictrans2_text::postprocess_en_hi_greetings(text, &raw_output)
        } else {
            raw_output
        };

        Ok(ConvertResponse {
            output,
            provider_used: provider_used.to_string(),
            chunk_count: chunk_count.max(1),
            intermediate_hindi: None,
            contains_url_or_email: indictrans2_text::contains_url_or_email(text),
        })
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
                let defaults = AppSettings::default();
                let direction = if from == "hi-IN" && to == "en-IN" {
                    "hi-en"
                } else if from == "en-IN" && to == "hi-IN" {
                    "en-hi"
                } else {
                    return Err(ProviderError::new(
                        ProviderErrorKind::Unsupported,
                        format!("Unsupported offline translation pair: {from} -> {to}"),
                    ));
                };
                let (model_id, _) =
                    resolve_translate_model(&self.models_base_dir, &defaults, direction);
                self.translate_with_model_sync(text, direction, model_id)
            }
            ConversionMode::Transliterate => self.transliterate_sync(text, from, to),
        }
    }

    pub async fn translate_with_settings(
        &self,
        text: &str,
        direction: &str,
        settings: &AppSettings,
    ) -> Result<ConvertResponse, ProviderError> {
        let (model_id, _) = resolve_translate_model(&self.models_base_dir, settings, direction);
        let base_dir = self.models_base_dir.clone();
        let cache = self.cache.clone();
        let app = self.app.clone();
        let text_owned = text.to_string();
        let dir_owned = direction.to_string();
        let model_owned = model_id.to_string();
        tauri::async_runtime::spawn_blocking(move || {
            let provider = OfflineIndicProvider::new(base_dir, cache).with_app(app);
            provider.translate_with_model_sync(&text_owned, &dir_owned, &model_owned)
        })
        .await
        .map_err(|e| {
            ProviderError::new(
                ProviderErrorKind::Unsupported,
                format!("Offline translation task failed: {e}"),
            )
        })?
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
        let app = self.app.clone();
        let text_owned = text.to_string();
        let from_owned = from.to_string();
        let to_owned = to.to_string();
        Box::pin(async move {
            tauri::async_runtime::spawn_blocking(move || {
                let provider = OfflineIndicProvider::new(base_dir, cache).with_app(app);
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
        assert!(err.message.contains("Indic-Transliterate"));

        let err_hi_en = provider
            .translate_with_model_sync("नमस्ते", "hi-en", INDICTRANS2_HI_EN_ID)
            .unwrap_err();
        assert!(err_hi_en.message.contains("IndicTrans2 HI → EN"));

        let err_en_hi = provider
            .translate_with_model_sync("hello", "en-hi", OPUS_MT_EN_HI_ID)
            .unwrap_err();
        assert!(err_en_hi.message.contains("OPUS-MT EN → HI"));

        let _ = fs::remove_dir_all(&temp_empty);
    }

    #[test]
    fn indic_transliterate_hinglish_and_reverse_samples() {
        let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) else {
            return;
        };
        let dir = app_data
            .join("com.akshar.desktop")
            .join("models")
            .join(INDIC_TRANSLITERATE_ID);
        let manifest = load_manifest().unwrap();
        let entry = manifest
            .into_iter()
            .find(|m| m.id == INDIC_TRANSLITERATE_ID)
            .unwrap();
        if !is_model_installed_in_dir(&dir, &entry) {
            println!("SKIP indic_transliterate test: model not installed locally");
            return;
        }
        let onnx_dir = dir.join("onnx_model");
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
