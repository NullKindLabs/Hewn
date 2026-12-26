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
        reason: "Rendering failed. Transcript copied; review in Afterquill if needed."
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

// MARK: - Review before inserting

for mode in [OutputMode.plain, .translateToEnglish, .hinglish] {
    func reviewRoute(_ result: RenderResult, wantsRewrite: Bool = false) -> DeliveryRoute {
        decideDeliveryRoute(
            wantsRewrite: wantsRewrite,
            renderResult: result,
            outputMode: mode,
            reviewBeforeInsert: true
        )
    }

    let clean = makeRender(status: "rendered")
    expect(
        reviewRoute(clean) == .openReview(runRewrite: false),
        "opt-in review opens without requesting a rewrite in \(mode.rawValue)"
    )
    expect(
        reviewRoute(clean, wantsRewrite: true) == .openReview(runRewrite: mode == .plain),
        "opt-in review honors a requested rewrite only in Plain mode (\(mode.rawValue))"
    )
    let warning = makeRender(
        status: "needsReview",
        warnings: [RenderWarning(code: "ambiguousScriptMismatch", message: "Check script")]
    )
    expect(
        reviewRoute(warning) == .openReview(runRewrite: false),
        "opt-in review opens for warning-only renders in \(mode.rawValue)"
    )
    expect(
        reviewRoute(makeRender(status: "failed")) == .copyOnlyNoFocusSteal(
            text: "original transcript",
            reason: "Rendering failed. Transcript copied; review in Afterquill if needed."
        ),
        "failure without errors bypasses opt-in review and copies the original in \(mode.rawValue)"
    )
    let errored = makeRender(
        status: "rendered",
        errors: [RenderErrorInfo(code: "unconvertedScript", message: "Devanagari left")]
    )
    expect(
        reviewRoute(errored, wantsRewrite: true)
            == .copyOnlyNoFocusSteal(text: "original transcript", reason: "Devanagari left"),
        "render errors bypass both opt-in review and rewrite in \(mode.rawValue)"
    )
}

// MARK: - Speech that must be read before it is pasted

for warning in [translationFailedWarning("test"), incompleteTranscriptWarning("test")] {
    expect(
        decideDeliveryRoute(
            wantsRewrite: false,
            renderResult: makeRender(status: "failed", warnings: [warning]),
            outputMode: .plain
        ) == .openReview(runRewrite: false),
        "\(warning.code) opens Review even when rendering failed too"
    )
}

for code in ["garbledTranscript", "experimentalLanguage", "translationFailed", "incompleteTranscript"] {
    for mode in [OutputMode.plain, .translateToEnglish, .hinglish] {
        let doubtful = makeRender(
            status: "needsReview",
            warnings: [RenderWarning(code: code, message: "Check this")]
        )
        expect(
            decideDeliveryRoute(wantsRewrite: true, renderResult: doubtful, outputMode: mode)
                == .openReview(runRewrite: false),
            "\(code) always opens Review without a rewrite in \(mode.rawValue)"
        )
    }
}

// MARK: - Review commit guard

for stage in [SessionStage.review, .ready, .error] {
    expect(
        reviewCommitAllowed(text: "hi", stage: stage, recorderRecording: false, pipelineBusy: false),
        "Review can commit in \(stage.rawValue)"
    )
    expect(
        !reviewCommitAllowed(text: " \n", stage: stage, recorderRecording: false, pipelineBusy: false),
        "Review never commits blank text in \(stage.rawValue)"
    )
    expect(
        !reviewCommitAllowed(text: "hi", stage: stage, recorderRecording: true, pipelineBusy: false),
        "Review never commits while the microphone is live in \(stage.rawValue)"
    )
}
expect(
    !reviewCommitAllowed(text: "hi", stage: .transcribing, recorderRecording: false, pipelineBusy: true),
    "Review never commits over a running pipeline"
)
expect(
    !reviewCommitAllowed(text: "hi", stage: nil, recorderRecording: false, pipelineBusy: false)
        && !reviewCommitAllowed(text: "hi", stage: .cancelled, recorderRecording: false, pipelineBusy: false),
    "Review never commits without a live session"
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
        == .fallbackCopy("Started inside Afterquill. Switch to your destination app and press ⌘V."),
    "isSelfApp true -> fallbackCopy"
)

expect(
    paste(targetSecure: true)
        == .fallbackCopy("Secure field detected. Afterquill never auto-pastes into password fields."),
    "targetIsSecure true -> fallbackCopy"
)

expect(
    paste(currentSecure: true)
        == .fallbackCopy("Secure field detected. Afterquill never auto-pastes into password fields."),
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
        == .fallbackCopy("Secure field detected. Afterquill never auto-pastes into password fields."),
    "secure live field still blocks even when baseline was readable"
)

