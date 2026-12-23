import Foundation

// Non-interactive unit tests for pure delivery/routing policy (no UI, AX, clipboard, or audio).

var failures = 0
var passed = 0

func expect(_ condition: Bool, _ name: String, _ detail: @autoclosure () -> String = "") {
    if condition {
        passed += 1
        print("PASS  \(name)")
    } else {
        failures += 1
        print("FAIL  \(name) \(detail())")
    }
}

func makeRender(
    status: String,
    original: String = "original transcript",
    rendered: String = "rendered transcript",
    warnings: [RenderWarning] = [],
    errors: [RenderErrorInfo] = [],
    automaticInsertAllowed: Bool? = true
) -> RenderResult {
    RenderResult(
        status: status,
        original: original,
        rendered: rendered,
        warnings: warnings,
        errors: errors,
        automaticInsertAllowed: automaticInsertAllowed,
        fallbackAvailable: true
    )
}

func paste(
    allow: Bool = true,
    hasTarget: Bool = true,
    selfApp: Bool = false,
    targetSecure: Bool = false,
    currentSecure: Bool = false,
    trusted: Bool = true,
    samePid: Bool = true,
    element: ElementMatch = .same,
    range: RangeMatch = .same,
    readableBaseline: Bool = true
) -> PasteDecision {
    decidePaste(
        allowAutoPaste: allow,
        hasTarget: hasTarget,
        isSelfApp: selfApp,
        targetIsSecure: targetSecure,
        currentIsSecure: currentSecure,
        accessibilityTrusted: trusted,
        samePid: samePid,
        elementMatch: element,
        rangeMatch: range,
        hasReadableBaselineAndExpectedChange: readableBaseline
    )
}

// MARK: - decideDeliveryRoute

expect(
    decideDeliveryRoute(wantsRewrite: false, renderResult: makeRender(status: "rendered"))
        == .directDeliver(text: "rendered transcript", hasWarning: false),
    "rendered + no rewrite -> directDeliver without warning"
)

expect(
    decideDeliveryRoute(
        wantsRewrite: false,
        renderResult: makeRender(
            status: "rendered",
            warnings: [RenderWarning(code: "languageNotIdentified", message: "Language uncertain")]
        )
    ) == .directDeliver(text: "rendered transcript", hasWarning: true),
    "rendered with warnings + no rewrite -> directDeliver with warning"
)

expect(
    decideDeliveryRoute(
        wantsRewrite: false,
        renderResult: makeRender(
            status: "needsReview",
            warnings: [RenderWarning(code: "ambiguousScriptMismatch", message: "Check script")]
        )
    ) == .directDeliver(text: "rendered transcript", hasWarning: true),
    "needsReview (warnings, no errors) + no rewrite -> directDeliver with warning"
)

let failedFallback = decideDeliveryRoute(
    wantsRewrite: false,
    renderResult: makeRender(status: "failed", original: "raw fallback", rendered: "raw fallback")
)
expect(
    failedFallback == .copyOnlyNoFocusSteal(
        text: "raw fallback",
        reason: "Rendering failed. Transcript copied; review in Hewn if needed."
    ),
    "failed with no errors -> copyOnlyNoFocusSteal with default reason"
)

expect(
    decideDeliveryRoute(
        wantsRewrite: false,
        renderResult: makeRender(
            status: "failed",
            original: "raw fallback",
            rendered: "raw fallback",
            errors: [RenderErrorInfo(code: "missingPack", message: "Hindi pack missing")]
        )
    ) == .copyOnlyNoFocusSteal(text: "raw fallback", reason: "Hindi pack missing"),
    "failed with error message -> copyOnlyNoFocusSteal uses first error message"
)

expect(
    decideDeliveryRoute(
        wantsRewrite: false,
        renderResult: makeRender(
            status: "rendered",
            original: "raw original",
            rendered: "rendered but errored",
            errors: [RenderErrorInfo(code: "unconvertedScript", message: "Devanagari left")]
        )
    ) == .copyOnlyNoFocusSteal(text: "raw original", reason: "Devanagari left"),
    "non-empty errors even on rendered -> copyOnlyNoFocusSteal with original text"
)

