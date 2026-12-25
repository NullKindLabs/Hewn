//! Splits a long recording into short windows, cut where the speaker pauses.
//!
//! Whisper writes at most about 220 tokens for each 30 seconds of audio and silently drops the
//! rest. Fluent speech in Indic scripts needs 15 to 26 tokens for each second, so without this a
//! dictation loses words after about 10 seconds.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::temp::{write_private, TempGuard};

const RATE: usize = 16_000;
/// Longer windows cut fewer sentences in two and are faster, but very fluent speech fills them.
/// The rest of the recording then gets shorter ones, see [`Recording::shorter_windows`].
const MAX_WINDOW: usize = 9 * RATE;
/// The cut is searched for in the last two thirds of a window. Whisper invents words for shorter
/// pieces.
const MIN_WINDOW: usize = MAX_WINDOW / 3;
/// The shortest pause between two sentences in the voices this was measured with.
const PAUSE: usize = RATE / 5;
const STEP: usize = RATE / 50;
/// Mean square of a 16-bit sample at about -60 dBFS. Whispering is louder than this.
const NEAR_SILENCE: u64 = 32 * 32;

pub struct Recording {
    samples: Vec<i16>,
    dir: PathBuf,
}

impl Recording {
    /// `None` when the file is not the 16 kHz mono format the apps record. Whisper reports an
    /// unreadable recording better than this can.
    pub fn open(wav: &Path) -> Option<Self> {
        let samples = mono_16k_samples(&std::fs::read(wav).ok()?)?;
        Some(Self { samples, dir: wav.parent().unwrap_or(Path::new(".")).to_path_buf() })
    }

    /// The whole recording as one window.
    pub fn whole(&self) -> Range<usize> {
        0..self.samples.len()
    }

    pub fn is_long(&self) -> bool {
        self.samples.len() > MAX_WINDOW
    }

    pub fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.samples.len() as f64 / RATE as f64)
    }

    /// The parts of the recording to transcribe, without the ones that are nearly silent, because
    /// Whisper invents words for silence.
    pub fn windows(&self) -> Vec<Range<usize>> {
        self.split_from(0, MAX_WINDOW)
    }

    /// The same from the start of `window` on, which Whisper could not write completely. `None`
    /// when it is too short already.
    pub fn shorter_windows(&self, window: &Range<usize>) -> Option<Vec<Range<usize>>> {
        let max = window.len() * 3 / 4;
        (max >= MIN_WINDOW).then(|| self.split_from(window.start, max))
    }

    fn split_from(&self, mut start: usize, max: usize) -> Vec<Range<usize>> {
        let mut windows = Vec::new();
        while self.samples.len() - start > max {
            // Leave enough for the last window.
            let end = (start + max).min(self.samples.len() - max / 3);
            let cut = self.quietest_cut(start + max / 3..end);
            windows.push(start..cut);
            start = cut;
        }
        windows.push(start..self.samples.len());
        windows.retain(|window| self.samples[window.clone()].chunks(PAUSE).any(|part| energy(part) > NEAR_SILENCE));
        windows
    }

    /// Write one window next to the recording as a private file that is deleted on drop.
    pub fn write(&self, window: &Range<usize>) -> io::Result<(TempGuard, PathBuf)> {
        write_private(&self.dir, "window", Some("wav"), &wav_bytes(&self.samples[window.clone()]))
    }

    /// The middle of the last pause in `range`. Speech without a pause is cut at its quietest part.
    fn quietest_cut(&self, range: Range<usize>) -> usize {
        let pauses = || {
            (range.start..=range.end - PAUSE).step_by(STEP).map(|at| (at, energy(&self.samples[at..at + PAUSE])))
        };
        let quietest = pauses().map(|(_, energy)| energy).min().unwrap_or(0);
        // Background noise makes equal pauses differ a little.
        let last = pauses().filter(|&(_, energy)| energy <= quietest * 2).last();
        last.map_or(range.end, |(at, _)| at) + PAUSE / 2
    }
}

/// Mean square of the samples.
fn energy(samples: &[i16]) -> u64 {
    samples.iter().map(|&s| (s as i64 * s as i64) as u64).sum::<u64>() / samples.len().max(1) as u64
}

fn mono_16k_samples(bytes: &[u8]) -> Option<Vec<i16>> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (mut at, mut supported) = (12, false);
    loop {
        let (id, size, body) = (bytes.get(at..at + 4)?, u32_at(at + 4)? as usize, at + 8);
        if id == b"fmt " {
            // 1 is PCM. 0xFFFE is the extensible form of the same thing.
            supported = matches!(u16_at(body)?, 1 | 0xFFFE)
                && u16_at(body + 2)? == 1
                && u32_at(body + 4)? as usize == RATE
                && u16_at(body + 14)? == 16;
        } else if id == b"data" {
            let data = bytes.get(body..body.saturating_add(size).min(bytes.len()))?;
            return supported.then(|| data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect());
        }
        at = body.checked_add(size)?.checked_add(size % 2)?;
    }
}

