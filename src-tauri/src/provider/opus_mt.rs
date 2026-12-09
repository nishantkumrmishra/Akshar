use crate::provider::indictrans2::{
    has_repeating_tail_cycle, load_tokenizer, reorder_kv_cache_f32, select_top_beam_tokens,
    trim_repeating_tail_cycle, TRANSLATE_BEAM_SIZE, TRANSLATE_LENGTH_PENALTY,
};
use crate::provider::indictrans2_text;
use ort::environment::Environment;
use ort::logging::LogLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use serde::Deserialize;
use std::borrow::Cow;
use std::fs;
use std::path::Path;
use tokenizers::pipeline::{EncodeOptions, Tokenizer};

pub const OPUS_MT_EN_HI_ID: &str = "opus-mt-en-hi-onnx";
pub const OPUS_MT_HI_EN_ID: &str = "opus-mt-hi-en-onnx";

#[derive(Debug, Deserialize)]
struct OpusMtConfig {
    #[serde(default = "default_d_model")]
    d_model: usize,
    #[serde(default = "default_heads")]
    decoder_attention_heads: usize,
    #[serde(default = "default_layers")]
    decoder_layers: usize,
    #[serde(default = "default_start_or_pad")]
    decoder_start_token_id: i64,
    #[serde(default)]
    eos_token_id: i64,
    #[serde(default = "default_start_or_pad")]
    pad_token_id: i64,
    #[serde(default = "default_vocab_size")]
    vocab_size: usize,
    #[serde(default = "default_max_pos")]
    max_position_embeddings: usize,
}

#[derive(Debug, Deserialize, Default)]
struct OpusMtGenConfig {
    decoder_start_token_id: Option<i64>,
    eos_token_id: Option<i64>,
    pad_token_id: Option<i64>,
    max_length: Option<usize>,
}

fn default_d_model() -> usize {
    512
}
fn default_heads() -> usize {
    8
}
fn default_layers() -> usize {
    6
}
fn default_start_or_pad() -> i64 {
    61949
}
fn default_vocab_size() -> usize {
    61950
}
fn default_max_pos() -> usize {
    512
}

pub struct OpusMtEngine {
    encoder: Session,
    decoder: Session,
    tokenizer: Tokenizer,
    decoder_start_id: i64,
    eos_id: i64,
    pad_id: i64,
    unk_id: u32,
    vocab_size: usize,
    max_source_positions: usize,
    max_target_positions: usize,
    num_layers: usize,
    num_heads: usize,
    head_dim: usize,
    decoder_has_enc_mask: bool,
    decoder_has_enc_hidden: bool,
}

impl OpusMtEngine {
    pub fn load(model_dir: &Path, env: &Environment) -> Result<Self, String> {
        let cfg_raw = fs::read_to_string(model_dir.join("config.json"))
            .map_err(|e| format!("Failed to read config.json: {e}"))?;
        let cfg: OpusMtConfig = serde_json::from_str(&cfg_raw)
            .map_err(|e| format!("Failed to parse config.json: {e}"))?;

        let gen_cfg: OpusMtGenConfig =
            match fs::read_to_string(model_dir.join("generation_config.json")) {
                Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
                Err(_) => OpusMtGenConfig::default(),
            };

        let tokenizer = load_tokenizer(&model_dir.join("tokenizer.json"))?;
        let unk_id = tokenizer.token_to_id("<unk>").unwrap_or(1);
        let vocab_size = cfg.vocab_size.max(tokenizer.get_vocab_size(true));

        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4);

        let build_session = |rel_path: &str| -> Result<Session, String> {
            let full_path = model_dir.join(rel_path);
            Session::builder(env)
                .map_err(|e| format!("ONNX session builder failed for {rel_path}: {e}"))?
                .with_intra_threads(threads)
                .map_err(|e| format!("ONNX thread config failed for {rel_path}: {e}"))?
                .with_inter_threads(1)
                .map_err(|e| format!("ONNX inter-thread config failed for {rel_path}: {e}"))?
                .with_log_level(LogLevel::Error)
                .map_err(|e| format!("ONNX log level failed for {rel_path}: {e}"))?
                .commit_from_file(&full_path)
                .map_err(|e| format!("Failed to load {rel_path}: {e}"))
        };

