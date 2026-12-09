//! Pure-Rust audio resampling, RMS input-level / silence detection, WAV encoding,
//! and Whisper 80-bin Slaney log-Mel spectrogram computation.
//! Kept isolated so dedicated crates (e.g. `rubato` or `vad-rs`) can be swapped in later
//! without changing capture or provider code.

use std::sync::OnceLock;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
const SILENCE_FRAME_MS: usize = 20;
const SPEECH_RMS_THRESHOLD: f32 = 0.005; // ~ -46 dBFS
const SPEECH_PEAK_THRESHOLD: f32 = 0.018;
const MIN_SPEECH_MS: usize = 120;
const EDGE_PADDING_FRAMES: usize = 12; // ~240 ms padding before/after speech to preserve soft consonants

pub const WHISPER_N_FFT: usize = 400;
pub const WHISPER_HOP_LENGTH: usize = 160;
pub const WHISPER_N_MELS: usize = 80;
pub const WHISPER_NB_MAX_FRAMES: usize = 3000;
pub const WHISPER_N_SAMPLES: usize = 480_000; // 30s @ 16kHz
const BLUESTEIN_M: usize = 1024;
const N_FREQ_BINS: usize = WHISPER_N_FFT / 2 + 1; // 201

/// Downmix interleaved multi-channel f32 samples into mono f32.
#[allow(dead_code)]
pub fn interleaved_to_mono_f32(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    let mut mono = Vec::with_capacity(samples.len() / channels);
    for frame in samples.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push((sum / channels as f32).clamp(-1.0, 1.0));
    }
    mono
}

/// Computes normalized RMS input level in `0.0..=1.0` for live UI metering.
pub fn compute_input_level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    // Scale normal speech RMS (~0.02..0.25) visibly into 0..1.
    (rms * 4.5).clamp(0.0, 1.0)
}

