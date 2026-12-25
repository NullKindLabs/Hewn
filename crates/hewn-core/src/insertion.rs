//! Pure insertion-safety policy. Runtime adapters capture the destination before capture and
//! recheck it at commit; this module decides whether direct paste is allowed or the transcript
//! must fall back to the clipboard for a manual paste.

use serde::{Deserialize, Serialize};

/// Identity of the original destination captured at shortcut press.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetRef {
    pub app_id: String,
    pub pid: i32,
    pub app_name: Option<String>,
    /// Opaque token identifying the focused UI element when Accessibility exposes it.
    pub element_token: Option<String>,
    /// Selected/caret range `(location, length)` when Accessibility exposes it.
    pub selected_range: Option<(i64, i64)>,
    /// True when the focused element reports a secure-text role/subrole.
    pub secure: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FocusChange {
    /// Same app, same focused element and same caret range as at capture start.
    Same,
    /// Same app and element, but the caret/selection moved.
    CaretMoved,
    /// A different app or element is focused now.
    TargetChanged,
    /// Focus could not be verified (Accessibility unavailable or element unknown).
    Unknown,
}

/// Compare the re-checked destination with the original captured target.
pub fn compare_focus(before: &TargetRef, now: &TargetRef) -> FocusChange {
    if before.app_id != now.app_id || before.pid != now.pid {
        return FocusChange::TargetChanged;
    }
    match (&before.element_token, &now.element_token) {
        (Some(a), Some(b)) if a == b => {
            if let (Some(ra), Some(rb)) = (before.selected_range, now.selected_range) {
                if ra != rb {
                    return FocusChange::CaretMoved;
                }
            }
            if before.secure != now.secure {
                return FocusChange::TargetChanged;
            }
            FocusChange::Same
        }
        (Some(_), Some(_)) => FocusChange::TargetChanged,
        // Without an element token we cannot prove the same field is focused.
        _ => FocusChange::Unknown,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FallbackReason {
    NoTargetCaptured,
    AccessibilityNotGranted,
    DirectPasteUnsupported,
    TargetChanged,
    CaretMoved,
    FocusUnknown,
    SecureField,
    ClipboardUnavailable,
    ClipboardOwnershipLost,
    FieldVerificationUnavailable,
    PasteNotObservable,
    SessionInvalidated,
}

impl FallbackReason {
    pub fn message(self) -> &'static str {
        match self {
            FallbackReason::NoTargetCaptured => {
                "No destination field was captured when dictation started."
            }
            FallbackReason::AccessibilityNotGranted => {
                "Accessibility access is not granted, so Afterquill cannot verify or paste into the destination."
            }
            FallbackReason::DirectPasteUnsupported => {
                "Direct paste is not supported on this platform build."
            }
            FallbackReason::TargetChanged => {
                "The destination changed during dictation, so Afterquill did not paste into the new target."
            }
            FallbackReason::CaretMoved => {
                "The cursor moved during dictation, so Afterquill did not paste at a different position."
            }
            FallbackReason::FocusUnknown => {
                "Afterquill could not re-verify the original field, so it did not paste."
            }
            FallbackReason::SecureField => {
                "The focused field is a secure field, so Afterquill did not paste into it."
            }
            FallbackReason::ClipboardUnavailable => {
                "The clipboard is unavailable, so the transcript is only shown on screen."
            }
            FallbackReason::ClipboardOwnershipLost => {
                "Another app changed the clipboard before Afterquill could paste, so Afterquill did not paste."
            }
            FallbackReason::FieldVerificationUnavailable => {
                "Afterquill could not read the field's text and cursor position before pasting, so it copied the transcript instead of pasting unverified."
            }
            FallbackReason::PasteNotObservable => {
                "Pasting would not change the field's text, so Afterquill could not confirm that a paste landed and copied the transcript instead."
            }
            FallbackReason::SessionInvalidated => {
                "This dictation session is no longer current."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InsertionPlan {
    /// Paste once into the verified original field. The transcript remains on the clipboard
    /// afterwards: Afterquill does not automatically restore the previous clipboard because
    /// NSPasteboard has no ownership-conditioned replace primitive (a check-then-clear restore
    /// would race another app's newer clipboard write).
    DirectPaste,
    /// Copy the transcript to the clipboard and tell the user to paste manually.
    ClipboardCopy {
        reason: FallbackReason,
        manual_paste_required: bool,
    },
    /// Neither direct paste nor clipboard is available; show the transcript for manual copying.
    ManualOnly {
        reason: FallbackReason,
        manual_paste_required: bool,
    },
}

impl InsertionPlan {
    pub fn direct_paste(&self) -> bool {
        matches!(self, InsertionPlan::DirectPaste)
    }

    pub fn copied_to_clipboard(&self) -> bool {
        matches!(
            self,
            InsertionPlan::DirectPaste | InsertionPlan::ClipboardCopy { .. }
        )
    }

    pub fn fallback_reason(&self) -> Option<FallbackReason> {
        match self {
            InsertionPlan::DirectPaste => None,
            InsertionPlan::ClipboardCopy { reason, .. } | InsertionPlan::ManualOnly { reason, .. } => {
                Some(*reason)
            }
        }
    }
}

/// Atomic claim result for delivering a dictation exactly once. Callers check and set their
/// in-progress flag under the same lock (or atomic) so concurrent Insert requests cannot both
/// dispatch a paste. Once claimed, the claim is never released: an uncertain dispatch must not
/// be retried automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimError {
    AlreadyDelivered,
    InProgress,
    Cancelled,
}

impl ClaimError {
    pub fn message(self) -> &'static str {
        match self {
            ClaimError::AlreadyDelivered => "This dictation was already delivered. Afterquill never inserts the same dictation twice.",
            ClaimError::InProgress => "This dictation is already being delivered. Afterquill will not dispatch it twice.",
            ClaimError::Cancelled => "This dictation was cancelled and cannot be delivered.",
        }
    }
}

/// Decide whether a delivery may be claimed. The in-progress flag must be set by the caller in
/// the same critical section that observes `Ok(())`; it must not be cleared afterwards.
pub fn try_claim_delivery(committed: bool, in_progress: bool, cancelled: bool) -> Result<(), ClaimError> {
    if committed {
        return Err(ClaimError::AlreadyDelivered);
    }
    if in_progress {
        return Err(ClaimError::InProgress);
    }
    if cancelled {
        return Err(ClaimError::Cancelled);
    }
    Ok(())
}

/// Clipboard fields for an insertion receipt. Kept as a pure helper so receipt claims cannot
/// drift from what actually happened to the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiptClipboardFlags {
    pub copied_to_clipboard: bool,
    pub clipboard_restored: Option<bool>,
    pub manual_paste_required: bool,
}

/// Flags after a paste was confirmed in the target field. `transcript_on_clipboard` is the
/// verified actual clipboard state after the paste. Afterquill never automatically restores the
/// previous clipboard (there is no ownership-conditioned replace primitive for NSPasteboard),
/// so `clipboard_restored` is always `None` here and a confirmed paste never needs a manual
/// paste; `copied_to_clipboard` reports only whether the transcript is actually on the clipboard.
pub fn confirmed_paste_clipboard_flags(transcript_on_clipboard: bool) -> ReceiptClipboardFlags {
    ReceiptClipboardFlags {
        copied_to_clipboard: transcript_on_clipboard,
        clipboard_restored: None,
        manual_paste_required: false,
    }
}

/// Flags after a paste was dispatched but its result could not be confirmed. No restore is
/// attempted; the transcript is only reported as copied when Afterquill still owns it on the
/// clipboard (if another app replaced the clipboard, its new contents are preserved).
pub fn unconfirmed_paste_clipboard_flags(transcript_on_clipboard: bool) -> ReceiptClipboardFlags {
    ReceiptClipboardFlags {
        copied_to_clipboard: transcript_on_clipboard,
        clipboard_restored: None,
        manual_paste_required: true,
    }
}

/// Compute the full field text expected after pasting `text` over the current selection.
/// Accessibility `AXSelectedTextRange` locations/lengths are UTF-16 code-unit offsets (the same
/// units as NSRange), so slicing uses `encode_utf16` rather than chars or UTF-8 bytes.
/// Returns `None` when the range is invalid/misaligned with the baseline text; callers must treat
/// that as "paste cannot be confirmed" and keep the transcript on the clipboard.
pub fn expected_text_after_paste(
    baseline: &str,
    selected_range: (i64, i64),
    text: &str,
) -> Option<String> {
    if selected_range.0 < 0 || selected_range.1 < 0 {
        return None;
    }
    let location = usize::try_from(selected_range.0).ok()?;
    let length = usize::try_from(selected_range.1).ok()?;
    let mut units: Vec<u16> = baseline.encode_utf16().collect();
    let end = location.checked_add(length)?;
    if end > units.len() {
        return None;
    }
    let replacement: Vec<u16> = text.encode_utf16().collect();
    units.splice(location..end, replacement);
    String::from_utf16(&units).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InsertionContext {
    pub target_captured: bool,
    pub accessibility_trusted: bool,
    pub direct_paste_supported: bool,
    pub clipboard_available: bool,
    pub focus_change: FocusChange,
    pub secure_field_now: bool,
    pub session_current: bool,
}

/// Decide how completed rendered text may be delivered. This is the only place the policy lives
/// so the runtime adapter and tests make identical decisions.
pub fn plan_insertion(ctx: InsertionContext) -> InsertionPlan {
    if !ctx.session_current {
        return InsertionPlan::ManualOnly {
            reason: FallbackReason::SessionInvalidated,
            manual_paste_required: true,
        };
    }
    if !ctx.clipboard_available {
        return InsertionPlan::ManualOnly {
            reason: FallbackReason::ClipboardUnavailable,
            manual_paste_required: true,
        };
    }
    let fallback = |reason: FallbackReason| InsertionPlan::ClipboardCopy {
        reason,
        manual_paste_required: true,
    };
    if !ctx.target_captured {
        return fallback(FallbackReason::NoTargetCaptured);
    }
    if ctx.secure_field_now {
        return fallback(FallbackReason::SecureField);
    }
    if !ctx.accessibility_trusted {
        return fallback(FallbackReason::AccessibilityNotGranted);
    }
    if !ctx.direct_paste_supported {
        return fallback(FallbackReason::DirectPasteUnsupported);
    }
    match ctx.focus_change {
        FocusChange::Same => InsertionPlan::DirectPaste,
        FocusChange::TargetChanged => fallback(FallbackReason::TargetChanged),
        FocusChange::CaretMoved => fallback(FallbackReason::CaretMoved),
        FocusChange::Unknown => fallback(FallbackReason::FocusUnknown),
    }
}

/// Pure routing decision for a completed render, matching native macOS `DeliveryPolicy.swift`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryRoute {
    OpenReview { run_rewrite: bool },
    DirectDeliver { text: String, has_warning: bool },
    CopyOnlyNoFocusSteal { text: String, reason: String },
}

/// Warning codes that never allow an automatic paste (matches native macOS `DeliveryPolicy.swift`).
pub fn warnings_require_review(warnings: &[crate::render::RenderWarning]) -> bool {
    warnings.iter().any(|w| {
        w.code.is_about_dictation()
            || matches!(
                w.code,
                crate::render::RenderWarningCode::GarbledTranscript
                    | crate::render::RenderWarningCode::ExperimentalLanguage
            )
    })
}

pub fn decide_delivery_route(
    wants_rewrite: bool,
    status: crate::render::RenderStatus,
    has_errors: bool,
    has_warnings: bool,
    original_text: &str,
    rendered_text: &str,
    first_error: Option<&str>,
    output_mode: crate::lang::OutputMode,
) -> DeliveryRoute {
    if status == crate::render::RenderStatus::Failed || has_errors {
        let reason = first_error
            .unwrap_or("Rendering failed. Transcript copied; review in Afterquill if needed.")
            .to_string();
        return DeliveryRoute::CopyOnlyNoFocusSteal {
            text: original_text.to_string(),
            reason,
        };
    }
    if wants_rewrite && output_mode == crate::lang::OutputMode::Plain {
        return DeliveryRoute::OpenReview { run_rewrite: true };
    }
    match status {
        crate::render::RenderStatus::Rendered => DeliveryRoute::DirectDeliver {
            text: rendered_text.to_string(),
            has_warning: has_warnings,
        },
        crate::render::RenderStatus::NeedsReview | crate::render::RenderStatus::Failed => {
            DeliveryRoute::DirectDeliver {
                text: rendered_text.to_string(),
                has_warning: true,
            }
        }
    }
}

/// Derive the effective output mode from resolved preferences (mirrors native macOS).
pub fn effective_output_mode(
    output_mode: Option<crate::lang::OutputMode>,
    hi_script: crate::lang::ScriptPreference,
) -> crate::lang::OutputMode {
    if let Some(mode) = output_mode {
        return mode;
    }
    if hi_script == crate::lang::ScriptPreference::Romanized {
        crate::lang::OutputMode::Hinglish
    } else {
        crate::lang::OutputMode::Plain
    }
}

/// Result of reading a target control's selection via AT-SPI2 (or equivalent).
/// Failed, negative, inverted, or multi-selection reads are `Invalid`, never mapped to `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionReadResult {
    None,
    Single(i32, i32),
    Invalid,
}

/// Validate an AT-SPI2 `CaretOffset` (must be present and non-negative).
pub fn atspi_caret_valid(caret: Option<i32>) -> Option<i32> {
    caret.filter(|&c| c >= 0)
}

/// Strictly classify AT-SPI2 `GetNSelections` + `GetSelection(0)` without treating failures or
/// multi-selection as "no selection".
pub fn classify_atspi_selection(
    n_sel: Option<i32>,
    first_sel: Option<(i32, i32)>,
) -> SelectionReadResult {
    match n_sel {
        Some(0) => SelectionReadResult::None,
        Some(1) => match first_sel {
            Some((start, end)) if start >= 0 && end >= start => {
                SelectionReadResult::Single(start, end)
            }
            _ => SelectionReadResult::Invalid,
        },
        _ => SelectionReadResult::Invalid,
    }
}

/// Convert an AT-SPI2 Unicode scalar (`char`) range `[char_start, char_end)` into a UTF-16
/// `(utf16_start, utf16_len)` range compatible with `expected_text_after_paste`.
/// Returns `None` on negative, inverted, or out-of-bounds offsets.
pub fn atspi_char_range_to_utf16(
    text: &str,
    char_start: i32,
    char_end: i32,
) -> Option<(i64, i64)> {
    if char_start < 0 || char_end < char_start {
        return None;
    }
    let start_idx = char_start as usize;
    let end_idx = char_end as usize;
    let mut char_pos = 0usize;
    let mut u16_pos = 0usize;
    let mut start_u16 = None;
    let mut end_u16 = None;
    for ch in text.chars() {
        if char_pos == start_idx {
            start_u16 = Some(u16_pos);
        }
        if char_pos == end_idx {
            end_u16 = Some(u16_pos);
        }
        u16_pos += ch.len_utf16();
        char_pos += 1;
    }
    if char_pos == start_idx {
        start_u16 = Some(u16_pos);
    }
    if char_pos == end_idx {
        end_u16 = Some(u16_pos);
    }
    let s = start_u16?;
    let e = end_u16?;
    Some((s as i64, e.checked_sub(s)? as i64))
}

/// Pure summary of Windows UI Automation properties for pre-paste safety gating.
/// `is_edit_control` must be true for `UIA_EditControlTypeId`; `UIA_DocumentControlTypeId`
/// alone is NOT treated as writable unless `is_writable == Some(true)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsUiaGate {
    pub pid: i32,
    pub runtime_id: Vec<i32>,
    pub control_type: i32,
    pub is_password: bool,
    pub is_enabled: bool,
    pub is_edit_control: bool,
    pub is_document_control: bool,
    /// Affirmatively determined writability: `Some(true)` writable, `Some(false)` read-only,
    /// `None` unknown (fails closed).
    pub is_writable: Option<bool>,
    /// Reliable UTF-16 selection endpoints `(start, len)` from a single TextPattern selection.
    pub selection_range_u16: Option<(i64, i64)>,
}

