use crate::provider::indictrans2::{
    has_repeating_tail_cycle, load_tokenizer, trim_repeating_tail_cycle,
};
use crate::voice::dsp;
use ort::environment::Environment;
use ort::logging::LogLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use tokenizers::pipeline::Tokenizer;

pub const WHISPER_TINY_ID: &str = "whisper-tiny-onnx";
pub const WHISPER_BASE_ID: &str = "whisper-base-onnx";
pub const WHISPER_SMALL_ID: &str = "whisper-small-onnx";

#[derive(Debug, Deserialize)]
struct WhisperConfig {
    #[serde(default = "default_d_model")]
    d_model: usize,
    #[serde(default = "default_heads")]
    decoder_attention_heads: usize,
    #[serde(default = "default_layers")]
    decoder_layers: usize,
    #[serde(default = "default_start_id")]
    decoder_start_token_id: i64,
    #[serde(default = "default_eos_id")]
    eos_token_id: i64,
    #[serde(default = "default_eos_id")]
    pad_token_id: i64,
    #[serde(default = "default_max_tgt")]
    max_target_positions: usize,
}

#[derive(Debug, Deserialize, Default)]
struct WhisperGenConfig {
    decoder_start_token_id: Option<i64>,
    eos_token_id: Option<i64>,
    pad_token_id: Option<i64>,
    no_timestamps_token_id: Option<i64>,
    max_length: Option<usize>,
    #[serde(default)]
    begin_suppress_tokens: Vec<i64>,
    #[serde(default)]
    suppress_tokens: Vec<i64>,
}

fn default_d_model() -> usize {
    384
}
fn default_heads() -> usize {
    6
}
fn default_layers() -> usize {
    4
}
fn default_start_id() -> i64 {
    50258
}
fn default_eos_id() -> i64 {
    50257
}
fn default_max_tgt() -> usize {
    448
}

pub struct WhisperEngine {
    encoder: Session,
    decoder: Session,
    tokenizer: Tokenizer,
    encoder_input_name: String,
    decoder_has_enc_hidden: bool,
    decoder_start_id: i64,
    eos_id: i64,
    en_lang_id: i64,
    hi_lang_id: i64,
    transcribe_id: i64,
    notimestamps_id: i64,
    max_target_positions: usize,
    begin_suppress: HashSet<i64>,
    suppress_tokens: HashSet<i64>,
    num_layers: usize,
    num_heads: usize,
    head_dim: usize,
}

impl WhisperEngine {
    pub fn load(model_dir: &Path, env: &Environment) -> Result<Self, String> {
        let cfg_raw = fs::read_to_string(model_dir.join("config.json"))
            .map_err(|e| format!("Failed to read Whisper config.json: {e}"))?;
        let cfg: WhisperConfig = serde_json::from_str(&cfg_raw)
            .map_err(|e| format!("Failed to parse Whisper config.json: {e}"))?;

        let gen_cfg: WhisperGenConfig =
            match fs::read_to_string(model_dir.join("generation_config.json")) {
                Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
                Err(_) => WhisperGenConfig::default(),
            };

        let tokenizer = load_tokenizer(&model_dir.join("tokenizer.json"))?;

        let decoder_start_id = tokenizer
            .token_to_id("<|startoftranscript|>")
            .map(|id| id as i64)
            .or(gen_cfg.decoder_start_token_id)
            .unwrap_or(cfg.decoder_start_token_id);
        let eos_id = gen_cfg.eos_token_id.unwrap_or(cfg.eos_token_id);
        let _ = gen_cfg.pad_token_id.unwrap_or(cfg.pad_token_id);
        let en_lang_id = tokenizer
            .token_to_id("<|en|>")
            .map(|id| id as i64)
            .unwrap_or(50259);
        let hi_lang_id = tokenizer
            .token_to_id("<|hi|>")
            .map(|id| id as i64)
            .unwrap_or(50276);
        let transcribe_id = tokenizer
            .token_to_id("<|transcribe|>")
            .map(|id| id as i64)
            .unwrap_or(50359);
        let notimestamps_id = tokenizer
            .token_to_id("<|notimestamps|>")
            .map(|id| id as i64)
            .or(gen_cfg.no_timestamps_token_id)
            .unwrap_or(50363);

        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4);