/// Resample mono f32 audio from `src_rate` Hz to 16 kHz PCM i16.
/// Uses anti-aliased window averaging when downsampling and linear interpolation otherwise.
pub fn resample_to_16khz_mono(mono: &[f32], src_rate: u32) -> Vec<i16> {
    if mono.is_empty() || src_rate == 0 {
        return Vec::new();
    }
    if src_rate == TARGET_SAMPLE_RATE {
        return mono
            .iter()
            .map(|&s| (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)
            .collect();
    }

    let ratio = src_rate as f64 / TARGET_SAMPLE_RATE as f64;
    let out_len = ((mono.len() as f64) / ratio).floor() as usize;
    if out_len == 0 {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(out_len);
    if src_rate > TARGET_SAMPLE_RATE {
        // Windowed average around each target sample center (low-pass anti-aliasing)
        let half_win = ratio * 0.5;
        for i in 0..out_len {
            let center = (i as f64 + 0.5) * ratio;
            let start = (center - half_win).floor().max(0.0) as usize;
            let end = (center + half_win).ceil().min(mono.len() as f64) as usize;
            let sample = if end > start {
                let sum: f32 = mono[start..end].iter().copied().sum();
                sum / (end - start) as f32
            } else {
                mono[start.min(mono.len() - 1)]
            };
            out.push((sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16);
        }
    } else {
        // Linear interpolation upsampling
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let idx = pos.floor() as usize;
            let frac = (pos - idx as f64) as f32;
            let s0 = mono[idx.min(mono.len() - 1)];
            let s1 = mono[(idx + 1).min(mono.len() - 1)];
            let sample = s0 + (s1 - s0) * frac;
            out.push((sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16);
        }
    }

    out
}

/// Non-failing RMS-based silence trimming for live streaming previews.
pub fn trim_silence_optional(pcm_16k: &[i16]) -> Option<Vec<i16>> {
    let min_samples = (TARGET_SAMPLE_RATE as usize * MIN_SPEECH_MS) / 1000;
    if pcm_16k.len() < min_samples {
        return None;
    }

    let frame_len = (TARGET_SAMPLE_RATE as usize * SILENCE_FRAME_MS) / 1000; // 320 samples
    let frames: Vec<&[i16]> = pcm_16k.chunks(frame_len).collect();
    if frames.is_empty() {
        return None;
    }

    let mut frame_active = Vec::with_capacity(frames.len());
    let mut max_rms: f32 = 0.0;
    let mut max_peak: f32 = 0.0;

    for frame in &frames {
        let mut sum_sq = 0.0f64;
        let mut peak = 0.0f32;
        for &s in *frame {
            let norm = (s as f32) / 32768.0;
            let abs = norm.abs();
            if abs > peak {
                peak = abs;
            }
            sum_sq += (norm as f64) * (norm as f64);
        }
        let rms = (sum_sq / frame.len() as f64).sqrt() as f32;
        if rms > max_rms {
            max_rms = rms;
        }
        if peak > max_peak {
            max_peak = peak;
        }
        frame_active.push(rms >= SPEECH_RMS_THRESHOLD || peak >= SPEECH_PEAK_THRESHOLD);
    }

    if max_rms < SPEECH_RMS_THRESHOLD && max_peak < SPEECH_PEAK_THRESHOLD {
        return None;
    }

    let first_active = frame_active.iter().position(|&a| a);
    let last_active = frame_active.iter().rposition(|&a| a);

    let (Some(first), Some(last)) = (first_active, last_active) else {
        return None;
    };

    let start_frame = first.saturating_sub(EDGE_PADDING_FRAMES);
    let end_frame = (last + 1 + EDGE_PADDING_FRAMES).min(frames.len());
    let start_sample = start_frame * frame_len;
    let end_sample = (end_frame * frame_len).min(pcm_16k.len());

    let trimmed = pcm_16k[start_sample..end_sample].to_vec();
    if trimmed.len() < min_samples {
        return None;
    }

    Some(trimmed)
}

/// RMS-based silence detection and leading/trailing silence trimming on 16 kHz mono PCM.
/// Rejects empty / silent recordings with a clear user-facing error.
pub fn trim_silence_and_validate(pcm_16k: &[i16]) -> Result<Vec<i16>, String> {
    let min_samples = (TARGET_SAMPLE_RATE as usize * MIN_SPEECH_MS) / 1000;
    if pcm_16k.len() < min_samples {
        return Err(
            "Recording was too short. Speak clearly while recording, then stop.".to_string(),
        );
    }

    trim_silence_optional(pcm_16k).ok_or_else(|| {
        "No speech detected. Speak clearly closer to your microphone and try again.".to_string()
    })
}

const STREAM_FRAME_LEN: usize = (TARGET_SAMPLE_RATE as usize * SILENCE_FRAME_MS) / 1000; // 320 samples (20 ms)
const STREAM_PRE_ROLL_FRAMES: usize = 14; // 280 ms
const STREAM_SILENCE_FLUSH_FRAMES: usize = 24; // 480 ms pause
const STREAM_TAIL_KEEP_FRAMES: usize = 6; // 120 ms trailing context
const STREAM_SOFT_SPLIT_FRAMES: usize = 200; // 4.0 s
const STREAM_HARD_SPLIT_FRAMES: usize = 275; // 5.5 s
const STREAM_MIN_ACTIVE_FRAMES: usize = 7; // 140 ms
const STREAM_RMS_THRESHOLD: f32 = 0.0055;
const STREAM_PEAK_THRESHOLD: f32 = 0.020;
const STREAM_STRONG_PEAK_THRESHOLD: f32 = 0.045;
const STREAM_DIP_RMS_THRESHOLD: f32 = 0.015;

fn frame_rms_and_peak(frame: &[i16]) -> (f32, f32) {
    if frame.is_empty() {
        return (0.0, 0.0);
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    for &s in frame {
        let norm = (s as f32) / 32768.0;
        let abs = norm.abs();
        if abs > peak {
            peak = abs;
        }
        sum_sq += (norm as f64) * (norm as f64);
    }
    let rms = (sum_sq / frame.len() as f64).sqrt() as f32;
    (rms, peak)
}

/// Stateful 20ms-frame Voice Activity Detector for continuous hands-free dictation.
/// Emits complete speech phrases on natural ~480ms pauses (and splits long continuous
/// speech around 4.0–5.5s on energy dips) without losing leading or trailing consonants.
pub struct StreamingVad {
    remainder: Vec<i16>,
    pre_roll: std::collections::VecDeque<Vec<i16>>,
    in_speech: bool,
    onset_active_frames: usize,
    segment_frames: Vec<Vec<i16>>,
    active_frames_in_segment: usize,
    trailing_silent_frames: usize,
}

impl Default for StreamingVad {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamingVad {
    pub fn new() -> Self {
        Self {
            remainder: Vec::with_capacity(STREAM_FRAME_LEN),
            pre_roll: std::collections::VecDeque::with_capacity(STREAM_PRE_ROLL_FRAMES + 2),
            in_speech: false,
            onset_active_frames: 0,
            segment_frames: Vec::new(),
            active_frames_in_segment: 0,
            trailing_silent_frames: 0,
        }
    }

    pub fn push_16khz(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        let mut completed = Vec::new();
        if samples.is_empty() {
            return completed;
        }

        let mut offset = 0usize;
        if !self.remainder.is_empty() {
            let need = STREAM_FRAME_LEN.saturating_sub(self.remainder.len());
            let take = need.min(samples.len());
            self.remainder.extend_from_slice(&samples[..take]);
            offset = take;
            if self.remainder.len() == STREAM_FRAME_LEN {
                let frame = std::mem::take(&mut self.remainder);
                if let Some(seg) = self.process_frame(frame) {
                    completed.push(seg);
                }
            }
        }

        while offset + STREAM_FRAME_LEN <= samples.len() {
            let frame = samples[offset..offset + STREAM_FRAME_LEN].to_vec();
            offset += STREAM_FRAME_LEN;
            if let Some(seg) = self.process_frame(frame) {
                completed.push(seg);
            }
        }

        if offset < samples.len() {
            self.remainder.extend_from_slice(&samples[offset..]);
        }

        completed
    }

    fn process_frame(&mut self, frame: Vec<i16>) -> Option<Vec<i16>> {
        let (rms, peak) = frame_rms_and_peak(&frame);
        let active = rms >= STREAM_RMS_THRESHOLD || peak >= STREAM_PEAK_THRESHOLD;

        if !self.in_speech {
            self.pre_roll.push_back(frame);
            if active {
                self.onset_active_frames += 1;
                if self.onset_active_frames >= 2 || peak >= STREAM_STRONG_PEAK_THRESHOLD {
                    self.in_speech = true;
                    self.segment_frames.extend(self.pre_roll.drain(..));
                    self.active_frames_in_segment = self.onset_active_frames;
                    self.trailing_silent_frames = 0;
                    self.onset_active_frames = 0;
                    return None;
                }
            } else {
                self.onset_active_frames = 0;
            }
            while self.pre_roll.len() > STREAM_PRE_ROLL_FRAMES {
                self.pre_roll.pop_front();
            }
            return None;
        }

        self.segment_frames.push(frame);
        if active {
            self.active_frames_in_segment += 1;
            self.trailing_silent_frames = 0;
        } else {
            self.trailing_silent_frames += 1;
        }

        let pause_flush = self.trailing_silent_frames >= STREAM_SILENCE_FLUSH_FRAMES;
        let soft_split =
            self.segment_frames.len() >= STREAM_SOFT_SPLIT_FRAMES && rms < STREAM_DIP_RMS_THRESHOLD;
        let hard_split = self.segment_frames.len() >= STREAM_HARD_SPLIT_FRAMES;

        if pause_flush {
            let excess = self
                .trailing_silent_frames
                .saturating_sub(STREAM_TAIL_KEEP_FRAMES);
            let keep_len = self.segment_frames.len().saturating_sub(excess);
            self.segment_frames.truncate(keep_len);

            let out = if self.active_frames_in_segment >= STREAM_MIN_ACTIVE_FRAMES {
                Some(flatten_frames(&self.segment_frames))
            } else {
                None
            };
            self.reset_speech_state();
            return out;
        }

        if soft_split || hard_split {
            let out = if self.active_frames_in_segment >= STREAM_MIN_ACTIVE_FRAMES {
                Some(flatten_frames(&self.segment_frames))
            } else {
                None
            };
            // Preserve a brief 40ms lead-in into pre_roll if speech continues seamlessly across split.
            let overlap: Vec<Vec<i16>> = if active && self.segment_frames.len() >= 2 {
                self.segment_frames[self.segment_frames.len() - 2..].to_vec()
            } else {
                Vec::new()
            };
            self.reset_speech_state();
            self.pre_roll.extend(overlap);
            return out;
        }

        None
    }

    pub fn flush_remaining(&mut self) -> Option<Vec<i16>> {
        let tail = std::mem::take(&mut self.remainder);
        if !self.in_speech {
            self.reset_speech_state();
            return None;
        }

        let out = if self.active_frames_in_segment >= STREAM_MIN_ACTIVE_FRAMES {
            let mut pcm = flatten_frames(&self.segment_frames);
            pcm.extend_from_slice(&tail);
            Some(pcm)
        } else {
            None
        };
        self.reset_speech_state();
        out
    }

    fn reset_speech_state(&mut self) {
        self.in_speech = false;
        self.onset_active_frames = 0;
        self.segment_frames.clear();
        self.active_frames_in_segment = 0;
        self.trailing_silent_frames = 0;
        self.pre_roll.clear();
    }
}

fn flatten_frames(frames: &[Vec<i16>]) -> Vec<i16> {
    let total: usize = frames.iter().map(|f| f.len()).sum();
    let mut out = Vec::with_capacity(total);
    for f in frames {
        out.extend_from_slice(f);
    }
    out
}

/// Hand-write a standard 44-byte RIFF/WAVE PCM header (16 kHz, mono, 16-bit LE) in memory.
pub fn encode_wav_16k_mono(pcm: &[i16]) -> Vec<u8> {
    let data_bytes = (pcm.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let sample_rate = TARGET_SAMPLE_RATE;
    let channels = 1u16;
    let bits_per_sample = 16u16;
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * (block_align as u32);

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // AudioFormat = PCM (1)
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits_per_sample.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in pcm {
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    buf
}

/// Decode PCM 16-bit LE samples from an in-memory RIFF/WAVE buffer.
pub fn decode_wav_pcm_i16(wav_bytes: &[u8]) -> Result<Vec<i16>, String> {
    if wav_bytes.len() < 44 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err("Invalid WAV buffer.".to_string());
    }

    let mut pos = 12usize;
    while pos + 8 <= wav_bytes.len() {
        let chunk_id = &wav_bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            wav_bytes[pos + 4],
            wav_bytes[pos + 5],
            wav_bytes[pos + 6],
            wav_bytes[pos + 7],
        ]) as usize;
        pos += 8;
        if chunk_id == b"data" {
            let end = pos.saturating_add(chunk_size).min(wav_bytes.len());
            let data = &wav_bytes[pos..end];
            let mut out = Vec::with_capacity(data.len() / 2);
            for pair in data.chunks_exact(2) {
                out.push(i16::from_le_bytes([pair[0], pair[1]]));
            }
            return Ok(out);
        }
        pos = pos.saturating_add(chunk_size);
        if chunk_size % 2 == 1 {
            pos = pos.saturating_add(1);
        }
    }

    Err("WAV data chunk not found.".to_string())
}

#[derive(Clone, Copy, Default)]
struct Complex64 {
    re: f64,
    im: f64,
}

impl Complex64 {
    #[inline]
    fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.re + rhs.re, self.im + rhs.im)
    }
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.re - rhs.re, self.im - rhs.im)
    }
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self::new(
            self.re * rhs.re - self.im * rhs.im,
            self.re * rhs.im + self.im * rhs.re,
        )
    }
}