/// Determine whether a UIA control snapshot affirmatively permits automatic paste at capture.
/// Never treats empty selection text or unchanged full text as caret proof.
pub fn windows_uia_capture_safe(snap: &WindowsUiaGate, caret_matches_focus: bool) -> bool {
    if snap.is_password || !snap.is_enabled || snap.runtime_id.is_empty() {
        return false;
    }
    let supported_role = snap.is_edit_control || snap.is_document_control;
    if !supported_role || snap.is_writable != Some(true) {
        return false;
    }
    // Must have reliable position proof: either exact TextPattern UTF-16 selection endpoints or
    // a Win32 caret owned by the focused HWND.
    snap.selection_range_u16.is_some() || caret_matches_focus
}

/// Pre-paste UIA comparison requiring identical element, still writable, non-password, and
/// identical caret/selection endpoints.
pub fn windows_uia_pre_paste_change(
    before: &WindowsUiaGate,
    now: &WindowsUiaGate,
    caret_before: Option<(isize, (i32, i32, i32, i32))>,
    caret_now: Option<(isize, (i32, i32, i32, i32))>,
) -> (FocusChange, bool) {
    if now.is_password {
        return (FocusChange::Same, true);
    }
    if now.pid != before.pid
        || now.runtime_id != before.runtime_id
        || now.control_type != before.control_type
    {
        return (FocusChange::TargetChanged, false);
    }
    if !now.is_enabled || now.is_writable != Some(true) {
        return (FocusChange::Unknown, false);
    }
    let range_checked = match (before.selection_range_u16, now.selection_range_u16) {
        (Some(prev), Some(curr)) => {
            if prev != curr {
                return (FocusChange::CaretMoved, false);
            }
            true
        }
        (Some(_), None) => return (FocusChange::Unknown, false),
        _ => false,
    };
    let caret_checked = match (caret_before, caret_now) {
        (Some(prev), Some(curr)) => {
            if prev != curr {
                return (FocusChange::CaretMoved, false);
            }
            true
        }
        (Some(_), None) => return (FocusChange::Unknown, false),
        _ => false,
    };
    if !range_checked && !caret_checked {
        return (FocusChange::Unknown, false);
    }
    (FocusChange::Same, false)
}

