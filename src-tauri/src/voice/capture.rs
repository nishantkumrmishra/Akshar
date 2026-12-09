use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind as CpalErrorKind, SampleFormat, Stream, StreamConfig};
use serde::Serialize;

use crate::voice::dsp;

pub const MAX_RECORDING_MS: u64 = 28_500;
pub const CONTINUOUS_MAX_RECORDING_MS: u64 = 600_000;
pub const MIN_MIC_SENSITIVITY: f32 = 0.25;
pub const MAX_MIC_SENSITIVITY: f32 = 3.0;
pub const DEFAULT_MIC_SENSITIVITY: f32 = 1.0;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MicrophoneDevice {
    pub name: String,
    pub is_default: bool,
}

pub struct CapturedAudio {
    pub wav_bytes: Vec<u8>,
    #[allow(dead_code)]
    pub duration_ms: u64,
}

pub struct AudioRecorder {
    _stream: Stream,
    sample_rate: u32,
    samples_mono: Arc<Mutex<Vec<f32>>>,
    level_bits: Arc<AtomicU32>,
    sensitivity_bits: Arc<AtomicU32>,
    stream_error: Arc<Mutex<Option<String>>>,
}

pub fn normalize_sensitivity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_MIC_SENSITIVITY, MAX_MIC_SENSITIVITY)
    } else {
        DEFAULT_MIC_SENSITIVITY
    }
}

/// Linear below `0.85`, smooth asymptotic soft-knee compression up to `0.99`
/// so high microphone sensitivity boosts quiet speech without hard flat-top clipping.
#[inline]
pub(crate) fn soft_limit_sample(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    const KNEE: f32 = 0.85;
    const HEADROOM: f32 = 0.14;
    let abs_x = x.abs();
    if abs_x <= KNEE {
        x
    } else {
        let excess = (abs_x - KNEE) / HEADROOM;
        let compressed = KNEE + HEADROOM * (excess / (1.0 + excess));
        compressed.copysign(x)
    }
}

pub fn list_input_devices() -> Result<Vec<MicrophoneDevice>, String> {
    let host = cpal::default_host();
    let default_dev = host.default_input_device();
    let default_id = default_dev.as_ref().and_then(|d| d.id().ok());
    let default_name = default_dev.as_ref().map(|d| d.to_string());

    let devices = host.input_devices().map_err(|e| classify_cpal_error(&e))?;

    let mut out = Vec::new();
    for dev in devices {
        let name = dev.to_string();
        if name.trim().is_empty() {
            continue;
        }
        let is_default = match (&default_id, dev.id().ok()) {
            (Some(a), Some(b)) => a == &b,
            _ => default_name.as_deref() == Some(name.as_str()),
        };
        out.push(MicrophoneDevice { name, is_default });
    }

    // Show system default microphone first while keeping original order for others.
    out.sort_by_key(|d| !d.is_default);
    Ok(out)
}

impl AudioRecorder {
    /// Start capturing from the system default microphone with 1.0x sensitivity.
    #[allow(dead_code)]
    pub fn start() -> Result<Self, String> {
        Self::start_with_options(None, DEFAULT_MIC_SENSITIVITY)
    }