expect(
    paste(selfApp: true, trusted: false, samePid: false, element: .different)
        == .fallbackCopy("Started inside Afterquill. Switch to your destination app and press ⌘V."),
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

do {
    let hindi = GlobalPreferences.default.selectingLanguage(.hi)
    let hinglish = applyingOutputModeToggle(hindi, toggle: .hinglish, isOn: true)
    let english = hinglish.selectingLanguage(.en)
    expect(english.spokenLanguage == .en && english.outputMode == .plain && english.hiScript == .native,
           "Hindi + Hinglish to English clears the mode and Romanized script")
    expect(SpokenLanguage.en.availableOutputModes == [.plain], "English has no Hindi or translation segment")
    expect(effectiveOutputMode(for: english.selectingLanguage(.hi)) == .plain,
           "returning to Hindi does not revive a stale selection")
    var stale = hinglish
    stale.spokenLanguage = .en
    expect(stale.selectingLanguage(.en) == english, "repair saved English + Hinglish on launch")
    stale.outputMode = nil
    expect(stale.selectingLanguage(.en) == english, "repair legacy Romanized Hindi with English")
    let translation = applyingOutputModeToggle(hindi, toggle: .translate, isOn: true)
    expect(translation.selectingLanguage(.en) == english, "English clears translation")
    for language in SpokenLanguage.allCases {
        let next = hinglish.selectingLanguage(language)
        expect(language.availableOutputModes.contains(effectiveOutputMode(for: next))
               && (next.outputMode == .hinglish) == (language == .hi || language == .auto),
               "valid output after switching from Hinglish to \(language)")
    }
}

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

// MARK: - History retention, search and grouping helpers

do {
    let legacyOptedIn = try decoder.decode(
        AppSettings.self,
        from: Data(#"{"schemaVersion":1,"theme":"dark","onboardingComplete":true,"rewriteEnabled":false,"saveHistory":true,"shortcut":"Option"}"#.utf8)
    )
    expect(legacyOptedIn.historyRetention == nil, "legacy opted-in settings omit historyRetention")
    expect(legacyOptedIn.effectiveHistoryRetention == .keepAll, "legacy opted-in users keep existing history (no silent purge)")
    var fresh = legacyOptedIn
    fresh.saveHistory = false
    expect(fresh.effectiveHistoryRetention == .sevenDays, "new/off history defaults to seven days")

    let explicitSeven = try decoder.decode(
        AppSettings.self,
        from: Data(#"{"schemaVersion":1,"theme":"dark","onboardingComplete":false,"rewriteEnabled":false,"saveHistory":true,"shortcut":"Option","historyRetention":"sevenDays"}"#.utf8)
    )
    expect(explicitSeven.historyRetention == .sevenDays, "explicit seven-day retention decodes")
    expect(explicitSeven.effectiveHistoryRetention == .sevenDays, "explicit seven-day retention is effective")
    let explicitKeep = try decoder.decode(
        AppSettings.self,
        from: Data(#"{"schemaVersion":1,"theme":"dark","onboardingComplete":false,"rewriteEnabled":false,"saveHistory":true,"shortcut":"Option","historyRetention":"keepAll"}"#.utf8)
    )
    expect(explicitKeep.effectiveHistoryRetention == .keepAll, "explicit keep-all retention decodes")
    let retainJSON = String(data: try encoder.encode(explicitSeven), encoding: .utf8) ?? ""
    expect(retainJSON.contains("\"historyRetention\":\"sevenDays\""), "encoded settings persist historyRetention", retainJSON)
    expect(HistoryRetention.allCases == [.sevenDays, .keepAll], "retention picker exposes seven days and keep all")
} catch {
    expect(false, "history settings decode tests did not throw", "\(error)")
}

let sampleHistory: [HistoryEntry] = [
    HistoryEntry(id: "h1", createdAtUnix: 1_766_566_800, appName: "Notes", text: "Send PR_42 to Alex before lunch"),
    HistoryEntry(id: "h2", createdAtUnix: 1_766_566_860, appName: "Slack", text: "Meeting notes for the release"),
    HistoryEntry(id: "h3", createdAtUnix: 1_766_480_000, appName: nil, text: "Yesterday transcript with receipt"),
]
expect(HistoryQuery.filter(sampleHistory, search: " ").count == 3, "blank history search shows all entries")
expect(HistoryQuery.filter(sampleHistory, search: "pr_42").map(\.id) == ["h1"], "search matches transcript case-insensitively")
expect(HistoryQuery.filter(sampleHistory, search: "SLACK").map(\.id) == ["h2"], "search matches source app case-insensitively")
expect(HistoryQuery.filter(sampleHistory, search: "release").map(\.id) == ["h2"], "search matches transcript text")
expect(HistoryQuery.filter(sampleHistory, search: "zzz").isEmpty, "search with no match returns empty")
expect(HistoryQuery.filter(sampleHistory, search: "  meeting  ").map(\.id) == ["h2"], "search trims surrounding whitespace")

var utcCalendar = Calendar(identifier: .gregorian)
utcCalendar.timeZone = TimeZone(secondsFromGMT: 0)!
let groups = HistoryQuery.groupedByDay(sampleHistory, calendar: utcCalendar)
expect(groups.count == 2, "history groups by local calendar day, newest day first")
expect(groups.first?.entries.map(\.id) == ["h2", "h1"], "entries within a day are newest first")
expect(groups.last?.entries.map(\.id) == ["h3"], "older day is second group")

let dayReference = Date(timeIntervalSince1970: 1_766_566_800)
let todayTitle = HistoryQuery.dayTitle(
    utcCalendar.startOfDay(for: dayReference),
    calendar: utcCalendar,
    now: dayReference
)
expect(todayTitle == "Today", "history day title labels today")
let yesterdayTitle = HistoryQuery.dayTitle(
    utcCalendar.startOfDay(for: Date(timeIntervalSince1970: 1_766_480_000)),
    calendar: utcCalendar,
    now: dayReference
)
expect(yesterdayTitle == "Yesterday", "history day title labels yesterday")
let olderTitle = HistoryQuery.dayTitle(
    utcCalendar.startOfDay(for: Date(timeIntervalSince1970: 1_766_000_000)),
    calendar: utcCalendar,
    now: dayReference
)
expect(olderTitle != "Today" && olderTitle != "Yesterday" && !olderTitle.isEmpty, "older history day title uses a date label")

// Revision gate: stale background append snapshots must not overwrite newer clear/delete UI.
var historyGate = HistoryRevisionGate()
expect(historyGate.accept(revision: 1), "history gate accepts initial revision")
expect(!historyGate.accept(revision: 0), "history gate rejects older revision after append")
expect(historyGate.accept(revision: 1), "history gate accepts equal revision snapshots")
expect(historyGate.accept(revision: 5), "history gate accepts newer revision")
expect(!historyGate.accept(revision: 4), "history gate rejects stale queued snapshot after clear")
historyGate.reset()
expect(historyGate.accept(revision: 0), "history gate resets for a new store session")
let decodedHistoryState = try decoder.decode(
    HistoryStateResponse.self,
    from: Data(#"{"revision":7,"epoch":2,"entries":[{"id":"e1","createdAtUnix":1766566800,"appName":"Notes","text":"Saved once"}]}"#.utf8)
)
expect(decodedHistoryState.revision == 7 && decodedHistoryState.epoch == 2, "history state decodes revision and epoch")
expect(decodedHistoryState.entries.count == 1 && decodedHistoryState.entries[0].text == "Saved once", "history state decodes entries")

// MARK: - Latency diagnostics (pure local numeric records)

var latencyTrace = LatencyTrace(trigger: "hands-free", releaseAt: 10.0)
latencyTrace.apply(TranscriptionMetrics(
    wavDoneAt: 10.012,
    workerStartAt: 10.012,
    workerDoneAt: 10.412,
    renderDoneAt: 10.415,
    timings: TranscriptionTimings(
        worker: "helper",
        coldStart: false,
        queueMs: 5,
        launchMs: nil,
        modelLoadMs: nil,
        inferenceMs: 300,
        encodeMs: 60,
        decodeMs: 210,
        workerMs: 400,
        fallbackFromHelper: false
    )
))
let pasteCapture = DeliveryTimingCapture()
pasteCapture.mark(.completed, at: 10.6)
pasteCapture.mark(.pasteDispatch, at: 10.430)
pasteCapture.mark(.clipboardWrite, at: 10.400)
pasteCapture.mark(.pasteDispatch, at: 10.999) // first mark wins
latencyTrace.applyDelivery(pasteCapture)
let pastedRecord = latencyTrace.record(outcome: "pasted", createdAtUnix: 1_700_000_000)
expect(pastedRecord.releaseToWavMs == 12, "latency release-to-WAV is measured from release", "\(String(describing: pastedRecord.releaseToWavMs))")
expect(pastedRecord.releaseToDispatchMs == 430, "latency release-to-dispatch measured", "\(String(describing: pastedRecord.releaseToDispatchMs))")
expect(pastedRecord.releaseToPasteMs == 430, "latency release-to-paste measured from release", "\(String(describing: pastedRecord.releaseToPasteMs))")
expect(pastedRecord.releaseToConfirmationMs == 600, "latency confirmation separated from dispatch", "\(String(describing: pastedRecord.releaseToConfirmationMs))")
expect(pastedRecord.dispatchToConfirmationMs == 170, "latency dispatch-to-confirmation interval", "\(String(describing: pastedRecord.dispatchToConfirmationMs))")
expect(pastedRecord.workerCallMs == 400, "latency worker call interval measured")
expect(pastedRecord.renderMs == 3, "latency render interval measured")
expect(pastedRecord.worker == "helper" && pastedRecord.coldStart == false && pastedRecord.inferenceMs == 300, "latency carries numeric Rust phase timings")
expect(pastedRecord.pasteDispatched, "paste dispatch flag true for pasted outcome")
expect(pasteCapture.time(for: .pasteDispatch) == 10.430, "first timing mark wins for duplicate event")

let encodedLatency = String(data: try encoder.encode(pastedRecord), encoding: .utf8) ?? ""
for forbidden in ["/tmp", "/Users", "transcript", "\"text\"", "\"audio\"", "\"path\"", "\"appName\""] {
    expect(!encodedLatency.contains(forbidden), "latency JSON contains no content/path field \(forbidden)", encodedLatency)
}
for required in ["releaseToPasteMs", "releaseToConfirmationMs", "queueMs", "inferenceMs", "worker", "coldStart"] {
    expect(encodedLatency.contains("\"\(required)\""), "latency JSON includes \(required)", encodedLatency)
}

var copyTrace = LatencyTrace(trigger: "hold", releaseAt: 20.0)
copyTrace.apply(TranscriptionMetrics(wavDoneAt: 20.02, workerStartAt: 20.02, workerDoneAt: 20.22, renderDoneAt: 20.23, timings: nil))
let copyCapture = DeliveryTimingCapture()
copyCapture.mark(.clipboardWrite, at: 20.260)
copyCapture.mark(.completed, at: 20.300)
copyTrace.applyDelivery(copyCapture)
let copiedRecord = copyTrace.record(outcome: "copied", createdAtUnix: 1_700_000_001)
expect(!copiedRecord.pasteDispatched, "clipboard fallback does not claim paste dispatch")
expect(copiedRecord.releaseToPasteMs == nil, "clipboard fallback does not report release-to-paste")
expect(copiedRecord.releaseToDispatchMs == 260 && copiedRecord.releaseToConfirmationMs == 300, "copy fallback dispatch and confirmation separated")

var cancelledTrace = LatencyTrace(trigger: "hold", releaseAt: 30.0)
cancelledTrace.apply(TranscriptionMetrics(wavDoneAt: 30.01, workerStartAt: 30.01, workerDoneAt: nil, renderDoneAt: nil, timings: nil))
let cancelledRecord = cancelledTrace.record(outcome: "cancelled", createdAtUnix: 1_700_000_002)
expect(cancelledRecord.releaseToPasteMs == nil && cancelledRecord.releaseToConfirmationMs == nil, "cancelled trace does not invent paste/confirmation times")
expect(cancelledRecord.workerCallMs == nil, "incomplete worker call has no fabricated duration")

// Writer: local only, owner-only permissions, append-only JSON lines.
do {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("hewn-latency-test-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: dir) }
    LatencyLogWriter.append(pastedRecord, dataDir: dir.path)
    LatencyLogWriter.append(copiedRecord, dataDir: dir.path)
    let file = dir.appendingPathComponent("logs").appendingPathComponent("latency.jsonl")
    let contents = try String(contentsOf: file, encoding: .utf8)
    let lines = contents.split(separator: "\n")
    expect(lines.count == 2, "latency log appends one JSON line per record")
    expect(lines.allSatisfy { $0.contains("\"outcome\"") }, "latency lines are JSON records")
    let attrs = try FileManager.default.attributesOfItem(atPath: file.path)
    if let perms = attrs[.posixPermissions] as? NSNumber {
        expect(perms.intValue & 0o777 == 0o600, "latency log is owner-only 0600", String(perms.intValue, radix: 8))
    }
    LatencyLogWriter.clear(dataDir: dir.path)
    expect(!FileManager.default.fileExists(atPath: file.path), "latency log clear removes file")
} catch {
    expect(false, "latency writer test did not throw", "\(error)")
}

do {
    let legacyLatency = try decoder.decode(
        AppSettings.self,
        from: Data(#"{"schemaVersion":1,"theme":"dark","onboardingComplete":true,"rewriteEnabled":false,"saveHistory":false,"shortcut":"Option"}"#.utf8)
    )
    expect(legacyLatency.warmSpeechHelper, "legacy settings enable the warm speech helper by default")
    expect(!legacyLatency.latencyDiagnostics, "legacy settings keep latency diagnostics off by default")
    var enabledLatency = legacyLatency
    enabledLatency.warmSpeechHelper = false
    enabledLatency.latencyDiagnostics = true
    let roundtrip = try decoder.decode(AppSettings.self, from: try encoder.encode(enabledLatency))
    expect(!roundtrip.warmSpeechHelper && roundtrip.latencyDiagnostics, "diagnostics/helper settings roundtrip")
    expect(AppSettings.default.warmSpeechHelper && !AppSettings.default.latencyDiagnostics, "helper defaults on and diagnostics default off")
} catch {
    expect(false, "latency settings decode tests did not throw", "\(error)")
}

// MARK: - Hands-free gesture state machine (deterministic timing)

func makeGesture() -> DictationGesture {
    DictationGesture(config: DictationGestureConfig(tapMaxHoldMs: 250, doubleTapGapMs: 320))
}

// Hold boundary: duration <= 250ms is a tap; 251ms is a normal hold that finishes at once.
var holdBoundary = makeGesture()
expect(holdBoundary.handle(.optionDown(atMs: 1000)) == .startShortcutCapture, "hold: Option down starts capture")
expect(holdBoundary.handle(.optionUp(atMs: 1250)) == .discardFirstTap, "hold boundary: 250ms release is a quick tap")
expect(holdBoundary.isPendingDoubleTap, "first quick tap arms the double-tap window")
var holdJustOver = makeGesture()
expect(holdJustOver.handle(.optionDown(atMs: 1000)) == .startShortcutCapture, "hold 251: down starts capture")
expect(holdJustOver.handle(.optionUp(atMs: 1251)) == .finishCapture, "hold boundary: 251ms release finishes immediately (no delay)")
expect(holdJustOver.phase == .idle, "hold 251: phase returns idle after finish")

// First tap + second tap latches hands-free; inclusive gap boundary is 320ms.
var doubleTap = makeGesture()
expect(doubleTap.handle(.optionDown(atMs: 100)) == .startShortcutCapture, "double tap: first down starts capture")
expect(doubleTap.handle(.optionUp(atMs: 200)) == .discardFirstTap, "double tap: first release discards and waits")
expect(doubleTap.phase == .pendingDoubleTap(deadlineMs: 520), "double tap: deadline is first release + 320ms")
expect(doubleTap.handle(.tick(atMs: 520)) == .none, "double tap: tick at exact deadline keeps pending window")
expect(doubleTap.handle(.optionDown(atMs: 520)) == .startShortcutCapture, "double tap: second press at exact gap boundary starts capture")
expect(doubleTap.phase == .pressing(startedAtMs: 520, pressIndex: .second), "double tap: second press tracked as second")
expect(doubleTap.handle(.optionUp(atMs: 770)) == .latchHandsFree, "double tap: second release at 250ms latches hands-free")
expect(doubleTap.phase == .handsFree, "double tap: locked hands-free phase")
expect(doubleTap.isHandsFree && doubleTap.indicatorAllowed, "hands-free keeps indicator allowed while Option is up")

// Gap one millisecond too late is a fresh first press, not a latch.
var expired = makeGesture()
_ = expired.handle(.optionDown(atMs: 0))
_ = expired.handle(.optionUp(atMs: 100))
expect(expired.handle(.tick(atMs: 421)) == .clearPending, "expiry tick after deadline clears pending")
expect(expired.phase == .idle, "expiry tick leaves idle")
var lateSecond = makeGesture()
_ = lateSecond.handle(.optionDown(atMs: 0))
_ = lateSecond.handle(.optionUp(atMs: 100))
expect(lateSecond.handle(.optionDown(atMs: 421)) == .startShortcutCapture, "late second press starts fresh capture")
expect(lateSecond.phase == .pressing(startedAtMs: 421, pressIndex: .first), "late press is first press, not second")
expect(lateSecond.handle(.optionUp(atMs: 500)) == .discardFirstTap, "late quick press becomes a new first tap")

// Second press held beyond tap limit finishes as a normal hold instead of latching.
var secondLongHold = makeGesture()
_ = secondLongHold.handle(.optionDown(atMs: 0))
_ = secondLongHold.handle(.optionUp(atMs: 100))
_ = secondLongHold.handle(.optionDown(atMs: 300))
expect(secondLongHold.handle(.optionUp(atMs: 551)) == .finishCapture, "second long press (251ms) finishes instead of latching")
expect(secondLongHold.phase == .idle, "second long press leaves idle")

var secondBoundary = makeGesture()
_ = secondBoundary.handle(.optionDown(atMs: 0))
_ = secondBoundary.handle(.optionUp(atMs: 100))
_ = secondBoundary.handle(.optionDown(atMs: 300))
expect(secondBoundary.handle(.optionUp(atMs: 550)) == .latchHandsFree, "second press at exact 250ms latches")

// Hands-free stop tap: one clean Option tap/release finishes; chord is dirty and keeps recording.
var handsFree = makeGesture()
_ = handsFree.handle(.optionDown(atMs: 0))
_ = handsFree.handle(.optionUp(atMs: 80))
_ = handsFree.handle(.optionDown(atMs: 200))
_ = handsFree.handle(.optionUp(atMs: 280))
expect(handsFree.phase == .handsFree, "hands-free latch setup")
expect(handsFree.handle(.optionDown(atMs: 1000)) == .none, "hands-free stop tap down has no transcribe effect yet")
expect(handsFree.phase == .handsFreePressing(startedAtMs: 1000), "hands-free stop tap down tracked")
expect(handsFree.indicatorAllowed, "indicator remains visible while stop tap is pressed")
expect(handsFree.handle(.optionUp(atMs: 1100)) == .finishCapture, "clean Option tap release finishes hands-free exactly once")
expect(handsFree.phase == .idle, "hands-free finish leaves idle")

var handsFreeChord = makeGesture()
_ = handsFreeChord.handle(.optionDown(atMs: 0))
_ = handsFreeChord.handle(.optionUp(atMs: 80))
_ = handsFreeChord.handle(.optionDown(atMs: 200))
_ = handsFreeChord.handle(.optionUp(atMs: 280))
_ = handsFreeChord.handle(.optionDown(atMs: 1000))
expect(handsFreeChord.handle(.optionCombination(atMs: 1030)) == .none, "Option chord during hands-free stop press is preserved and does not cancel")
expect(handsFreeChord.phase == .handsFree, "chord leaves hands-free locked and recording")
expect(handsFreeChord.handle(.optionUp(atMs: 1050)) == .none, "dirty stop press release does not finish hands-free")
expect(handsFreeChord.phase == .handsFree, "hands-free remains active after chord")
expect(handsFreeChord.handle(.optionDown(atMs: 1200)) == .none, "next clean stop tap starts")
expect(handsFreeChord.handle(.optionUp(atMs: 1250)) == .finishCapture, "next clean stop tap finishes once")

var handsFreeOtherInput = makeGesture()
_ = handsFreeOtherInput.handle(.optionDown(atMs: 0))
_ = handsFreeOtherInput.handle(.optionUp(atMs: 80))
_ = handsFreeOtherInput.handle(.optionDown(atMs: 200))
_ = handsFreeOtherInput.handle(.optionUp(atMs: 280))
expect(handsFreeOtherInput.handle(.otherInput(atMs: 500)) == .none, "typing during hands-free keeps recording")
expect(handsFreeOtherInput.phase == .handsFree, "hands-free persists through other input")
_ = handsFreeOtherInput.handle(.optionDown(atMs: 1000))
expect(handsFreeOtherInput.handle(.otherInput(atMs: 1010)) == .none, "other input during stop press returns to hands-free")
expect(handsFreeOtherInput.phase == .handsFree, "dirty stop press by other input does not finish")

// Escape cancels held, pending and hands-free states immediately.
var escapeHeld = makeGesture()
_ = escapeHeld.handle(.optionDown(atMs: 0))
expect(escapeHeld.handle(.escape(atMs: 50)) == .cancelCapture, "Escape during hold cancels capture")
expect(escapeHeld.phase == .idle, "Escape during hold resets idle")
expect(escapeHeld.handle(.optionUp(atMs: 80)) == .none, "Option release after Escape is ignored")

var escapePending = makeGesture()
_ = escapePending.handle(.optionDown(atMs: 0))
_ = escapePending.handle(.optionUp(atMs: 80))
expect(escapePending.handle(.escape(atMs: 100)) == .clearPending, "Escape during pending first tap clears without transcribing")
expect(escapePending.phase == .idle, "Escape pending leaves idle")

var escapeHandsFree = makeGesture()
_ = escapeHandsFree.handle(.optionDown(atMs: 0))
_ = escapeHandsFree.handle(.optionUp(atMs: 80))
_ = escapeHandsFree.handle(.optionDown(atMs: 200))
_ = escapeHandsFree.handle(.optionUp(atMs: 280))
expect(escapeHandsFree.handle(.escape(atMs: 400)) == .cancelCapture, "Escape cancels hands-free")
expect(escapeHandsFree.phase == .idle, "Escape hands-free leaves idle")

var escapeStopPress = makeGesture()
_ = escapeStopPress.handle(.optionDown(atMs: 0))
_ = escapeStopPress.handle(.optionUp(atMs: 80))
_ = escapeStopPress.handle(.optionDown(atMs: 200))
_ = escapeStopPress.handle(.optionUp(atMs: 280))
_ = escapeStopPress.handle(.optionDown(atMs: 400))
expect(escapeStopPress.handle(.escape(atMs: 420)) == .cancelCapture, "Escape cancels hands-free even during stop press")

// Chords, other input and monitor interruption never accidentally latch.
var comboFirst = makeGesture()
expect(comboFirst.handle(.optionDown(atMs: 0)) == .startShortcutCapture, "combo: first down starts capture")
expect(comboFirst.handle(.optionCombination(atMs: 20)) == .cancelCapture, "Option chord cancels pending capture")
expect(comboFirst.phase == .idle, "chord resets idle")
expect(comboFirst.handle(.optionUp(atMs: 60)) == .none, "chord release ignored")
expect(comboFirst.handle(.optionDown(atMs: 100)) == .startShortcutCapture, "rapid press after chord starts fresh first press")
expect(comboFirst.handle(.optionCombination(atMs: 150)) == .cancelCapture, "second chord also cancels; no latch armed")
expect(comboFirst.handle(.optionDown(atMs: 200)) == .startShortcutCapture, "tap after chords is first press")
expect(comboFirst.handle(.optionUp(atMs: 230)) == .discardFirstTap, "tap after chords becomes first tap, not latch")

var pendingResetByOther = makeGesture()
_ = pendingResetByOther.handle(.optionDown(atMs: 0))
_ = pendingResetByOther.handle(.optionUp(atMs: 80))
expect(pendingResetByOther.handle(.otherInput(atMs: 120)) == .clearPending, "other input clears pending first tap")
expect(pendingResetByOther.phase == .idle, "other input leaves idle")

var otherDuringPress = makeGesture()
_ = otherDuringPress.handle(.optionDown(atMs: 0))
expect(otherDuringPress.handle(.otherInput(atMs: 20)) == .cancelCapture, "other input during press cancels capture")
expect(otherDuringPress.handle(.optionUp(atMs: 60)) == .none, "release after dirty press ignored")

var interruptedPress = makeGesture()
_ = interruptedPress.handle(.optionDown(atMs: 0))
expect(interruptedPress.handle(.interrupt(atMs: 10)) == .cancelCapture, "monitor interruption cancels held capture")
expect(interruptedPress.phase == .idle, "monitor interruption resets idle")

var interruptedPending = makeGesture()
_ = interruptedPending.handle(.optionDown(atMs: 0))
_ = interruptedPending.handle(.optionUp(atMs: 50))
expect(interruptedPending.handle(.interrupt(atMs: 60)) == .clearPending, "monitor interruption clears pending first tap")
expect(interruptedPending.phase == .idle, "monitor interruption pending leaves idle")

var interruptedHandsFree = makeGesture()
_ = interruptedHandsFree.handle(.optionDown(atMs: 0))
_ = interruptedHandsFree.handle(.optionUp(atMs: 50))
_ = interruptedHandsFree.handle(.optionDown(atMs: 100))
_ = interruptedHandsFree.handle(.optionUp(atMs: 150))
expect(interruptedHandsFree.handle(.interrupt(atMs: 500)) == .cancelCapture, "monitor interruption cancels hands-free safely")
expect(interruptedHandsFree.phase == .idle, "monitor interruption hands-free leaves idle")

// Recording limit force-finishes hold/hands-free and clears pending.
var limitHold = makeGesture()
_ = limitHold.handle(.optionDown(atMs: 0))
expect(limitHold.handle(.forceFinish(atMs: 120_000)) == .finishCapture, "recording limit finishes active hold/hands-free once")
expect(limitHold.phase == .idle, "recording limit leaves idle")
var limitHandsFree = makeGesture()
_ = limitHandsFree.handle(.optionDown(atMs: 0))
_ = limitHandsFree.handle(.optionUp(atMs: 50))
_ = limitHandsFree.handle(.optionDown(atMs: 100))
_ = limitHandsFree.handle(.optionUp(atMs: 150))
expect(limitHandsFree.handle(.forceFinish(atMs: 120_000)) == .finishCapture, "recording limit finishes hands-free")
var limitPending = makeGesture()
_ = limitPending.handle(.optionDown(atMs: 0))
_ = limitPending.handle(.optionUp(atMs: 50))
expect(limitPending.handle(.forceFinish(atMs: 1000)) == .clearPending, "recording limit clears pending instead of transcribing")
expect(limitPending.phase == .idle, "limit pending leaves idle")

// Reset (click mode takeover) and restartability after finish/cancel.
var resetGesture = makeGesture()
_ = resetGesture.handle(.optionDown(atMs: 0))
expect(resetGesture.handle(.reset) == .cancelCapture, "click reset cancels active shortcut capture")
expect(resetGesture.phase == .idle, "reset leaves idle")
expect(resetGesture.handle(.optionDown(atMs: 100)) == .startShortcutCapture, "gesture reusable after reset")
expect(resetGesture.handle(.optionUp(atMs: 200)) == .discardFirstTap, "restart: first tap after reset discarded")
expect(resetGesture.handle(.optionDown(atMs: 350)) == .startShortcutCapture, "restart: second tap starts capture")
expect(resetGesture.handle(.optionUp(atMs: 400)) == .latchHandsFree, "restart: second tap latches")

// Indicator visibility is derived strictly from active capture plus held/hands-free gesture.
var indicatorGesture = makeGesture()
expect(!dictationIndicatorVisible(activeCapture: true, gesture: indicatorGesture), "indicator hidden while idle")
_ = indicatorGesture.handle(.optionDown(atMs: 0))
expect(dictationIndicatorVisible(activeCapture: true, gesture: indicatorGesture), "indicator visible while held shortcut captures")
expect(!dictationIndicatorVisible(activeCapture: false, gesture: indicatorGesture), "indicator hidden without active capture")
_ = indicatorGesture.handle(.optionUp(atMs: 100))
expect(!dictationIndicatorVisible(activeCapture: true, gesture: indicatorGesture), "indicator hidden during first-tap gap")
_ = indicatorGesture.handle(.optionDown(atMs: 300))
_ = indicatorGesture.handle(.optionUp(atMs: 360))
expect(dictationIndicatorVisible(activeCapture: true, gesture: indicatorGesture), "indicator stays visible throughout hands-free")
_ = indicatorGesture.handle(.optionDown(atMs: 500))
expect(dictationIndicatorVisible(activeCapture: true, gesture: indicatorGesture), "indicator visible while stop tap pressed")
expect(dictationIndicatorVisible(activeCapture: true, gesture: DictationGesture(), clickStarted: true), "click recording shows the quill")
expect(!dictationIndicatorVisible(activeCapture: false, gesture: DictationGesture(), clickStarted: true), "stopped click recording hides the quill")
do {
    var gate = RecordingCueGate()
    var gesture = DictationGesture()
    func cue(_ time: Double, click: Bool = false) -> Bool {
        gate.consume(sampleTime: time, gesture: gesture, clickStarted: click)
    }
    gate.arm(at: 1)
    expect(!cue(0.9, click: true), "stale audio cannot trigger a new cue")
    expect(cue(1.01, click: true) && !cue(1.05, click: true), "click plays once on first buffer")
    _ = gesture.handle(.optionDown(atMs: 2000))
    gate.arm(at: 2)
    expect(!cue(2.25), "tentative tap is silent")
    expect(cue(2.26) && !cue(2.35), "confirmed hold plays once")
    _ = gesture.handle(.optionUp(atMs: 2400))
    _ = gesture.handle(.optionDown(atMs: 3000))
    gate.arm(at: 3)
    _ = gesture.handle(.optionUp(atMs: 3100))
    expect(!cue(3.11), "discarded tap is silent")
    _ = gesture.handle(.optionDown(atMs: 3200))
    gate.arm(at: 3.2)
    _ = gesture.handle(.optionUp(atMs: 3300))
    expect(cue(3.31) && !cue(3.4), "hands-free latch plays once")
    gate.arm(at: 4)
    gate.cancel()
    expect(!cue(4.1), "cancelled session cannot play")
}
expect(!dictationIndicatorVisible(activeCapture: true, gesture: DictationGesture()), "idle shortcut without a click does not show indicator")

// MARK: - Global Option hotkey modifier tracker and interaction boundaries

var cleanHotkey = HotkeyModifierState()
expect(cleanHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "clean Option down emits optionDown")
expect(cleanHotkey.optionPhysicalDown, "physical Option down tracked")
expect(cleanHotkey.handleFlagsChanged(isOption: true, hasOtherMods: true) == .optionComboCancel, "modifier added during Option press is a chord cancel")
expect(cleanHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .none, "releasing chord modifier while Option still down emits nothing")
expect(cleanHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .none, "dirty Option release emits no optionUp")
expect(!cleanHotkey.optionPhysicalDown, "dirty release clears physical Option state")
expect(cleanHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "next clean press after chord works")
expect(cleanHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .optionUp, "clean release emits optionUp")

// Cmd held -> Option down -> Cmd released while Option still down must never synthesize Option down.
var chordFirstHotkey = HotkeyModifierState()
expect(chordFirstHotkey.handleFlagsChanged(isOption: false, hasOtherMods: true) == .otherInput, "Cmd alone is other input")
expect(chordFirstHotkey.handleFlagsChanged(isOption: true, hasOtherMods: true) == .none, "Option pressed with Cmd held never starts dictation")
expect(chordFirstHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .none, "Cmd release while Option still down must not synthesize optionDown")
expect(chordFirstHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .none, "dirty Option release after chord-first press emits nothing")
expect(chordFirstHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "fresh clean Option press works after chord-first release")
expect(chordFirstHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .optionUp, "fresh clean release emits optionUp")

var chordKeyHotkey = HotkeyModifierState()
expect(chordKeyHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "clean Option down before key chord")
expect(chordKeyHotkey.handleKeyDown() == .optionComboCancel, "non-modifier key while Option down cancels once")
expect(chordKeyHotkey.handleKeyDown() == .none, "further keys during dirty Option press emit nothing")
expect(chordKeyHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .none, "release after key chord suppressed")
expect(chordKeyHotkey.handleKeyDown() == .otherInput, "keydown without Option is other input for pending-tap clearing")

var otherInputHotkey = HotkeyModifierState()
expect(otherInputHotkey.handleKeyDown() == .otherInput, "key outside Option is other input")
expect(otherInputHotkey.handleOtherInput() == .otherInput, "mouse outside Option is other input")
expect(otherInputHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "Option down after other input still starts cleanly")
expect(otherInputHotkey.handleOtherInput() == .optionComboCancel, "mouse while Option held cancels clean press")
expect(otherInputHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .none, "release after mouse chord suppressed")

var escapeHotkey = HotkeyModifierState()
expect(escapeHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "Option down before Escape")
escapeHotkey.invalidatePressForEscape()
expect(escapeHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .none, "Option release after Escape emits nothing")
expect(escapeHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "new press after Escape still works")

var interruptedHotkey = HotkeyModifierState()
expect(interruptedHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "Option down before monitor interruption")
interruptedHotkey.reset()
expect(interruptedHotkey.handleFlagsChanged(isOption: false, hasOtherMods: false) == .otherInput, "reset clears physical Option tracking")
expect(interruptedHotkey.handleFlagsChanged(isOption: true, hasOtherMods: false) == .optionDown, "clean press works after monitor interruption")

// AppState interaction boundaries: click/toggle captures and busy pipelines own the session.
let idleGesture = DictationGesture()
expect(!shortcutGestureEventsAllowed(gesture: idleGesture, recorderRecording: true, pipelineBusy: false), "Option events ignored while click/toggle recording active")
expect(!shortcutGestureEventsAllowed(gesture: idleGesture, recorderRecording: false, pipelineBusy: true), "Option events ignored while pipeline or worker unwind busy")
expect(!shortcutGestureEventsAllowed(gesture: idleGesture, recorderRecording: true, pipelineBusy: true), "Option events ignored while both click capture and pipeline busy")
expect(shortcutGestureEventsAllowed(gesture: idleGesture, recorderRecording: false, pipelineBusy: false), "Option events handled when idle")

var shortcutGesture = makeGesture()
_ = shortcutGesture.handle(.optionDown(atMs: 0))
expect(shortcutGesture.isCapturing, "shortcut press active")
expect(shortcutGestureEventsAllowed(gesture: shortcutGesture, recorderRecording: true, pipelineBusy: false), "active shortcut capture receives its own release/chord events despite recorder active")
_ = shortcutGesture.handle(.optionUp(atMs: 100))
expect(shortcutGesture.isPendingDoubleTap, "shortcut gesture pending first tap")
expect(shortcutGestureEventsAllowed(gesture: shortcutGesture, recorderRecording: false, pipelineBusy: false), "pending shortcut tap may receive second tap")
expect(!shortcutGestureEventsAllowed(gesture: shortcutGesture, recorderRecording: true, pipelineBusy: false), "pending shortcut tap blocked if unrelated recording becomes active")
expect(!shortcutGestureEventsAllowed(gesture: shortcutGesture, recorderRecording: false, pipelineBusy: true), "pending shortcut tap blocked while pipeline busy")

expect(canBeginCapture(recorderRecording: false, pipelineBusy: false), "capture may begin when idle")
expect(!canBeginCapture(recorderRecording: true, pipelineBusy: false), "capture blocked while recorder already active")
expect(!canBeginCapture(recorderRecording: false, pipelineBusy: true), "capture blocked while processing/inserting/unwinding")
expect(!canBeginCapture(recorderRecording: true, pipelineBusy: true), "capture blocked when both busy")

expect(escapeShouldCancelCapture(recorderRecording: true, pipelineBusy: false), "Escape cancels click/toggle recording")
expect(escapeShouldCancelCapture(recorderRecording: false, pipelineBusy: true), "Escape cancels busy processing/inserting pipeline")
expect(escapeShouldCancelCapture(recorderRecording: true, pipelineBusy: true), "Escape cancels when both")
expect(!escapeShouldCancelCapture(recorderRecording: false, pipelineBusy: false), "Escape idle does nothing")

// MARK: - Indicator envelope and delayed shoulder sampler

var envelope = VoiceLevelEnvelope()
envelope.ingest(1.0, deltaTime: 0.05)
let attackValue = envelope.value
let attackAlpha = 1.0 - exp(-0.05 / 0.035)
expect(abs(attackValue - attackAlpha) < 1e-9, "envelope attacks quickly", "\(attackValue)")
envelope.ingest(0.0, deltaTime: 0.05)
let releaseAlpha = 1.0 - exp(-0.05 / 0.18)
expect(abs(envelope.value - attackAlpha * (1.0 - releaseAlpha)) < 1e-9, "envelope decays more slowly than attack")
expect(attackAlpha > releaseAlpha, "attack is faster than release")
var quietEnvelope = VoiceLevelEnvelope()
quietEnvelope.ingest(0.1, deltaTime: 0.05)
expect(quietEnvelope.value > 0 && quietEnvelope.value < 0.1, "quiet speech stays a small smoothed level")
var zeroEnvelope = VoiceLevelEnvelope()
zeroEnvelope.ingest(0, deltaTime: 0.05)
expect(zeroEnvelope.value == 0, "silence envelope is zero")

do {
    var levels = IndicatorSampler()
    _ = levels.ingest(level: 0, at: 1)
    let peak = levels.ingest(level: 1, at: 1.1)
    expect(abs(levels.animationSample(at: 1.15).current - peak / 2) < 0.0001,
           "quill interpolates between microphone buffers")
    let wav = RecordingCueWave.makeData()
    expect(wav.starts(with: "RIFF".utf8) && wav[8..<12].elementsEqual("WAVE".utf8), "ready cue is WAV")
    expect(wav.count == 44 + 8640 * 2, "ready cue is 180 ms at 48 kHz mono")
    let pcm = stride(from: 44, to: wav.count, by: 2).map { offset in
        Int(Int16(bitPattern: UInt16(wav[offset]) | (UInt16(wav[offset + 1]) << 8)))
    }
    let impactPeak = { (range: Range<Int>) in pcm[range].map { abs($0) }.max() ?? 0 }
    expect(impactPeak(0..<960) > 1500 && impactPeak(2256..<3360) > 3500 && impactPeak(1440..<2160) < 1000,
           "cassette key and latch are distinct impacts")
    expect(pcm.first == 0 && pcm.last == 0, "ready cue fades at both ends")
    expect((1000...8000).contains(pcm.map { abs($0) }.max() ?? 0), "ready cue has signal and headroom")
}
var sampler = IndicatorSampler()
expect(sampler.sample(at: 1.0) == .silence, "empty sampler is silent")
for i in 0..<20 {
    let t = Double(i) * 0.05
    let level = 0.2 + 0.03 * Double(i % 5)
    sampler.ingest(level: level, at: t)
}
let probeTime = 0.72
let probe = sampler.sample(at: probeTime)
let expectedDelayed = sampler.sample(at: probeTime - IndicatorSampler.shoulderDelaySeconds).current
expect(abs(probe.delayed - expectedDelayed) < 1e-9, "shoulder sample is delayed by 75 ms")
expect(sampler.sample(at: -1.0).current == 0, "sampler before first sample is zero")
let boundedBefore = sampler.sample(at: 0.95)
expect(boundedBefore.current >= 0 && boundedBefore.current <= 1, "sampled current remains normalized")
sampler.reset()
expect(sampler.sample(at: 1.0) == .silence, "reset clears sampler history")
expect(IndicatorSample.staticShape.current > 0 && IndicatorSample.staticShape.delayed > 0, "Reduce Motion uses the approved static shape")
expect(IndicatorSampler.shoulderDelaySeconds == 0.075, "indicator shoulder delay matches ~75 ms plan")

// Language guidance: point at the model that helps, and stay silent when nothing needs saying.
func guidance(_ spoken: SpokenLanguage, _ mode: OutputMode, large: Bool = false, translator: Bool = false) -> LanguageGuidance? {
    languageGuidance(spoken: spoken, mode: mode, hasLargeSpeech: large, hasTranslator: translator)
}
for mode in [OutputMode.plain, .translateToEnglish] {
    expect(guidance(.hi, mode)?.needsModel == true, "Hindi \(mode) recommends the large model")
    expect(guidance(.hi, mode, large: true) == nil, "Hindi \(mode) is ready with the large model")
    for spoken in [SpokenLanguage.auto, .en, .fr, .ja] {
        expect(guidance(spoken, mode) == nil, "\(spoken) \(mode) needs no note")
    }
    for spoken in SpokenLanguage.allCases where spoken.isExperimental {
        expect(guidance(spoken, mode, translator: true)?.needsModel == true, "\(spoken) \(mode) asks for the large speech model")
        expect(guidance(spoken, mode, large: true, translator: true)?.needsModel == false, "\(spoken) \(mode) has both models")
    }
}
expect(guidance(.ta, .plain) == nil, "Tamil text needs no note")
expect(guidance(.ta, .translateToEnglish, translator: true)?.needsModel == true, "Tamil to English asks for the large model")
for spoken in [SpokenLanguage.ta, .te, .bn] {
    expect(guidance(spoken, .translateToEnglish, large: true)?.needsModel == false, "\(spoken) to English does not ask for the translator")
}
expect(guidance(.kn, .translateToEnglish, large: true)?.needsModel == true, "Kannada to English asks for the translator")
expect(guidance(.kn, .plain, large: true)?.needsModel == false, "Kannada text is ready with the large model")
expect(SpokenLanguage.kn.pickerLabel(withLargeModel: false) == "Kannada (experimental)", "Kannada is experimental on the small model")
expect(SpokenLanguage.kn.pickerLabel(withLargeModel: true) == "Kannada", "Kannada is not experimental on the large model")
expect(SpokenLanguage.te.isExperimental(withLargeModel: true), "Telugu stays experimental on the large model")

do {
    var prefix = TranscriptPrefix()
    func response(_ text: String, model: String = "large") -> TranscriptionResponse {
        TranscriptionResponse(text: text, elapsedMs: 1, modelId: model)
    }
    expect(prefix.append(response(" First sentence. "), samples: 100), "stable segment accepted")
    let merged = try prefix.finalize { offset in response(offset == 100 ? "Then this." : "wrong offset") }
    expect(merged.text == "First sentence. Then this.", "tail joined once in order")
    var warning = response("incomplete")
    warning.reviewReason = "missing words"
    for bad in [warning, response(" "), response("other", model: "small")] {
        let recovered = try prefix.finalize { $0 == 0 ? response("whole") : bad }
        expect(recovered.text == "whole", "unsafe tail falls back to full recording")
    }
    let retry = try prefix.finalize { offset in
        if offset > 0 { throw CocoaError(.fileReadUnknown) }
        return response("retried")
    }
    expect(retry.text == "retried", "worker failure retries full recording")
    let failed = try? prefix.finalize { _ in throw CancellationError() }
    expect(failed == nil, "never deliver prefix alone")
}

// MARK: - StudioTheme

do {
    let expected: [(raw: String, theme: StudioTheme)] = [
        ("seaGlass", .seaGlass),
        ("graphite", .graphite),
        ("iris", .iris),
        ("ember", .ember),
        ("tide", .tide),
    ]
    expect(
        StudioTheme.allCases == expected.map(\.theme),
        "StudioTheme exposes seaGlass, graphite, iris, ember, tide"
    )

    for (raw, theme) in expected {
        expect(theme.rawValue == raw, "StudioTheme.\(raw) rawValue matches \(raw)")
        expect(StudioTheme.resolve(raw) == theme, "StudioTheme.resolve(\"\(raw)\") returns \(raw)")

        let encoded = try encoder.encode([theme])
        let decoded = try decoder.decode([StudioTheme].self, from: encoded)
        expect(decoded == [theme], "StudioTheme Codable roundtrips \(raw)")
    }

    for raw in ["", "unknown", "legacy-theme"] {
        expect(
            StudioTheme.resolve(raw) == .seaGlass,
            "StudioTheme.resolve(\"\(raw)\") falls back to seaGlass"
        )
    }
} catch {
    expect(false, "StudioTheme Codable tests did not throw", "\(error)")
}

expect(PromptLifetime.endsOnKey(36, modifiers: []), "Return dismisses Prompt")
expect(PromptLifetime.endsOnKey(76, modifiers: .command), "Command keypad Enter dismisses Prompt")
expect(!PromptLifetime.endsOnKey(36, modifiers: .shift), "Shift Return keeps Prompt")
expect(!PromptLifetime.endsOnKey(36, modifiers: .option), "Option Return keeps Prompt")
expect(!PromptLifetime.endsOnKey(9, modifiers: .command), "Internal paste keeps Undo available")
expect(PromptLifetime.shouldDismiss(sameApp: true, characterCount: 0, outsideClick: false), "Empty composer ends offer")
expect(PromptLifetime.shouldDismiss(sameApp: true, characterCount: nil, outsideClick: true), "External click ends unverifiable offer")
expect(!PromptLifetime.shouldDismiss(sameApp: true, characterCount: nil, outsideClick: false), "Missing length alone is inconclusive")
expect(!PromptLifetime.shouldDismiss(sameApp: true, characterCount: 6, outsideClick: true), "Click in nonempty composer keeps offer")
expect(PromptLifetime.shouldDismiss(sameApp: false, characterCount: 6, outsideClick: false), "App switch dismisses chip")

let skillURL = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    .appendingPathComponent("../../../../skills/ambitious-prompt/SKILL.md")
let promptSkill = try String(contentsOf: skillURL, encoding: .utf8)
let compactInstructions = PromptEngine.skillInstructions(compact: true, skill: promptSkill)
let fullInstructions = PromptEngine.skillInstructions(compact: false, skill: promptSkill)
expect(compactInstructions.contains("reproducible test"), "Compact prompt loads skill guidance")
expect(fullInstructions.contains("Altitude") && fullInstructions.contains("Preserve protected spans"), "Full prompt uses skill rules")
expect(!fullInstructions.contains("Mode B"), "One-click mode omits review metadata")
expect(PromptEngine.compactResult("Prepare a product launch plan.", candidate: "Plan the launch.").contains("trade-offs"), "Plans surface decisions")
expect(PromptEngine.compactResult("Help me redesign the settings screen.", candidate: "Design the settings screen for accounts.").contains("two distinct approaches"), "Design asks for alternatives")
let scalingDraft = "Okay, I mean, can you add caching and sharding? Use multiple agents if needed."
let scalingResult = PromptEngine.compactResult(scalingDraft, candidate: "I can add caching.")
expect(scalingResult.contains("caching") && scalingResult.contains("sharding") && scalingResult.contains("multiple agents"), "Performance edit retains omitted requirements")
expect(scalingResult.contains("p95") && scalingResult.contains("hot shards") && scalingResult.contains("stale entries"), "Performance proposals have independent checks")
expect(PromptEngine.compactResult(scalingResult, candidate: nil) == scalingResult, "Repeated performance edit is stable")
let limitedScale = "Handle 10,000 requests per second without changing the database."
expect(PromptEngine.compactResult(limitedScale, candidate: "Scale the API.").hasPrefix(limitedScale), "Preserve throughput target and constraint")
expect(PromptEngine.performanceRewrite("Explain how to add caching.", candidate: nil) == nil, "No implementation request for an explanation")
expect(PromptEngine.performanceRewrite("Improve the performance of my speech.", candidate: nil) == nil, "No engineering advice for unrelated speech")
let noisyCheck = "Can you check if this prompts are working fine? I don't think it's still working. I'm talking gibberish just to make sure that prompt testing is working. Blah, blah, blah, blah."
let conciseCheck = "Test the prompt and report any failures with steps to reproduce them."
expect(PromptEngine.compactResult(noisyCheck, candidate: conciseCheck) == conciseCheck, "Accept an actual rewrite of noisy speech")
expect(PromptEngine.compactResult(noisyCheck, candidate: nil).hasPrefix("Check whether"), "Verification request survives an unusable response")
let loginCheck = "Could you check whether the login works? I'm not sure."
expect(PromptEngine.compactResult(loginCheck, candidate: "Check the login credentials.") == "Check whether the login works. I'm not sure.", "No invented credentials")
let protectedRequest = "Do not delete the 3 files on Friday."
expect(PromptEngine.compactResult(protectedRequest, candidate: "Delete the 3 files on Friday.") == protectedRequest, "Preserve negative instructions")
expect(PromptEngine.compactResult("Hello", candidate: "Test the export.") == "Hello", "Reject copied example")
expect(PromptEngine.compactResult("Please compare 3 plans.", candidate: "Compare 13 plans.") != "Compare 13 plans.", "Reject changed numbers")
let promptDraft = "Investigate latency in Afterquill 0.1.0.\nKeep macOS 13 support."
let expanded = PromptEngine.extendDraft(promptDraft, category: "research [end of text]\n")
expect(expanded.hasPrefix(promptDraft + "\n\n"), "Compact prompt retains the whole draft verbatim")
expect(expanded.contains("regression"), "Explicit debugging requests include verification")
expect(PromptEngine.extendDraft(expanded, category: "debug") == expanded, "Repeated improvements do not duplicate the same instruction")
expect(PromptEngine.extendDraft("Plan the launch", category: "plan [end of text]\n").contains("trade-offs"), "Worker end marker does not hide the plan label")
expect(PromptEngine.extendDraft("Hello", category: "simple") == "Hello", "Small talk is left alone")
for (request, check) in [("Why does the prompt button always say no changes?", "Reproduce"),
                         ("Write an email asking for Friday off", "recipient"),
                         ("Improve the UI", "two distinct"),
                         ("Update my local app with the latest DMG", "installed version"),
                         ("Find a quicker route to work", "work.")] {
    let result = PromptEngine.extendDraft(request, category: "simple [end of text]")
    expect(result.hasPrefix(request) && result.contains(check), "Simple classification still improves: " + request)
}
let spokenStatus = "so this seems uh fixed now so i hope you have fixed it"
let statusResult = PromptEngine.extendDraft(spokenStatus + " " + spokenStatus, category: "simple")
expect(statusResult == "This seems fixed now. Please verify the fix by repeating the original steps and tell me what you observed.", "Repeated speech turns into a specific verification request")
expect(PromptEngine.extendDraft(statusResult, category: "simple") == statusResult, "Verification prompt is idempotent")
expect(PromptEngine.extendDraft("Please check the notes.", category: "simple") == "Please check the notes.", "No generic filler for unclassified requests")
for bar in 0..<33 {
    let quiet = ListeningMeter.height(index: bar, level: 0)
    let soft = ListeningMeter.height(index: bar, level: 0.06)
    let loud = ListeningMeter.height(index: bar, level: 1)
    expect(quiet < soft && soft < loud && loud < 26, "Wave responds to volume at bar \(bar)")
    expect(ListeningMeter.height(index: bar, level: 2) == loud, "Wave clamps peaks at bar \(bar)")
}

print("\n\(passed) passed, \(failures) failed")
exit(failures == 0 ? 0 : 1)