        let encoder = build_session("onnx/encoder_model_quantized.onnx")?;
        let decoder = build_session("onnx/decoder_model_merged_quantized.onnx")?;

        let decoder_has_enc_mask = decoder
            .inputs()
            .iter()
            .any(|i| i.name() == "encoder_attention_mask");
        let decoder_has_enc_hidden = decoder
            .inputs()
            .iter()
            .any(|i| i.name() == "encoder_hidden_states");

        let mut inferred_layers = 0usize;
        for input in decoder.inputs() {
            let name = input.name();
            if name.starts_with("past_key_values.") && name.ends_with(".decoder.key") {
                inferred_layers += 1;
            }
        }
        let num_layers = if inferred_layers > 0 {
            inferred_layers
        } else {
            cfg.decoder_layers.max(1)
        };
        let num_heads = cfg.decoder_attention_heads.max(1);
        let head_dim = (cfg.d_model / num_heads).max(1);

        let max_source_positions = cfg.max_position_embeddings.clamp(16, 256);
        let max_target_positions = gen_cfg
            .max_length
            .unwrap_or(cfg.max_position_embeddings)
            .clamp(32, 256);

        Ok(Self {
            encoder,
            decoder,
            tokenizer,
            decoder_start_id: gen_cfg
                .decoder_start_token_id
                .unwrap_or(cfg.decoder_start_token_id),
            eos_id: gen_cfg.eos_token_id.unwrap_or(cfg.eos_token_id),
            pad_id: gen_cfg.pad_token_id.unwrap_or(cfg.pad_token_id),
            unk_id,
            vocab_size,
            max_source_positions,
            max_target_positions,
            num_layers,
            num_heads,
            head_dim,
            decoder_has_enc_mask,
            decoder_has_enc_hidden,
        })
    }

    fn count_encoded_tokens(&self, text: &str) -> Result<usize, String> {
        let mut encs = self
            .tokenizer
            .encode(text, &EncodeOptions::default())
            .wait()
            .map_err(|e| format!("OPUS-MT tokenizer encode failed: {e}"))?;
        Ok(encs.pop().map(|e| e.len() + 1).unwrap_or(1))
    }

    fn prepare_chunks_for_sentence(&self, sentence: &str) -> Result<Vec<String>, String> {
        let clean = indictrans2_text::normalize_punctuation(sentence);
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        if self.count_encoded_tokens(&clean)? <= self.max_source_positions {
            return Ok(vec![clean]);
        }

        let words: Vec<&str> = clean.split_whitespace().collect();
        if words.len() <= 1 {
            return Ok(vec![clean]);
        }

        let mut out = Vec::new();
        let mut current = String::new();
        for word in words {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if self.count_encoded_tokens(&candidate)? <= self.max_source_positions {
                current = candidate;
            } else {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
                if self.count_encoded_tokens(word)? <= self.max_source_positions {
                    current = word.to_string();
                } else {
                    out.push(word.to_string());
                }
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
        Ok(out)
    }

    fn translate_chunk(&mut self, chunk: &str) -> Result<String, String> {
        let mut encs = self
            .tokenizer
            .encode(chunk, &EncodeOptions::default())
            .wait()
            .map_err(|e| format!("OPUS-MT source tokenization failed: {e}"))?;
        let encoding = encs
            .pop()
            .ok_or_else(|| "OPUS-MT tokenizer produced no encoding.".to_string())?;

        let mut input_ids: Vec<i64> = encoding
            .ids()
            .iter()
            .map(|t| {
                let id = t.id();
                if (id as usize) < self.vocab_size {
                    id as i64
                } else {
                    self.unk_id as i64
                }
            })
            .collect();

        if input_ids.last().copied() != Some(self.eos_id) {
            input_ids.push(self.eos_id);
        }
        if input_ids.len() > self.max_source_positions {
            input_ids.truncate(self.max_source_positions);
            if let Some(last) = input_ids.last_mut() {
                *last = self.eos_id;
            }
        }

        let src_len = input_ids.len().max(1);
        let attn_mask = vec![1i64; src_len];

        let enc_ids_tensor = Tensor::from_array((vec![1usize, src_len], input_ids))
            .map_err(|e| format!("Failed to build OPUS-MT encoder input_ids: {e}"))?;
        let enc_mask_for_enc = Tensor::from_array((vec![1usize, src_len], attn_mask.clone()))
            .map_err(|e| format!("Failed to build OPUS-MT encoder attention_mask: {e}"))?;

        let (enc_shape, enc_data) = {
            let enc_out = self
                .encoder
                .run(ort::inputs![
                    "input_ids" => enc_ids_tensor,
                    "attention_mask" => enc_mask_for_enc
                ])
                .map_err(|e| format!("OPUS-MT ONNX encoder failed: {e}"))?;
            let (shape, slice) = enc_out["last_hidden_state"]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract OPUS-MT encoder hidden state: {e}"))?;
            let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
            (dims, slice.to_vec())
        };

        if enc_shape.len() != 3 || enc_shape[0] != 1 {
            return Err(format!(
                "Unexpected OPUS-MT encoder output shape: {:?}",
                enc_shape
            ));
        }

        let enc_hidden_dim = enc_shape[2];
        let enc_hidden_tensor = Tensor::from_array((enc_shape, enc_data.clone()))
            .map_err(|e| format!("Failed to build OPUS-MT encoder hidden states tensor: {e}"))?;
        let enc_mask_tensor = Tensor::from_array((vec![1usize, src_len], attn_mask.clone()))
            .map_err(|e| format!("Failed to build OPUS-MT encoder_attention_mask tensor: {e}"))?;

        let max_new_tokens = (src_len * 3 + 24)
            .min(self.max_target_positions.saturating_sub(2))
            .max(16);

        let beams = TRANSLATE_BEAM_SIZE;

        // Step 0: single-batch prefill
        let mut step0_outputs = {
            let dec_ids_tensor = Tensor::from_array((vec![1usize, 1], vec![self.decoder_start_id]))
                .map_err(|e| format!("Failed to build OPUS-MT decoder input_ids: {e}"))?;
            let use_cache_tensor = Tensor::from_array((vec![1usize], vec![false]))
                .map_err(|e| format!("Failed to build OPUS-MT use_cache_branch: {e}"))?;

            let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                Vec::with_capacity(4 + self.num_layers * 4);
            feed.push((
                Cow::Borrowed("input_ids"),
                SessionInputValue::from(dec_ids_tensor),
            ));
            if self.decoder_has_enc_hidden {
                feed.push((
                    Cow::Borrowed("encoder_hidden_states"),
                    SessionInputValue::from(&enc_hidden_tensor),
                ));
            }
            if self.decoder_has_enc_mask {
                feed.push((
                    Cow::Borrowed("encoder_attention_mask"),
                    SessionInputValue::from(&enc_mask_tensor),
                ));
            }
            feed.push((
                Cow::Borrowed("use_cache_branch"),
                SessionInputValue::from(use_cache_tensor),
            ));

            for i in 0..self.num_layers {
                for kind in [
                    "decoder.key",
                    "decoder.value",
                    "encoder.key",
                    "encoder.value",
                ] {
                    let empty_kv = Tensor::<f32>::from_array((
                        vec![1usize, self.num_heads, 0usize, self.head_dim],
                        Vec::new(),
                    ))
                    .map_err(|e| format!("Failed to build empty KV tensor: {e}"))?;
                    feed.push((
                        Cow::Owned(format!("past_key_values.{i}.{kind}")),
                        SessionInputValue::from(empty_kv),
                    ));
                }
            }

            self.decoder
                .run(feed)
                .map_err(|e| format!("OPUS-MT decoder step 0 failed: {e}"))?
        };

        let step0_top = {
            let (shape, logits_slice) = step0_outputs["logits"]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract OPUS-MT logits: {e}"))?;
            if shape.len() != 3 || shape[0] != 1 || shape[2] <= 0 {
                return Err(format!("Unexpected OPUS-MT logits shape: {:?}", shape));
            }
            let seq_t = shape[1] as usize;
            let vocab = shape[2] as usize;
            let row_start = (seq_t - 1) * vocab;
            let row_logits = &logits_slice[row_start..row_start + vocab];
            select_top_beam_tokens(row_logits, &[], self.pad_id, beams * 2)
        };

        let mut active_seqs: Vec<Vec<i64>> = Vec::with_capacity(beams);
        let mut active_scores: Vec<f32> = Vec::with_capacity(beams);
        let mut next_input_ids: Vec<i64> = Vec::with_capacity(beams);
        for &(tok, lp) in &step0_top {
            if tok == self.eos_id {
                continue;
            }
            active_seqs.push(vec![tok]);
            active_scores.push(lp);
            next_input_ids.push(tok);
            if active_seqs.len() == beams {
                break;
            }
        }

        let generated = if active_seqs.is_empty() {
            Vec::new()
        } else if max_new_tokens <= 1 {
            active_seqs.remove(0)
        } else {
            let active_beams = active_seqs.len();
            let zero_sources = vec![0usize; active_beams];

            let mut enc_kv_tiled: Vec<(String, Tensor<f32>)> =
                Vec::with_capacity(self.num_layers * 2);
            for i in 0..self.num_layers {
                for kind in ["encoder.key", "encoder.value"] {
                    let present_name = format!("present.{i}.{kind}");
                    let past_name = format!("past_key_values.{i}.{kind}");
                    let val = step0_outputs.remove(present_name.as_str()).ok_or_else(|| {
                        format!("OPUS-MT decoder missing KV output '{present_name}'")
                    })?;
                    let tiled = reorder_kv_cache_f32(&val, &zero_sources)?;
                    enc_kv_tiled.push((past_name, tiled));
                }
            }

            let mut dec_kv_cache: Vec<(String, DynValue)> = Vec::with_capacity(self.num_layers * 2);
            for i in 0..self.num_layers {
                for kind in ["decoder.key", "decoder.value"] {
                    let present_name = format!("present.{i}.{kind}");
                    let past_name = format!("past_key_values.{i}.{kind}");
                    let val = step0_outputs.remove(present_name.as_str()).ok_or_else(|| {
                        format!("OPUS-MT decoder missing KV output '{present_name}'")
                    })?;
                    let tiled = reorder_kv_cache_f32(&val, &zero_sources)?;
                    dec_kv_cache.push((past_name, tiled.into_dyn()));
                }
            }
            drop(step0_outputs);

            let mut batched_hidden = Vec::with_capacity(active_beams * enc_data.len());
            let mut batched_mask = Vec::with_capacity(active_beams * src_len);
            for _ in 0..active_beams {
                batched_hidden.extend_from_slice(&enc_data);
                batched_mask.extend_from_slice(&attn_mask);
            }
            let enc_hidden_batched =
                Tensor::from_array((vec![active_beams, src_len, enc_hidden_dim], batched_hidden))
                    .map_err(|e| format!("Failed to build batched OPUS-MT encoder hidden: {e}"))?;
            let enc_mask_batched = Tensor::from_array((vec![active_beams, src_len], batched_mask))
                .map_err(|e| format!("Failed to build batched OPUS-MT encoder mask: {e}"))?;

            let mut completed: Vec<(Vec<i64>, f64)> = Vec::new();

            #[derive(Clone)]
            struct BeamCandidate {
                score: f32,
                source_beam: usize,
                token_id: i64,
            }

            for step in 1..max_new_tokens {
                let cur_beams = active_seqs.len();
                let dec_ids_tensor =
                    Tensor::from_array((vec![cur_beams, 1usize], next_input_ids.clone()))
                        .map_err(|e| format!("Failed to build OPUS-MT decoder input_ids: {e}"))?;
                let use_cache_tensor = Tensor::from_array((vec![1usize], vec![true]))
                    .map_err(|e| format!("Failed to build OPUS-MT use_cache_branch: {e}"))?;

                let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                    Vec::with_capacity(4 + dec_kv_cache.len() + enc_kv_tiled.len());
                feed.push((
                    Cow::Borrowed("input_ids"),
                    SessionInputValue::from(dec_ids_tensor),
                ));
                if self.decoder_has_enc_hidden {
                    feed.push((
                        Cow::Borrowed("encoder_hidden_states"),
                        SessionInputValue::from(&enc_hidden_batched),
                    ));
                }
                if self.decoder_has_enc_mask {
                    feed.push((
                        Cow::Borrowed("encoder_attention_mask"),
                        SessionInputValue::from(&enc_mask_batched),
                    ));
                }
                feed.push((
                    Cow::Borrowed("use_cache_branch"),
                    SessionInputValue::from(use_cache_tensor),
                ));
                for (name, val) in dec_kv_cache {
                    feed.push((Cow::Owned(name), SessionInputValue::from(val)));
                }
                for (name, val) in &enc_kv_tiled {
                    feed.push((Cow::Borrowed(name.as_str()), SessionInputValue::from(val)));
                }

                let mut outputs = self
                    .decoder
                    .run(feed)
                    .map_err(|e| format!("OPUS-MT decoder step {step} failed: {e}"))?;

                let mut all_cands: Vec<BeamCandidate> = Vec::with_capacity(cur_beams * beams * 2);
                {
                    let (shape, logits_slice) = outputs["logits"]
                        .try_extract_tensor::<f32>()
                        .map_err(|e| format!("Failed to extract OPUS-MT logits: {e}"))?;
                    if shape.len() != 3 || shape[0] as usize != cur_beams || shape[2] <= 0 {
                        return Err(format!("Unexpected OPUS-MT logits shape: {:?}", shape));
                    }
                    let seq_t = shape[1] as usize;
                    let vocab = shape[2] as usize;
                    for b in 0..cur_beams {
                        let row_start = (b * seq_t + (seq_t - 1)) * vocab;
                        let row_logits = &logits_slice[row_start..row_start + vocab];
                        let top = select_top_beam_tokens(
                            row_logits,
                            &active_seqs[b],
                            self.pad_id,
                            beams * 2,
                        );
                        for (tok, lp) in top {
                            all_cands.push(BeamCandidate {
                                score: active_scores[b] + lp,
                                source_beam: b,
                                token_id: tok,
                            });
                        }
                    }
                }

                all_cands.sort_by(|a, b| {
                    b.score
                        .partial_cmp(&a.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });

                let mut next_seqs: Vec<Vec<i64>> = Vec::with_capacity(beams);
                let mut next_scores: Vec<f32> = Vec::with_capacity(beams);
                let mut next_ids: Vec<i64> = Vec::with_capacity(beams);
                let mut source_beams: Vec<usize> = Vec::with_capacity(beams);

                for (rank, cand) in all_cands.into_iter().enumerate() {
                    if cand.token_id == self.eos_id {
                        if rank < beams || completed.len() < beams {
                            let mut finished_seq = active_seqs[cand.source_beam].clone();
                            if has_repeating_tail_cycle(&finished_seq) {
                                trim_repeating_tail_cycle(&mut finished_seq);
                            }
                            let norm = (cand.score as f64)
                                / (finished_seq.len().max(1) as f64).powf(TRANSLATE_LENGTH_PENALTY);
                            completed.push((finished_seq, norm));
                        }
                        continue;
                    }

                    let mut new_seq = active_seqs[cand.source_beam].clone();
                    new_seq.push(cand.token_id);
                    if has_repeating_tail_cycle(&new_seq) {
                        trim_repeating_tail_cycle(&mut new_seq);
                        let norm = (cand.score as f64)
                            / (new_seq.len().max(1) as f64).powf(TRANSLATE_LENGTH_PENALTY);
                        completed.push((new_seq, norm));
                        continue;
                    }

                    next_seqs.push(new_seq);
                    next_scores.push(cand.score);
                    next_ids.push(cand.token_id);
                    source_beams.push(cand.source_beam);

                    if next_seqs.len() == beams {
                        break;
                    }
                }

                active_seqs = next_seqs;
                active_scores = next_scores;
                next_input_ids = next_ids;

                if active_seqs.is_empty() || completed.len() >= beams {
                    break;
                }
                if step + 1 >= max_new_tokens {
                    break;
                }

                let mut next_dec = Vec::with_capacity(self.num_layers * 2);
                for i in 0..self.num_layers {
                    for kind in ["decoder.key", "decoder.value"] {
                        let present_name = format!("present.{i}.{kind}");
                        let past_name = format!("past_key_values.{i}.{kind}");
                        let val = outputs.remove(present_name.as_str()).ok_or_else(|| {
                            format!("OPUS-MT decoder missing KV output '{present_name}'")
                        })?;
                        let gathered = reorder_kv_cache_f32(&val, &source_beams)?;
                        next_dec.push((past_name, gathered.into_dyn()));
                    }
                }
                dec_kv_cache = next_dec;
            }

            if let Some((best_seq, _)) = completed
                .into_iter()
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            {
                best_seq
            } else {
                let mut fallback = active_seqs.into_iter().next().unwrap_or_default();
                if has_repeating_tail_cycle(&fallback) {
                    trim_repeating_tail_cycle(&mut fallback);
                }
                fallback
            }
        };

        let safe_ids: Vec<u32> = generated
            .into_iter()
            .filter_map(|id| u32::try_from(id).ok())
            .map(|id| {
                if (id as usize) < self.vocab_size {
                    id
                } else {
                    self.unk_id
                }
            })
            .collect();

        let decoded = self
            .tokenizer
            .decode(&safe_ids, true)
            .map_err(|e| format!("OPUS-MT token decode failed: {e}"))?;

        Ok(decoded.trim().to_string())
    }

    pub fn translate(&mut self, text: &str) -> Result<(String, usize), String> {
        if text.trim().is_empty() {
            return Ok((text.to_string(), 0));
        }

        let (leading, core, trailing) = crate::provider::split_whitespace_edges(text);
        let lines = indictrans2_text::split_preserving_newlines(core);
        let mut out_lines = Vec::with_capacity(lines.len());
        let mut chunk_count = 0usize;

        for line in lines {
            if line.trim().is_empty() {
                out_lines.push(line);
                continue;
            }
            let sentences = indictrans2_text::split_sentences(&line);
            let mut translated_sentences = Vec::with_capacity(sentences.len());
            for sentence in sentences {
                let chunks = self.prepare_chunks_for_sentence(sentence)?;
                for chunk in chunks {
                    chunk_count += 1;
                    let translated = self.translate_chunk(&chunk)?;
                    if !translated.is_empty() {
                        translated_sentences.push(translated);
                    }
                }
            }
            out_lines.push(translated_sentences.join(" "));
        }

        let joined = out_lines.join("\n");
        Ok((format!("{leading}{joined}{trailing}"), chunk_count.max(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::offline_indic::get_ort_env;
    use std::path::PathBuf;
    use std::time::Instant;

    #[repr(C)]
    #[allow(non_snake_case)]
    struct PROCESS_MEMORY_COUNTERS_EX {
        cb: u32,
        PageFaultCount: u32,
        PeakWorkingSetSize: usize,
        WorkingSetSize: usize,
        QuotaPeakPagedPoolUsage: usize,
        QuotaPagedPoolUsage: usize,
        QuotaPeakNonPagedPoolUsage: usize,
        QuotaNonPagedPoolUsage: usize,
        PagefileUsage: usize,
        PeakPagefileUsage: usize,
        PrivateUsage: usize,
    }

    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(
            Process: isize,
            ppsmemCounters: *mut PROCESS_MEMORY_COUNTERS_EX,
            cb: u32,
        ) -> i32;
    }

    fn process_private_and_ws_mb() -> (f64, f64) {
        unsafe {
            let mut pmc: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
                (
                    pmc.PrivateUsage as f64 / (1024.0 * 1024.0),
                    pmc.WorkingSetSize as f64 / (1024.0 * 1024.0),
                )
            } else {
                (0.0, 0.0)
            }
        }
    }

    fn installed_model_dir(id: &str) -> Option<PathBuf> {
        let app_data = std::env::var_os("APPDATA").map(PathBuf::from)?;
        let dir = app_data.join("com.akshar.desktop").join("models").join(id);
        if dir
            .join("onnx")
            .join("encoder_model_quantized.onnx")
            .is_file()
        {
            Some(dir)
        } else {
            None
        }
    }

    #[test]
    fn opus_mt_en_hi_real_inference_and_benchmark() {
        let Some(model_dir) = installed_model_dir(OPUS_MT_EN_HI_ID) else {
            println!("SKIP opus_mt_en_hi benchmark: model not installed locally");
            return;
        };

        let env = get_ort_env().expect("ORT env");
        let (priv_before, ws_before) = process_private_and_ws_mb();
        let t_load = Instant::now();
        let mut engine =
            OpusMtEngine::load(&model_dir, env).expect("OpusMtEngine EN->HI should load");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        let (priv_after, ws_after) = process_private_and_ws_mb();

        println!(
            "BENCH_LOAD | model={} | load_ms={:.1} | private_before={:.1}MB private_after={:.1}MB delta={:.1}MB | ws_before={:.1}MB ws_after={:.1}MB delta={:.1}MB",
            OPUS_MT_EN_HI_ID,
            load_ms,
            priv_before,
            priv_after,
            priv_after - priv_before,
            ws_before,
            ws_after,
            ws_after - ws_before,
        );

        let sentences = [
            "Hello",
            "Hello, how are you? Where are you from?",
            "Please send the report before five.",
            "I will call you tomorrow morning.",
        ];
        for sent in sentences {
            let t0 = Instant::now();
            let (out, chunks) = engine.translate(sent).expect("EN->HI translation failed");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("BENCH_OPUS_EN_HI | chunks={chunks} | ms={ms:.1} | in={sent:?} | out={out:?}");
            assert!(!out.trim().is_empty(), "empty translation for {sent}");
        }
    }

    #[test]
    fn opus_mt_hi_en_real_inference_and_benchmark() {
        let Some(model_dir) = installed_model_dir(OPUS_MT_HI_EN_ID) else {
            println!("SKIP opus_mt_hi_en benchmark: model not installed locally");
            return;
        };

        let env = get_ort_env().expect("ORT env");
        let (priv_before, ws_before) = process_private_and_ws_mb();
        let t_load = Instant::now();
        let mut engine =
            OpusMtEngine::load(&model_dir, env).expect("OpusMtEngine HI->EN should load");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        let (priv_after, ws_after) = process_private_and_ws_mb();

        println!(
            "BENCH_LOAD | model={} | load_ms={:.1} | private_before={:.1}MB private_after={:.1}MB delta={:.1}MB | ws_before={:.1}MB ws_after={:.1}MB delta={:.1}MB",
            OPUS_MT_HI_EN_ID,
            load_ms,
            priv_before,
            priv_after,
            priv_after - priv_before,
            ws_before,
            ws_after,
            ws_after - ws_before,
        );

        let sentences = ["आज मौसम बहुत अच्छा है", "मुझे चाय चाहिए"];
        for sent in sentences {
            let t0 = Instant::now();
            let (out, chunks) = engine.translate(sent).expect("HI->EN translation failed");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("BENCH_OPUS_HI_EN | chunks={chunks} | ms={ms:.1} | in={sent:?} | out={out:?}");
            assert!(!out.trim().is_empty(), "empty translation for {sent}");
        }
    }
}
