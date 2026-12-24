//! Microphone capture with cpal. The cpal stream lives on a dedicated thread; shared state holds
//! only a bounded mono float buffer (max 120 s) and a local amplitude value for the non-activating
//! overlay. No audio is written to disk except a temporary WAV for the local ASR worker, which is
//! deleted immediately after use. No waveform history is retained.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use hewn_core::gesture::{IndicatorSample, IndicatorSampler};
use hewn_runtime::temp::TempGuard;

pub const MAX_RECORDING_SECS: u64 = 120;

struct CaptureSamples {
    data: Vec<f32>,
    len: usize,
}

struct CaptureBuffer {
    samples: Mutex<CaptureSamples>,
    max_samples: usize,
    /// Set once the bounded buffer reaches its cap (MAX_RECORDING_SECS); the capture thread then
    /// stops instead of recording indefinitely.
    filled: AtomicBool,
    error: Mutex<Option<String>>,
}

impl CaptureBuffer {
    fn new(sample_rate: u32) -> Self {
        Self::with_max_samples((sample_rate as usize).saturating_mul(MAX_RECORDING_SECS as usize).max(1))
    }

    fn with_max_samples(max_samples: usize) -> Self {
        // One allocation up front; the realtime audio callback only writes into this fixed
        // allocation and never grows/reallocates it.
        Self {
            samples: Mutex::new(CaptureSamples {
                data: vec![0.0f32; max_samples],
                len: 0,
            }),
            max_samples,
            filled: AtomicBool::new(false),
            error: Mutex::new(None),
        }
    }

    fn len(&self) -> usize {
        self.samples.lock().map(|s| s.len).unwrap_or(0)
    }

    /// Consume one interleaved audio callback. Real-time safe: no heap allocation, bounded write
    /// into the preallocated buffer, RMS computed from the local frames. Frames beyond the cap
    /// are dropped and `filled` is set so the capture thread can stop.
    fn ingest<T>(&self, data: &[T], channels: usize, live: &LiveLevel)
    where
        T: SizedSample + Copy,
        f32: FromSample<T>,
    {
        if data.is_empty() || channels == 0 {
            return;
        }
        if self.filled.load(Ordering::Relaxed) {
            return;
        }
        let mut sum_sq = 0f32;
        let mut frame_count = 0usize;
        let mut reached_cap = false;
        if let Ok(mut buffer) = self.samples.lock() {
            for frame in data.chunks_exact(channels) {
                let mut sum = 0f32;
                for s in frame {
                    let v: f32 = f32::from_sample(*s);
                    sum += v;
                }
                let mono = sum / channels as f32;
                sum_sq += mono * mono;
                frame_count += 1;
                if buffer.len < self.max_samples {
                    let idx = buffer.len;
                    buffer.data[idx] = mono;
                    buffer.len = idx + 1;
                    if buffer.len == self.max_samples {
                        reached_cap = true;
                    }
                } else {
                    reached_cap = true;
                    break;
                }
            }
        }
        if reached_cap {
            self.filled.store(true, Ordering::Release);
        }
        if frame_count > 0 {
            let rms = (sum_sq / frame_count as f32).sqrt();
            live.update_rms(rms);
        }
    }
}

/// Smoothed local RMS amplitude, 0..=1, plus 75 ms delayed shoulder sample for the 64x26 indicator.
pub struct LiveLevel {
    bits: AtomicU32,
    sampler: Mutex<IndicatorSampler>,
    epoch: Instant,
}

impl LiveLevel {
    fn new() -> Self {
        Self {
            bits: AtomicU32::new(0),
            sampler: Mutex::new(IndicatorSampler::new()),
            epoch: Instant::now(),
        }
    }

