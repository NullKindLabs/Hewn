import Foundation
import AppKit

/// Pure routing decision for a completed render: where the transcript should go without
/// stealing focus from the user's active app.
enum DeliveryRoute: Equatable, Sendable {
    case openReview(runRewrite: Bool)
    case directDeliver(text: String, hasWarning: Bool)
    case copyOnlyNoFocusSteal(text: String, reason: String)
}

/// Renderer warning codes that never allow an automatic paste.
let mustReviewWarningCodes = dictationWarningCodes.union(["garbledTranscript", "experimentalLanguage"])

/// Warnings about the dictation, not the rendering. A new rendering must keep them, and even a
/// failed one must open Review.
let dictationWarningCodes: Set<String> = ["translationFailed", "incompleteTranscript"]

/// The user asked for English but got their own words back. They must see that before it is used.
func translationFailedWarning(_ reason: String) -> RenderWarning {
    RenderWarning(
        code: "translationFailed",
        message: "Afterquill could not translate this, so here is what you said. Reason: \(reason)."
    )
}

/// Some words are missing, or a weaker model had to write them.
func incompleteTranscriptWarning(_ reason: String) -> RenderWarning {
    RenderWarning(code: "incompleteTranscript", message: reason)
}

/// Whether Review may insert or copy its text now.
func reviewCommitAllowed(
    text: String,
    stage: SessionStage?,
    recorderRecording: Bool,
    pipelineBusy: Bool
) -> Bool {
    guard let stage, stage != .cancelled, !recorderRecording, !pipelineBusy else { return false }
    return !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
}

/// Routes a rendered dictation result.
///
/// Rules:
/// - Failed renders / render errors never yank the user into Afterquill; copy the transcript and
///   leave the overlay non-activating.
/// - An explicit local rewrite opens Review only in Plain mode. Translate to English and
///   Hinglish default to direct delivery (no automatic Review hijacking).
/// - Speech the model cannot be trusted with (garbled output or an experimental language) opens
///   Review: it can be fluent and wrong, so pasting it unread is worse than taking focus.
/// - Clean renders and other warning-only `needsReview` renders deliver directly at the cursor.
/// - Unknown statuses fall back to direct delivery with a warning hint.
func decideDeliveryRoute(
    wantsRewrite: Bool,
    renderResult: RenderResult,
    outputMode: OutputMode = .plain,
    reviewBeforeInsert: Bool = false
) -> DeliveryRoute {
    // The user must always see that their words were not translated, or that some are missing.
    if renderResult.warnings.contains(where: { dictationWarningCodes.contains($0.code) }) {
        return .openReview(runRewrite: false)
    }
    if renderResult.status == "failed" || !renderResult.errors.isEmpty {
        let reason = renderResult.errors.first?.message
            ?? "Rendering failed. Transcript copied; review in Afterquill if needed."
        return .copyOnlyNoFocusSteal(text: renderResult.originalText, reason: reason)
    }
    if renderResult.warnings.contains(where: { mustReviewWarningCodes.contains($0.code) }) {
        return .openReview(runRewrite: false)
    }
    if wantsRewrite && outputMode == .plain {
        return .openReview(runRewrite: true)
    }
    if reviewBeforeInsert { return .openReview(runRewrite: false) }
    if renderResult.status == "rendered" {
        return .directDeliver(text: renderResult.renderedText, hasWarning: !renderResult.warnings.isEmpty)
    }
    if renderResult.status == "needsReview" {
        // Warnings only, no errors: do not steal focus into Review. Deliver at cursor and keep
        // the warning available in Afterquill for optional manual review.
        return .directDeliver(text: renderResult.renderedText, hasWarning: true)
    }
    return .directDeliver(text: renderResult.renderedText, hasWarning: true)
}

