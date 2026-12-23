import Foundation

/// Pure routing decision for a completed render: where the transcript should go without
/// stealing focus from the user's active app.
enum DeliveryRoute: Equatable, Sendable {
    case openReview(runRewrite: Bool)
    case directDeliver(text: String, hasWarning: Bool)
    case copyOnlyNoFocusSteal(text: String, reason: String)
}

/// Routes a rendered dictation result.
///
/// Rules:
/// - An explicit local rewrite always opens Review (rewrites require explicit approval).
/// - Failed renders / render errors never yank the user into Hewn; copy the transcript and
///   leave the overlay non-activating.
/// - Clean renders and warning-only `needsReview` renders deliver directly at the cursor.
/// - Unknown statuses fall back to direct delivery with a warning hint.
func decideDeliveryRoute(wantsRewrite: Bool, renderResult: RenderResult) -> DeliveryRoute {
    if wantsRewrite {
        return .openReview(runRewrite: true)
    }
    if renderResult.status == "failed" || !renderResult.errors.isEmpty {
        let reason = renderResult.errors.first?.message
            ?? "Rendering failed. Transcript copied; review in Hewn if needed."
        return .copyOnlyNoFocusSteal(text: renderResult.originalText, reason: reason)
    }
    if renderResult.status == "rendered" {
        return .directDeliver(text: renderResult.renderedText, hasWarning: !renderResult.warnings.isEmpty)
    }
    if renderResult.status == "needsReview" {
        // Warnings only, no errors: do not steal focus into Review. Deliver at cursor and keep
        // the warning available in Hewn for optional manual review.
        return .directDeliver(text: renderResult.renderedText, hasWarning: true)
    }
    return .directDeliver(text: renderResult.renderedText, hasWarning: true)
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
        return .fallbackCopy("Started inside Hewn. Switch to your destination app and press ⌘V.")
    }
    if targetIsSecure || currentIsSecure {
        return .fallbackCopy("Secure field detected. Hewn never auto-pastes into password fields.")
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
