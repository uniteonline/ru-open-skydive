//! Native Windows WASAPI Microphone + Zero-Driver Loopback Virtual Mic Capture (`cpal`).
//! Features 60fps RMS streaming, 0ms Push-to-Talk cutoff, fast 550ms VAD auto-stop,
//! and zero-disk 16kHz mono PCM16 WAV encoding.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Shared live PCM buffer used by the concurrent local sliding-window Whisper subtitle thread!
pub struct LiveAudioState {
    pub sample_rate: AtomicU32,
    pub speech_started: AtomicBool,
    pub samples: Mutex<Vec<f32>>,
}

impl LiveAudioState {
    pub fn new() -> Self {
        Self {
            sample_rate: AtomicU32::new(0),
            speech_started: AtomicBool::new(false),
            samples: Mutex::new(Vec::with_capacity(48000 * 6)),
        }
    }

    /// Snapshot the most recent `max_secs` of mono audio as a 16kHz PCM16 WAV buffer
    /// along with the total sample count captured so far.
    pub fn snapshot_tail_wav(&self, max_secs: f32) -> Option<(usize, Vec<u8>)> {
        let rate = self.sample_rate.load(Ordering::Acquire);
        if rate == 0 {
            return None;
        }
        let slice = {
            let guard = self.samples.lock().ok()?;
            let total = guard.len();
            if total < (rate as usize / 2) {
                return None;
            }
            let max_samples = ((rate as f32) * max_secs).round() as usize;
            let start = total.saturating_sub(max_samples);
            (total, guard[start..].to_vec())
        };
        let wav = encode_mono_f32_to_wav_16k(&slice.1, rate);
        Some((slice.0, wav))
    }

    /// Inspect how much audio (ms + RMS) arrived *after* `sample_offset` so post-release commit
    /// can decide whether the live partial subtitle already covered all spoken words (0ms extra STT!).
    pub fn tail_stats_since(&self, sample_offset: usize) -> (u64, f32, usize) {
        let rate = self.sample_rate.load(Ordering::Acquire).max(1) as usize;
        let guard = match self.samples.lock() {
            Ok(g) => g,
            Err(_) => return (0, 0.0, 0),
        };
        let total = guard.len();
        if total <= sample_offset {
            return (0, 0.0, total);
        }
        let tail = &guard[sample_offset..];
        let tail_ms = ((tail.len() as u64) * 1000) / (rate as u64);
        let sum_sq: f32 = tail.iter().map(|s| s * s).sum();
        let rms = (sum_sq / tail.len().max(1) as f32).sqrt();
        (tail_ms, rms, total)
    }
}

pub fn encode_mono_f32_to_wav_16k(mono: &[f32], src_rate: u32) -> Vec<u8> {
    let normalized = normalize_mono_agc(mono);
    let pcm16 = resample_to_16k_i16(&normalized, src_rate);
    encode_wav_16khz_mono(&pcm16)
}

/// Decode a standard PCM16 mono/stereo WAV buffer into normalized `f32` mono + sample rate.
/// Used for deterministic live sliding-window subtitle testing (`--test-live-subtitles`).
pub fn decode_wav_pcm16_to_mono_f32(wav_bytes: &[u8]) -> Option<(Vec<f32>, u32)> {
    if wav_bytes.len() < 44 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return None;
    }
    let channels = u16::from_le_bytes([wav_bytes[22], wav_bytes[23]]).max(1) as usize;
    let sample_rate = u32::from_le_bytes([wav_bytes[24], wav_bytes[25], wav_bytes[26], wav_bytes[27]]);
    let mut pos = 12usize;
    while pos + 8 <= wav_bytes.len() {
        let id = &wav_bytes[pos..pos + 4];
        let sz = u32::from_le_bytes([
            wav_bytes[pos + 4],
            wav_bytes[pos + 5],
            wav_bytes[pos + 6],
            wav_bytes[pos + 7],
        ]) as usize;
        if id == b"data" {
            let start = pos + 8;
            let end = (start + sz).min(wav_bytes.len());
            let raw = &wav_bytes[start..end];
            let frame_bytes = 2 * channels;
            let mut mono = Vec::with_capacity(raw.len() / frame_bytes);
            for frame in raw.chunks_exact(frame_bytes) {
                let mut acc = 0.0f32;
                for c in 0..channels {
                    let s = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]);
                    acc += s as f32 / 32768.0;
                }
                mono.push(acc / channels as f32);
            }
            return Some((mono, sample_rate));
        }
        pos = pos.saturating_add(8 + sz + (sz & 1));
    }
    None
}

