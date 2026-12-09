use crate::provider::indictrans2::{
    has_repeating_tail_cycle, load_tokenizer, trim_repeating_tail_cycle,
};
use ort::environment::Environment;
use ort::logging::LogLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use serde::Deserialize;
use std::borrow::Cow;
use std::fs;
use std::path::Path;
use tokenizers::pipeline::Tokenizer;

pub const MOONSHINE_BASE_ID: &str = "moonshine-base-onnx";

#[derive(Debug, Deserialize)]
struct MoonshineConfig {
    #[serde(default = "default_hidden_size")]
    hidden_size: usize,
    #[serde(default = "default_heads")]
    decoder_num_attention_heads: usize,
    #[serde(default = "default_layers")]
    decoder_num_hidden_layers: usize,
    #[serde(default)]
    decoder_num_key_value_heads: Option<usize>,
    #[serde(default = "default_start_id")]
    decoder_start_token_id: i64,
    #[serde(default = "default_eos_id")]
    eos_token_id: i64,
    #[serde(default = "default_max_pos")]
    max_position_embeddings: usize,
}

#[derive(Debug, Deserialize, Default)]
struct MoonshineGenConfig {
    decoder_start_token_id: Option<i64>,
    eos_token_id: Option<i64>,
}

fn default_hidden_size() -> usize {
    416
}
fn default_heads() -> usize {
    8
}
fn default_layers() -> usize {
    8
}
fn default_start_id() -> i64 {
    1
}
fn default_eos_id() -> i64 {
    2
}
fn default_max_pos() -> usize {
    512
}

pub struct MoonshineEngine {
    encoder: Session,
    decoder: Session,
    tokenizer: Tokenizer,
    encoder_input_name: String,
    encoder_has_attention_mask: bool,
    decoder_has_enc_hidden: bool,
    decoder_has_enc_attention_mask: bool,
    decoder_has_use_cache: bool,
    decoder_start_id: i64,
    eos_id: i64,
    max_position_embeddings: usize,
    num_layers: usize,
    num_kv_heads: usize,
    head_dim: usize,
}

impl MoonshineEngine {
    pub fn load(model_dir: &Path, env: &Environment) -> Result<Self, String> {
        let cfg_raw = fs::read_to_string(model_dir.join("config.json"))
            .map_err(|e| format!("Failed to read Moonshine config.json: {e}"))?;
        let cfg: MoonshineConfig = serde_json::from_str(&cfg_raw)
            .map_err(|e| format!("Failed to parse Moonshine config.json: {e}"))?;

        let gen_cfg: MoonshineGenConfig =
            match fs::read_to_string(model_dir.join("generation_config.json")) {
                Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
                Err(_) => MoonshineGenConfig::default(),
            };

        let tokenizer = load_tokenizer(&model_dir.join("tokenizer.json"))?;

        let decoder_start_id = gen_cfg
            .decoder_start_token_id
            .unwrap_or(cfg.decoder_start_token_id);
        let eos_id = gen_cfg.eos_token_id.unwrap_or(cfg.eos_token_id);

        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4);

        let build_session = |rel_path: &str| -> Result<Session, String> {
            let full_path = model_dir.join(rel_path);
            Session::builder(env)
                .map_err(|e| format!("Moonshine ONNX session builder failed for {rel_path}: {e}"))?
                .with_intra_threads(threads)
                .map_err(|e| format!("Moonshine ONNX thread config failed for {rel_path}: {e}"))?
                .with_inter_threads(1)
                .map_err(|e| {
                    format!("Moonshine ONNX inter-thread config failed for {rel_path}: {e}")
                })?
                .with_log_level(LogLevel::Error)
                .map_err(|e| format!("Moonshine ONNX log level failed for {rel_path}: {e}"))?
                .commit_from_file(&full_path)
                .map_err(|e| format!("Failed to load {rel_path}: {e}"))
        };

        let encoder = build_session("onnx/encoder_model_int8.onnx")?;
        let decoder = build_session("onnx/decoder_model_merged_int8.onnx")?;