struct WhisperDspTables {
    hann_window: [f64; WHISPER_N_FFT],
    chirp_neg: [Complex64; WHISPER_N_FFT],
    fft_b: [Complex64; BLUESTEIN_M],
    bit_rev: [usize; BLUESTEIN_M],
    twiddles_fwd: Vec<Vec<Complex64>>,
    twiddles_inv: Vec<Vec<Complex64>>,
    mel_filters: Vec<f32>, // [WHISPER_N_MELS * N_FREQ_BINS]
}

static WHISPER_TABLES: OnceLock<WhisperDspTables> = OnceLock::new();

fn radix2_fft_inplace(
    buf: &mut [Complex64; BLUESTEIN_M],
    bit_rev: &[usize; BLUESTEIN_M],
    twiddles: &[Vec<Complex64>],
    inverse: bool,
) {
    for i in 0..BLUESTEIN_M {
        let j = bit_rev[i];
        if i < j {
            buf.swap(i, j);
        }
    }
    for (stage_idx, stage_tw) in twiddles.iter().enumerate() {
        let half = 1usize << stage_idx;
        let step = half << 1;
        for block in (0..BLUESTEIN_M).step_by(step) {
            for k in 0..half {
                let u = buf[block + k];
                let t = buf[block + k + half].mul(stage_tw[k]);
                buf[block + k] = u.add(t);
                buf[block + k + half] = u.sub(t);
            }
        }
    }
    if inverse {
        let scale = 1.0 / (BLUESTEIN_M as f64);
        for c in buf.iter_mut() {
            c.re *= scale;
            c.im *= scale;
        }
    }
}