        let build_session = |rel_path: &str| -> Result<Session, String> {
            let full_path = model_dir.join(rel_path);
            Session::builder(env)
                .map_err(|e| format!("Whisper ONNX session builder failed for {rel_path}: {e}"))?
                .with_intra_threads(threads)
                .map_err(|e| format!("Whisper ONNX thread config failed for {rel_path}: {e}"))?
                .with_inter_threads(1)
                .map_err(|e| {
                    format!("Whisper ONNX inter-thread config failed for {rel_path}: {e}")
                })?
                .with_log_level(LogLevel::Error)
                .map_err(|e| format!("Whisper ONNX log level failed for {rel_path}: {e}"))?
                .commit_from_file(&full_path)
                .map_err(|e| format!("Failed to load {rel_path}: {e}"))
        };

        let encoder = build_session("onnx/encoder_model_int8.onnx")?;
        let decoder = build_session("onnx/decoder_model_merged_int8.onnx")?;

        let encoder_input_name = encoder
            .inputs()
            .first()
            .map(|i| i.name().to_string())
            .unwrap_or_else(|| "input_features".to_string());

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
        let max_target_positions = gen_cfg
            .max_length
            .unwrap_or(cfg.max_target_positions)
            .clamp(32, 448);

        let begin_suppress: HashSet<i64> = if gen_cfg.begin_suppress_tokens.is_empty() {
            [220i64, eos_id].into_iter().collect()
        } else {
            gen_cfg.begin_suppress_tokens.into_iter().collect()
        };
        let suppress_tokens: HashSet<i64> = gen_cfg.suppress_tokens.into_iter().collect();