        let encoder_input_name = encoder
            .inputs()
            .iter()
            .find(|i| i.name() == "input_values")
            .or_else(|| encoder.inputs().first())
            .map(|i| i.name().to_string())
            .unwrap_or_else(|| "input_values".to_string());

        let encoder_has_attention_mask = encoder
            .inputs()
            .iter()
            .any(|i| i.name() == "attention_mask");

        let decoder_has_enc_hidden = decoder
            .inputs()
            .iter()
            .any(|i| i.name() == "encoder_hidden_states");

        let decoder_has_enc_attention_mask = decoder
            .inputs()
            .iter()
            .any(|i| i.name() == "encoder_attention_mask");

        let decoder_has_use_cache = decoder
            .inputs()
            .iter()
            .any(|i| i.name() == "use_cache_branch");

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
            cfg.decoder_num_hidden_layers.max(1)
        };
        let num_attn_heads = cfg.decoder_num_attention_heads.max(1);
        let num_kv_heads = cfg
            .decoder_num_key_value_heads
            .unwrap_or(num_attn_heads)
            .max(1);
        let head_dim = (cfg.hidden_size / num_attn_heads).max(1);
        let max_position_embeddings = cfg.max_position_embeddings.clamp(32, 512);

        Ok(Self {
            encoder,
            decoder,
            tokenizer,
            encoder_input_name,
            encoder_has_attention_mask,
            decoder_has_enc_hidden,
            decoder_has_enc_attention_mask,
            decoder_has_use_cache,
            decoder_start_id,
            eos_id,
            max_position_embeddings,
            num_layers,
            num_kv_heads,
            head_dim,
        })
    }

    fn run_decoder_initial(
        &mut self,
        prompt_ids: &[i64],
        enc_hidden_tensor: &Tensor<f32>,
        enc_attention_mask: Option<&Tensor<i64>>,
    ) -> Result<(Vec<f32>, Vec<(String, DynValue)>, Vec<(String, DynValue)>), String> {
        let dec_ids_tensor =
            Tensor::from_array((vec![1usize, prompt_ids.len()], prompt_ids.to_vec()))
                .map_err(|e| format!("Failed to build Moonshine decoder input_ids: {e}"))?;

        let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
            Vec::with_capacity(4 + self.num_layers * 4);
        feed.push((
            Cow::Borrowed("input_ids"),
            SessionInputValue::from(dec_ids_tensor),
        ));
        if self.decoder_has_enc_hidden {
            feed.push((
                Cow::Borrowed("encoder_hidden_states"),
                SessionInputValue::from(enc_hidden_tensor),
            ));
        }
        if self.decoder_has_enc_attention_mask {
            if let Some(mask_tensor) = enc_attention_mask {
                feed.push((
                    Cow::Borrowed("encoder_attention_mask"),
                    SessionInputValue::from(mask_tensor),
                ));
            }
        }
        if self.decoder_has_use_cache {
            let use_cache_tensor = Tensor::from_array((vec![1usize], vec![false]))
                .map_err(|e| format!("Failed to build Moonshine use_cache_branch: {e}"))?;
            feed.push((
                Cow::Borrowed("use_cache_branch"),
                SessionInputValue::from(use_cache_tensor),
            ));
        }

        for i in 0..self.num_layers {
            for kind in [
                "decoder.key",
                "decoder.value",
                "encoder.key",
                "encoder.value",
            ] {
                let empty_kv = Tensor::<f32>::from_array((
                    vec![1usize, self.num_kv_heads, 0usize, self.head_dim],
                    Vec::new(),
                ))
                .map_err(|e| format!("Failed to build empty Moonshine KV tensor: {e}"))?;
                feed.push((
                    Cow::Owned(format!("past_key_values.{i}.{kind}")),
                    SessionInputValue::from(empty_kv),
                ));
            }
        }

        let mut outputs = self
            .decoder
            .run(feed)
            .map_err(|e| format!("Moonshine decoder initial step failed: {e}"))?;

        let last_logits = {
            let (shape, logits_slice) = outputs["logits"]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract Moonshine decoder logits: {e}"))?;
            if shape.len() != 3 || shape[0] != 1 || shape[2] <= 0 {
                return Err(format!("Unexpected Moonshine logits shape: {:?}", shape));
            }
            let seq_t = shape[1] as usize;
            let vocab = shape[2] as usize;
            let row_start = (seq_t - 1) * vocab;
            logits_slice[row_start..row_start + vocab].to_vec()
        };

        let mut dec_kv = Vec::with_capacity(self.num_layers * 2);
        let mut enc_kv = Vec::with_capacity(self.num_layers * 2);
        for i in 0..self.num_layers {
            for kind in ["decoder.key", "decoder.value"] {
                let present_name = format!("present.{i}.{kind}");
                let past_name = format!("past_key_values.{i}.{kind}");
                let val = outputs.remove(present_name.as_str()).ok_or_else(|| {
                    format!("Moonshine decoder missing KV output '{present_name}'")
                })?;
                dec_kv.push((past_name, val));
            }
            for kind in ["encoder.key", "encoder.value"] {
                let present_name = format!("present.{i}.{kind}");
                let past_name = format!("past_key_values.{i}.{kind}");
                let val = outputs.remove(present_name.as_str()).ok_or_else(|| {
                    format!("Moonshine decoder missing KV output '{present_name}'")
                })?;
                enc_kv.push((past_name, val));
            }
        }

        Ok((last_logits, dec_kv, enc_kv))
    }

    pub fn transcribe_pcm_16k(&mut self, pcm_16k: &[i16]) -> Result<String, String> {
        if pcm_16k.is_empty() {
            return Err("No audio samples to transcribe.".to_string());
        }

        // Moonshine expects raw 16kHz float32 waveform in [-1.0, 1.0].
        // Pad tiny clips to at least 1600 samples (100ms) so conv front-end stays non-empty.
        let target_len = pcm_16k.len().max(1600);
        let mut wave = vec![0.0f32; target_len];

        let sum: f64 = pcm_16k.iter().map(|&s| (s as f64) / 32768.0).sum();
        let mean = sum / (pcm_16k.len() as f64);
        let mut max_abs = 0.0f64;
        let mut sum_sq = 0.0f64;
        for (dst, &s) in wave[..pcm_16k.len()].iter_mut().zip(pcm_16k.iter()) {
            let centered = ((s as f64) / 32768.0 - mean).clamp(-1.0, 1.0);
            *dst = centered as f32;
            let a = centered.abs();
            if a > max_abs {
                max_abs = a;
            }
            sum_sq += centered * centered;
        }
        // Gently normalize quiet speech without boosting pure background noise
        let rms = (sum_sq / (pcm_16k.len() as f64)).sqrt();
        if rms > 0.002 && max_abs > 1e-4 && max_abs < 0.35 {
            let gain = (0.65 / max_abs).min(4.0) as f32;
            for dst in wave[..pcm_16k.len()].iter_mut() {
                *dst = (*dst * gain).clamp(-1.0, 1.0);
            }
        }

        let input_tensor = Tensor::from_array((vec![1usize, target_len], wave))
            .map_err(|e| format!("Failed to build Moonshine input_values tensor: {e}"))?;

        let (enc_shape, enc_data) = {
            let mut enc_feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> = Vec::with_capacity(2);
            enc_feed.push((
                Cow::Borrowed(self.encoder_input_name.as_str()),
                SessionInputValue::from(input_tensor),
            ));
            if self.encoder_has_attention_mask {
                let mask_tensor =
                    Tensor::from_array((vec![1usize, target_len], vec![1i64; target_len]))
                        .map_err(|e| format!("Failed to build Moonshine attention_mask: {e}"))?;
                enc_feed.push((
                    Cow::Borrowed("attention_mask"),
                    SessionInputValue::from(mask_tensor),
                ));
            }
            let enc_out = self
                .encoder
                .run(enc_feed)
                .map_err(|e| format!("Moonshine ONNX encoder failed: {e}"))?;
            let (shape, slice) = enc_out[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract Moonshine encoder output: {e}"))?;
            let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
            (dims, slice.to_vec())
        };

        if enc_shape.len() != 3 || enc_shape[0] != 1 {
            return Err(format!(
                "Unexpected Moonshine encoder shape: {:?}",
                enc_shape
            ));
        }
        let enc_seq_len = enc_shape[1];
        let enc_hidden_tensor = Tensor::from_array((enc_shape, enc_data))
            .map_err(|e| format!("Failed to build Moonshine encoder_hidden_states: {e}"))?;

        let enc_attention_mask = if self.decoder_has_enc_attention_mask {
            Some(
                Tensor::from_array((vec![1usize, enc_seq_len], vec![1i64; enc_seq_len])).map_err(
                    |e| format!("Failed to build Moonshine encoder_attention_mask: {e}"),
                )?,
            )
        } else {
            None
        };

        let prompt = [self.decoder_start_id];
        let (mut current_logits, mut dec_kv, enc_kv) =
            self.run_decoder_initial(&prompt, &enc_hidden_tensor, enc_attention_mask.as_ref())?;

        let audio_secs = (pcm_16k.len() as f32) / 16_000.0;
        let max_new = ((audio_secs * 6.5).ceil() as usize)
            .clamp(12, self.max_position_embeddings.saturating_sub(4).max(16));
        let mut generated: Vec<i64> = Vec::with_capacity(48);

        for step in 0..max_new {
            let next_id = self.pick_next_token(&current_logits, &generated, step == 0);
            if next_id == self.eos_id {
                break;
            }
            generated.push(next_id);

            if has_repeating_tail_cycle(&generated) {
                trim_repeating_tail_cycle(&mut generated);
                break;
            }
            if step + 1 >= max_new {
                break;
            }

            let dec_ids_tensor = Tensor::from_array((vec![1usize, 1], vec![next_id]))
                .map_err(|e| format!("Failed to build Moonshine step input_ids: {e}"))?;

            let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                Vec::with_capacity(4 + dec_kv.len() + enc_kv.len());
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
            if let Some(ref mask_tensor) = enc_attention_mask {
                feed.push((
                    Cow::Borrowed("encoder_attention_mask"),
                    SessionInputValue::from(mask_tensor),
                ));
            }
            if self.decoder_has_use_cache {
                let use_cache_tensor = Tensor::from_array((vec![1usize], vec![true]))
                    .map_err(|e| format!("Failed to build Moonshine step use_cache_branch: {e}"))?;
                feed.push((
                    Cow::Borrowed("use_cache_branch"),
                    SessionInputValue::from(use_cache_tensor),
                ));
            }
            for (name, val) in dec_kv {
                feed.push((Cow::Owned(name), SessionInputValue::from(val)));
            }
            for (name, val) in &enc_kv {
                feed.push((Cow::Borrowed(name.as_str()), SessionInputValue::from(val)));
            }

            let mut outputs = self
                .decoder
                .run(feed)
                .map_err(|e| format!("Moonshine decoder step {} failed: {e}", step + 1))?;

            current_logits = {
                let (shape, logits_slice) = outputs["logits"]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("Failed to extract Moonshine logits: {e}"))?;
                if shape.len() != 3 || shape[0] != 1 || shape[2] <= 0 {
                    return Err(format!("Unexpected Moonshine logits shape: {:?}", shape));
                }
                let seq_t = shape[1] as usize;
                let vocab = shape[2] as usize;
                let row_start = (seq_t - 1) * vocab;
                logits_slice[row_start..row_start + vocab].to_vec()
            };

            let mut next_dec = Vec::with_capacity(self.num_layers * 2);
            for i in 0..self.num_layers {
                for kind in ["decoder.key", "decoder.value"] {
                    let present_name = format!("present.{i}.{kind}");
                    let past_name = format!("past_key_values.{i}.{kind}");
                    let val = outputs.remove(present_name.as_str()).ok_or_else(|| {
                        format!("Moonshine decoder missing KV output '{present_name}'")
                    })?;
                    next_dec.push((past_name, val));
                }
            }
            dec_kv = next_dec;
        }

        let safe_ids: Vec<u32> = generated
            .into_iter()
            .filter_map(|id| u32::try_from(id).ok())
            .collect();
        let decoded = self
            .tokenizer
            .decode(&safe_ids, true)
            .map_err(|e| format!("Moonshine token decode failed: {e}"))?;

        Ok(decoded.trim().to_string())
    }

    fn pick_next_token(&self, logits: &[f32], generated: &[i64], is_first: bool) -> i64 {
        let mut best_id: Option<i64> = None;
        let mut best_score = f32::NEG_INFINITY;

        for (idx, &score) in logits.iter().enumerate() {
            let id = idx as i64;
            if !score.is_finite() {
                continue;
            }
            // Skip pad/unk (0) and BOS (1); allow EOS (2) after first token
            if id == 0 || id == self.decoder_start_id {
                continue;
            }
            if is_first && id == self.eos_id {
                continue;
            }
            if id != self.eos_id {
                if generated.len() >= 2
                    && generated[generated.len() - 1] == id
                    && generated[generated.len() - 2] == id
                {
                    continue;
                }
                if would_repeat_4gram(generated, id) {
                    continue;
                }
            }
            if score > best_score {
                best_score = score;
                best_id = Some(id);
            }
        }

        best_id.unwrap_or(self.eos_id)
    }
}

