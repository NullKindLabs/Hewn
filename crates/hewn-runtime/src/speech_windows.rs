//! Splits a long recording into short windows, cut where the speaker is quietest.
//!
//! Whisper writes at most about 220 tokens for each 30 seconds of audio and silently drops the
//! rest. Indic scripts need 11 to 14 tokens for each second of speech, so without this a
//! dictation loses words after 15 to 20 seconds.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::temp::{write_private, TempGuard};

const RATE: usize = 16_000;
/// Leaves room for people who speak faster than the voices this was measured with.
const MAX_WINDOW: usize = 7 * RATE;
/// The cut is searched for between here and `MAX_WINDOW`.
const MIN_WINDOW: usize = 3 * RATE;
const FRAME: usize = RATE / 10;

/// Write the windows of `wav` next to it as private files that are deleted on drop. Returns
/// nothing when the recording is short enough, or is not the 16 kHz mono format the apps record.
pub fn split(wav: &Path) -> io::Result<Vec<(TempGuard, PathBuf)>> {
    // Whisper reports an unreadable recording better than this can.
    let Ok(bytes) = std::fs::read(wav) else { return Ok(Vec::new()) };
    let Some(samples) = mono_16k_samples(&bytes) else { return Ok(Vec::new()) };
    let windows = window_ranges(&samples);
    if windows.len() < 2 {
        return Ok(Vec::new());
    }
    let dir = wav.parent().unwrap_or(Path::new("."));
    windows.into_iter().map(|range| write_private(dir, "window", Some("wav"), &wav_bytes(&samples[range]))).collect()
}

fn window_ranges(samples: &[i16]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    while samples.len() - start > MAX_WINDOW {
        let quietest = (start + MIN_WINDOW..=start + MAX_WINDOW - FRAME)
            .step_by(FRAME)
            // On a tie, the later frame makes the longer window.
            .min_by_key(|&at| (energy(&samples[at..at + FRAME]), std::cmp::Reverse(at)))
            .unwrap_or(start + MAX_WINDOW - FRAME);
        let cut = quietest + FRAME / 2;
        ranges.push(start..cut);
        start = cut;
    }
    ranges.push(start..samples.len());
    // Whisper invents words for silence, so leave out windows without speech.
    let loudest = |range: &Range<usize>| samples[range.clone()].chunks(FRAME).map(energy).max().unwrap_or(0);
    let peak = ranges.iter().map(loudest).max().unwrap_or(0);
    if ranges.len() > 1 {
        ranges.retain(|range| loudest(range) > peak / 400); // 26 dB below the loudest speech
    }
    ranges
}

fn energy(frame: &[i16]) -> u64 {
    frame.iter().map(|&s| (s as i64 * s as i64) as u64).sum::<u64>() / frame.len().max(1) as u64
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

fn wav_bytes(samples: &[i16]) -> Vec<u8> {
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

    fn speech(seconds: usize) -> Vec<i16> {
        (0..seconds * RATE).map(|i| if i % 2 == 0 { 8_000 } else { -8_000 }).collect()
    }

    #[test]
    fn long_speech_is_cut_in_the_pauses_without_losing_audio() {
        let mut samples = speech(25);
        for pause in [7, 15] {
            samples[pause * RATE..pause * RATE + 2 * FRAME].fill(0);
        }
        let ranges = window_ranges(&samples);
        assert_eq!(ranges.len(), 3, "{ranges:?}");
        for (range, pause) in ranges.iter().zip([7, 15]) {
            assert!((pause * RATE..=pause * RATE + 2 * FRAME).contains(&range.end), "{ranges:?}");
        }
        assert_eq!((ranges[0].start, ranges[2].end), (0, samples.len()));
        assert!(ranges.windows(2).all(|pair| pair[0].end == pair[1].start));
        // Speech without any pause still gets windows that fit.
        assert!(window_ranges(&speech(120)).iter().all(|r| r.len() <= MAX_WINDOW));
    }

    #[test]
    fn short_and_silent_parts_make_no_extra_window() {
        assert_eq!(window_ranges(&speech(10)), [0..10 * RATE]);
        assert_eq!(window_ranges(&[]), [0..0]);
        let mut trailing_silence = speech(8);
        trailing_silence.resize(30 * RATE, 3);
        assert_eq!(window_ranges(&trailing_silence).len(), 1);
    }

    #[test]
    fn windows_are_private_wav_files_that_are_deleted() {
        let dir = std::env::temp_dir().join(format!("hewn-windows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("capture.wav");
        std::fs::write(&wav, wav_bytes(&speech(18))).unwrap();
        let windows = split(&wav).unwrap();
        assert_eq!(windows.len(), 2);
        let total: usize = windows.iter().map(|(_, p)| mono_16k_samples(&std::fs::read(p).unwrap()).unwrap().len()).sum();
        assert_eq!(total, 18 * RATE);
        drop(windows);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the recording is left");
        // Other formats are left to Whisper.
        std::fs::write(&wav, b"RIFF\0\0\0\0WAVEjunk").unwrap();
        assert!(split(&wav).unwrap().is_empty());
        let mut other_rate = wav_bytes(&speech(18));
        other_rate[24..28].copy_from_slice(&48_000u32.to_le_bytes());
        std::fs::write(&wav, other_rate).unwrap();
        assert!(split(&wav).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