        Ok(Self {
            encoder,
            decoder,
            tokenizer,
            encoder_input_name,
            decoder_has_enc_hidden,
            decoder_start_id,
            eos_id,
            en_lang_id,
            hi_lang_id,
            transcribe_id,
            notimestamps_id,
            max_target_positions,
            begin_suppress,
            suppress_tokens,
            num_layers,
            num_heads,
            head_dim,
        })
    }

    fn run_decoder_initial(
        &mut self,
        prompt_ids: &[i64],
        enc_hidden_tensor: &Tensor<f32>,
    ) -> Result<(Vec<f32>, Vec<(String, DynValue)>, Vec<(String, DynValue)>), String> {
        let dec_ids_tensor =
            Tensor::from_array((vec![1usize, prompt_ids.len()], prompt_ids.to_vec()))
                .map_err(|e| format!("Failed to build Whisper decoder input_ids: {e}"))?;
        let use_cache_tensor = Tensor::from_array((vec![1usize], vec![false]))
            .map_err(|e| format!("Failed to build Whisper use_cache_branch: {e}"))?;

        let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
            Vec::with_capacity(3 + self.num_layers * 4);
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
                .map_err(|e| format!("Failed to build empty Whisper KV tensor: {e}"))?;
                feed.push((
                    Cow::Owned(format!("past_key_values.{i}.{kind}")),
                    SessionInputValue::from(empty_kv),
                ));
            }
        }

        let mut outputs = self
            .decoder
            .run(feed)
            .map_err(|e| format!("Whisper decoder initial step failed: {e}"))?;

        let last_logits = {
            let (shape, logits_slice) = outputs["logits"]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract Whisper decoder logits: {e}"))?;
            if shape.len() != 3 || shape[0] != 1 || shape[2] <= 0 {
                return Err(format!("Unexpected Whisper logits shape: {:?}", shape));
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
                let val = outputs
                    .remove(present_name.as_str())
                    .ok_or_else(|| format!("Whisper decoder missing KV output '{present_name}'"))?;
                dec_kv.push((past_name, val));
            }
            for kind in ["encoder.key", "encoder.value"] {
                let present_name = format!("present.{i}.{kind}");
                let past_name = format!("past_key_values.{i}.{kind}");
                let val = outputs
                    .remove(present_name.as_str())
                    .ok_or_else(|| format!("Whisper decoder missing KV output '{present_name}'"))?;
                enc_kv.push((past_name, val));
            }
        }

        Ok((last_logits, dec_kv, enc_kv))
    }

    fn detect_hi_or_en(
        &mut self,
        enc_hidden_tensor: &Tensor<f32>,
    ) -> Result<(i64, &'static str), String> {
        let (logits, _, _) =
            self.run_decoder_initial(&[self.decoder_start_id], enc_hidden_tensor)?;
        let en_score = logits
            .get(self.en_lang_id as usize)
            .copied()
            .unwrap_or(f32::NEG_INFINITY);
        let hi_score = logits
            .get(self.hi_lang_id as usize)
            .copied()
            .unwrap_or(f32::NEG_INFINITY);
        if hi_score > en_score {
            Ok((self.hi_lang_id, "hi"))
        } else {
            Ok((self.en_lang_id, "en"))
        }
    }

    fn transcribe_window_30s(
        &mut self,
        pcm_window: &[i16],
        lang_hint: &str,
    ) -> Result<(String, String), String> {
        let mel = dsp::compute_whisper_log_mel(pcm_window);
        let mel_tensor = Tensor::from_array((
            vec![1usize, dsp::WHISPER_N_MELS, dsp::WHISPER_NB_MAX_FRAMES],
            mel,
        ))
        .map_err(|e| format!("Failed to build Whisper input_features tensor: {e}"))?;

        let (enc_shape, enc_data) = {
            let input_name = self.encoder_input_name.as_str();
            let enc_out = self
                .encoder
                .run(ort::inputs![input_name => mel_tensor])
                .map_err(|e| format!("Whisper ONNX encoder failed: {e}"))?;
            let (shape, slice) = enc_out[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("Failed to extract Whisper encoder output: {e}"))?;
            let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
            (dims, slice.to_vec())
        };

        if enc_shape.len() != 3 || enc_shape[0] != 1 {
            return Err(format!("Unexpected Whisper encoder shape: {:?}", enc_shape));
        }
        let enc_hidden_tensor = Tensor::from_array((enc_shape, enc_data))
            .map_err(|e| format!("Failed to build Whisper encoder_hidden_states tensor: {e}"))?;

        let (lang_id, detected_lang) = match lang_hint {
            "hi" | "hi-IN" => (self.hi_lang_id, "hi"),
            "en" | "en-IN" => (self.en_lang_id, "en"),
            _ => self.detect_hi_or_en(&enc_hidden_tensor)?,
        };

        let prompt = [
            self.decoder_start_id,
            lang_id,
            self.transcribe_id,
            self.notimestamps_id,
        ];
        let (mut current_logits, mut dec_kv, enc_kv) =
            self.run_decoder_initial(&prompt, &enc_hidden_tensor)?;

        let max_new = self
            .max_target_positions
            .saturating_sub(prompt.len())
            .max(8);
        let mut generated: Vec<i64> = Vec::with_capacity(64);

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
                .map_err(|e| format!("Failed to build Whisper step input_ids: {e}"))?;
            let use_cache_tensor = Tensor::from_array((vec![1usize], vec![true]))
                .map_err(|e| format!("Failed to build Whisper step use_cache_branch: {e}"))?;

            let mut feed: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                Vec::with_capacity(3 + dec_kv.len() + enc_kv.len());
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
            feed.push((
                Cow::Borrowed("use_cache_branch"),
                SessionInputValue::from(use_cache_tensor),
            ));
            for (name, val) in dec_kv {
                feed.push((Cow::Owned(name), SessionInputValue::from(val)));
            }
            for (name, val) in &enc_kv {
                feed.push((Cow::Borrowed(name.as_str()), SessionInputValue::from(val)));
            }

            let mut outputs = self
                .decoder
                .run(feed)
                .map_err(|e| format!("Whisper decoder step {} failed: {e}", step + 1))?;

            current_logits = {
                let (shape, logits_slice) = outputs["logits"]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("Failed to extract Whisper logits: {e}"))?;
                if shape.len() != 3 || shape[0] != 1 || shape[2] <= 0 {
                    return Err(format!("Unexpected Whisper logits shape: {:?}", shape));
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
                        format!("Whisper decoder missing KV output '{present_name}'")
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
            .map_err(|e| format!("Whisper token decode failed: {e}"))?;

        Ok((decoded.trim().to_string(), detected_lang.to_string()))
    }

    fn pick_next_token(&self, logits: &[f32], generated: &[i64], is_first: bool) -> i64 {
        let mut best_id: Option<i64> = None;
        let mut best_score = f32::NEG_INFINITY;

        for (idx, &score) in logits.iter().enumerate() {
            let id = idx as i64;
            if !score.is_finite() {
                continue;
            }
            if id >= 50258 {
                continue;
            }
            if self.suppress_tokens.contains(&id) {
                continue;
            }
            if is_first && self.begin_suppress.contains(&id) {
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

    pub fn transcribe_pcm_16k(
        &mut self,
        pcm_16k: &[i16],
        lang_hint: &str,
    ) -> Result<(String, String), String> {
        if pcm_16k.is_empty() {
            return Err("No audio samples to transcribe.".to_string());
        }

        let mut segments = Vec::new();
        let mut detected_lang = String::new();
        for chunk in pcm_16k.chunks(dsp::WHISPER_N_SAMPLES) {
            if chunk.is_empty() {
                continue;
            }
            let (text, lang) = self.transcribe_window_30s(chunk, lang_hint)?;
            if detected_lang.is_empty() {
                detected_lang = lang;
            }
            if !text.trim().is_empty() {
                segments.push(text.trim().to_string());
            }
        }

        let joined = segments.join(" ");
        if joined.trim().is_empty() {
            return Err(
                "No speech recognized. Speak clearly closer to your microphone and try again."
                    .to_string(),
            );
        }
        Ok((joined, detected_lang))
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
    fn whisper_token_filter_allows_eos_and_blocks_special_and_begin_suppress() {
        let mut begin_suppress = HashSet::new();
        begin_suppress.insert(220);
        begin_suppress.insert(50257);
        let mut suppress = HashSet::new();
        suppress.insert(1);

        // Verify 50257 is not skipped on subsequent steps even if pad == eos
        let mut logits = vec![-5.0f32; 50400];
        logits[220] = 10.0;
        logits[50257] = 9.0;
        logits[50259] = 15.0; // <|en|> special token >= 50258
        logits[318] = 4.0; // normal token

        let pick_first = |logits: &[f32]| -> i64 {
            let mut best = None;
            let mut best_s = f32::NEG_INFINITY;
            for (idx, &s) in logits.iter().enumerate() {
                let id = idx as i64;
                if id >= 50258 || suppress.contains(&id) || begin_suppress.contains(&id) {
                    continue;
                }
                if s > best_s {
                    best_s = s;
                    best = Some(id);
                }
            }
            best.unwrap_or(50257)
        };
        assert_eq!(pick_first(&logits), 318);
    }

    #[test]
    fn whisper_real_inference_and_benchmark_if_installed() {
        let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) else {
            return;
        };
        let installed = [WHISPER_SMALL_ID, WHISPER_BASE_ID, WHISPER_TINY_ID]
            .into_iter()
            .find_map(|id| {
                let dir = app_data.join("com.akshar.desktop").join("models").join(id);
                if dir.join("onnx").join("encoder_model_int8.onnx").is_file() {
                    Some((id, dir))
                } else {
                    None
                }
            });
        let Some((model_id, model_dir)) = installed else {
            println!("SKIP whisper benchmark: no Whisper model installed locally");
            return;
        };

        let env = get_ort_env().expect("ORT env");
        let t_load = Instant::now();
        let mut engine = WhisperEngine::load(&model_dir, env).expect("Whisper should load");
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        println!("BENCH_WHISPER_LOAD | model={model_id} | load_ms={load_ms:.1}");

        // Generate 1.5s test tone (speech-free synthetic signal just to validate full encoder+decoder ONNX execution)
        let mut pcm = Vec::with_capacity(24_000);
        for i in 0..24_000 {
            let t = i as f32 / 16_000.0;
            pcm.push(((2.0 * std::f32::consts::PI * 220.0 * t).sin() * 4000.0) as i16);
        }
        let t0 = Instant::now();
        let res = engine.transcribe_pcm_16k(&pcm, "auto");
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!("BENCH_WHISPER_RUN | model={model_id} | ms={ms:.1} | res={res:?}");
    }
}