fn would_repeat_4gram(generated: &[i64], cand: i64) -> bool {
    let n = 4usize;
    if generated.len() < n {
        return false;
    }
    let suffix = &generated[generated.len() - (n - 1)..];
    generated
        .windows(n)
        .any(|win| &win[..n - 1] == suffix && win[n - 1] == cand)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::offline_indic::get_ort_env;
    use std::path::PathBuf;
    use std::time::Instant;

    #[test]
    fn moonshine_real_inference_and_benchmark_if_installed() {
        let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) else {
            return;
        };
        let model_dir = app_data
            .join("com.akshar.desktop")
            .join("models")
            .join(MOONSHINE_BASE_ID);
        if !model_dir
            .join("onnx")
            .join("encoder_model_int8.onnx")
            .is_file()
        {
            println!("SKIP moonshine benchmark: moonshine-base-onnx not installed locally");
            return;
        }

        let env = get_ort_env().expect("ORT env");
        let t_load = Instant::now();
        let mut engine = MoonshineEngine::load(&model_dir, env).expect("Moonshine should load");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        println!(
            "BENCH_MOONSHINE_LOAD | load_ms={load_ms:.1} | enc_in={} | enc_mask={} | dec_enc_mask={} | use_cache={} | layers={} | kv_heads={} | head_dim={}",
            engine.encoder_input_name,
            engine.encoder_has_attention_mask,
            engine.decoder_has_enc_attention_mask,
            engine.decoder_has_use_cache,
            engine.num_layers,
            engine.num_kv_heads,
            engine.head_dim
        );
        println!(
            "ENC_INPUTS={:?}",
            engine
                .encoder
                .inputs()
                .iter()
                .map(|i| i.name())
                .collect::<Vec<_>>()
        );
        println!(
            "DEC_INPUTS={:?}",
            engine
                .decoder
                .inputs()
                .iter()
                .take(8)
                .map(|i| i.name())
                .collect::<Vec<_>>()
        );

        let mut pcm = Vec::with_capacity(24_000);
        for i in 0..24_000 {
            let t = i as f32 / 16_000.0;
            pcm.push(((2.0 * std::f32::consts::PI * 220.0 * t).sin() * 4000.0) as i16);
        }
        let t0 = Instant::now();
        let res = engine.transcribe_pcm_16k(&pcm);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!("BENCH_MOONSHINE_RUN_1_5S | ms={ms:.1} | res={res:?}");
        assert!(res.is_ok(), "Moonshine inference failed: {res:?}");
    }
}