#[derive(Debug, Clone, Serialize)]
pub struct MicTestResult {
    pub ok: bool,
    pub device_name: String,
    pub peak_level: f32,
    pub is_loopback: bool,
    pub message_ru: String,
}

#[derive(Debug, Clone)]
pub struct RecordedAudio {
    pub wav_bytes: Vec<u8>,
    pub duration_ms: u64,
    pub peak_rms: f32,
    pub device_name: String,
    pub speech_detected: bool,
}

fn should_use_loopback(prefer_loopback: bool) -> bool {
    prefer_loopback
        || std::env::var("SKYDIVE_VIRTUAL_MIC")
            .map(|v| v.eq_ignore_ascii_case("loopback") || v == "1")
            .unwrap_or(false)
}

/// Resolve active WASAPI capture endpoint (physical/VB-Cable mic OR zero-driver WASAPI Loopback).
fn open_capture_device(prefer_loopback: bool) -> Result<(cpal::Device, cpal::SupportedStreamConfig, String, bool), String> {
    let host = cpal::default_host();
    if !should_use_loopback(prefer_loopback) {
        if let Some(dev) = host.default_input_device() {
            let name = dev.name().unwrap_or_else(|_| "Микрофон Windows".into());
            let cfg = dev
                .default_input_config()
                .map_err(|e| format!("Не удалось открыть конфигурацию микрофона «{name}»: {e}"))?;
            return Ok((dev, cfg, name, false));
        }
    }

    // Zero-driver Windows WASAPI Loopback virtual microphone (captures system audio output directly!)
    if should_use_loopback(prefer_loopback) {
        let out_dev = host.default_output_device().ok_or_else(|| {
            "Виртуальный WASAPI Loopback недоступен: не найдено аудиоустройство вывода.".to_string()
        })?;
        let name = format!(
            "Loopback · {}",
            out_dev.name().unwrap_or_else(|_| "Системный звук".into())
        );
        let cfg = out_dev
            .default_output_config()
            .map_err(|e| format!("Не удалось открыть WASAPI Loopback ({name}): {e}"))?;
        return Ok((out_dev, cfg, name, true));
    }

    Err("Микрофон не найден в Windows. Подключите микрофон, включите «Виртуальный Loopback» в настройках или введите команду текстом.".into())
}

pub fn default_mic_name(prefer_loopback: bool) -> Option<String> {
    let host = cpal::default_host();
    if !should_use_loopback(prefer_loopback) {
        if let Some(dev) = host.default_input_device() {
            return dev.name().ok();
        }
        return None;
    }
    host.default_output_device()
        .and_then(|d| d.name().ok())
        .map(|n| format!("Loopback · {n}"))
}

