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
use tokenizers::{canonicalize_str, from_json};

pub const INDICTRANS2_HI_EN_ID: &str = "indictrans2-hi-en-onnx";
pub const INDICTRANS2_EN_HI_ID: &str = "indictrans2-en-hi-onnx";

pub(crate) const TRANSLATE_BEAM_SIZE: usize = 4;
pub(crate) const TRANSLATE_LENGTH_PENALTY: f64 = 1.0;

#[derive(Debug, Deserialize)]
struct ModelConfig {
    #[serde(default = "default_max_pos")]
    max_source_positions: usize,
    #[serde(default = "default_max_pos")]
    max_target_positions: usize,
    #[serde(default = "default_eos_or_start")]
    decoder_start_token_id: i64,
    #[serde(default = "default_eos_or_start")]
    eos_token_id: i64,
    #[serde(default = "default_pad_id")]
    pad_token_id: i64,
    #[serde(default)]
    num_hidden_layers: Option<usize>,
}

#[derive(Debug, Deserialize, Default)]
struct GenerationConfig {
    decoder_start_token_id: Option<i64>,
    eos_token_id: Option<i64>,
    pad_token_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct TokenizerMeta {
    src_dict_size: u32,
    tgt_dict_size: u32,
    unk_id: u32,
}

fn default_max_pos() -> usize {
    256
}

fn default_eos_or_start() -> i64 {
    2
}

fn default_pad_id() -> i64 {
    1
}

fn strip_null_precompiled_normalizer(norm: &mut serde_json::Value) -> bool {
    let Some(norm_obj) = norm.as_object_mut() else {
        return false;
    };
    let norm_type = norm_obj.get("type").and_then(|v| v.as_str());
    if norm_type == Some("Precompiled")
        && norm_obj
            .get("precompiled_charsmap")
            .map_or(true, |v| v.is_null())
    {
        *norm = serde_json::Value::Null;
        return true;
    }
    if norm_type == Some("Sequence") {
        if let Some(arr) = norm_obj
            .get_mut("normalizers")
            .and_then(|v| v.as_array_mut())
        {
            let before = arr.len();
            let mut changed = false;
            arr.retain_mut(|item| {
                if strip_null_precompiled_normalizer(item) && item.is_null() {
                    changed = true;
                    false
                } else {
                    true
                }
            });
            if changed || arr.len() != before {
                if arr.is_empty() {
                    *norm = serde_json::Value::Null;
                }
                return true;
            }
        }
    }
    false
}

fn sanitize_normalizer_value(val: &mut serde_json::Value) -> bool {
    let Some(obj) = val.as_object_mut() else {
        return false;
    };
    let Some(norm) = obj.get_mut("normalizer") else {
        return false;
    };
    strip_null_precompiled_normalizer(norm)
}

fn load_tokenizer_from_str(raw: &str, label: &str) -> Result<Tokenizer, String> {
    if let Ok(tok) = from_json(raw) {
        return Ok(tok);
    }

    let sanitized_cow: Cow<'_, str> = match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(mut val) => {
            if sanitize_normalizer_value(&mut val) {
                let s = serde_json::to_string(&val)
                    .map_err(|e| format!("Failed to serialize sanitized tokenizer {label}: {e}"))?;
                if let Ok(tok) = from_json(&s) {
                    return Ok(tok);
                }
                Cow::Owned(s)
            } else {
                Cow::Borrowed(raw)
            }
        }
        Err(_) => Cow::Borrowed(raw),
    };

    let canonical = canonicalize_str(&sanitized_cow)
        .map_err(|e| format!("Failed to canonicalize tokenizer {label}: {e}"))?;
    from_json(&canonical).map_err(|e| format!("Failed to parse tokenizer {label}: {e}"))
}

pub(crate) fn load_tokenizer(path: &Path) -> Result<Tokenizer, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read tokenizer {}: {e}", path.display()))?;
    load_tokenizer_from_str(&raw, &path.display().to_string())
}