    /// Start capturing microphone audio into memory only (no disk files).
    pub fn start_with_options(device_name: Option<&str>, sensitivity: f32) -> Result<Self, String> {
        let host = cpal::default_host();
        let requested_name = device_name.map(str::trim).filter(|s| !s.is_empty());

        let device = if let Some(target_name) = requested_name {
            let devices = host.input_devices().map_err(|e| classify_cpal_error(&e))?;
            devices
                .into_iter()
                .find(|d| d.to_string() == target_name)
                .ok_or_else(|| {
                    format!(
                        "Selected microphone \"{target_name}\" is not available. Connect it or select System Default in Settings."
                    )
                })?
        } else {
            host.default_input_device().ok_or_else(|| {
                "No microphone found. Connect or enable a microphone in Windows Sound settings."
                    .to_string()
            })?
        };

        let supported = device
            .default_input_config()
            .map_err(|e| classify_cpal_error(&e))?;

        let sample_rate = supported.sample_rate();
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let stream_cfg: StreamConfig = supported.into();

        // Pre-allocate mono f32 capacity in memory.
        let samples_mono = Arc::new(Mutex::new(Vec::with_capacity(sample_rate as usize * 4)));
        let level_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let sensitivity_bits =
            Arc::new(AtomicU32::new(normalize_sensitivity(sensitivity).to_bits()));
        let stream_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let err_ref = Arc::clone(&stream_error);
        let err_fn = move |err: cpal::Error| {
            // Buffer underruns/overruns (Xrun), real-time scheduling notices, and default route
            // changes are transient audio driver events on Windows and should not abort capture.
            if is_non_fatal_cpal_error(&err) {
                return;
            }
            let friendly = classify_cpal_error(&err);
            if let Ok(mut guard) = err_ref.lock() {
                if guard.is_none() {
                    *guard = Some(friendly);
                }
            }
        };

        let stream = match sample_format {
            SampleFormat::F32 => {
                let buf_ref = Arc::clone(&samples_mono);
                let lvl_ref = Arc::clone(&level_bits);
                let sens_ref = Arc::clone(&sensitivity_bits);
                let mut scratch = Vec::with_capacity(2048);
                device.build_input_stream(
                    stream_cfg,
                    move |data: &[f32], _| {
                        let gain = f32::from_bits(sens_ref.load(Ordering::Relaxed));
                        fill_mono_with_gain(data, channels, gain, &mut scratch, |s| s);
                        record_mono_chunk(&scratch, &lvl_ref, &buf_ref);
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::I16 => {
                let buf_ref = Arc::clone(&samples_mono);
                let lvl_ref = Arc::clone(&level_bits);
                let sens_ref = Arc::clone(&sensitivity_bits);
                let mut scratch = Vec::with_capacity(2048);
                let scale = 1.0f32 / (i16::MAX as f32 + 1.0);
                device.build_input_stream(
                    stream_cfg,
                    move |data: &[i16], _| {
                        let gain = f32::from_bits(sens_ref.load(Ordering::Relaxed));
                        fill_mono_with_gain(data, channels, gain, &mut scratch, |s| {
                            (s as f32) * scale
                        });
                        record_mono_chunk(&scratch, &lvl_ref, &buf_ref);
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::U16 => {
                let buf_ref = Arc::clone(&samples_mono);
                let lvl_ref = Arc::clone(&level_bits);
                let sens_ref = Arc::clone(&sensitivity_bits);
                let mut scratch = Vec::with_capacity(2048);
                device.build_input_stream(
                    stream_cfg,
                    move |data: &[u16], _| {
                        let gain = f32::from_bits(sens_ref.load(Ordering::Relaxed));
                        fill_mono_with_gain(data, channels, gain, &mut scratch, |s| {
                            ((s as f32) - 32768.0) / 32768.0
                        });
                        record_mono_chunk(&scratch, &lvl_ref, &buf_ref);
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::I32 => {
                let buf_ref = Arc::clone(&samples_mono);
                let lvl_ref = Arc::clone(&level_bits);
                let sens_ref = Arc::clone(&sensitivity_bits);
                let mut scratch = Vec::with_capacity(2048);
                let scale = 1.0f64 / (i32::MAX as f64 + 1.0);
                device.build_input_stream(
                    stream_cfg,
                    move |data: &[i32], _| {
                        let gain = f32::from_bits(sens_ref.load(Ordering::Relaxed));
                        fill_mono_with_gain(data, channels, gain, &mut scratch, |s| {
                            ((s as f64) * scale) as f32
                        });
                        record_mono_chunk(&scratch, &lvl_ref, &buf_ref);
                    },
                    err_fn,
                    None,
                )
            }
            other => {
                return Err(format!(
                    "Unsupported microphone audio format ({other:?}). Check your Windows microphone settings."
                ));
            }
        }
        .map_err(|e| classify_cpal_error(&e))?;

        stream.play().map_err(|e| classify_cpal_error(&e))?;

        Ok(Self {
            _stream: stream,
            sample_rate,
            samples_mono,
            level_bits,
            sensitivity_bits,
            stream_error,
        })
    }

    pub fn set_sensitivity(&self, sensitivity: f32) {
        self.sensitivity_bits.store(
            normalize_sensitivity(sensitivity).to_bits(),
            Ordering::Relaxed,
        );
    }

    pub fn current_level(&self) -> f32 {
        f32::from_bits(self.level_bits.load(Ordering::Relaxed))
    }

    pub fn stream_error(&self) -> Option<String> {
        self.stream_error.lock().ok().and_then(|g| g.clone())
    }

    /// Non-destructive snapshot of captured mono samples and source sample rate for live streaming previews.
    #[allow(dead_code)]
    pub fn snapshot_mono(&self) -> Option<(Vec<f32>, u32)> {
        let guard = self.samples_mono.lock().ok()?;
        if guard.is_empty() {
            return None;
        }
        Some((guard.clone(), self.sample_rate))
    }

    /// Non-destructive incremental read of newly captured mono samples since `*cursor`.
    pub fn drain_new_mono_since(&self, cursor: &mut usize) -> Option<(Vec<f32>, u32)> {
        let guard = self.samples_mono.lock().ok()?;
        let start = (*cursor).min(guard.len());
        if start >= guard.len() {
            return None;
        }
        let slice = guard[start..].to_vec();
        *cursor = guard.len();
        Some((slice, self.sample_rate))
    }

    /// Stop capture cleanly and return any remaining un-drained mono samples since `*cursor`.
    pub fn stop_and_drain_since(
        self,
        cursor: &mut usize,
    ) -> Result<Option<(Vec<f32>, u32)>, String> {
        let AudioRecorder {
            _stream,
            sample_rate,
            samples_mono,
            level_bits: _,
            sensitivity_bits: _,
            stream_error,
        } = self;

        drop(_stream);

        if let Some(err) = stream_error.lock().ok().and_then(|g| g.clone()) {
            return Err(err);
        }

        let guard = samples_mono
            .lock()
            .map_err(|_| "Microphone buffer lock poisoned.".to_string())?;
        let start = (*cursor).min(guard.len());
        if start >= guard.len() {
            return Ok(None);
        }
        let slice = guard[start..].to_vec();
        *cursor = guard.len();
        Ok(Some((slice, sample_rate)))
    }

    /// Stop recording, resample to 16 kHz mono, validate/trim silence, and encode WAV in memory.
    pub fn finish_in_memory(self) -> Result<CapturedAudio, String> {
        let AudioRecorder {
            _stream,
            sample_rate,
            samples_mono,
            level_bits: _,
            sensitivity_bits: _,
            stream_error,
        } = self;

        // Dropping stream stops audio callback cleanly before reading the buffer.
        drop(_stream);

        if let Some(err) = stream_error.lock().ok().and_then(|g| g.clone()) {
            return Err(err);
        }

        let mono = samples_mono
            .lock()
            .map_err(|_| "Microphone buffer lock poisoned.".to_string())?
            .clone();

        if mono.is_empty() {
            return Err(
                "No audio received from microphone. Check your mic or Windows microphone privacy settings."
                    .to_string(),
            );
        }

        let pcm_16k = dsp::resample_to_16khz_mono(&mono, sample_rate);
        let trimmed = dsp::trim_silence_and_validate(&pcm_16k)?;
        let duration_ms = ((trimmed.len() as u64) * 1000) / (dsp::TARGET_SAMPLE_RATE as u64);
        let wav_bytes = dsp::encode_wav_16k_mono(&trimmed);

        Ok(CapturedAudio {
            wav_bytes,
            duration_ms,
        })
    }
}

fn fill_mono_with_gain<T: Copy>(
    data: &[T],
    channels: usize,
    gain: f32,
    out: &mut Vec<f32>,
    to_f32: impl Fn(T) -> f32,
) {
    out.clear();
    if channels <= 1 {
        if out.capacity() < data.len() {
            out.reserve(data.len() - out.capacity());
        }
        for &s in data {
            out.push(soft_limit_sample(to_f32(s) * gain));
        }
        return;
    }

    let frames = data.len() / channels;
    if out.capacity() < frames {
        out.reserve(frames - out.capacity());
    }
    let inv_ch = 1.0f32 / (channels as f32);
    for frame in data.chunks_exact(channels) {
        let mut sum = 0.0f32;
        for &s in frame {
            sum += to_f32(s);
        }
        out.push(soft_limit_sample((sum * inv_ch) * gain));
    }
}

fn record_mono_chunk(mono: &[f32], lvl_ref: &AtomicU32, buf_ref: &Mutex<Vec<f32>>) {
    let level = dsp::compute_input_level(mono);
    lvl_ref.store(level.to_bits(), Ordering::Relaxed);
    if let Ok(mut guard) = buf_ref.try_lock() {
        guard.extend_from_slice(mono);
    }
}

fn is_non_fatal_cpal_error(err: &cpal::Error) -> bool {
    if matches!(
        err.kind(),
        CpalErrorKind::Xrun | CpalErrorKind::RealtimeDenied | CpalErrorKind::DeviceChanged
    ) {
        return true;
    }
    let lower = err.to_string().to_ascii_lowercase();
    lower.contains("underrun") || lower.contains("overrun") || lower.contains("xrun")
}

fn classify_cpal_error(err: &cpal::Error) -> String {
    let raw = err.to_string();
    let lower = raw.to_ascii_lowercase();
    match err.kind() {
        CpalErrorKind::PermissionDenied => {
            "Microphone permission denied. Enable microphone access in Windows Settings → Privacy & security → Microphone."
                .to_string()
        }
        CpalErrorKind::DeviceNotAvailable => {
            "No microphone found. Connect or enable a microphone in Windows Sound settings."
                .to_string()
        }
        CpalErrorKind::DeviceBusy => {
            "Microphone is busy in another application. Close exclusive audio apps and try again."
                .to_string()
        }
        _ if lower.contains("access is denied")
            || lower.contains("0x80070005")
            || lower.contains("permission")
            || lower.contains("denied") =>
        {
            "Microphone permission denied. Enable microphone access in Windows Settings → Privacy & security → Microphone."
                .to_string()
        }
        _ if lower.contains("no such device")
            || lower.contains("0x80070490")
            || lower.contains("element not found") =>
        {
            "No microphone found. Connect or enable a microphone in Windows Sound settings."
                .to_string()
        }
        _ => format!("Microphone error: {raw}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xrun_and_realtime_errors_are_non_fatal() {
        assert!(is_non_fatal_cpal_error(&cpal::Error::new(
            CpalErrorKind::Xrun
        )));
        assert!(is_non_fatal_cpal_error(&cpal::Error::with_message(
            CpalErrorKind::Other,
            "A buffer underrun or overrun occurred."
        )));
        assert!(is_non_fatal_cpal_error(&cpal::Error::new(
            CpalErrorKind::RealtimeDenied
        )));
        assert!(!is_non_fatal_cpal_error(&cpal::Error::new(
            CpalErrorKind::PermissionDenied
        )));
        assert!(!is_non_fatal_cpal_error(&cpal::Error::new(
            CpalErrorKind::DeviceNotAvailable
        )));
    }

    #[test]
    fn downmix_and_sensitivity_gain_soft_limits_cleanly() {
        let stereo = [0.25f32, 0.25, -0.6, -0.6];
        let mut out = Vec::new();
        fill_mono_with_gain(&stereo, 2, 2.0, &mut out, |s| s);
        assert_eq!(out.len(), 2);
        assert!((out[0] - 0.5).abs() < 1e-6);
        // -0.6 * 2.0 = -1.2 -> soft knee limits smoothly into (-0.99, -0.85) without flat-top -1.0
        assert!(out[1] > -0.99 && out[1] < -0.90, "got {}", out[1]);
        assert!(soft_limit_sample(2.0) > soft_limit_sample(1.0));
        assert!(soft_limit_sample(5.0) < 0.99);
        assert_eq!(soft_limit_sample(f32::NAN), 0.0);

        assert_eq!(normalize_sensitivity(f32::NAN), DEFAULT_MIC_SENSITIVITY);
        assert_eq!(normalize_sensitivity(0.05), MIN_MIC_SENSITIVITY);
        assert_eq!(normalize_sensitivity(10.0), MAX_MIC_SENSITIVITY);
    }
}