fn hz_to_mel_slaney(hz: f64) -> f64 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if hz >= min_log_hz {
        min_log_mel + (hz / min_log_hz).ln() / logstep
    } else {
        hz / f_sp
    }
}

fn mel_to_hz_slaney(mel: f64) -> f64 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if mel >= min_log_mel {
        min_log_hz * (logstep * (mel - min_log_mel)).exp()
    } else {
        f_sp * mel
    }
}

fn build_whisper_tables() -> WhisperDspTables {
    let mut hann_window = [0.0f64; WHISPER_N_FFT];
    for k in 0..WHISPER_N_FFT {
        hann_window[k] =
            0.5 * (1.0 - (2.0 * std::f64::consts::PI * (k as f64) / (WHISPER_N_FFT as f64)).cos());
    }

    let mut bit_rev = [0usize; BLUESTEIN_M];
    let log2_m = BLUESTEIN_M.trailing_zeros() as usize; // 10
    for i in 0..BLUESTEIN_M {
        let mut rev = 0usize;
        let mut x = i;
        for _ in 0..log2_m {
            rev = (rev << 1) | (x & 1);
            x >>= 1;
        }
        bit_rev[i] = rev;
    }

    let mut twiddles_fwd = Vec::with_capacity(log2_m);
    let mut twiddles_inv = Vec::with_capacity(log2_m);
    for stage in 0..log2_m {
        let half = 1usize << stage;
        let step = half << 1;
        let mut fwd = Vec::with_capacity(half);
        let mut inv = Vec::with_capacity(half);
        for k in 0..half {
            let angle = 2.0 * std::f64::consts::PI * (k as f64) / (step as f64);
            fwd.push(Complex64::new(angle.cos(), -angle.sin()));
            inv.push(Complex64::new(angle.cos(), angle.sin()));
        }
        twiddles_fwd.push(fwd);
        twiddles_inv.push(inv);
    }

    let mut chirp_neg = [Complex64::default(); WHISPER_N_FFT];
    let mut b_buf = [Complex64::default(); BLUESTEIN_M];
    b_buf[0] = Complex64::new(1.0, 0.0);
    chirp_neg[0] = Complex64::new(1.0, 0.0);

    for k in 1..WHISPER_N_FFT {
        let angle = std::f64::consts::PI * ((k * k) as f64) / (WHISPER_N_FFT as f64);
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        chirp_neg[k] = Complex64::new(cos_a, -sin_a);
        let pos = Complex64::new(cos_a, sin_a);
        b_buf[k] = pos;
        b_buf[BLUESTEIN_M - k] = pos;
    }

    radix2_fft_inplace(&mut b_buf, &bit_rev, &twiddles_fwd, false);

    // 80-bin Slaney Mel filterbank (0..8000 Hz, area-normalized)
    let mel_min = hz_to_mel_slaney(0.0);
    let mel_max = hz_to_mel_slaney(8000.0);
    let n_pts = WHISPER_N_MELS + 2; // 82
    let mut mel_hz = Vec::with_capacity(n_pts);
    for i in 0..n_pts {
        let mel = mel_min + (mel_max - mel_min) * (i as f64) / ((n_pts - 1) as f64);
        mel_hz.push(mel_to_hz_slaney(mel));
    }

    let mut fft_freqs = Vec::with_capacity(N_FREQ_BINS);
    for k in 0..N_FREQ_BINS {
        fft_freqs.push((k as f64) * 8000.0 / ((N_FREQ_BINS - 1) as f64));
    }

    let mut mel_filters = vec![0.0f32; WHISPER_N_MELS * N_FREQ_BINS];
    for m in 0..WHISPER_N_MELS {
        let f_left = mel_hz[m];
        let f_center = mel_hz[m + 1];
        let f_right = mel_hz[m + 2];
        let enorm = 2.0 / (f_right - f_left).max(1e-12);
        let row_offset = m * N_FREQ_BINS;
        for (k, &freq) in fft_freqs.iter().enumerate() {
            let lower = (freq - f_left) / (f_center - f_left).max(1e-12);
            let upper = (f_right - freq) / (f_right - f_center).max(1e-12);
            let w = lower.min(upper).max(0.0) * enorm;
            mel_filters[row_offset + k] = w as f32;
        }
    }

    WhisperDspTables {
        hann_window,
        chirp_neg,
        fft_b: b_buf,
        bit_rev,
        twiddles_fwd,
        twiddles_inv,
        mel_filters,
    }
}