/// Encode 16kHz mono signed 16-bit PCM samples directly into an in-memory WAV buffer.
pub fn encode_wav_16khz_mono(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let mut out = Vec::with_capacity((44 + data_bytes) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&32000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn resample_to_16k_i16(mono: &[f32], src_rate: u32) -> Vec<i16> {
    if mono.is_empty() {
        return Vec::new();
    }
    if src_rate == 16000 {
        return mono
            .iter()
            .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect();
    }
    let ratio = src_rate as f64 / 16000.0;
    let out_len = ((mono.len() as f64) / ratio).floor().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let s0 = mono[idx.min(mono.len() - 1)];
        let s1 = mono[(idx + 1).min(mono.len() - 1)];
        let v = s0 + (s1 - s0) * frac;
        out.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
    }
    out
}

/// Gentle Peak Auto-Gain Control (AGC) so quiet Realtek laptop mics or low-volume loopback
/// produce broadcast-clear -3 dBFS 16kHz WAV for Russian ASR without clipping!
fn normalize_mono_agc(mono: &[f32]) -> Vec<f32> {
    let peak = mono
        .iter()
        .map(|s| s.abs())
        .fold(0.0f32, |a, b| if b > a { b } else { a });
    if peak < 0.00012 || peak >= 0.55 {
        return mono.to_vec();
    }
    let gain = (0.72 / peak).min(600.0);
    mono.iter().map(|&s| (s * gain).clamp(-0.98, 0.98)).collect()
}

/// Record from default Windows WASAPI mic (or WASAPI Loopback virtual mic) until `stop_flag` or 360ms VAD silence.
/// When `live_audio` is provided, streams live PCM frames into it so local sliding-window Whisper can emit real-time Russian subtitles!
pub fn record_voice_blocking_with_live<F>(
    stop_flag: Arc<AtomicBool>,
    abort_flag: Arc<AtomicBool>,
    use_vad_autostop: bool,
    prefer_loopback: bool,
    max_duration: Duration,
    live_audio: Option<Arc<LiveAudioState>>,
    mut on_level: F,
) -> Result<RecordedAudio, String>
where
    F: FnMut(f32),
{
    let (device, supported, device_name, is_loopback) = open_capture_device(prefer_loopback)?;
    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let live_state = live_audio.unwrap_or_else(|| Arc::new(LiveAudioState::new()));
    live_state.sample_rate.store(sample_rate, Ordering::Release);
    let latest_rms: Arc<Mutex<f32>> = Arc::new(Mutex::new(0.0));
    let peak_rms: Arc<Mutex<f32>> = Arc::new(Mutex::new(0.0));

    let live_clone = live_state.clone();
    let rms_clone = latest_rms.clone();
    let peak_clone = peak_rms.clone();

    let push_samples = move |mono_chunk: &[f32]| {
        if mono_chunk.is_empty() {
            return;
        }
        let sum_sq: f32 = mono_chunk.iter().map(|s| s * s).sum();
        let rms = (sum_sq / mono_chunk.len() as f32).sqrt();
        if let Ok(mut l) = rms_clone.lock() {
            *l = rms;
        }
        if let Ok(mut p) = peak_clone.lock() {
            if rms > *p {
                *p = rms;
            }
        }
        if let Ok(mut b) = live_clone.samples.lock() {
            b.extend_from_slice(mono_chunk);
        }
    };

    let err_fn = |err| {
        eprintln!("WASAPI mic stream error: {err}");
    };

    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            let cb = push_samples;
            device.build_input_stream(
                &supported.into(),
                move |data: &[f32], _| {
                    let mono: Vec<f32> = data
                        .chunks(channels.max(1))
                        .map(|frame| frame.iter().sum::<f32>() / frame.len().max(1) as f32)
                        .collect();
                    cb(&mono);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let cb = push_samples;
            device.build_input_stream(
                &supported.into(),
                move |data: &[i16], _| {
                    let mono: Vec<f32> = data
                        .chunks(channels.max(1))
                        .map(|frame| {
                            frame.iter().map(|&s| s as f32 / 32768.0).sum::<f32>()
                                / frame.len().max(1) as f32
                        })
                        .collect();
                    cb(&mono);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let cb = push_samples;
            device.build_input_stream(
                &supported.into(),
                move |data: &[u16], _| {
                    let mono: Vec<f32> = data
                        .chunks(channels.max(1))
                        .map(|frame| {
                            frame
                                .iter()
                                .map(|&s| (s as f32 - 32768.0) / 32768.0)
                                .sum::<f32>()
                                / frame.len().max(1) as f32
                        })
                        .collect();
                    cb(&mono);
                },
                err_fn,
                None,
            )
        }
        other => {
            return Err(format!("Неподдерживаемый формат аудио микрофона: {other:?}"));
        }
    }
    .map_err(|e| format!("Не удалось открыть поток микрофона WASAPI: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Не удалось начать запись с микрофона: {e}"))?;

    let started = Instant::now();
    let mut speech_started = false;
    let mut silence_since: Option<Instant> = None;
    let vad_threshold = if is_loopback { 0.00018f32 } else { 0.010f32 };
    let silence_cutoff = Duration::from_millis(360);
    let no_speech_timeout = Duration::from_millis(4500);
    let mut running_peak = vad_threshold * 2.0;

    while started.elapsed() < max_duration {
        if abort_flag.load(Ordering::Relaxed) {
            drop(stream);
            return Err("Запись отменена.".into());
        }
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        let rms = latest_rms.lock().map(|v| *v).unwrap_or(0.0);
        if rms > running_peak {
            running_peak = rms;
        }
        let ui_scale = if is_loopback {
            (0.85 / running_peak.max(0.0003)).min(2400.0)
        } else {
            7.5
        };
        let ui_level = (rms * ui_scale).clamp(0.0, 1.0);
        on_level(ui_level);

        if rms >= vad_threshold {
            if !speech_started {
                speech_started = true;
                live_state.speech_started.store(true, Ordering::Release);
            }
            silence_since = None;
        } else if use_vad_autostop {
            if speech_started {
                let since = silence_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= silence_cutoff {
                    break;
                }
            } else if started.elapsed() >= no_speech_timeout {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stream);

    let duration_ms = started.elapsed().as_millis() as u64;
    let mono = live_state.samples.lock().map(|b| b.clone()).unwrap_or_default();
    let peak = peak_rms.lock().map(|v| *v).unwrap_or(0.0);
    if mono.len() < (sample_rate as usize / 8) {
        return Err("Слишком короткая запись — удерживайте Alt+Space пока говорите.".into());
    }
    let wav = encode_mono_f32_to_wav_16k(&mono, sample_rate);
    Ok(RecordedAudio {
        wav_bytes: wav,
        duration_ms,
        peak_rms: peak,
        device_name,
        speech_detected: speech_started || peak >= vad_threshold,
    })
}

pub fn record_voice_blocking<F>(
    stop_flag: Arc<AtomicBool>,
    abort_flag: Arc<AtomicBool>,
    use_vad_autostop: bool,
    prefer_loopback: bool,
    max_duration: Duration,
    on_level: F,
) -> Result<RecordedAudio, String>
where
    F: FnMut(f32),
{
    record_voice_blocking_with_live(
        stop_flag,
        abort_flag,
        use_vad_autostop,
        prefer_loopback,
        max_duration,
        None,
        on_level,
    )
}

/// 1-click microphone readiness check (850ms WASAPI sample).
pub fn test_microphone(prefer_loopback: bool) -> MicTestResult {
    let is_lb = should_use_loopback(prefer_loopback);
    let device_name = default_mic_name(prefer_loopback).unwrap_or_else(|| "Не найден".into());
    let stop = Arc::new(AtomicBool::new(false));
    let abort = Arc::new(AtomicBool::new(false));
    match record_voice_blocking(stop, abort, false, prefer_loopback, Duration::from_millis(850), |_| {}) {
        Ok(rec) => {
            let pct = (rec.peak_rms * 600.0).clamp(0.0, 100.0).round() as i32;
            let msg = if rec.peak_rms > 0.005 {
                format!("✓ Аудиовход «{}» работает (сигнал {pct}%). Жмите Alt+Space!", rec.device_name)
            } else {
                format!("✓ Аудиовход «{}» открыт (тихо, {pct}%). Скажите что-нибудь во время теста.", rec.device_name)
            };
            MicTestResult {
                ok: true,
                device_name: rec.device_name,
                peak_level: (rec.peak_rms * 7.5).clamp(0.0, 1.0),
                is_loopback: is_lb,
                message_ru: msg,
            }
        }
        Err(e) => MicTestResult {
            ok: false,
            device_name,
            peak_level: 0.0,
            is_loopback: is_lb,
            message_ru: e,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_and_resampler_are_valid() {
        let mono = vec![0.0f32, 0.5, -0.5, 0.25, -0.25, 0.0];
        let pcm = resample_to_16k_i16(&mono, 48000);
        assert_eq!(pcm.len(), 2);
        let wav = encode_wav_16khz_mono(&pcm);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + pcm.len() * 2);
    }

    #[test]
    fn agc_normalizes_quiet_mic_without_clipping() {
        let quiet = vec![0.0, 0.0005, -0.0005, 0.0002];
        let norm = normalize_mono_agc(&quiet);
        let peak = norm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak >= 0.25 && peak <= 0.98, "unexpected normalized peak: {peak}");
    }

    #[test]
    fn live_audio_state_snapshots_and_measures_silent_tail() {
        let live = LiveAudioState::new();
        live.sample_rate.store(16000, Ordering::Release);
        {
            let mut g = live.samples.lock().unwrap();
            g.extend((0..16000).map(|i| if i % 2 == 0 { 0.35 } else { -0.35 }));
            g.extend(vec![0.0f32; 5600]);
        }
        let (len, wav) = live.snapshot_tail_wav(10.0).expect("snapshot");
        assert_eq!(len, 21600);
        assert_eq!(&wav[0..4], b"RIFF");
        let (tail_ms, tail_rms, total) = live.tail_stats_since(16000);
        assert_eq!(total, 21600);
        assert_eq!(tail_ms, 350);
        assert!(tail_rms < 0.001);
        let (decoded, rate) = decode_wav_pcm16_to_mono_f32(&wav).expect("decode");
        assert_eq!(rate, 16000);
        assert_eq!(decoded.len(), 21600);
    }
}