/// Post-paste identity & non-secure check that intentionally ALLOWS expected caret/value movement
/// after a successful paste so readback confirmation can succeed.
pub fn windows_post_paste_identity_ok(
    hwnd_same: bool,
    pid_same: bool,
    focus_hwnd_same: bool,
    secure_now: bool,
    uia_before_rid: Option<&[i32]>,
    uia_now: Option<&WindowsUiaGate>,
) -> bool {
    if !hwnd_same || !pid_same || !focus_hwnd_same || secure_now {
        return false;
    }
    if let Some(prev_rid) = uia_before_rid {
        let Some(now) = uia_now else {
            return false;
        };
        if now.is_password || !now.is_enabled || now.runtime_id.as_slice() != prev_rid {
            return false;
        }
        if now.is_writable == Some(false) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> TargetRef {
        TargetRef {
            app_id: "com.apple.TextEdit".into(),
            pid: 1234,
            app_name: Some("TextEdit".into()),
            element_token: Some("ax-element-1".into()),
            selected_range: Some((42, 0)),
            secure: false,
        }
    }

    fn ctx() -> InsertionContext {
        InsertionContext {
            target_captured: true,
            accessibility_trusted: true,
            direct_paste_supported: true,
            clipboard_available: true,
            focus_change: FocusChange::Same,
            secure_field_now: false,
            session_current: true,
        }
    }

    #[test]
    fn verified_same_target_pastes_once_and_keeps_transcript_on_clipboard() {
        let plan = plan_insertion(ctx());
        assert_eq!(plan, InsertionPlan::DirectPaste);
        assert!(plan.direct_paste());
        assert!(plan.copied_to_clipboard());
        assert!(plan.fallback_reason().is_none());
    }

    #[test]
    fn target_change_never_pastes_into_new_target() {
        // Different app.
        let before = target();
        let mut now = target();
        now.app_id = "com.apple.Notes".into();
        now.pid = 999;
        assert_eq!(compare_focus(&before, &now), FocusChange::TargetChanged);
        let mut c = ctx();
        c.focus_change = compare_focus(&before, &now);
        let plan = plan_insertion(c);
        assert!(!plan.direct_paste());
        assert!(plan.copied_to_clipboard());
        assert_eq!(plan.fallback_reason(), Some(FallbackReason::TargetChanged));
        match plan {
            InsertionPlan::ClipboardCopy { manual_paste_required, .. } => assert!(manual_paste_required),
            other => panic!("unexpected {other:?}"),
        }

        // Same app, different field.
        let mut other_field = target();
        other_field.element_token = Some("ax-element-2".into());
        assert_eq!(compare_focus(&before, &other_field), FocusChange::TargetChanged);

        // Same app, same field, caret moved.
        let mut moved = target();
        moved.selected_range = Some((43, 0));
        assert_eq!(compare_focus(&before, &moved), FocusChange::CaretMoved);
        let mut c = ctx();
        c.focus_change = FocusChange::CaretMoved;
        assert_eq!(plan_insertion(c).fallback_reason(), Some(FallbackReason::CaretMoved));
    }

    #[test]
    fn missing_element_identity_is_unknown_not_assumed_same() {
        let mut before = target();
        before.element_token = None;
        let mut now = target();
        now.element_token = None;
        assert_eq!(compare_focus(&before, &now), FocusChange::Unknown);
        let mut c = ctx();
        c.focus_change = FocusChange::Unknown;
        let plan = plan_insertion(c);
        assert!(!plan.direct_paste());
        assert_eq!(plan.fallback_reason(), Some(FallbackReason::FocusUnknown));
    }

    #[test]
    fn unavailable_permissions_and_secure_fields_fall_back_to_clipboard() {
        let mut c = ctx();
        c.accessibility_trusted = false;
        let plan = plan_insertion(c);
        assert_eq!(plan.fallback_reason(), Some(FallbackReason::AccessibilityNotGranted));
        assert!(plan.copied_to_clipboard());

        let mut c = ctx();
        c.target_captured = false;
        assert_eq!(plan_insertion(c).fallback_reason(), Some(FallbackReason::NoTargetCaptured));

        let mut c = ctx();
        c.secure_field_now = true;
        assert_eq!(plan_insertion(c).fallback_reason(), Some(FallbackReason::SecureField));

        let mut c = ctx();
        c.direct_paste_supported = false;
        assert_eq!(plan_insertion(c).fallback_reason(), Some(FallbackReason::DirectPasteUnsupported));

        let mut c = ctx();
        c.clipboard_available = false;
        let plan = plan_insertion(c);
        assert!(matches!(plan, InsertionPlan::ManualOnly { .. }));
        assert!(!plan.copied_to_clipboard());
    }

    #[test]
    fn stale_session_is_never_delivered() {
        let mut c = ctx();
        c.session_current = false;
        let plan = plan_insertion(c);
        assert!(matches!(plan, InsertionPlan::ManualOnly { reason: FallbackReason::SessionInvalidated, .. }));
        assert!(!plan.direct_paste());
    }

    #[test]
    fn expected_text_after_paste_uses_utf16_selection_units() {
        // Plain ASCII insertion in the middle.
        assert_eq!(
            expected_text_after_paste("Hello world", (5, 0), ", dear").as_deref(),
            Some("Hello, dear world")
        );
        // Selection replacement.
        assert_eq!(
            expected_text_after_paste("Hello old friend", (6, 3), "new").as_deref(),
            Some("Hello new friend")
        );
        // Non-BMP emoji and Devanagari are measured in UTF-16 code units, like AX ranges.
        let baseline = "🙂 नमस्ते world";
        let units: Vec<u16> = baseline.encode_utf16().collect();
        let deva_end = 3 + "नमस्ते".encode_utf16().count();
        assert_eq!(deva_end, 9);
        assert_eq!(
            expected_text_after_paste(baseline, (deva_end as i64, 0), " dost").as_deref(),
            Some("🙂 नमस्ते dost world")
        );
        // A range inside a surrogate pair is invalid and must not be guessed.
        assert_eq!(expected_text_after_paste("🙂 ok", (1, 0), "x"), None);
        // Out-of-bounds or negative ranges are rejected.
        assert_eq!(expected_text_after_paste("short", (99, 0), "x"), None);
        assert_eq!(expected_text_after_paste("short", (2, 99), "x"), None);
        assert_eq!(expected_text_after_paste("short", (-1, 0), "x"), None);
        // Insertion at the very end of the field is valid.
        assert_eq!(expected_text_after_paste("end", (3, 0), "!").as_deref(), Some("end!"));
    }

    #[test]
    fn paste_receipt_flags_report_actual_clipboard_without_restore_claims() {
        // Confirmed paste while Afterquill still owns the clipboard: the transcript remains there and
        // no automatic restore is claimed; a confirmed insertion never needs a manual paste.
        let kept = confirmed_paste_clipboard_flags(true);
        assert!(kept.copied_to_clipboard);
        assert_eq!(kept.clipboard_restored, None);
        assert!(!kept.manual_paste_required);

        // Another app changed the clipboard after the paste: the transcript is not claimed as
        // copied and no restore is claimed.
        let replaced = confirmed_paste_clipboard_flags(false);
        assert!(!replaced.copied_to_clipboard);
        assert_eq!(replaced.clipboard_restored, None);
        assert!(!replaced.manual_paste_required);

        // Unconfirmed paste never claims a restore; transcript ownership is reported truthfully.
        let kept = unconfirmed_paste_clipboard_flags(true);
        assert!(kept.copied_to_clipboard);
        assert_eq!(kept.clipboard_restored, None);
        assert!(kept.manual_paste_required);
        let replaced = unconfirmed_paste_clipboard_flags(false);
        assert!(!replaced.copied_to_clipboard);
        assert_eq!(replaced.clipboard_restored, None);
        assert!(replaced.manual_paste_required);
    }

    #[test]
    fn expected_text_after_paste_detects_noop_paste_that_must_not_count_as_success() {
        // Inserting nothing leaves the baseline unchanged; callers must not treat that as an
        // observable paste (confirmation would trivially match the pre-paste text).
        assert_eq!(expected_text_after_paste("same", (4, 0), ""), Some("same".into()));
        assert_eq!(expected_text_after_paste("same", (0, 4), ""), Some(String::new()));
        // Any real insertion/replacement differs from the baseline.
        assert_ne!(expected_text_after_paste("same", (4, 0), "x"), Some("same".into()));
    }

    #[test]
    fn delivery_claim_allows_exactly_one_dispatch_even_under_concurrent_attempts() {
        use std::sync::{Arc, Barrier, Mutex};
        #[derive(Default)]
        struct Gate {
            committed: bool,
            claimed: bool,
            cancelled: bool,
        }
        let gate = Arc::new(Mutex::new(Gate::default()));
        let barrier = Arc::new(Barrier::new(16));
        let mut handles = Vec::new();
        for _ in 0..16 {
            let gate = gate.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let mut g = gate.lock().unwrap();
                match try_claim_delivery(g.committed, g.claimed, g.cancelled) {
                    Ok(()) => {
                        g.claimed = true; // same critical section as the check
                        true
                    }
                    Err(ClaimError::InProgress) => false,
                    Err(other) => panic!("unexpected claim error: {other:?}"),
                }
            }));
        }
        let winners = handles.into_iter().map(|h| h.join().unwrap()).filter(|won| *won).count();
        assert_eq!(winners, 1, "exactly one concurrent request may claim dispatch");

        // Even if the one dispatch is not confirmed delivered, the claim is not released:
        // a retry must not paste twice automatically.
        {
            let g = gate.lock().unwrap();
            assert_eq!(try_claim_delivery(g.committed, g.claimed, g.cancelled), Err(ClaimError::InProgress));
        }
        {
            let mut g = gate.lock().unwrap();
            g.committed = true;
            assert_eq!(try_claim_delivery(g.committed, g.claimed, g.cancelled), Err(ClaimError::AlreadyDelivered));
        }
        let cancelled_gate = Gate { committed: false, claimed: false, cancelled: true };
        assert_eq!(
            try_claim_delivery(cancelled_gate.committed, cancelled_gate.claimed, cancelled_gate.cancelled),
            Err(ClaimError::Cancelled)
        );
    }

    #[test]
    fn delivery_route_matches_macos_mode_and_error_rules() {
        use crate::lang::{OutputMode, ScriptPreference};
        use crate::render::RenderStatus;

        assert_eq!(
            effective_output_mode(Some(OutputMode::TranslateToEnglish), ScriptPreference::Romanized),
            OutputMode::TranslateToEnglish
        );
        assert_eq!(
            effective_output_mode(None, ScriptPreference::Romanized),
            OutputMode::Hinglish
        );
        assert_eq!(
            effective_output_mode(None, ScriptPreference::Native),
            OutputMode::Plain
        );

        assert_eq!(
            decide_delivery_route(
                true,
                RenderStatus::Failed,
                true,
                false,
                "raw",
                "rendered",
                Some("boom"),
                OutputMode::Plain,
            ),
            DeliveryRoute::CopyOnlyNoFocusSteal {
                text: "raw".into(),
                reason: "boom".into(),
            }
        );
        assert_eq!(
            decide_delivery_route(
                true,
                RenderStatus::Rendered,
                false,
                false,
                "raw",
                "rendered",
                None,
                OutputMode::Plain,
            ),
            DeliveryRoute::OpenReview { run_rewrite: true }
        );
        // Translate to English and Hinglish deliver directly without hijacking into Review.
        for mode in [OutputMode::TranslateToEnglish, OutputMode::Hinglish] {
            assert_eq!(
                decide_delivery_route(
                    true,
                    RenderStatus::Rendered,
                    false,
                    false,
                    "raw",
                    "rendered",
                    None,
                    mode,
                ),
                DeliveryRoute::DirectDeliver {
                    text: "rendered".into(),
                    has_warning: false,
                }
            );
        }
        assert_eq!(
            decide_delivery_route(
                false,
                RenderStatus::NeedsReview,
                false,
                true,
                "raw",
                "rendered",
                None,
                OutputMode::Plain,
            ),
            DeliveryRoute::DirectDeliver {
                text: "rendered".into(),
                has_warning: true,
            }
        );
    }

    #[test]
    fn atspi_selection_and_caret_validation_reject_unknown_negative_and_multi_selections() {
        assert_eq!(atspi_caret_valid(Some(0)), Some(0));
        assert_eq!(atspi_caret_valid(Some(7)), Some(7));
        assert_eq!(atspi_caret_valid(Some(-1)), None);
        assert_eq!(atspi_caret_valid(None), None);

        assert_eq!(classify_atspi_selection(Some(0), None), SelectionReadResult::None);
        assert_eq!(
            classify_atspi_selection(Some(1), Some((2, 5))),
            SelectionReadResult::Single(2, 5)
        );
        // Collapsed single selection at an explicit offset is valid; inverted/negative is not.
        assert_eq!(
            classify_atspi_selection(Some(1), Some((3, 3))),
            SelectionReadResult::Single(3, 3)
        );
        assert_eq!(classify_atspi_selection(Some(1), Some((5, 2))), SelectionReadResult::Invalid);
        assert_eq!(classify_atspi_selection(Some(1), Some((-1, 2))), SelectionReadResult::Invalid);
        assert_eq!(classify_atspi_selection(Some(1), None), SelectionReadResult::Invalid);
        // Failed GetNSelections, negative count, or multi-selection must NEVER map to None.
        assert_eq!(classify_atspi_selection(None, None), SelectionReadResult::Invalid);
        assert_eq!(classify_atspi_selection(Some(-1), None), SelectionReadResult::Invalid);
        assert_eq!(classify_atspi_selection(Some(2), Some((0, 1))), SelectionReadResult::Invalid);
    }

    #[test]
    fn atspi_char_range_converts_emoji_and_indic_to_utf16_for_expected_paste() {
        // "a😀b": chars [a(0), 😀(1), b(2), end(3)]; UTF-16 [a(0), hi(1), lo(2), b(3), end(4)].
        let baseline = "a😀b";
        assert_eq!(atspi_char_range_to_utf16(baseline, 2, 2), Some((3, 0)));
        assert_eq!(
            expected_text_after_paste(baseline, atspi_char_range_to_utf16(baseline, 2, 2).unwrap(), "!")
                .as_deref(),
            Some("a😀!b")
        );
        // Replacing the emoji itself: char [1, 2) -> UTF-16 (1, 2).
        assert_eq!(atspi_char_range_to_utf16(baseline, 1, 2), Some((1, 2)));
        assert_eq!(
            expected_text_after_paste(baseline, atspi_char_range_to_utf16(baseline, 1, 2).unwrap(), "ok")
                .as_deref(),
            Some("aokb")
        );
        // Out-of-bounds / negative / inverted char offsets rejected.
        assert_eq!(atspi_char_range_to_utf16(baseline, 4, 4), None);
        assert_eq!(atspi_char_range_to_utf16(baseline, -1, 1), None);
        assert_eq!(atspi_char_range_to_utf16(baseline, 2, 1), None);
        // Devanagari + emoji at end.
        let hi = "🙂 कल";
        let end_char = hi.chars().count() as i32;
        assert_eq!(end_char, 4);
        assert_eq!(atspi_char_range_to_utf16(hi, end_char, end_char), Some((5, 0)));
        assert_eq!(
            expected_text_after_paste(hi, atspi_char_range_to_utf16(hi, end_char, end_char).unwrap(), "!")
                .as_deref(),
            Some("🙂 कल!")
        );
    }

    #[test]
    fn windows_uia_requires_positive_writability_and_real_position_proof_and_allows_post_paste_move() {
        let base = WindowsUiaGate {
            pid: 42,
            runtime_id: vec![1, 2, 3],
            control_type: 50004, // Edit
            is_password: false,
            is_enabled: true,
            is_edit_control: true,
            is_document_control: false,
            is_writable: Some(true),
            selection_range_u16: Some((4, 0)),
        };
        assert!(windows_uia_capture_safe(&base, false));

        // Document control without affirmative writability MUST be rejected.
        let readonly_doc = WindowsUiaGate {
            control_type: 50030,
            is_edit_control: false,
            is_document_control: true,
            is_writable: None,
            ..base.clone()
        };
        assert!(!windows_uia_capture_safe(&readonly_doc, true));
        let explicit_ro_doc = WindowsUiaGate {
            is_writable: Some(false),
            ..readonly_doc.clone()
        };
        assert!(!windows_uia_capture_safe(&explicit_ro_doc, true));
        let writable_doc = WindowsUiaGate {
            is_writable: Some(true),
            ..readonly_doc
        };
        assert!(windows_uia_capture_safe(&writable_doc, false));

        // Neither selection endpoints nor caret matching focused HWND -> rejected (no empty-selection/value fallback!).
        let no_pos = WindowsUiaGate {
            selection_range_u16: None,
            ..base.clone()
        };
        assert!(!windows_uia_capture_safe(&no_pos, false));
        assert!(windows_uia_capture_safe(&no_pos, true));

        // Password or unknown writability always rejected.
        assert!(!windows_uia_capture_safe(&WindowsUiaGate { is_password: true, ..base.clone() }, true));
        assert!(!windows_uia_capture_safe(&WindowsUiaGate { is_writable: None, ..base.clone() }, true));

        // Pre-paste rejects moved selection endpoints even if text value were unchanged.
        let moved = WindowsUiaGate {
            selection_range_u16: Some((9, 0)),
            ..base.clone()
        };
        assert_eq!(
            windows_uia_pre_paste_change(&base, &moved, None, None),
            (FocusChange::CaretMoved, false)
        );
        // Pre-paste rejects missing selection endpoint when capture had one.
        assert_eq!(
            windows_uia_pre_paste_change(&base, &no_pos, None, None),
            (FocusChange::Unknown, false)
        );
        // Pre-paste rejects turning into a password control.
        let pw_now = WindowsUiaGate { is_password: true, ..base.clone() };
        assert_eq!(
            windows_uia_pre_paste_change(&base, &pw_now, None, None),
            (FocusChange::Same, true)
        );
        // Pre-paste passes when endpoints and writability match.
        assert_eq!(
            windows_uia_pre_paste_change(&base, &base, None, None),
            (FocusChange::Same, false)
        );

        // Post-paste identity check ALLOWS moved caret/selection after paste, while STILL
        // rejecting window/pid/focus changes, password transitions, and changed RuntimeId.
        assert!(windows_post_paste_identity_ok(true, true, true, false, Some(&[1, 2, 3]), Some(&moved)));
        assert!(windows_post_paste_identity_ok(true, true, true, false, None, None));
        assert!(!windows_post_paste_identity_ok(true, true, true, true, Some(&[1, 2, 3]), Some(&moved)));
        assert!(!windows_post_paste_identity_ok(false, true, true, false, Some(&[1, 2, 3]), Some(&moved)));
        assert!(!windows_post_paste_identity_ok(true, true, true, false, Some(&[1, 2, 3]), Some(&pw_now)));
        let other_el = WindowsUiaGate { runtime_id: vec![9, 9], ..moved };
        assert!(!windows_post_paste_identity_ok(true, true, true, false, Some(&[1, 2, 3]), Some(&other_el)));
    }

    #[test]
    fn garbled_and_experimental_language_warnings_always_require_review() {
        use crate::render::{RenderWarning, RenderWarningCode};
        let warn = |code| RenderWarning {
            code,
            message: "msg".into(),
            source_range: None,
        };
        assert!(warnings_require_review(&[warn(RenderWarningCode::GarbledTranscript)]));
        assert!(warnings_require_review(&[warn(RenderWarningCode::ExperimentalLanguage)]));
        assert!(warnings_require_review(&[warn(RenderWarningCode::TranslationFailed)]));
        assert!(warnings_require_review(&[warn(RenderWarningCode::IncompleteTranscript)]));
        assert!(!warnings_require_review(&[warn(RenderWarningCode::AmbiguousScriptMismatch)]));
        assert!(!warnings_require_review(&[]));
    }
}