    fn update_rms(&self, rms: f32) {
        // Speech RMS is roughly 0.01-0.2; map to a responsive 0..1 visual level.
        let level = (rms * 5.0).clamp(0.0, 1.0);
        let prev = f32::from_bits(self.bits.load(Ordering::Relaxed));
        // Fast attack, slower release so the line moves like a pen stroke.
        let next = if level > prev { prev * 0.35 + level * 0.65 } else { prev * 0.88 + level * 0.12 };
        self.bits.store(next.to_bits(), Ordering::Relaxed);
        if let Ok(mut sampler) = self.sampler.try_lock() {
            sampler.ingest(level as f64, self.epoch.elapsed().as_secs_f64());
        }
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    pub fn indicator_sample(&self) -> IndicatorSample {
        let now = self.epoch.elapsed().as_secs_f64();
        self.sampler
            .lock()
            .map(|s| s.sample(now))
            .unwrap_or(IndicatorSample::SILENCE)
    }
}

#[derive(Debug, Clone)]
pub struct AudioBuffer {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl AudioBuffer {
    pub fn duration_ms(&self) -> u64 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.samples.len() as u64 * 1000) / self.sample_rate as u64
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    shared: Arc<CaptureBuffer>,
    live: Arc<LiveLevel>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    let channels = config.channels.max(1) as usize;
    let err_shared = shared.clone();
    let err_fn = move |err: cpal::StreamError| {
        if let Ok(mut slot) = err_shared.error.lock() {
            *slot = Some(err.to_string());
        }
    };
    device
        .build_input_stream(
            config,
            move |data: &[T], _info: &cpal::InputCallbackInfo| {
                shared.ingest(data, channels, &live);
            },
            err_fn,
            None,
        )
        .map_err(|e| format!("cannot open microphone stream: {e}"))
}

fn record_thread(
    ready_tx: SyncSender<Result<(), String>>,
    stop_rx: mpsc::Receiver<()>,
    live: Arc<LiveLevel>,
) -> Result<AudioBuffer, String> {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
        let msg = "No microphone input device is available.".to_string();
        let _ = ready_tx.send(Err(msg.clone()));
        return Err(msg);
    };
    let default_config = match device.default_input_config() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("The microphone is unavailable: {e}");
            let _ = ready_tx.send(Err(msg.clone()));
            return Err(msg);
        }
    };
    let sample_rate = default_config.sample_rate().0;
    let format = default_config.sample_format();
    let config: StreamConfig = default_config.into();
    let buffer = Arc::new(CaptureBuffer::new(sample_rate));
    let stream = match format {
        SampleFormat::F32 => build_stream::<f32>(&device, &config, buffer.clone(), live.clone()),
        SampleFormat::I16 => build_stream::<i16>(&device, &config, buffer.clone(), live.clone()),
        SampleFormat::U16 => build_stream::<u16>(&device, &config, buffer.clone(), live.clone()),
        SampleFormat::I32 => build_stream::<i32>(&device, &config, buffer.clone(), live.clone()),
        other => Err(format!("The microphone uses an unsupported sample format ({other}).")),
    };
    let stream = match stream {
        Ok(s) => s,
        Err(msg) => {
            let _ = ready_tx.send(Err(msg.clone()));
            return Err(msg);
        }
    };
    if let Err(e) = stream.play() {
        let msg = format!("Could not start microphone capture: {e}");
        let _ = ready_tx.send(Err(msg.clone()));
        return Err(msg);
    }
    let _ = ready_tx.send(Ok(()));
    let started = Instant::now();
    loop {
        match stop_rx.recv_timeout(Duration::from_millis(40)) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if buffer.filled.load(Ordering::Acquire) || started.elapsed() >= Duration::from_secs(MAX_RECORDING_SECS) {
            break;
        }
    }
    drop(stream);
    if let Ok(err) = buffer.error.lock() {
        if let Some(msg) = err.as_ref() {
            // A transient stream error may still have captured useful audio; only fail when
            // nothing at all was recorded.
            if buffer.len() == 0 {
                return Err(format!("Microphone capture failed: {msg}"));
            }
        }
    }
    let samples = match buffer.samples.lock() {
        Ok(s) => s.data[..s.len].to_vec(),
        Err(_) => Vec::new(),
    };
    Ok(AudioBuffer { samples, sample_rate })
}

struct ActiveRecording {
    stop_tx: mpsc::Sender<()>,
    live: Arc<LiveLevel>,
    thread: JoinHandle<Result<AudioBuffer, String>>,
    started: Instant,
}

/// Owns at most one active recording. `stop` returns the captured mono samples.
pub struct RecordingController {
    active: Mutex<Option<ActiveRecording>>,
    is_recording: AtomicBool,
}

impl Default for RecordingController {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordingController {
    pub fn new() -> Self {
        Self { active: Mutex::new(None), is_recording: AtomicBool::new(false) }
    }

    pub fn is_recording(&self) -> bool {
        self.is_recording.load(Ordering::SeqCst)
    }

    pub fn elapsed_ms(&self) -> u64 {
        if let Ok(guard) = self.active.lock() {
            if let Some(active) = guard.as_ref() {
                return active.started.elapsed().as_millis() as u64;
            }
        }
        0
    }