/// Typed preview always renders with the local deterministic renderer (`.transcribe` task,
/// never speech inference). Translate mode previews its Plain scripts; Hinglish previews
/// Hinglish; Plain previews Plain.
func typedPreviewPlan(
    for resolved: ResolvedPreferences
) -> (preferences: ResolvedPreferences, task: SpeechTask) {
    var prefs = resolved
    switch effectiveOutputMode(for: resolved) {
    case .translateToEnglish, .plain:
        prefs.outputMode = .plain
        prefs.hiScript = .native
        prefs.knScript = .native
    case .hinglish:
        prefs.outputMode = .hinglish
        prefs.hiScript = .romanized
        prefs.knScript = .native
    }
    return (prefs, .transcribe)
}

/// A translated session shows one English stream. Any source transcript is only for reading, so Review labels it as an English translation and hides script switching.
func sessionIsEnglishTranslation(_ session: ActiveSession) -> Bool {
    if let task = session.task { return task == .translateToEnglish }
    return effectiveOutputMode(for: session.preferences) == .translateToEnglish
}

func scriptSwitchEligible(for session: ActiveSession) -> Bool {
    !sessionIsEnglishTranslation(session)
}

enum ElementMatch: Equatable, Sendable {
    case same
    case different
    case unreadable
}

enum RangeMatch: Equatable, Sendable {
    case same
    case different
    case unreadable
}

enum PasteDecision: Equatable, Sendable {
    /// Exact app + AX element + caret range + readable baseline; post ⌘V once and verify readback.
    case verifiedPaste
    /// Same app PID, AX trusted, non-secure, same element (or element unreadable), but AX
    /// value/range unavailable for readback (browsers, Electron, Slack, VS Code, Terminal…).
    /// Post ⌘V once; verification is impossible.
    case bestEffortPaste
    /// Hard safety block: copy only, never post ⌘V.
    case fallbackCopy(String)
}

/// Decides whether safe auto-paste is allowed for the currently focused target.
func decidePaste(
    allowAutoPaste: Bool,
    hasTarget: Bool,
    isSelfApp: Bool,
    targetIsSecure: Bool,
    currentIsSecure: Bool,
    accessibilityTrusted: Bool,
    samePid: Bool,
    elementMatch: ElementMatch,
    rangeMatch: RangeMatch,
    hasReadableBaselineAndExpectedChange: Bool
) -> PasteDecision {
    if !allowAutoPaste || !hasTarget {
        return .fallbackCopy("Transcript copied to your clipboard.")
    }
    if isSelfApp {
        return .fallbackCopy("Started inside Afterquill. Switch to your destination app and press ⌘V.")
    }
    if targetIsSecure || currentIsSecure {
        return .fallbackCopy("Secure field detected. Afterquill never auto-pastes into password fields.")
    }
    if !accessibilityTrusted {
        return .fallbackCopy("Accessibility is off. Enable it in Settings to paste automatically.")
    }
    if !samePid {
        return .fallbackCopy("Active app changed before paste. Press ⌘V where you want it.")
    }
    if elementMatch == .different {
        return .fallbackCopy("Cursor moved to a different field. Press ⌘V where you want it.")
    }
    if rangeMatch == .different {
        return .fallbackCopy("Caret position changed before paste. Press ⌘V where you want it.")
    }
    if elementMatch == .same && rangeMatch == .same && hasReadableBaselineAndExpectedChange {
        return .verifiedPaste
    }
    return .bestEffortPaste
}

/// A transient offer belongs to one unsent draft. No keystroke text is needed.
enum PromptLifetime {
    static func endsOnKey(_ keyCode: UInt16, modifiers: NSEvent.ModifierFlags) -> Bool {
        if keyCode == 53 { return true }
        guard keyCode == 36 || keyCode == 76 else { return false }
        return modifiers.intersection([.shift, .option, .control]).isEmpty
    }

    static func shouldDismiss(sameApp: Bool, characterCount: Int?, outsideClick: Bool) -> Bool {
        if !sameApp { return true }
        guard let characterCount else { return outsideClick }
        return characterCount == 0
    }
}