pub struct IndicTransEngine {
    encoder: Session,
    decoder: Session,
    decoder_with_past: Session,
    src_tok: Tokenizer,
    tgt_tok: Tokenizer,
    meta: TokenizerMeta,
    decoder_start_id: i64,
    eos_id: i64,
    pad_id: i64,
    max_source_positions: usize,
    max_target_positions: usize,
    num_layers: usize,
}

impl IndicTransEngine {
    pub fn load(model_dir: &Path, env: &Environment) -> Result<Self, String> {
        let cfg_raw = fs::read_to_string(model_dir.join("config.json"))
            .map_err(|e| format!("Failed to read config.json: {e}"))?;
        let cfg: ModelConfig = serde_json::from_str(&cfg_raw)
            .map_err(|e| format!("Failed to parse config.json: {e}"))?;

        let gen_cfg: GenerationConfig =
            match fs::read_to_string(model_dir.join("generation_config.json")) {
                Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
                Err(_) => GenerationConfig::default(),
            };

        let meta_raw = fs::read_to_string(model_dir.join("tokenizer_meta.json"))
            .map_err(|e| format!("Failed to read tokenizer_meta.json: {e}"))?;
        let meta: TokenizerMeta = serde_json::from_str(&meta_raw)
            .map_err(|e| format!("Failed to parse tokenizer_meta.json: {e}"))?;

        let src_tok = load_tokenizer(&model_dir.join("tokenizer_src.json"))?;
        let tgt_tok = load_tokenizer(&model_dir.join("tokenizer_tgt.json"))?;

        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4);

        let build_session = |filename: &str| -> Result<Session, String> {
            let full_path = model_dir.join(filename);
            Session::builder(env)
                .map_err(|e| format!("ONNX session builder failed for {filename}: {e}"))?
                .with_intra_threads(threads)
                .map_err(|e| format!("ONNX thread config failed for {filename}: {e}"))?
                .with_inter_threads(1)
                .map_err(|e| format!("ONNX inter-thread config failed for {filename}: {e}"))?
                .with_log_level(LogLevel::Error)
                .map_err(|e| format!("ONNX log level failed for {filename}: {e}"))?
                .commit_from_file(&full_path)
                .map_err(|e| format!("Failed to load {filename}: {e}"))
        };

        let encoder = build_session("encoder_model.onnx")?;
        let decoder = build_session("decoder_model.onnx")?;
        let decoder_with_past = build_session("decoder_with_past_model.onnx")?;

        let inferred_layers = decoder.outputs().len().saturating_sub(1) / 4;
        let num_layers = cfg
            .num_hidden_layers
            .unwrap_or(inferred_layers)
            .min(inferred_layers)
            .max(1);

