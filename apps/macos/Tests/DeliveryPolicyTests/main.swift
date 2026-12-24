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

// MARK: - Languages redesign: model decoding

let decoder = JSONDecoder()
let encoder = JSONEncoder()

do {
    let legacyGlobal = try decoder.decode(
        GlobalPreferences.self,
        from: Data(#"{"schemaVersion":1,"spokenLanguage":"hi","hiScript":"romanized","knScript":"native"}"#.utf8)
    )
    expect(legacyGlobal.outputMode == nil, "legacy GlobalPreferences decodes with nil outputMode")
    expect(effectiveOutputMode(for: legacyGlobal) == .hinglish, "legacy romanized hiScript displays Hinglish")

    let newGlobal = try decoder.decode(
        GlobalPreferences.self,
        from: Data(#"{"schemaVersion":1,"spokenLanguage":"fr","hiScript":"native","knScript":"native","outputMode":"translateToEnglish"}"#.utf8)
    )
    expect(newGlobal.outputMode == .translateToEnglish, "new GlobalPreferences decodes translateToEnglish")
    expect(effectiveOutputMode(for: newGlobal) == .translateToEnglish, "explicit mode wins over scripts")

    let legacyOverride = try decoder.decode(
        AppOverride.self,
        from: Data(#"{"appId":"com.apple.Notes","appName":"Notes","spokenLanguage":"hi","hiScript":"romanized","knScript":"native"}"#.utf8)
    )
    expect(legacyOverride.outputMode == nil, "legacy AppOverride decodes with nil outputMode")
    expect(legacyOverride.spokenLanguage == .hi, "legacy AppOverride spokenLanguage preserved")

    let plainOverride = AppOverride(
        appId: "com.apple.TextEdit",
        appName: nil,
        spokenLanguage: nil,
        hiScript: nil,
        knScript: nil,
        outputMode: .plain
    )
    let plainOverrideJSON = String(data: try encoder.encode(plainOverride), encoding: .utf8) ?? ""
    expect(plainOverrideJSON.contains("\"outputMode\":\"plain\""), "per-app explicit plain encodes wire value plain", plainOverrideJSON)
    let inheritedOverride = AppOverride(
        appId: "com.example.Editor",
        appName: nil,
        spokenLanguage: .en,
        hiScript: nil,
        knScript: nil,
        outputMode: nil
    )
    let inheritedJSON = String(data: try encoder.encode(inheritedOverride), encoding: .utf8) ?? ""
    expect(!inheritedJSON.contains("outputMode"), "inherited AppOverride omits outputMode", inheritedJSON)
    let decodedPlain = try decoder.decode(AppOverride.self, from: Data(plainOverrideJSON.utf8))
    expect(decodedPlain.outputMode == .plain, "new AppOverride roundtrips outputMode")

    let legacyResolved = try decoder.decode(
        ResolvedPreferences.self,
        from: Data(#"{"schemaVersion":1,"spokenLanguage":"auto","hiScript":"native","knScript":"native","resolvedFromApp":null,"spokenLanguageOverridden":false,"hiScriptOverridden":false,"knScriptOverridden":false}"#.utf8)
    )
    expect(legacyResolved.outputMode == nil && legacyResolved.outputModeOverridden == nil, "legacy ResolvedPreferences decodes new fields as nil")

    let newResolved = try decoder.decode(
        ResolvedPreferences.self,
        from: Data(#"{"schemaVersion":1,"spokenLanguage":"auto","hiScript":"romanized","knScript":"native","resolvedFromApp":"com.x","spokenLanguageOverridden":false,"hiScriptOverridden":false,"knScriptOverridden":false,"outputMode":"hinglish","outputModeOverridden":true}"#.utf8)
    )
    expect(newResolved.outputMode == .hinglish, "new ResolvedPreferences decodes outputMode")
    expect(newResolved.outputModeOverridden == true, "new ResolvedPreferences decodes outputModeOverridden")
} catch {
    expect(false, "model JSON decode tests did not throw", "\(error)")
}

// MARK: - Accent preference decode/compat

do {
    let legacy = try decoder.decode(
        AppSettings.self,
        from: Data(#"{"schemaVersion":1,"theme":"light","onboardingComplete":true,"rewriteEnabled":false,"saveHistory":false,"shortcut":"Option"}"#.utf8)
    )
    expect(legacy.accent == .graphite, "legacy AppSettings without accent defaults to Graphite")
    expect(legacy.theme == .light && legacy.onboardingComplete, "legacy AppSettings keeps existing fields")

    for accent in AccentPreference.allCases {
        var settings = AppSettings.default
        settings.accent = accent
        let encoded = try encoder.encode(settings)
        let decoded = try decoder.decode(AppSettings.self, from: encoded)
        expect(decoded.accent == accent, "AppSettings roundtrips accent \(accent.rawValue)")
    }
    let explicit = try decoder.decode(
        AppSettings.self,
        from: Data(#"{"schemaVersion":1,"theme":"dark","onboardingComplete":false,"rewriteEnabled":false,"saveHistory":false,"shortcut":"Option","accent":"petrol"}"#.utf8)
    )
    expect(explicit.accent == .petrol, "AppSettings decodes explicit petrol accent")
    expect(AccentPreference.allCases == [.graphite, .petrol, .purple], "accent picker exposes exactly Graphite, Petrol, Purple")
} catch {
    expect(false, "AppSettings accent decode tests did not throw", "\(error)")
}

// MARK: - Languages redesign: mutual-exclusion transitions

var basePrefs = GlobalPreferences.default
basePrefs.spokenLanguage = .fr

let markedTranslate = applyingOutputModeToggle(basePrefs, toggle: .translate, isOn: true)
expect(markedTranslate.outputMode == .translateToEnglish, "off -> Translate sets translateToEnglish")
expect(effectiveOutputMode(for: markedTranslate) == .translateToEnglish, "Translate effective mode")
expect(markedTranslate.spokenLanguage == .fr, "Translate transition preserves spoken language")
expect(markedTranslate.hiScript == .native && markedTranslate.knScript == .native, "Translate uses native scripts")

let switchedToHinglish = applyingOutputModeToggle(markedTranslate, toggle: .hinglish, isOn: true)
expect(switchedToHinglish.outputMode == .hinglish, "Translate -> Hinglish switches in one save")
expect(effectiveOutputMode(for: switchedToHinglish) == .hinglish, "Translate toggle is now off automatically")
expect(switchedToHinglish.spokenLanguage == .fr, "Hinglish transition preserves spoken language")
expect(switchedToHinglish.hiScript == .romanized && switchedToHinglish.knScript == .native, "Hinglish uses romanized hi + native kn")

let hinglishOff = applyingOutputModeToggle(switchedToHinglish, toggle: .hinglish, isOn: false)
expect(hinglishOff.outputMode == .plain, "Hinglish -> Plain on off")
expect(hinglishOff.spokenLanguage == .fr, "Plain transition preserves spoken language")
expect(hinglishOff.hiScript == .native && hinglishOff.knScript == .native, "Plain uses native scripts")

// Reverse order: Plain -> Hinglish -> Translate -> Plain.
let reversedHinglish = applyingOutputModeToggle(hinglishOff, toggle: .hinglish, isOn: true)
expect(reversedHinglish.outputMode == .hinglish, "Plain -> Hinglish")
let reversedTranslate = applyingOutputModeToggle(reversedHinglish, toggle: .translate, isOn: true)
expect(reversedTranslate.outputMode == .translateToEnglish, "Hinglish -> Translate switches in one save")
let reversedPlain = applyingOutputModeToggle(reversedTranslate, toggle: .translate, isOn: false)
expect(reversedPlain.outputMode == .plain, "Translate -> Plain on off")

// Inactive switch off-events are strict no-ops.
expect(
    applyingOutputModeToggle(reversedTranslate, toggle: .hinglish, isOn: false) == reversedTranslate,
    "off event for inactive Hinglish toggle is a no-op"
)
expect(
    applyingOutputModeToggle(markedTranslate, toggle: .hinglish, isOn: false) == markedTranslate,
    "Hinglish off while Translate active is a no-op"
)
expect(
    applyingOutputModeToggle(hinglishOff, toggle: .translate, isOn: false) == hinglishOff,
    "Translate off while Plain active is a no-op"
)
expect(
    applyingOutputModeToggle(switchedToHinglish, toggle: .translate, isOn: false) == switchedToHinglish,
    "Translate off while Hinglish active is a no-op"
)

// Legacy record with outputMode nil + romanized hi displays Hinglish and turns off cleanly.
var legacyHinglish = GlobalPreferences.default
legacyHinglish.hiScript = .romanized
legacyHinglish.spokenLanguage = .hi
expect(effectiveOutputMode(for: legacyHinglish) == .hinglish, "legacy romanized prefs display Hinglish ON")
expect(
    applyingOutputModeToggle(legacyHinglish, toggle: .translate, isOn: false) == legacyHinglish,
    "legacy inactive Translate off event is a no-op"
)
let legacyOff = applyingOutputModeToggle(legacyHinglish, toggle: .hinglish, isOn: false)
expect(legacyOff.outputMode == .plain && legacyOff.hiScript == .native, "legacy Hinglish off sets explicit plain")

// Per-app preview helper agrees with resolved semantics.
var globalHinglish = GlobalPreferences.default
globalHinglish.outputMode = .hinglish
let explicitPlainOverride = AppOverride(
    appId: "com.x",
    appName: nil,
    spokenLanguage: nil,
    hiScript: nil,
    knScript: nil,
    outputMode: .plain
)
expect(
    effectiveOutputMode(global: globalHinglish, override: explicitPlainOverride) == .plain,
    "override plain wins over global Hinglish"
)
let spokenOnlyOverride = AppOverride(
    appId: "com.y",
    appName: nil,
    spokenLanguage: .en,
    hiScript: nil,
    knScript: nil,
    outputMode: nil
)
expect(
    effectiveOutputMode(global: globalHinglish, override: spokenOnlyOverride) == .hinglish,
    "spoken-only override inherits global output mode"
)

// MARK: - Languages redesign: routing

expect(
    decideDeliveryRoute(
        wantsRewrite: true,
        renderResult: makeRender(status: "rendered"),
        outputMode: .translateToEnglish
    ) == .directDeliver(text: "rendered transcript", hasWarning: false),
    "Translate mode with rewrite enabled routes directly (no Review hijack)"
)
expect(
    decideDeliveryRoute(
        wantsRewrite: true,
        renderResult: makeRender(status: "rendered"),
        outputMode: .hinglish
    ) == .directDeliver(text: "rendered transcript", hasWarning: false),
    "Hinglish mode with rewrite enabled routes directly (no Review hijack)"
)
expect(
    decideDeliveryRoute(
        wantsRewrite: true,
        renderResult: makeRender(status: "rendered"),
        outputMode: .plain
    ) == .openReview(runRewrite: true),
    "Plain mode with rewrite enabled opens Rewrite Review"
)
for mode in [OutputMode.plain, .translateToEnglish, .hinglish] {
    expect(
        decideDeliveryRoute(
            wantsRewrite: true,
            renderResult: makeRender(
                status: "failed",
                original: "raw fallback",
                rendered: "raw fallback",
                errors: [RenderErrorInfo(code: "missingPack", message: "Pack missing")]
            ),
            outputMode: mode
        ) == .copyOnlyNoFocusSteal(text: "raw fallback", reason: "Pack missing"),
        "render errors stay copy-only no-focus-steal in \(mode.rawValue) even with rewrite enabled"
    )
}

// MARK: - Languages redesign: typed preview + translated session eligibility

func makeResolved(
    spoken: SpokenLanguage = .auto,
    hi: ScriptPreference = .native,
    kn: ScriptPreference = .native,
    mode: OutputMode? = nil
) -> ResolvedPreferences {
    ResolvedPreferences(
        schemaVersion: 1,
        spokenLanguage: spoken,
        hiScript: hi,
        knScript: kn,
        resolvedFromApp: nil,
        spokenLanguageOverridden: false,
        hiScriptOverridden: false,
        knScriptOverridden: false,
        outputMode: mode,
        outputModeOverridden: false
    )
}

let translatePlan = typedPreviewPlan(for: makeResolved(hi: .romanized, kn: .romanized, mode: .translateToEnglish))
expect(translatePlan.task == .transcribe, "typed preview in Translate uses .transcribe task (never speech inference)")
expect(translatePlan.preferences.outputMode == .plain, "typed preview in Translate previews as Plain mode")
expect(translatePlan.preferences.hiScript == .native && translatePlan.preferences.knScript == .native, "typed preview in Translate uses Plain scripts")

let hinglishPlan = typedPreviewPlan(for: makeResolved(mode: .hinglish))
expect(hinglishPlan.task == .transcribe, "typed preview in Hinglish uses .transcribe task")
expect(hinglishPlan.preferences.outputMode == .hinglish, "typed preview in Hinglish keeps Hinglish mode")
expect(hinglishPlan.preferences.hiScript == .romanized && hinglishPlan.preferences.knScript == .native, "typed preview in Hinglish demonstrates Hinglish")

let plainPlan = typedPreviewPlan(for: makeResolved(mode: .plain))
expect(plainPlan.task == .transcribe, "typed preview in Plain uses .transcribe task")
expect(plainPlan.preferences.outputMode == .plain, "typed preview in Plain keeps Plain mode")

func makeSession(task: SpeechTask?, prefs: ResolvedPreferences) -> ActiveSession {
    ActiveSession(
        id: "s",
        stage: .review,
        triggerMode: "typed",
        sourceAppId: nil,
        sourceAppName: nil,
        preferences: prefs,
        rawTranscript: "text",
        detectedLanguage: nil,
        elapsedMs: nil,
        renderResult: nil,
        rewriteReview: nil,
        acceptedHunkIds: [],
        rewriteRunning: false,
        rewriteError: nil,
        receipt: nil,
        errorMessage: nil,
        task: task
    )
}

let translatedSession = makeSession(task: .translateToEnglish, prefs: makeResolved(mode: .translateToEnglish))
expect(sessionIsEnglishTranslation(translatedSession), "translated session is labeled as English translation")
expect(!scriptSwitchEligible(for: translatedSession), "translated session hides script-switch eligibility")

let hinglishSession = makeSession(task: .transcribe, prefs: makeResolved(hi: .romanized, mode: .hinglish))
expect(!sessionIsEnglishTranslation(hinglishSession), "Hinglish session is not an English translation")
expect(scriptSwitchEligible(for: hinglishSession), "Hinglish session keeps script switching")

let plainSession = makeSession(task: .transcribe, prefs: makeResolved(mode: .plain))
expect(scriptSwitchEligible(for: plainSession), "Plain session keeps script switching")

expect(
    outputStatusSummary(spoken: .auto, mode: .translateToEnglish) == "Auto · Translate to English",
    "Output status summary shows Auto · Translate to English"
)
expect(
    outputStatusSummary(spoken: .en, mode: .plain) == "English · Plain",
    "Output status summary shows English · Plain"
)

print("\n\(passed) passed, \(failures) failed")
exit(failures == 0 ? 0 : 1)
