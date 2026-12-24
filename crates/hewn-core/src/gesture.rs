//! Pure, deterministic dictation shortcut gesture, modifier tracking, and quiet indicator
//! envelope state machines. Shared by macOS, Windows, and Linux shells so timing boundaries,
//! hands-free double-tap, clean tap stop, chord isolation, and Escape behavior stay identical.

use serde::{Deserialize, Serialize};

/// Timing thresholds for single-key/chord hold vs. double-tap hands-free gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationGestureConfig {
    /// Maximum press duration (inclusive) that counts as a quick tap.
    pub tap_max_hold_ms: u64,
    /// Maximum gap (inclusive) from the first tap release to the second tap press.
    pub double_tap_gap_ms: u64,
}

impl Default for DictationGestureConfig {
    fn default() -> Self {
        Self {
            tap_max_hold_ms: 250,
            double_tap_gap_ms: 320,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationGestureEffect {
    None,
    StartShortcutCapture,
    DiscardFirstTap,
    FinishCapture,
    LatchHandsFree,
    CancelCapture,
    ClearPending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationGestureEvent {
    ShortcutDown { at_ms: u64 },
    ShortcutUp { at_ms: u64 },
    ShortcutCombination { at_ms: u64 },
    OtherInput { at_ms: u64 },
    Escape { at_ms: u64 },
    Tick { at_ms: u64 },
    Interrupt { at_ms: u64 },
    ForceFinish { at_ms: u64 },
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressIndex {
    First,
    Second,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GesturePhase {
    Idle,
    PendingDoubleTap { deadline_ms: u64 },
    Pressing { started_at_ms: u64, press_index: PressIndex },
    HandsFree,
    HandsFreePressing { started_at_ms: u64 },
}

/// Deterministic state machine mirroring native macOS `DictationGesture`:
/// - Hold longer than `tap_max_hold_ms`, then release: finish and transcribe once.
/// - Two clean taps (each <= `tap_max_hold_ms`, second press within `double_tap_gap_ms` of first
///   release): discard first tap without transcribing, keep mic off in the gap, and latch
///   hands-free capture on the second release.
/// - While hands-free, one more clean tap/release finishes and transcribes once.
/// - Chords, other input, Escape, interruption, or reset prevent accidental latching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationGesture {
    pub config: DictationGestureConfig,
    phase: GesturePhase,
}

impl Default for DictationGesture {
    fn default() -> Self {
        Self::new(DictationGestureConfig::default())
    }
}

impl DictationGesture {
    pub fn new(config: DictationGestureConfig) -> Self {
        Self {
            config,
            phase: GesturePhase::Idle,
        }
    }

    pub fn phase(&self) -> GesturePhase {
        self.phase
    }

    pub fn is_capturing_shortcut(&self) -> bool {
        matches!(self.phase, GesturePhase::Pressing { .. })
    }

    pub fn is_hands_free(&self) -> bool {
        matches!(
            self.phase,
            GesturePhase::HandsFree | GesturePhase::HandsFreePressing { .. }
        )
    }

    pub fn is_hands_free_pressing(&self) -> bool {
        matches!(self.phase, GesturePhase::HandsFreePressing { .. })
    }

    pub fn is_pending_double_tap(&self) -> bool {
        matches!(self.phase, GesturePhase::PendingDoubleTap { .. })
    }

    pub fn is_capturing(&self) -> bool {
        self.is_capturing_shortcut() || self.is_hands_free()
    }

    /// First-tap candidate presses count as held shortcut while down; hands-free keeps the
    /// indicator visible for the full locked capture, including while stopping.
    pub fn indicator_allowed(&self) -> bool {
        self.is_capturing_shortcut() || self.is_hands_free()
    }

    pub fn handle(&mut self, event: DictationGestureEvent) -> DictationGestureEffect {
        match event {
            DictationGestureEvent::ShortcutDown { at_ms } => self.handle_down(at_ms),
            DictationGestureEvent::ShortcutUp { at_ms } => self.handle_up(at_ms),
            DictationGestureEvent::ShortcutCombination { .. } => self.handle_combination(),
            DictationGestureEvent::OtherInput { .. } => self.handle_other_input(),
            DictationGestureEvent::Escape { .. } | DictationGestureEvent::Interrupt { .. } => {
                self.handle_cancel()
            }
            DictationGestureEvent::Tick { at_ms } => self.handle_tick(at_ms),
            DictationGestureEvent::ForceFinish { .. } => self.handle_force_finish(),
            DictationGestureEvent::Reset => self.handle_cancel(),
        }
    }

    fn handle_down(&mut self, at_ms: u64) -> DictationGestureEffect {
        match self.phase {
            GesturePhase::Idle => {
                self.phase = GesturePhase::Pressing {
                    started_at_ms: at_ms,
                    press_index: PressIndex::First,
                };
                DictationGestureEffect::StartShortcutCapture
            }
            GesturePhase::PendingDoubleTap { deadline_ms } => {
                let press_index = if at_ms <= deadline_ms {
                    PressIndex::Second
                } else {
                    PressIndex::First
                };
                self.phase = GesturePhase::Pressing {
                    started_at_ms: at_ms,
                    press_index,
                };
                DictationGestureEffect::StartShortcutCapture
            }
            GesturePhase::Pressing { .. } | GesturePhase::HandsFreePressing { .. } => {
                DictationGestureEffect::None
            }
            GesturePhase::HandsFree => {
                self.phase = GesturePhase::HandsFreePressing {
                    started_at_ms: at_ms,
                };
                DictationGestureEffect::None
            }
        }
    }

    fn handle_up(&mut self, at_ms: u64) -> DictationGestureEffect {
        match self.phase {
            GesturePhase::Pressing {
                started_at_ms,
                press_index,
            } => {
                let duration = at_ms.saturating_sub(started_at_ms);
                match press_index {
                    PressIndex::First => {
                        if duration <= self.config.tap_max_hold_ms {
                            self.phase = GesturePhase::PendingDoubleTap {
                                deadline_ms: at_ms.saturating_add(self.config.double_tap_gap_ms),
                            };
                            DictationGestureEffect::DiscardFirstTap
                        } else {
                            self.phase = GesturePhase::Idle;
                            DictationGestureEffect::FinishCapture
                        }
                    }
                    PressIndex::Second => {
                        if duration <= self.config.tap_max_hold_ms {
                            self.phase = GesturePhase::HandsFree;
                            DictationGestureEffect::LatchHandsFree
                        } else {
                            self.phase = GesturePhase::Idle;
                            DictationGestureEffect::FinishCapture
                        }
                    }
                }
            }
            GesturePhase::HandsFreePressing { .. } => {
                self.phase = GesturePhase::Idle;
                DictationGestureEffect::FinishCapture
            }
            GesturePhase::Idle
            | GesturePhase::PendingDoubleTap { .. }
            | GesturePhase::HandsFree => DictationGestureEffect::None,
        }
    }

    fn handle_combination(&mut self) -> DictationGestureEffect {
        match self.phase {
            GesturePhase::Pressing { .. } => {
                self.phase = GesturePhase::Idle;
                DictationGestureEffect::CancelCapture
            }
            GesturePhase::PendingDoubleTap { .. } => {
                self.phase = GesturePhase::Idle;
                DictationGestureEffect::ClearPending
            }
            GesturePhase::HandsFreePressing { .. } => {
                // Dirty chord while hands-free: keep hands-free recording alive.
                self.phase = GesturePhase::HandsFree;
                DictationGestureEffect::None
            }
            GesturePhase::HandsFree | GesturePhase::Idle => DictationGestureEffect::None,
        }
    }

    fn handle_other_input(&mut self) -> DictationGestureEffect {
        match self.phase {
            GesturePhase::PendingDoubleTap { .. } => {
                self.phase = GesturePhase::Idle;
                DictationGestureEffect::ClearPending
            }
            GesturePhase::Pressing { .. } => {
                self.phase = GesturePhase::Idle;
                DictationGestureEffect::CancelCapture
            }
            GesturePhase::HandsFreePressing { .. } => {
                // Dirty stop-tap press: keep hands-free recording alive.
                self.phase = GesturePhase::HandsFree;
                DictationGestureEffect::None
            }
            GesturePhase::HandsFree | GesturePhase::Idle => DictationGestureEffect::None,
        }
    }

    fn handle_cancel(&mut self) -> DictationGestureEffect {
        let previous = self.phase;
        self.phase = GesturePhase::Idle;
        match previous {
            GesturePhase::Idle => DictationGestureEffect::None,
            GesturePhase::PendingDoubleTap { .. } => DictationGestureEffect::ClearPending,
            GesturePhase::Pressing { .. }
            | GesturePhase::HandsFree
            | GesturePhase::HandsFreePressing { .. } => DictationGestureEffect::CancelCapture,
        }
    }

    fn handle_tick(&mut self, at_ms: u64) -> DictationGestureEffect {
        if let GesturePhase::PendingDoubleTap { deadline_ms } = self.phase {
            if at_ms > deadline_ms {
                self.phase = GesturePhase::Idle;
                return DictationGestureEffect::ClearPending;
            }
        }
        DictationGestureEffect::None
    }

    fn handle_force_finish(&mut self) -> DictationGestureEffect {
        let previous = self.phase;
        self.phase = GesturePhase::Idle;
        match previous {
            GesturePhase::Pressing { .. }
            | GesturePhase::HandsFree
            | GesturePhase::HandsFreePressing { .. } => DictationGestureEffect::FinishCapture,
            GesturePhase::PendingDoubleTap { .. } => DictationGestureEffect::ClearPending,
            GesturePhase::Idle => DictationGestureEffect::None,
        }
    }
}

/// Indicator visibility rule: held-shortcut capture OR locked hands-free capture, and only
/// while capture is active. Click-started sessions never show the floating indicator.
pub fn dictation_indicator_visible(active_capture: bool, gesture: &DictationGesture) -> bool {
    active_capture && gesture.indicator_allowed()
}

/// Shortcut events may advance the gesture only when no unrelated click/toggle recording owns
/// the microphone and no transcription/render/delivery pipeline is busy.
pub fn shortcut_gesture_events_allowed(
    gesture: &DictationGesture,
    recorder_recording: bool,
    pipeline_busy: bool,
) -> bool {
    if gesture.is_capturing() {
        return true;
    }
    !pipeline_busy && !recorder_recording
}

pub fn can_begin_capture(recorder_recording: bool, pipeline_busy: bool) -> bool {
    !recorder_recording && !pipeline_busy
}

pub fn escape_should_cancel_capture(recorder_recording: bool, pipeline_busy: bool) -> bool {
    recorder_recording || pipeline_busy
}

/// Physical modifier tracker for standalone-modifier push-to-talk (Option on macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyTransition {
    None,
    ModifierDown,
    ModifierUp,
    ComboCancel,
    OtherInput,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HotkeyModifierState {
    physical_down: bool,
    press_accepted: bool,
    chord_notified: bool,
}

impl HotkeyModifierState {
    pub fn handle_flags_changed(
        &mut self,
        is_target_mod: bool,
        has_other_mods: bool,
    ) -> HotkeyTransition {
        if is_target_mod && !self.physical_down {
            self.physical_down = true;
            if has_other_mods {
                self.press_accepted = false;
                self.chord_notified = true;
                return HotkeyTransition::None;
            }
            self.press_accepted = true;
            self.chord_notified = false;
            return HotkeyTransition::ModifierDown;
        }
        if is_target_mod && self.physical_down {
            if has_other_mods && self.press_accepted && !self.chord_notified {
                self.press_accepted = false;
                self.chord_notified = true;
                return HotkeyTransition::ComboCancel;
            }
            return HotkeyTransition::None;
        }
        if !is_target_mod && self.physical_down {
            let accepted = self.press_accepted && !self.chord_notified;
            self.physical_down = false;
            self.press_accepted = false;
            self.chord_notified = false;
            return if accepted {
                HotkeyTransition::ModifierUp
            } else {
                HotkeyTransition::None
            };
        }
        HotkeyTransition::OtherInput
    }

    pub fn handle_key_down(&mut self) -> HotkeyTransition {
        if self.physical_down {
            if self.press_accepted && !self.chord_notified {
                self.press_accepted = false;
                self.chord_notified = true;
                return HotkeyTransition::ComboCancel;
            }
            return HotkeyTransition::None;
        }
        HotkeyTransition::OtherInput
    }

    pub fn handle_other_input(&mut self) -> HotkeyTransition {
        self.handle_key_down()
    }

    pub fn invalidate_press_for_escape(&mut self) {
        if self.physical_down {
            self.press_accepted = false;
            self.chord_notified = true;
        }
    }

    pub fn reset(&mut self) {
        self.physical_down = false;
        self.press_accepted = false;
        self.chord_notified = false;
    }
}

/// Smoothed voice-level pair for the quiet 64x26 indicator wave.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndicatorSample {
    pub current: f64,
    pub delayed: f64,
}

impl IndicatorSample {
    pub const SILENCE: Self = Self {
        current: 0.0,
        delayed: 0.0,
    };

    /// Approved static shape used when Reduce Motion is enabled.
    pub const STATIC_SHAPE: Self = Self {
        current: 6.0 / 7.0,
        delayed: 2.0 / 3.0,
    };
}

/// Fast-attack, slower-decay RMS envelope matching native macOS `VoiceLevelEnvelope`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceLevelEnvelope {
    value: f64,
    pub attack_seconds: f64,
    pub release_seconds: f64,
}

impl Default for VoiceLevelEnvelope {
    fn default() -> Self {
        Self {
            value: 0.0,
            attack_seconds: 0.035,
            release_seconds: 0.18,
        }
    }
}

impl VoiceLevelEnvelope {
    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn ingest(&mut self, raw_sample: f64, delta_time: f64) {
        let target = if raw_sample.is_finite() {
            raw_sample.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dt = delta_time.max(0.0);
        if dt == 0.0 {
            self.value = target;
            return;
        }
        let tau = if target > self.value {
            self.attack_seconds
        } else {
            self.release_seconds
        };
        let alpha = 1.0 - (-dt / tau.max(0.001)).exp();
        self.value = (self.value + (target - self.value) * alpha).clamp(0.0, 1.0);
    }

    pub fn reset(&mut self) {
        self.value = 0.0;
    }
}

/// Bounded ring/history of smoothed levels with a 75 ms delayed shoulder sample.
#[derive(Debug, Clone, Default)]
pub struct IndicatorSampler {
    envelope: VoiceLevelEnvelope,
    samples: Vec<(f64, f64)>,
    last_ingest_time: Option<f64>,
}

impl IndicatorSampler {
    pub const SHOULDER_DELAY_SECONDS: f64 = 0.075;
    pub const HISTORY_SECONDS: f64 = 0.75;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.envelope.reset();
        self.samples.clear();
        self.last_ingest_time = None;
    }

    pub fn ingest(&mut self, level: f64, at_seconds: f64) -> f64 {
        let delta = match self.last_ingest_time {
            Some(last) => (at_seconds - last).max(0.0),
            None => 0.05,
        };
        self.envelope.ingest(level, delta);
        self.last_ingest_time = Some(at_seconds);
        let value = self.envelope.value();
        if let Some(last) = self.samples.last_mut() {
            if at_seconds <= last.0 {
                *last = (at_seconds, value);
            } else {
                self.samples.push((at_seconds, value));
            }
        } else {
            self.samples.push((at_seconds, value));
        }
        let cutoff = at_seconds - Self::HISTORY_SECONDS;
        if self.samples.len() > 2 && self.samples[0].0 < cutoff {
            self.samples.retain(|(t, _)| *t >= cutoff);
        }
        value
    }

    pub fn sample(&self, at_seconds: f64) -> IndicatorSample {
        if self.samples.is_empty() {
            return IndicatorSample::SILENCE;
        }
        IndicatorSample {
            current: self.level_at(at_seconds),
            delayed: self.level_at(at_seconds - Self::SHOULDER_DELAY_SECONDS),
        }
    }

    fn level_at(&self, at_seconds: f64) -> f64 {
        let (Some(first), Some(last)) = (self.samples.first(), self.samples.last()) else {
            return 0.0;
        };
        if at_seconds < first.0 {
            return 0.0;
        }
        if at_seconds >= last.0 {
            return last.1;
        }
        let mut lower = *first;
        for &(t, lvl) in self.samples.iter().skip(1) {
            if t >= at_seconds {
                let span = t - lower.0;
                if span <= 0.0 {
                    return lvl;
                }
                let frac = (at_seconds - lower.0) / span;
                return lower.1 + (lvl - lower.1) * frac;
            }
            lower = (t, lvl);
        }
        last.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_longer_than_threshold_finishes_once() {
        let mut g = DictationGesture::default();
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutDown { at_ms: 100 }),
            DictationGestureEffect::StartShortcutCapture
        );
        assert!(g.is_capturing_shortcut());
        assert!(dictation_indicator_visible(true, &g));
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 351 }),
            DictationGestureEffect::FinishCapture
        );
        assert!(!g.is_capturing());
        assert!(!dictation_indicator_visible(true, &g));
    }

    #[test]
    fn first_tap_discards_and_second_tap_latches_hands_free_then_clean_tap_stops() {
        let mut g = DictationGesture::default();
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutDown { at_ms: 0 }),
            DictationGestureEffect::StartShortcutCapture
        );
        // Exact boundary 250 ms counts as a quick tap.
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 250 }),
            DictationGestureEffect::DiscardFirstTap
        );
        assert!(g.is_pending_double_tap());
        assert!(!dictation_indicator_visible(true, &g));

        // Exact boundary 320 ms gap (250 + 320 = 570) latches on second short release.
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutDown { at_ms: 570 }),
            DictationGestureEffect::StartShortcutCapture
        );
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 700 }),
            DictationGestureEffect::LatchHandsFree
        );
        assert!(g.is_hands_free());
        assert!(dictation_indicator_visible(true, &g));

        // Normal typing/chords while locked hands-free do not stop capture.
        assert_eq!(
            g.handle(DictationGestureEvent::OtherInput { at_ms: 900 }),
            DictationGestureEffect::None
        );
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutCombination { at_ms: 1000 }),
            DictationGestureEffect::None
        );
        assert!(g.is_hands_free());

        // Dirty stop-tap keeps hands-free alive.
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutDown { at_ms: 1200 }),
            DictationGestureEffect::None
        );
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutCombination { at_ms: 1250 }),
            DictationGestureEffect::None
        );
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 1300 }),
            DictationGestureEffect::None
        );
        assert!(g.is_hands_free());

        // One clean tap stops and finishes once.
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutDown { at_ms: 1500 }),
            DictationGestureEffect::None
        );
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 1620 }),
            DictationGestureEffect::FinishCapture
        );
        assert!(!g.is_capturing());
    }

    #[test]
    fn expired_gap_starts_fresh_first_tap_and_other_input_clears_pending() {
        let mut g = DictationGesture::default();
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutDown { at_ms: 0 }),
            DictationGestureEffect::StartShortcutCapture
        );
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 100 }),
            DictationGestureEffect::DiscardFirstTap
        );
        // 321 ms gap expires (100 + 320 = 420; 421 > 420).
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutDown { at_ms: 421 }),
            DictationGestureEffect::StartShortcutCapture
        );
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 520 }),
            DictationGestureEffect::DiscardFirstTap
        );
        assert_eq!(
            g.handle(DictationGestureEvent::OtherInput { at_ms: 600 }),
            DictationGestureEffect::ClearPending
        );
        assert_eq!(g.phase(), GesturePhase::Idle);
    }

    #[test]
    fn chords_escape_and_interrupt_cancel_cleanly_and_second_long_hold_finishes() {
        let mut g = DictationGesture::default();
        let _ = g.handle(DictationGestureEvent::ShortcutDown { at_ms: 0 });
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutCombination { at_ms: 40 }),
            DictationGestureEffect::CancelCapture
        );
        assert_eq!(g.phase(), GesturePhase::Idle);

        // Second press held longer than tap threshold finishes instead of latching hands-free.
        let _ = g.handle(DictationGestureEvent::ShortcutDown { at_ms: 0 });
        let _ = g.handle(DictationGestureEvent::ShortcutUp { at_ms: 80 });
        let _ = g.handle(DictationGestureEvent::ShortcutDown { at_ms: 160 });
        assert_eq!(
            g.handle(DictationGestureEvent::ShortcutUp { at_ms: 500 }),
            DictationGestureEffect::FinishCapture
        );

        let _ = g.handle(DictationGestureEvent::ShortcutDown { at_ms: 600 });
        assert_eq!(
            g.handle(DictationGestureEvent::Escape { at_ms: 650 }),
            DictationGestureEffect::CancelCapture
        );
        assert_eq!(g.phase(), GesturePhase::Idle);
    }

    #[test]
    fn modifier_tracker_isolates_physical_option_chords() {
        let mut m = HotkeyModifierState::default();
        // Cmd -> Option -> release Cmd -> release Option stays dirty the whole time.
        assert_eq!(m.handle_flags_changed(true, true), HotkeyTransition::None);
        assert_eq!(m.handle_flags_changed(true, false), HotkeyTransition::None);
        assert_eq!(m.handle_flags_changed(false, false), HotkeyTransition::None);

        // Clean press + key down emits ComboCancel once and suppresses release.
        assert_eq!(m.handle_flags_changed(true, false), HotkeyTransition::ModifierDown);
        assert_eq!(m.handle_key_down(), HotkeyTransition::ComboCancel);
        assert_eq!(m.handle_key_down(), HotkeyTransition::None);
        assert_eq!(m.handle_flags_changed(false, false), HotkeyTransition::None);

        // Clean press + release works afterwards.
        assert_eq!(m.handle_flags_changed(true, false), HotkeyTransition::ModifierDown);
        assert_eq!(m.handle_flags_changed(false, false), HotkeyTransition::ModifierUp);
    }

    #[test]
    fn indicator_sampler_delays_shoulders_and_resets_cleanly() {
        let mut sampler = IndicatorSampler::new();
        assert_eq!(sampler.sample(0.0), IndicatorSample::SILENCE);
        sampler.ingest(0.0, 0.0);
        sampler.ingest(1.0, 0.1);
        let sample = sampler.sample(0.1);
        assert!(sample.current > sample.delayed);
        assert!(sample.current > 0.0 && sample.current <= 1.0);
        sampler.reset();
        assert_eq!(sampler.sample(0.2), IndicatorSample::SILENCE);
    }

    #[test]
    fn indicator_and_pipeline_guards_block_click_overlays_and_reentry() {
        let mut g = DictationGesture::default();
        assert!(!dictation_indicator_visible(true, &g));
        assert!(shortcut_gesture_events_allowed(&g, false, false));
        assert!(!shortcut_gesture_events_allowed(&g, true, false));
        assert!(!shortcut_gesture_events_allowed(&g, false, true));
        assert!(!can_begin_capture(true, false));
        assert!(!can_begin_capture(false, true));
        assert!(escape_should_cancel_capture(true, false));
        assert!(escape_should_cancel_capture(false, true));
        let _ = g.handle(DictationGestureEvent::ShortcutDown { at_ms: 0 });
        assert!(shortcut_gesture_events_allowed(&g, true, true));
    }
}