        Ok(Self {
            encoder,
            decoder,
            decoder_with_past,
            src_tok,
            tgt_tok,
            meta,
            decoder_start_id: gen_cfg
                .decoder_start_token_id
                .unwrap_or(cfg.decoder_start_token_id),
            eos_id: gen_cfg.eos_token_id.unwrap_or(cfg.eos_token_id),
            pad_id: gen_cfg.pad_token_id.unwrap_or(cfg.pad_token_id),
            max_source_positions: cfg.max_source_positions.max(16),
            max_target_positions: cfg.max_target_positions.max(16),
            num_layers,
        })
    }

    fn count_encoded_tokens(&self, prefixed: &str) -> Result<usize, String> {
        let mut encs = self
            .src_tok
            .encode(prefixed, &EncodeOptions::default())
            .wait()
            .map_err(|e| format!("Tokenizer encode failed: {e}"))?;
        Ok(encs.pop().map(|e| e.len()).unwrap_or(0))
    }

    fn prepare_chunks_for_sentence(
        &self,
        sentence: &str,
        src_lang: &str,
        tgt_lang: &str,
    ) -> Result<Vec<String>, String> {
        let pre = indictrans2_text::preprocess_sentence(sentence, src_lang);
        if pre.is_empty() {
            return Ok(Vec::new());
        }
        let prefixed = format!("{src_lang} {tgt_lang} {pre}");
        if self.count_encoded_tokens(&prefixed)? <= self.max_source_positions {
            return Ok(vec![prefixed]);
        }

        let words: Vec<&str> = pre.split_whitespace().collect();
        if words.len() <= 1 {
            return Ok(vec![prefixed]);
        }

        let mut out = Vec::new();
        let mut current = String::new();
        for word in words {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            let cand_prefixed = format!("{src_lang} {tgt_lang} {candidate}");
            if self.count_encoded_tokens(&cand_prefixed)? <= self.max_source_positions {
                current = candidate;
            } else {
                if !current.is_empty() {
                    out.push(format!("{src_lang} {tgt_lang} {current}"));
                    current.clear();
                }
                let single_prefixed = format!("{src_lang} {tgt_lang} {word}");
                if self.count_encoded_tokens(&single_prefixed)? <= self.max_source_positions {
                    current = word.to_string();
                } else {
                    out.push(single_prefixed);
                }
            }
        }
        if !current.is_empty() {
            out.push(format!("{src_lang} {tgt_lang} {current}"));
        }
        Ok(out)
    }

    fn translate_chunk(&mut self, prefixed: &str, tgt_lang: &str) -> Result<String, String> {
        let mut encs = self
            .src_tok
            .encode(prefixed, &EncodeOptions::default())
            .wait()
            .map_err(|e| format!("Source tokenization failed: {e}"))?;
        let encoding = encs
            .pop()
            .ok_or_else(|| "Source tokenizer produced no encoding.".to_string())?;

        let mut input_ids: Vec<i64> = encoding
            .ids()
            .iter()
            .map(|t| {
                let id = t.id();
                if id < self.meta.src_dict_size {
                    id as i64
                } else {
                    self.meta.unk_id as i64
                }
            })
            .collect();

        if input_ids.len() > self.max_source_positions {
            input_ids.truncate(self.max_source_positions);
            if let Some(last) = input_ids.last_mut() {
                *last = self.eos_id;
            }
        }

        let src_len = input_ids.len().max(1);
        let attn_mask = vec![1i64; src_len];

        let enc_ids_tensor = Tensor::from_array((vec![1usize, src_len], input_ids))
            .map_err(|e| format!("Failed to build encoder input_ids tensor: {e}"))?;
        let enc_mask_for_enc = Tensor::from_array((vec![1usize, src_len], attn_mask.clone()))
            .map_err(|e| format!("Failed to build encoder attention_mask tensor: {e}"))?;

        let (enc_shape, enc_data) = {
            let enc_out = self
                .encoder
                .run(ort::inputs![
                    "input_ids" => enc_ids_tensor,
                    "attention_mask" => enc_mask_for_enc
                ])
                .map_err(|e| format!("ONNX encoder failed: {e}"))?;
            let (shape, slice) = enc_out["last_hidden_state"]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract encoder last_hidden_state: {e}"))?;
            let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
            (dims, slice.to_vec())
        };

        if enc_shape.len() != 3 || enc_shape[0] != 1 {
            return Err(format!("Unexpected encoder output shape: {:?}", enc_shape));
        }

        let enc_hidden_tensor = Tensor::from_array((enc_shape, enc_data))
            .map_err(|e| format!("Failed to build encoder hidden states tensor: {e}"))?;
        let enc_mask_tensor = Tensor::from_array((vec![1usize, src_len], attn_mask.clone()))
            .map_err(|e| format!("Failed to build decoder encoder_attention_mask tensor: {e}"))?;

        let max_new_tokens = (src_len * 3 + 24)
            .min(self.max_target_positions.saturating_sub(2))
            .max(16);

        let dec_kv_names = build_decoder_kv_names(self.num_layers);
        let enc_kv_names = build_encoder_kv_names(self.num_layers);
        let beams = TRANSLATE_BEAM_SIZE;

        // Step 0: single-batch prefill
        let step0_ids = Tensor::from_array((vec![1usize, 1], vec![self.decoder_start_id]))
            .map_err(|e| format!("Failed to build decoder input_ids tensor: {e}"))?;
        let mut step0_outputs = self
            .decoder
            .run(ort::inputs![
                "input_ids" => step0_ids,
                "encoder_hidden_states" => &enc_hidden_tensor,
                "encoder_attention_mask" => &enc_mask_tensor
            ])
            .map_err(|e| format!("ONNX decoder step 0 failed: {e}"))?;

        let step0_top = {
            let (shape, logits_slice) = step0_outputs["logits"]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract decoder logits: {e}"))?;
            if shape.len() != 3 || shape[0] != 1 || shape[2] <= 0 {
                return Err(format!("Unexpected decoder logits shape: {:?}", shape));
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
                Vec::with_capacity(enc_kv_names.len());
            for (present_name, past_name) in &enc_kv_names {
                let val = step0_outputs.remove(present_name.as_str()).ok_or_else(|| {
                    format!("Decoder missing expected KV output '{present_name}'")
                })?;
                let tiled = reorder_kv_cache_f32(&val, &zero_sources)?;
                enc_kv_tiled.push((past_name.clone(), tiled));
            }

            let mut dec_kv_cur: Vec<(String, DynValue)> = Vec::with_capacity(dec_kv_names.len());
            for (present_name, past_name) in &dec_kv_names {
                let val = step0_outputs.remove(present_name.as_str()).ok_or_else(|| {
                    format!("Decoder missing expected KV output '{present_name}'")
                })?;
                let tiled = reorder_kv_cache_f32(&val, &zero_sources)?;
                dec_kv_cur.push((past_name.clone(), tiled.into_dyn()));
            }
            drop(step0_outputs);

            let mut batched_mask = Vec::with_capacity(active_beams * src_len);
            for _ in 0..active_beams {
                batched_mask.extend_from_slice(&attn_mask);
            }
            let enc_mask_batched = Tensor::from_array((vec![active_beams, src_len], batched_mask))
                .map_err(|e| format!("Failed to build batched encoder_attention_mask: {e}"))?;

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
                        .map_err(|e| format!("Failed to build decoder input_ids tensor: {e}"))?;

                let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                    Vec::with_capacity(2 + dec_kv_cur.len() + enc_kv_tiled.len());
                feed.push((
                    Cow::Borrowed("input_ids"),
                    SessionInputValue::from(dec_ids_tensor),
                ));
                feed.push((
                    Cow::Borrowed("encoder_attention_mask"),
                    SessionInputValue::from(&enc_mask_batched),
                ));
                for (name, val) in dec_kv_cur {
                    feed.push((Cow::Owned(name), SessionInputValue::from(val)));
                }
                for (name, val) in &enc_kv_tiled {
                    feed.push((Cow::Borrowed(name.as_str()), SessionInputValue::from(val)));
                }

                let mut outputs = self
                    .decoder_with_past
                    .run(feed)
                    .map_err(|e| format!("ONNX decoder_with_past step {step} failed: {e}"))?;

                let mut all_cands: Vec<BeamCandidate> = Vec::with_capacity(cur_beams * beams * 2);
                {
                    let (shape, logits_slice) = outputs["logits"]
                        .try_extract_tensor::<f32>()
                        .map_err(|e| format!("Failed to extract decoder logits: {e}"))?;
                    if shape.len() != 3 || shape[0] as usize != cur_beams || shape[2] <= 0 {
                        return Err(format!("Unexpected decoder logits shape: {:?}", shape));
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

                let mut next_dec = Vec::with_capacity(dec_kv_names.len());
                for (present_name, past_name) in &dec_kv_names {
                    let val = outputs.remove(present_name.as_str()).ok_or_else(|| {
                        format!("Decoder missing expected KV output '{present_name}'")
                    })?;
                    let gathered = reorder_kv_cache_f32(&val, &source_beams)?;
                    next_dec.push((past_name.clone(), gathered.into_dyn()));
                }
                dec_kv_cur = next_dec;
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
                if id < self.meta.tgt_dict_size {
                    id
                } else {
                    self.meta.unk_id
                }
            })
            .collect();

        let decoded = self
            .tgt_tok
            .decode(&safe_ids, true)
            .map_err(|e| format!("Target token decode failed: {e}"))?;

        Ok(indictrans2_text::postprocess_sentence(&decoded, tgt_lang))
    }

    pub fn translate(
        &mut self,
        text: &str,
        src_lang: &str,
        tgt_lang: &str,
    ) -> Result<(String, usize), String> {
        if text.trim().is_empty() {
            return Ok((text.to_string(), 0));
        }

        let (leading, core, trailing) = crate::provider::split_whitespace_edges(text);
        let lines = indictrans2_text::split_preserving_newlines(core);
        let mut out_lines = Vec::with_capacity(lines.len());
        let mut chunk_count = 0usize;

        for line in lines {
            if line.trim().is_empty() {
                out_lines.push(line.to_string());
                continue;
            }
            let sentences = indictrans2_text::split_sentences(&line);
            let mut translated_sentences = Vec::with_capacity(sentences.len());
            for sentence in sentences {
                let chunks = self.prepare_chunks_for_sentence(sentence, src_lang, tgt_lang)?;
                for chunk in chunks {
                    chunk_count += 1;
                    let translated = self.translate_chunk(&chunk, tgt_lang)?;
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

fn build_decoder_kv_names(num_layers: usize) -> Vec<(String, String)> {
    let mut pairs = Vec::with_capacity(num_layers * 2);
    for i in 0..num_layers {
        for kind in ["decoder.key", "decoder.value"] {
            pairs.push((
                format!("present.{i}.{kind}"),
                format!("past_key_values.{i}.{kind}"),
            ));
        }
    }
    pairs
}

fn build_encoder_kv_names(num_layers: usize) -> Vec<(String, String)> {
    let mut pairs = Vec::with_capacity(num_layers * 2);
    for i in 0..num_layers {
        for kind in ["encoder.key", "encoder.value"] {
            pairs.push((
                format!("present.{i}.{kind}"),
                format!("past_key_values.{i}.{kind}"),
            ));
        }
    }
    pairs
}

pub(crate) fn reorder_kv_cache_f32(
    val: &DynValue,
    source_beams: &[usize],
) -> Result<Tensor<f32>, String> {
    let (shape, slice) = val
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("Failed to extract KV cache tensor: {e}"))?;
    if shape.len() != 4 {
        return Err(format!("Unexpected KV cache rank: {:?}", shape));
    }
    let in_beams = shape[0] as usize;
    let d1 = shape[1] as usize;
    let d2 = shape[2] as usize;
    let d3 = shape[3] as usize;
    let row_stride = d1 * d2 * d3;
    let out_beams = source_beams.len();
    let mut out = Vec::with_capacity(out_beams * row_stride);
    for &src_b in source_beams {
        if src_b >= in_beams {
            return Err(format!(
                "KV cache beam index {src_b} out of bounds for batch {in_beams}"
            ));
        }
        let start = src_b * row_stride;
        out.extend_from_slice(&slice[start..start + row_stride]);
    }
    Tensor::from_array((vec![out_beams, d1, d2, d3], out))
        .map_err(|e| format!("Failed to build reordered KV tensor: {e}"))
}

pub(crate) fn select_top_beam_tokens(
    logits: &[f32],
    generated: &[i64],
    pad_id: i64,
    k: usize,
) -> Vec<(i64, f32)> {
    if k == 0 || logits.is_empty() {
        return Vec::new();
    }

    let mut max_val = f32::NEG_INFINITY;
    for (idx, &s) in logits.iter().enumerate() {
        if (idx as i64) != pad_id && s.is_finite() && s > max_val {
            max_val = s;
        }
    }
    if !max_val.is_finite() {
        return Vec::new();
    }

    let mut sum_exp = 0.0f64;
    for (idx, &s) in logits.iter().enumerate() {
        if (idx as i64) != pad_id && s.is_finite() {
            sum_exp += ((s - max_val) as f64).exp();
        }
    }
    let log_z = (max_val as f64) + sum_exp.ln();

    // Fast path: keep a small sorted shortlist (size k * 2 + 8) to avoid O(V) ngram checks
    let shortlist_cap = (k * 2 + 8).min(32);
    let mut shortlist: Vec<(i64, f32)> = Vec::with_capacity(shortlist_cap + 1);
    for (idx, &s) in logits.iter().enumerate() {
        let id = idx as i64;
        if id == pad_id || !s.is_finite() {
            continue;
        }
        if shortlist.len() == shortlist_cap && s <= shortlist[shortlist_cap - 1].1 {
            continue;
        }
        let pos = shortlist.partition_point(|&(_, cur)| cur >= s);
        shortlist.insert(pos, (id, s));
        if shortlist.len() > shortlist_cap {
            shortlist.pop();
        }
    }

    let is_banned = |id: i64| -> bool {
        if generated.len() >= 2
            && generated[generated.len() - 1] == id
            && generated[generated.len() - 2] == id
        {
            return true;
        }
        would_repeat_ngram(generated, id, 4)
    };

    let mut picked: Vec<(i64, f32)> = Vec::with_capacity(k);
    for &(id, raw_score) in &shortlist {
        if !is_banned(id) {
            let lp = ((raw_score as f64) - log_z) as f32;
            picked.push((id, lp));
            if picked.len() == k {
                return picked;
            }
        }
    }

    // Fallback scan if shortlist was saturated by repeated n-grams
    let mut full_picked: Vec<(i64, f32)> = Vec::with_capacity(k + 1);
    for (idx, &s) in logits.iter().enumerate() {
        let id = idx as i64;
        if id == pad_id || !s.is_finite() || is_banned(id) {
            continue;
        }
        if full_picked.len() == k && s <= full_picked[k - 1].1 {
            continue;
        }
        let pos = full_picked.partition_point(|&(_, cur)| cur >= s);
        full_picked.insert(pos, (id, s));
        if full_picked.len() > k {
            full_picked.pop();
        }
    }
    if !full_picked.is_empty() {
        return full_picked
            .into_iter()
            .map(|(id, raw)| (id, ((raw as f64) - log_z) as f32))
            .collect();
    }

    shortlist
        .into_iter()
        .take(k)
        .map(|(id, raw)| (id, ((raw as f64) - log_z) as f32))
        .collect()
}

fn would_repeat_ngram(generated: &[i64], cand: i64, n: usize) -> bool {
    if n < 2 || generated.len() < n {
        return false;
    }
    let suffix = &generated[generated.len() - (n - 1)..];
    for win in generated.windows(n) {
        if &win[..n - 1] == suffix && win[n - 1] == cand {
            return true;
        }
    }
    false
}

#[allow(dead_code)]
pub(crate) fn pick_next_token_with_guard(logits: &[f32], generated: &[i64], pad_id: i64) -> i64 {
    let mut best_id: Option<i64> = None;
    let mut best_score = f32::NEG_INFINITY;

    for (idx, &score) in logits.iter().enumerate() {
        let id = idx as i64;
        if id == pad_id || !score.is_finite() {
            continue;
        }
        // Ban 3 consecutive identical tokens
        if generated.len() >= 2
            && generated[generated.len() - 1] == id
            && generated[generated.len() - 2] == id
        {
            continue;
        }
        // Ban repeating any seen 4-gram
        if would_repeat_ngram(generated, id, 4) {
            continue;
        }
        if score > best_score {
            best_score = score;
            best_id = Some(id);
        }
    }

    if let Some(id) = best_id {
        return id;
    }

    // Fallback: unrestricted argmax excluding pad
    logits
        .iter()
        .enumerate()
        .filter(|(idx, score)| (*idx as i64) != pad_id && score.is_finite())
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(idx, _)| idx as i64)
        .unwrap_or(2)
}

fn detect_repeating_tail_period(generated: &[i64]) -> Option<usize> {
    let len = generated.len();
    for period in 1..=6 {
        if len >= period * 3 {
            let a = &generated[len - period..len];
            let b = &generated[len - period * 2..len - period];
            let c = &generated[len - period * 3..len - period * 2];
            if a == b && b == c {
                return Some(period);
            }
        }
    }
    None
}

pub(crate) fn has_repeating_tail_cycle(generated: &[i64]) -> bool {
    detect_repeating_tail_period(generated).is_some()
}

pub(crate) fn trim_repeating_tail_cycle(generated: &mut Vec<i64>) {
    if let Some(period) = detect_repeating_tail_period(generated) {
        let keep = generated.len().saturating_sub(period * 2);
        generated.truncate(keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::offline_indic::{get_ort_env, IndicEngine, INDIC_TRANSLITERATE_ID};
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

    fn resolve_hi_en_model_dir() -> PathBuf {
        if let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) {
            let installed = app_data
                .join("com.akshar.desktop")
                .join("models")
                .join(INDICTRANS2_HI_EN_ID);
            if installed.join("encoder_model.onnx").is_file() {
                return installed;
            }
        }
        PathBuf::from(
            r"C:\Users\lenovo\.gemini\antigravity-acp\brain\66e73225-fbe7-43d1-8eb2-9d891c395071\scratch\indic-en",
        )
    }

    #[test]
    fn repetition_guard_blocks_triple_repeats_and_4gram_cycles() {
        let mut generated = vec![10, 20, 20];
        let logits = [0.0f32; 25];
        let mut custom = logits;
        custom[20] = 10.0; // would make triple 20
        custom[15] = 5.0;
        let picked = pick_next_token_with_guard(&custom, &generated, 1);
        assert_eq!(picked, 15);
        let beam_top = select_top_beam_tokens(&custom, &generated, 1, 3);
        assert_eq!(beam_top[0].0, 15);
        assert!(beam_top.iter().all(|&(id, _)| id != 20 && id != 1));

        generated = vec![10, 11, 12, 13, 10, 11, 12];
        let mut cycle_logits = [0.0f32; 25];
        cycle_logits[13] = 10.0; // would repeat 4-gram [10,11,12,13]
        cycle_logits[19] = 4.0;
        let picked2 = pick_next_token_with_guard(&cycle_logits, &generated, 1);
        assert_eq!(picked2, 19);
        let beam_top2 = select_top_beam_tokens(&cycle_logits, &generated, 1, 2);
        assert_eq!(beam_top2[0].0, 19);

        let mut tail = vec![5, 7, 8, 7, 8, 7, 8];
        assert!(has_repeating_tail_cycle(&tail));
        trim_repeating_tail_cycle(&mut tail);
        assert_eq!(tail, vec![5, 7, 8]);
    }

    #[test]
    fn load_tokenizer_strips_null_precompiled_normalizer() {
        let sample = r#"{
            "version": "1.0",
            "truncation": null,
            "padding": null,
            "added_tokens": [
                {"id": 0, "special": true, "content": "</s>", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false},
                {"id": 1, "special": true, "content": "<unk>", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false}
            ],
            "normalizer": {
                "type": "Precompiled",
                "precompiled_charsmap": null
            },
            "pre_tokenizer": {"type": "WhitespaceSplit"},
            "post_processor": null,
            "decoder": null,
            "model": {
                "type": "Unigram",
                "unk_id": 1,
                "vocab": [["</s>", 0.0], ["<unk>", 0.0], ["hello", -1.0]]
            }
        }"#;
        let tok = load_tokenizer_from_str(sample, "test-null-precompiled")
            .expect("null Precompiled normalizer should be sanitized");
        assert_eq!(tok.token_to_id("hello"), Some(2));
    }

    #[test]
    fn indictrans2_hi_en_real_inference_and_benchmark() {
        let model_dir = resolve_hi_en_model_dir();
        assert!(
            model_dir.join("encoder_model.onnx").is_file(),
            "IndicTrans2 HI->EN ONNX model missing at {}",
            model_dir.display()
        );

        let env = get_ort_env().expect("ORT env");
        let (priv_before, ws_before) = process_private_and_ws_mb();
        let t_load = Instant::now();
        let mut engine =
            IndicTransEngine::load(&model_dir, env).expect("IndicTransEngine should load");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        let (priv_after, ws_after) = process_private_and_ws_mb();

        println!(
            "BENCH_LOAD | model={} | load_ms={:.1} | private_before={:.1}MB private_after={:.1}MB delta={:.1}MB | ws_before={:.1}MB ws_after={:.1}MB delta={:.1}MB",
            model_dir.display(),
            load_ms,
            priv_before,
            priv_after,
            priv_after - priv_before,
            ws_before,
            ws_after,
            ws_after - ws_before,
        );

        let sentences = [
            "आज मौसम बहुत अच्छा है",
            "मुझे चाय चाहिए",
            "क़लम ५ रुपये की है। कृपया https://example.com पर जाएं।",
            "पहला वाक्य।\nदूसरा वाक्य? बिल्कुल सही!",
        ];

        for sent in sentences {
            let t0 = Instant::now();
            let (out, chunks) = engine
                .translate(sent, "hin_Deva", "eng_Latn")
                .expect("translation should succeed");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("BENCH_HI_EN | chunks={chunks} | ms={ms:.1} | in={sent:?} | out={out:?}");
            assert!(!out.trim().is_empty(), "empty translation for {sent}");
        }

        // Also benchmark Task 5 offline chain if Indic-Transliterate is installed
        if let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) {
            let indic_dir = app_data
                .join("com.akshar.desktop")
                .join("models")
                .join(INDIC_TRANSLITERATE_ID)
                .join("onnx_model");
            if indic_dir.join("encoder.onnx").is_file() {
                let t_tr_load = Instant::now();
                let mut translit = IndicEngine::load(&indic_dir).expect("IndicEngine should load");
                let tr_load_ms = t_tr_load.elapsed().as_secs_f64() * 1000.0;

                let input = "kal meeting hai at 5 pm";
                let t_step1 = Instant::now();
                let hi = translit
                    .transliterate(input, "en-hi")
                    .expect("transliteration should work");
                let step1_ms = t_step1.elapsed().as_secs_f64() * 1000.0;

                let t_step2 = Instant::now();
                let (en, chunks) = engine
                    .translate(&hi, "hin_Deva", "eng_Latn")
                    .expect("step 2 translation should work");
                let step2_ms = t_step2.elapsed().as_secs_f64() * 1000.0;

                println!(
                    "BENCH_CHAIN | translit_load_ms={tr_load_ms:.1} | step1_ms={step1_ms:.1} | step2_ms={step2_ms:.1} | total_ms={:.1} | chunks={chunks} | in={input:?} | hi={hi:?} | out={en:?}",
                    step1_ms + step2_ms
                );
                assert!(!en.trim().is_empty());
            }
        }
    }

    #[test]
    fn indictrans2_en_hi_real_inference_and_benchmark() {
        let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) else {
            return;
        };
        let model_dir = app_data
            .join("com.akshar.desktop")
            .join("models")
            .join(INDICTRANS2_EN_HI_ID);
        if !model_dir.join("encoder_model.onnx").is_file() {
            println!("SKIP indictrans2_en_hi benchmark: model not installed locally");
            return;
        }

        let env = get_ort_env().expect("ORT env");
        let (priv_before, ws_before) = process_private_and_ws_mb();
        let t_load = Instant::now();
        let mut engine =
            IndicTransEngine::load(&model_dir, env).expect("IndicTransEngine EN->HI should load");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        let (priv_after, ws_after) = process_private_and_ws_mb();

        println!(
            "BENCH_LOAD | model={} | load_ms={:.1} | private_before={:.1}MB private_after={:.1}MB delta={:.1}MB | ws_before={:.1}MB ws_after={:.1}MB delta={:.1}MB",
            INDICTRANS2_EN_HI_ID,
            load_ms,
            priv_before,
            priv_after,
            priv_after - priv_before,
            ws_before,
            ws_after,
            ws_after - ws_before,
        );

        let sentences = [
            "Hello, how are you?",
            "Please send the report before five.",
            "I will call you tomorrow morning.",
        ];
        for sent in sentences {
            let t0 = Instant::now();
            let (out, chunks) = engine
                .translate(sent, "eng_Latn", "hin_Deva")
                .expect("EN->HI translation should succeed");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("BENCH_IT2_EN_HI | chunks={chunks} | ms={ms:.1} | in={sent:?} | out={out:?}");
            assert!(!out.trim().is_empty(), "empty translation for {sent}");
        }
    }
}
