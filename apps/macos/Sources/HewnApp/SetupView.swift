import SwiftUI

struct SetupView: View {
    @ObservedObject var state: AppState
    @State private var step: Int = 0

    private let steps = ["Welcome", "Permissions", "Local models", "Try it"]

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 16) {
                HStack(spacing: 9) {
                    BrandMark(size: 20, showTile: false)
                    Text("Afterquill")
                        .font(.system(size: 16, weight: .medium, design: .serif))
                }

                Spacer()

                HStack(spacing: 22) {
                    ForEach(0..<steps.count, id: \.self) { i in
                        stepButton(i)
                    }
                }

                Spacer()

                quietLink("Skip setup") { state.completeOnboarding() }
            }
            .padding(.leading, 84) // Clears native macOS traffic lights
            .padding(.trailing, 24)
            .padding(.vertical, 14)

            rule

            ScrollView {
                Group {
                    switch step {
                    case 0: welcomeStep
                    case 1: permissionsStep
                    case 2: modelsStep
                    default: tryItStep
                    }
                }
                .frame(maxWidth: 640, alignment: .leading)
                .padding(.horizontal, 36)
                .padding(.vertical, 40)
                .frame(maxWidth: .infinity)
            }

            rule

            HStack {
                if step > 0 {
                    Button("Back") { step -= 1 }
                        .controlSize(.large)
                }
                Spacer()
                if step < steps.count - 1 {
                    HewnPrimaryButton(step == 0 ? "Set up Afterquill" : "Continue") {
                        step += 1
                    }
                    .controlSize(.large)
                } else {
                    HewnPrimaryButton("Open Afterquill") {
                        state.completeOnboarding()
                    }
                    .controlSize(.large)
                }
            }
            .padding(.horizontal, 28)
            .padding(.vertical, 14)
        }
    }

    // MARK: - Shared pieces

    private var rule: some View {
        Rectangle()
            .fill(Color.primary.opacity(0.14))
            .frame(height: 1)
            .accessibilityHidden(true)
    }

    private func stepButton(_ i: Int) -> some View {
        let isCurrent = i == step
        return Button {
            step = i
        } label: {
            Text(steps[i])
                .font(.system(size: 12.5, weight: isCurrent ? .semibold : .regular))
                .quietInk(!isCurrent)
                .padding(.vertical, 5)
                .overlay(alignment: .bottom) {
                    Rectangle()
                        .fill(Color.primary)
                        .frame(height: 1)
                        .opacity(isCurrent ? 1 : 0)
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Step \(i + 1) of \(steps.count), \(steps[i])")
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
    }

    private func quietLink(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 12.5))
                .underline(true, color: Color.primary.opacity(0.3))
                .quietInk()
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func stepHeading(_ title: String, detail: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title)
                .font(.system(size: 32, weight: .regular, design: .serif))
                .accessibilityAddTraits(.isHeader)
            Text(detail)
                .font(.system(size: 14))
                .lineSpacing(3)
                .quietInk()
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func sectionHeading(_ title: String) -> some View {
        Text(title)
            .font(.system(size: 18, weight: .regular, design: .serif))
            .accessibilityAddTraits(.isHeader)
    }

    // MARK: - Welcome

    private var welcomeStep: some View {
        VStack(alignment: .leading, spacing: 36) {
            VStack(alignment: .leading, spacing: 16) {
                Text("Dictate on your Mac")
                    .font(.system(size: 46, weight: .regular, design: .serif))
                    .tracking(-0.6)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)

                Text("Afterquill turns speech into text at your cursor, in any app. Transcription runs on this Mac with no cloud calls.")
                    .font(.system(size: 15))
                    .lineSpacing(4)
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 500, alignment: .leading)

                HStack(spacing: 18) {
                    HewnPrimaryButton("Set up Afterquill") { step = 1 }
                        .controlSize(.large)
                    quietLink("I'll set it up later") { state.completeOnboarding() }
                }
                .padding(.top, 8)
            }

            VStack(spacing: 0) {
                rule
                gestureRow("Hold ⌥ Option", "Speak, then release to paste.")
                rule
                gestureRow("Double-tap ⌥ Option", "Talk hands-free. Tap once more to finish.")
                rule
                gestureRow("Esc", "Cancel the recording.")
                rule
            }
        }
        .padding(.top, 20)
    }

    private func gestureRow(_ gesture: String, _ result: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 20) {
            Text(gesture)
                .font(.system(size: 15, weight: .regular, design: .serif))
                .frame(width: 180, alignment: .leading)
            Text(result)
                .font(.system(size: 13))
                .quietInk()
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.vertical, 13)
        .accessibilityElement(children: .combine)
    }

    // MARK: - Permissions

    private var permissionsStep: some View {
        VStack(alignment: .leading, spacing: 0) {
            stepHeading(
                "Permissions",
                detail: "Afterquill only requests the macOS permissions needed for local dictation, the Option shortcut, and safe pasting."
            )
            .padding(.bottom, 26)

            rule
            permissionRow(
                icon: "mic",
                title: "Microphone",
                detail: "Captures your voice while you hold Option. Audio is written to a private temporary local WAV for transcription and deleted immediately after.",
                statusText: state.permissions.microphone == .granted ? "Granted" : (state.permissions.microphone == .denied ? "Denied" : "Not granted"),
                isGranted: state.permissions.microphone == .granted,
                primaryTitle: state.permissions.microphone == .granted ? nil : "Allow microphone",
                primaryAction: { Task { await state.requestMicrophonePermission() } },
                settingsAction: { Permissions.openMicrophoneSettings() }
            )
            rule
            permissionRow(
                icon: "hand.point.up.left",
                title: "Accessibility",
                detail: "Verifies the focused field and caret before pasting once. Without it, Afterquill copies the transcript for manual ⌘V.",
                statusText: state.permissions.accessibility ? "Granted" : "Off",
                isGranted: state.permissions.accessibility,
                primaryTitle: state.permissions.accessibility ? nil : "Allow Accessibility",
                primaryAction: { state.requestAccessibilityPermission() },
                settingsAction: { Permissions.openAccessibilitySettings() }
            )
            rule
            permissionRow(
                icon: "keyboard",
                title: "Input Monitoring",
                detail: "Lets Afterquill detect holding, releasing or double-tapping Option alone in other apps. Option key combinations pass through untouched.",
                statusText: state.permissions.inputMonitoring ? (state.hotkeyActive ? "Granted" : "Shortcut not running") : "Off",
                isGranted: state.permissions.inputMonitoring && state.hotkeyActive,
                primaryTitle: state.hotkeyActive ? nil : "Enable Option shortcut",
                primaryAction: { state.enableOptionShortcut() },
                settingsAction: { Permissions.openInputMonitoringSettings() }
            )
            rule

            HStack {
                Spacer()
                Button("Re-check permissions") { state.refreshPermissions(retryShortcut: true) }
            }
            .padding(.top, 18)
        }
    }

    private func permissionRow(
        icon: String,
        title: String,
        detail: String,
        statusText: String,
        isGranted: Bool,
        primaryTitle: String?,
        primaryAction: @escaping () -> Void,
        settingsAction: @escaping () -> Void
    ) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 14) {
            Image(systemName: icon)
                .font(.system(size: 14))
                .quietInk()
                .frame(width: 22)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(title)
                        .font(.system(size: 18, weight: .regular, design: .serif))
                    Spacer()
                    Label(statusText, systemImage: isGranted ? "checkmark" : "circle")
                        .font(.system(size: 12, weight: .medium))
                        .quietInk(isGranted)
                }
                Text(detail)
                    .font(.system(size: 13))
                    .lineSpacing(2)
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)

                HStack(spacing: 14) {
                    if let primaryTitle {
                        HewnPrimaryButton(primaryTitle, action: primaryAction)
                            .controlSize(.small)
                    }
                    quietLink("Open System Settings", action: settingsAction)
                }
                .padding(.top, 4)
            }
        }
        .padding(.vertical, 18)
    }

    // MARK: - Local models

    private var modelsStep: some View {
        VStack(alignment: .leading, spacing: 18) {
            stepHeading(
                "Local models",
                detail: "Speech, translation and rewrites run on this Mac. You only need the speech model marked Required. Nothing downloads until you click Download."
            )

            rule

            if let models = state.catalog?.models {
                ForEach(models) { entry in
                    let installed = state.installedModels.first(where: { $0.id == entry.id })
                    let progress = state.activeDownloads[entry.id]
                    ModelCardView(
                        entry: entry,
                        installed: installed,
                        progress: progress,
                        busy: state.isBusyModelOp,
                        workerAvailable: entry.kind == "speech" ? state.workerStatus.whisperAvailable : state.workerStatus.llamaAvailable,
                        onDownload: { state.downloadModel(entry.id) },
                        onCancel: { state.cancelDownload() },
                        onImport: entry.isDefault == true ? { state.importModelPrompt(kind: entry.kind) } : nil,
                        onVerify: { state.verifyModel(entry.id) },
                        onRollback: { state.rollbackModel(entry.id) },
                        onRemove: { state.removeModel(entry.id) }
                    )
                }
            } else {
                Text("Model catalog unavailable.")
                    .quietInk()
            }
        }
    }

    // MARK: - Try it

    private var missingToDictate: [String] {
        var missing: [String] = []
        if state.permissions.microphone != .granted { missing.append("microphone access") }
        if state.speechModelInstalled == nil { missing.append("a speech model") }
        return missing
    }

    private var tryItStep: some View {
        VStack(alignment: .leading, spacing: 24) {
            stepHeading(
                missingToDictate.isEmpty ? "Ready to dictate" : "Almost ready",
                detail: missingToDictate.isEmpty ? "Place your cursor in TextEdit, Notes, or any text field. Hold Option, speak, and release. Or double-tap Option for hands-free and tap once more to finish. Esc cancels."
                    : "Afterquill still needs \(missingToDictate.formatted(.list(type: .and))). Go back to finish setup."
            )

            VStack(spacing: 0) {
                rule
                HStack(spacing: 14) {
                    KeyCap(text: "⌥ Option")
                    Text("Hold to speak, release to paste")
                        .font(.system(size: 13.5))
                    Spacer()
                    Label(
                        state.hotkeyActive ? "Shortcut active" : "Needs Input Monitoring",
                        systemImage: state.hotkeyActive ? "checkmark" : "circle"
                    )
                    .font(.system(size: 12, weight: .medium))
                    .quietInk(state.hotkeyActive)
                }
                .padding(.vertical, 16)
                rule
            }

            languageSection

            rule

            VStack(alignment: .leading, spacing: 12) {
                sectionHeading("Test offline rendering")
                TextField("Enter a sample sentence", text: $state.typedInput)
                    .textFieldStyle(.roundedBorder)
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Current output: \(outputMode.displayName)")
                        if outputMode == .translateToEnglish {
                            Text("Only speech is translated. Typed samples stay in their own language.")
                        }
                    }
                    .font(.system(size: 12))
                    .quietInk()
                    Spacer()
                    Button("Run in Review") {
                        state.completeOnboarding()
                        state.runTypedPreview()
                    }
                }
            }
        }
    }

    // MARK: - Language and output

    private var outputMode: OutputMode { effectiveOutputMode(for: state.preferences) }

    private var languageSection: some View {
        VStack(alignment: .leading, spacing: 16) {
            sectionHeading("Your language")

            Picker("I speak", selection: Binding(
                get: { state.preferences.spokenLanguage },
                set: { language in
                    state.selectSpokenLanguage(language)
                }
            )) {
                ForEach(SpokenLanguage.allCases) { language in
                    Text(language == .auto ? "Auto (detect language)"
                        : language.pickerLabel(withLargeModel: state.hasLargeSpeechModel))
                        .tag(language)
                }
            }
            .frame(maxWidth: 320)

            Picker("Afterquill writes", selection: Binding(
                get: { outputMode },
                set: { selectOutputMode($0) }
            )) {
                ForEach(availableOutputModes, id: \.self) { mode in
                    Text(outputLabel(mode)).tag(mode)
                }
            }
            .pickerStyle(.radioGroup)

            Text(outputExplanation)
                .font(.system(size: 12.5))
                .lineSpacing(2)
                .quietInk()
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    /// Offers only the modes that suit the spoken language, plus whichever mode is already
    /// saved so the current choice is always visible.
    private var availableOutputModes: [OutputMode] {
        let language = state.preferences.spokenLanguage
        var modes: [OutputMode] = [.plain]
        if language.supportsTranslationToEnglish || outputMode == .translateToEnglish {
            modes.append(.translateToEnglish)
        }
        if language == .hi || language == .auto || outputMode == .hinglish {
            modes.append(.hinglish)
        }
        return modes
    }

    private func outputLabel(_ mode: OutputMode) -> String {
        switch mode {
        case .plain: return "The language I speak"
        case .translateToEnglish: return "English, translated from my speech"
        case .hinglish: return "Hinglish, Hindi in English letters"
        }
    }

    private var outputExplanation: String {
        let language = state.preferences.spokenLanguage
        if outputMode != .hinglish, let guidance = languageGuidance(
            spoken: language,
            mode: outputMode,
            hasLargeSpeech: state.hasLargeSpeechModel,
            hasTranslator: state.hasTranslationModel
        ) {
            return guidance.note + (guidance.needsModel ? " Find it in Local models." : "")
        }
        switch outputMode {
        case .plain:
            switch language {
            case .auto: return "Afterquill detects the language and writes it without translating."
            default: return "Speak \(language.displayName) and get \(language.displayName) text."
            }
        case .translateToEnglish:
            switch language {
            case .en: return "You already speak English, so there is nothing to translate."
            case .auto: return "Speak and get English text. Translation runs on this Mac. Experimental languages open in Review first."
            default: return "Speak \(language.displayName) and get English text. Translation runs on this Mac."
            }
        case .hinglish:
            return "Hindi speech keeps its words but uses English letters: क्या कर रहे हो? becomes kya kar rahe ho?"
        }
    }

    private func selectOutputMode(_ mode: OutputMode) {
        // Plain has no toggle of its own; it is reached by switching the active one off.
        let target = mode == .plain ? outputMode : mode
        let next = applyingOutputModeToggle(
            state.preferences,
            toggle: target == .translateToEnglish ? .translate : .hinglish,
            isOn: mode != .plain
        )
        guard next != state.preferences else { return }
        state.savePreferences(next)
    }
}