expect(
    decideDeliveryRoute(
        wantsRewrite: true,
        renderResult: makeRender(status: "rendered")
    ) == .openReview(runRewrite: true),
    "wantsRewrite true -> openReview(runRewrite: true)"
)

expect(
    decideDeliveryRoute(
        wantsRewrite: true,
        renderResult: makeRender(status: "needsReview")
    ) == .openReview(runRewrite: true),
    "wantsRewrite true overrides needsReview -> openReview(runRewrite: true)"
)

expect(
    decideDeliveryRoute(
        wantsRewrite: false,
        renderResult: makeRender(status: "someFutureStatus")
    ) == .directDeliver(text: "rendered transcript", hasWarning: true),
    "unknown status + no errors -> directDeliver with warning"
)

// MARK: - decidePaste ordering & safety blocks

expect(
    paste(allow: false, element: .same, range: .same, readableBaseline: true)
        == .fallbackCopy("Transcript copied to your clipboard."),
    "allowAutoPaste false -> fallbackCopy"
)

expect(
    paste(hasTarget: false) == .fallbackCopy("Transcript copied to your clipboard."),
    "hasTarget false -> fallbackCopy"
)

expect(
    paste(selfApp: true)
        == .fallbackCopy("Started inside Hewn. Switch to your destination app and press ⌘V."),
    "isSelfApp true -> fallbackCopy"
)

expect(
    paste(targetSecure: true)
        == .fallbackCopy("Secure field detected. Hewn never auto-pastes into password fields."),
    "targetIsSecure true -> fallbackCopy"
)

expect(
    paste(currentSecure: true)
        == .fallbackCopy("Secure field detected. Hewn never auto-pastes into password fields."),
    "currentIsSecure true -> fallbackCopy"
)

expect(
    paste(trusted: false)
        == .fallbackCopy("Accessibility is off. Enable it in Settings to paste automatically."),
    "accessibilityTrusted false -> fallbackCopy"
)

expect(
    paste(samePid: false)
        == .fallbackCopy("Active app changed before paste. Press ⌘V where you want it."),
    "samePid false -> fallbackCopy"
)

expect(
    paste(element: .different)
        == .fallbackCopy("Cursor moved to a different field. Press ⌘V where you want it."),
    "elementMatch different -> fallbackCopy"
)

expect(
    paste(range: .different)
        == .fallbackCopy("Caret position changed before paste. Press ⌘V where you want it."),
    "rangeMatch different -> fallbackCopy"
)

// MARK: - decidePaste success paths

expect(
    paste(element: .same, range: .same, readableBaseline: true) == .verifiedPaste,
    "same element + same range + readable baseline -> verifiedPaste"
)

expect(
    paste(element: .same, range: .same, readableBaseline: false) == .bestEffortPaste,
    "same element + same range without readable baseline -> bestEffortPaste"
)

expect(
    paste(element: .same, range: .unreadable, readableBaseline: false) == .bestEffortPaste,
    "same element + unreadable range (browser/Electron) -> bestEffortPaste"
)

expect(
    paste(element: .unreadable, range: .unreadable, readableBaseline: false) == .bestEffortPaste,
    "unreadable element/range, same app + trusted + non-secure -> bestEffortPaste"
)

expect(
    paste(element: .unreadable, range: .same, readableBaseline: false) == .bestEffortPaste,
    "unreadable element but readable range -> bestEffortPaste"
)

expect(
    paste(currentSecure: true, element: .same, range: .same, readableBaseline: true)
        == .fallbackCopy("Secure field detected. Hewn never auto-pastes into password fields."),
    "secure live field still blocks even when baseline was readable"
)

expect(
    paste(selfApp: true, trusted: false, samePid: false, element: .different)
        == .fallbackCopy("Started inside Hewn. Switch to your destination app and press ⌘V."),
    "fallback reason ordering prefers isSelfApp"
)

print("\n\(passed) passed, \(failures) failed")
exit(failures == 0 ? 0 : 1)