    /// Current local amplitude (0..=1) for the overlay animation.
    pub fn level(&self) -> f32 {
        if let Ok(guard) = self.active.lock() {
            if let Some(active) = guard.as_ref() {
                return active.live.level();
            }
        }
        0.0
    }

    /// Smoothed current + 75 ms delayed sample for the 64x26 indicator wave.
    pub fn indicator_sample(&self) -> IndicatorSample {
        if let Ok(guard) = self.active.lock() {
            if let Some(active) = guard.as_ref() {
                return active.live.indicator_sample();
            }
        }
        IndicatorSample::SILENCE
    }

    pub fn start(&self) -> Result<(), String> {
        let mut guard = self.active.lock().map_err(|_| "audio state is poisoned".to_string())?;
        if guard.is_some() {
            return Err("Afterquill is already recording".into());
        }
        let live = Arc::new(LiveLevel::new());
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let live_thread = live.clone();
        let handle = std::thread::Builder::new()
            .name("hewn-capture".into())
            .spawn(move || record_thread(ready_tx, stop_rx, live_thread))
            .map_err(|e| format!("could not start the microphone thread: {e}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(4)) {
            Ok(Ok(())) => {
                *guard = Some(ActiveRecording { stop_tx, live, thread: handle, started: Instant::now() });
                self.is_recording.store(true, Ordering::SeqCst);
                Ok(())
            }
            Ok(Err(msg)) => {
                let _ = handle.join();
                Err(msg)
            }
            Err(_) => {
                // Thread did not report readiness (for example a hanging device open). Dropping
                // stop_tx makes it exit when it can; report a clear error instead of blocking.
                let _ = stop_tx.send(());
                Err("The microphone did not start. Check your system microphone settings and input device.".into())
            }
        }
    }

    pub fn stop(&self) -> Result<AudioBuffer, String> {
        let active = {
            let mut guard = self.active.lock().map_err(|_| "audio state is poisoned".to_string())?;
            self.is_recording.store(false, Ordering::SeqCst);
            guard.take()
        };
        let Some(active) = active else {
            return Err("Afterquill is not recording".into());
        };
        let _ = active.stop_tx.send(());
        active
            .thread
            .join()
            .map_err(|_| "microphone thread panicked".to_string())?
    }

    /// Stop and discard any active recording (cancellation path).
    pub fn cancel(&self) {
        let active = {
            let mut guard = match self.active.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            self.is_recording.store(false, Ordering::SeqCst);
            guard.take()
        };
        if let Some(active) = active {
            let _ = active.stop_tx.send(());
            let _ = active.thread.join();
        }
    }
}

/// Resample mono f32 audio to 16 kHz with linear interpolation.
pub fn resample_16k(samples: &[f32], source_rate: u32) -> Vec<f32> {
    const TARGET: u32 = 16_000;
    if source_rate == 0 || samples.is_empty() {
        return Vec::new();
    }
    if source_rate == TARGET {
        return samples.to_vec();
    }
    let ratio = source_rate as f64 / TARGET as f64;
    let out_len = ((samples.len() as f64) / ratio).floor().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = samples.get(idx).copied().unwrap_or(0.0);
        let b = samples.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Write a mono 16-bit PCM WAV file at 16 kHz for the local ASR worker. The caller removes the
/// temporary file after transcription.
pub fn write_wav_16k(path: &Path, samples: &[f32], source_rate: u32) -> Result<(), String> {
    let resampled = resample_16k(samples, source_rate);
    if resampled.is_empty() {
        return Err("no audio was captured".into());
    }
    let data_len = (resampled.len() * 2) as u32;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = match options.open(path) {
        Ok(f) => f,
        // Exclusive creation failed before any file was created by Afterquill: do not arm a guard that
        // could delete a pre-existing file at this path.
        Err(e) => return Err(format!("cannot create temporary audio file: {e}")),
    };
    // Creation succeeded (and this file is ours), so arm cleanup now. Any partial write or flush
    // error below drops the guard and removes the incomplete WAV.
    let guard = TempGuard::new(path);
    let mut out = std::io::BufWriter::new(file);
    let write_all = |out: &mut std::io::BufWriter<std::fs::File>, bytes: &[u8]| -> Result<(), String> {
        out.write_all(bytes).map_err(|e| format!("cannot write temporary audio file: {e}"))
    };
    write_all(&mut out, b"RIFF")?;
    write_all(&mut out, &(36 + data_len).to_le_bytes())?;
    write_all(&mut out, b"WAVE")?;
    write_all(&mut out, b"fmt ")?;
    write_all(&mut out, &16u32.to_le_bytes())?;
    write_all(&mut out, &1u16.to_le_bytes())?; // PCM
    write_all(&mut out, &1u16.to_le_bytes())?; // mono
    write_all(&mut out, &16_000u32.to_le_bytes())?;
    write_all(&mut out, &(16_000u32 * 2).to_le_bytes())?; // byte rate
    write_all(&mut out, &2u16.to_le_bytes())?; // block align
    write_all(&mut out, &16u16.to_le_bytes())?; // bits per sample
    write_all(&mut out, b"data")?;
    write_all(&mut out, &data_len.to_le_bytes())?;
    for s in resampled {
        let clamped = s.clamp(-1.0, 1.0);
        let value = (clamped * i16::MAX as f32).round() as i16;
        write_all(&mut out, &value.to_le_bytes())?;
    }
    out.flush().map_err(|e| format!("cannot flush temporary audio file: {e}"))?;
    // Successful write: hand cleanup to the caller, which arms its own guard for the job.
    guard.disarm();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_produces_16k_length_and_preserves_silence() {
        let silence = vec![0.0f32; 48_000];
        let out = resample_16k(&silence, 48_000);
        assert_eq!(out.len(), 16_000);
        assert!(out.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn wav_writer_outputs_valid_16k_mono_pcm_header() {
        let dir = std::env::temp_dir().join(format!("hewn-wav-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let samples: Vec<f32> = (0..8_000)
            .map(|i| (i as f32 / 8_000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.5)
            .collect();
        write_wav_16k(&path, &samples, 8_000).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 16);
        // 8000 samples @8k -> 16000 samples @16k -> 32000 data bytes
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 32_000);
        assert_eq!(bytes.len(), 44 + 32_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_capture_is_rejected() {
        let dir = std::env::temp_dir().join(format!("hewn-wav-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(write_wav_16k(&dir.join("x.wav"), &[], 16_000).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capture_buffer_is_preallocated_capped_and_never_reallocates() {
        let buffer = CaptureBuffer::with_max_samples(8);
        let live = LiveLevel::new();
        let (ptr_before, cap_before) = {
            let g = buffer.samples.lock().unwrap();
            (g.data.as_ptr(), g.data.capacity())
        };
        assert_eq!(cap_before, 8, "buffer must be allocated up front");

        // 6 interleaved floats at 2 channels = 3 mono frames.
        buffer.ingest::<f32>(&vec![0.5f32; 6], 2, &live);
        assert_eq!(buffer.len(), 3);
        assert!(!buffer.filled.load(Ordering::Acquire));
        assert!(live.level() > 0.0);

        // 10 more frames only fill the remaining 5 slots; cap is enforced and `filled` is set.
        buffer.ingest::<f32>(&vec![0.25f32; 20], 2, &live);
        assert_eq!(buffer.len(), 8);
        assert!(buffer.filled.load(Ordering::Acquire));
        assert_eq!(buffer.max_samples, 8);

        // Frames after the cap are ignored without touching the allocation.
        buffer.ingest::<f32>(&vec![0.9f32; 4], 1, &live);
        assert_eq!(buffer.len(), 8);
        let (ptr_after, cap_after) = {
            let g = buffer.samples.lock().unwrap();
            (g.data.as_ptr(), g.data.capacity())
        };
        assert_eq!(ptr_before, ptr_after, "capture buffer must not reallocate in the callback");
        assert_eq!(cap_before, cap_after);
        assert!(buffer.samples.lock().unwrap().data[..8].iter().all(|v| (*v - 0.5).abs() < 1e-6 || (*v - 0.25).abs() < 1e-6));
    }
    #[cfg(unix)]
    #[test]
    fn wav_writer_creates_owner_only_0600_and_refuses_existing_paths() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "hewn-wav-private-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("private.wav");
        let samples = vec![0.1f32; 1_600];
        write_wav_16k(&path, &samples, 16_000).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "temporary capture WAV must be owner-only 0600");
        assert!(std::fs::metadata(&path).unwrap().len() > 44);

        // Exclusive creation: writing to an existing path must fail and must not truncate or
        // replace the existing file contents.
        let existing = dir.join("existing.wav");
        std::fs::write(&existing, b"do not overwrite").unwrap();
        let err = write_wav_16k(&existing, &samples, 16_000).unwrap_err();
        assert!(err.contains("cannot create temporary audio file"), "unexpected error: {err}");
        assert_eq!(std::fs::read(&existing).unwrap(), b"do not overwrite");
        let _ = std::fs::remove_dir_all(&dir);
    }

}