fn bluestein_power_spectrum_400(
    frame: &[f64],
    tables: &WhisperDspTables,
    out_power: &mut [f32; N_FREQ_BINS],
) {
    let mut a_buf = [Complex64::default(); BLUESTEIN_M];
    for n in 0..WHISPER_N_FFT {
        let windowed = frame[n] * tables.hann_window[n];
        let c = tables.chirp_neg[n];
        a_buf[n] = Complex64::new(windowed * c.re, windowed * c.im);
    }

    radix2_fft_inplace(&mut a_buf, &tables.bit_rev, &tables.twiddles_fwd, false);
    for i in 0..BLUESTEIN_M {
        a_buf[i] = a_buf[i].mul(tables.fft_b[i]);
    }
    radix2_fft_inplace(&mut a_buf, &tables.bit_rev, &tables.twiddles_inv, true);

    for k in 0..N_FREQ_BINS {
        let xk = a_buf[k].mul(tables.chirp_neg[k]);
        out_power[k] = (xk.re * xk.re + xk.im * xk.im) as f32;
    }
}

/// Computes Whisper's 80-bin Slaney log-Mel spectrogram `[1, 80, 3000]` flattened row-major (`[80][3000]`).
pub fn compute_whisper_log_mel(pcm_16k: &[i16]) -> Vec<f32> {
    let tables = WHISPER_TABLES.get_or_init(build_whisper_tables);

    // Normalize to float32 [-1, 1], strip microphone DC bias, gently boost quiet speech, and pad to 30s
    let mut wave = vec![0.0f64; WHISPER_N_SAMPLES];
    let copy_len = pcm_16k.len().min(WHISPER_N_SAMPLES);
    if copy_len > 0 {
        let sum: f64 = pcm_16k[..copy_len]
            .iter()
            .map(|&s| (s as f64) / 32768.0)
            .sum();
        let mean = sum / (copy_len as f64);

        let mut max_abs = 0.0f64;
        let mut sum_sq = 0.0f64;
        for (dst, &s) in wave[..copy_len].iter_mut().zip(pcm_16k[..copy_len].iter()) {
            let centered = ((s as f64) / 32768.0 - mean).clamp(-1.0, 1.0);
            *dst = centered;
            let a = centered.abs();
            if a > max_abs {
                max_abs = a;
            }
            sum_sq += centered * centered;
        }

        let rms = (sum_sq / (copy_len as f64)).sqrt();
        if rms > 0.002 && max_abs > 1e-4 && max_abs < 0.35 {
            let gain = (0.65 / max_abs).min(4.0);
            for dst in wave[..copy_len].iter_mut() {
                *dst = (*dst * gain).clamp(-1.0, 1.0);
            }
        }
    }

    // Reflect padding of n_fft / 2 = 200 samples on both sides (matching torch.stft center=True)
    let pad = WHISPER_N_FFT / 2; // 200
    let mut padded = vec![0.0f64; WHISPER_N_SAMPLES + pad * 2];
    for i in 0..pad {
        padded[i] = wave[pad - i];
    }
    padded[pad..pad + WHISPER_N_SAMPLES].copy_from_slice(&wave);
    for i in 0..pad {
        padded[pad + WHISPER_N_SAMPLES + i] = wave[WHISPER_N_SAMPLES - 2 - i];
    }

    let mut mel_spec = vec![0.0f32; WHISPER_N_MELS * WHISPER_NB_MAX_FRAMES];
    let mut power = [0.0f32; N_FREQ_BINS];
    let mut max_log = f32::NEG_INFINITY;

    for frame_idx in 0..WHISPER_NB_MAX_FRAMES {
        let start = frame_idx * WHISPER_HOP_LENGTH;
        let slice = &padded[start..start + WHISPER_N_FFT];

        if slice.iter().all(|&v| v == 0.0) {
            let log_zero = (1e-10f32).log10();
            if log_zero > max_log {
                max_log = log_zero;
            }
            for m in 0..WHISPER_N_MELS {
                mel_spec[m * WHISPER_NB_MAX_FRAMES + frame_idx] = log_zero;
            }
            continue;
        }

        bluestein_power_spectrum_400(slice, tables, &mut power);

        for m in 0..WHISPER_N_MELS {
            let filter_row = &tables.mel_filters[m * N_FREQ_BINS..(m + 1) * N_FREQ_BINS];
            let mut acc = 0.0f32;
            for k in 0..N_FREQ_BINS {
                acc += filter_row[k] * power[k];
            }
            let log_val = acc.max(1e-10).log10();
            if log_val > max_log {
                max_log = log_val;
            }
            mel_spec[m * WHISPER_NB_MAX_FRAMES + frame_idx] = log_val;
        }
    }

    let floor_val = max_log - 8.0;
    for v in &mut mel_spec {
        *v = ((*v).max(floor_val) + 4.0) / 4.0;
    }

    mel_spec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo_and_resamples_48k_to_16k() {
        // 1.0 second at 48kHz stereo -> 16,000 samples at 16kHz mono
        let mut stereo = Vec::with_capacity(48_000 * 2);
        for i in 0..48_000 {
            let t = i as f32 / 48_000.0;
            let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5;
            stereo.push(s);
            stereo.push(s);
        }
        let mono = interleaved_to_mono_f32(&stereo, 2);
        assert_eq!(mono.len(), 48_000);

        let pcm_16k = resample_to_16khz_mono(&mono, 48_000);
        assert_eq!(pcm_16k.len(), 16_000);
    }

    #[test]
    fn rejects_silence_and_trims_leading_trailing_silence() {
        let silent = vec![0i16; 16_000];
        let err = trim_silence_and_validate(&silent).unwrap_err();
        assert!(err.contains("No speech detected"));

        // 1s silence + 0.5s tone + 1s silence = 2.5s (40,000 samples)
        let mut clip = vec![0i16; 16_000];
        for i in 0..8_000 {
            let t = i as f32 / 16_000.0;
            clip.push(((2.0 * std::f32::consts::PI * 300.0 * t).sin() * 12000.0) as i16);
        }
        clip.extend(vec![0i16; 16_000]);

        let trimmed = trim_silence_and_validate(&clip).unwrap();
        // Should keep 0.5s tone (8,000) + ~480ms edge padding (7,680) -> under original 40,000
        assert!(trimmed.len() >= 8_000 && trimmed.len() < 16_000);
    }

    #[test]
    fn hand_written_wav_header_is_valid_44_bytes_pcm_16k_mono_and_decodes() {
        let pcm = vec![100i16, -200, 300, -400];
        let wav = encode_wav_16k_mono(&pcm);
        assert_eq!(wav.len(), 44 + 8);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 44);
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(wav[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1); // PCM
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1); // Mono
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32_000);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        assert_eq!(decode_wav_pcm_i16(&wav).unwrap(), pcm);
    }

    #[test]
    fn bluestein_400_power_spectrum_matches_exact_dft() {
        let tables = WHISPER_TABLES.get_or_init(build_whisper_tables);
        let mut frame = [0.0f64; WHISPER_N_FFT];
        for n in 0..WHISPER_N_FFT {
            let t = n as f64 / 16_000.0;
            frame[n] = 0.6 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()
                + 0.3 * (2.0 * std::f64::consts::PI * 1200.0 * t).cos();
        }

        let mut fast_power = [0.0f32; N_FREQ_BINS];
        bluestein_power_spectrum_400(&frame, tables, &mut fast_power);

        let mut max_err = 0.0f64;
        for k in 0..N_FREQ_BINS {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for n in 0..WHISPER_N_FFT {
                let w = frame[n] * tables.hann_window[n];
                let angle = -2.0 * std::f64::consts::PI * ((k * n) as f64) / (WHISPER_N_FFT as f64);
                re += w * angle.cos();
                im += w * angle.sin();
            }
            let exact_p = re * re + im * im;
            let err = ((fast_power[k] as f64) - exact_p).abs();
            if err > max_err {
                max_err = err;
            }
        }
        assert!(
            max_err < 1e-4,
            "Bluestein DFT max power error {max_err} >= 1e-4"
        );
    }

    #[test]
    fn whisper_log_mel_produces_80x3000_finite_normalized_features() {
        let mut pcm = Vec::with_capacity(16_000);
        for i in 0..16_000 {
            let t = i as f32 / 16_000.0;
            pcm.push(((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 14000.0) as i16);
        }
        let mel = compute_whisper_log_mel(&pcm);
        assert_eq!(mel.len(), WHISPER_N_MELS * WHISPER_NB_MAX_FRAMES);
        assert!(mel.iter().all(|v| v.is_finite()));
        // Silent frames are clamped to (max_log - 8 + 4)/4 <= max normalized value
        let min_v = mel.iter().copied().fold(f32::INFINITY, f32::min);
        let max_v = mel.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(max_v > min_v);
    }

    #[test]
    fn streaming_vad_emits_phrases_on_pause_splits_long_speech_and_ignores_clicks() {
        let mut vad = StreamingVad::new();

        // 1. Pure silence emits nothing
        assert!(vad.push_16khz(&vec![0i16; 16_000]).is_empty());
        assert!(vad.flush_remaining().is_none());

        // 2. Short 60ms click + silence is ignored
        let mut click = vec![8000i16; 960];
        click.extend(vec![0i16; 12_000]);
        assert!(vad.push_16khz(&click).is_empty());
        assert!(vad.flush_remaining().is_none());

        // 3. 0.5s speech + 0.6s silence emits one segment (fed in uneven chunk sizes like 560 samples)
        let mut phrase = vec![0i16; 4_800]; // 300ms lead-in
        for i in 0..8_000 {
            let t = i as f32 / 16_000.0;
            phrase.push(((2.0 * std::f32::consts::PI * 260.0 * t).sin() * 10000.0) as i16);
        }
        phrase.extend(vec![0i16; 9_600]); // 600ms pause

        let mut emitted = Vec::new();
        for chunk in phrase.chunks(560) {
            emitted.extend(vad.push_16khz(chunk));
        }
        assert_eq!(emitted.len(), 1);
        assert!(emitted[0].len() >= 8_000 && emitted[0].len() <= 16_000);

        // 4. Continuous 6s speech splits automatically before 6s finishes
        let mut long_speech = Vec::with_capacity(96_000);
        for i in 0..96_000 {
            let t = i as f32 / 16_000.0;
            long_speech.push(((2.0 * std::f32::consts::PI * 300.0 * t).sin() * 9000.0) as i16);
        }
        let long_emitted = vad.push_16khz(&long_speech);
        assert!(!long_emitted.is_empty(), "long speech should split before 6s");
        let tail = vad.flush_remaining();
        assert!(tail.is_some(), "trailing active speech should flush on stop");
    }
}