pub(crate) fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    let size = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((RATE as u32).to_le_bytes());
    out.extend((RATE as u32 * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(samples: usize) -> Vec<i16> {
        (0..samples).map(|i| if i % 2 == 0 { 8_000 } else { -8_000 }).collect()
    }

    fn recording(samples: Vec<i16>) -> Recording {
        Recording { samples, dir: std::env::temp_dir() }
    }

    #[test]
    fn long_speech_is_cut_in_the_pauses_without_losing_audio() {
        // Each pause is the last one that the window can reach. The first has an earlier rival.
        let first = MAX_WINDOW - 2 * PAUSE;
        let second = first + MIN_WINDOW + PAUSE;
        let mut samples = speech(MAX_WINDOW * 2);
        for pause in [MIN_WINDOW + PAUSE, first, second] {
            samples[pause..pause + PAUSE].fill(0);
        }
        let len = samples.len();
        let windows = recording(samples).windows();
        assert_eq!(windows.len(), 3, "{windows:?}");
        for (window, pause) in windows.iter().zip([first, second]) {
            assert!((pause..pause + PAUSE).contains(&window.end), "{windows:?}");
        }
        assert_eq!((windows[0].start, windows[2].end), (0, len));
        assert!(windows.windows(2).all(|pair| pair[0].end == pair[1].start));
        // Speech without any pause still gets windows that fit.
        assert!(recording(speech(MAX_WINDOW * 10)).windows().iter().all(|w| w.len() <= MAX_WINDOW));
    }

    #[test]
    fn an_overfull_window_makes_the_rest_shorter() {
        let recording = recording(speech(MAX_WINDOW * 3));
        let full = MAX_WINDOW..MAX_WINDOW * 2;
        let shorter = recording.shorter_windows(&full).unwrap();
        assert_eq!((shorter[0].start, shorter.last().unwrap().end), (full.start, MAX_WINDOW * 3));
        assert!(shorter.windows(2).all(|pair| pair[0].end == pair[1].start));
        assert!(shorter.iter().all(|w| w.len() < full.len() && w.len() >= MAX_WINDOW / 4), "{shorter:?}");
        assert_eq!(recording.shorter_windows(&(0..MIN_WINDOW)), None);
    }

    #[test]
    fn only_nearly_silent_windows_are_left_out() {
        assert_eq!(recording(speech(MAX_WINDOW)).windows(), [0..MAX_WINDOW]);
        assert!(!recording(speech(MAX_WINDOW)).is_long());
        assert!(recording(Vec::new()).windows().is_empty());
        let mut trailing_silence = speech(MIN_WINDOW);
        trailing_silence.resize(MAX_WINDOW * 3, 3);
        assert_eq!(recording(trailing_silence).windows().len(), 1);
        // A bump on the desk is far louder than a quiet speaker.
        let mut quiet: Vec<i16> = speech(MAX_WINDOW * 5).iter().map(|s| s / 80).collect();
        quiet[..PAUSE].fill(i16::MAX);
        let kept: usize = recording(quiet).windows().iter().map(|w| w.len()).sum();
        assert_eq!(kept, MAX_WINDOW * 5);
    }

    #[test]
    fn windows_are_private_wav_files_that_are_deleted() {
        let dir = std::env::temp_dir().join(format!("hewn-windows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("capture.wav");
        std::fs::write(&wav, wav_bytes(&speech(MAX_WINDOW * 2))).unwrap();
        let recording = Recording::open(&wav).unwrap();
        assert!(recording.is_long());
        let written: Vec<_> = recording.windows().iter().map(|w| recording.write(w).unwrap()).collect();
        let total: usize = written.iter().map(|(_, p)| mono_16k_samples(&std::fs::read(p).unwrap()).unwrap().len()).sum();
        assert_eq!(total, MAX_WINDOW * 2);
        drop(written);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the recording is left");
        // Other formats are left to Whisper.
        std::fs::write(&wav, b"RIFF\0\0\0\0WAVEjunk").unwrap();
        assert!(Recording::open(&wav).is_none());
        let mut other_rate = wav_bytes(&speech(MAX_WINDOW * 2));
        other_rate[24..28].copy_from_slice(&48_000u32.to_le_bytes());
        std::fs::write(&wav, other_rate).unwrap();
        assert!(Recording::open(&wav).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
