import SwiftUI

struct SettingsView: View {
    @ObservedObject var state: AppState
    @Environment(\.hewnAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme
    @State private var newOverrideAppId = ""
    @State private var newOverrideAppName = ""
    @State private var newOverrideLang: SpokenLanguage? = nil
    @State private var newOverrideOutputMode: OutputMode? = nil
    @AppStorage("afterquill.reviewBeforeInsert") private var reviewBeforeInsert = false
    @AppStorage(PromptPanel.enabledKey) private var promptEnabled = true
    @AppStorage("hewn.recordingStartSound") private var recordingStartSound = true
    @AppStorage(AudioInputDevices.defaultsKey) private var preferredMicrophoneUID = ""
    @State private var inputDevices: [AudioInputDevice] = []
    @State private var bluetoothDefaultMic = false
    @State private var showAppOverrides = false
    @State private var compactTabs = false
    @State private var newGlossaryTerm = ""
    @State private var newGlossaryNote = ""
    @State private var showClearHistoryConfirmation = false

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                ForEach(AppState.SettingsTab.allCases) { tab in
                    Button {
                        state.settingsTab = tab
                    } label: {
                        tabLabel(tab)
                            .lineLimit(1)
                            .fixedSize()
                            .font(.system(size: 12.5, weight: state.settingsTab == tab ? .semibold : .regular))
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .contentShape(Rectangle())
                            .background { if state.settingsTab == tab { GlassLens() } }
                    }
                    .buttonStyle(QuillControlStyle())
                    .accessibilityLabel(tab.title)
                    .accessibilityAddTraits(state.settingsTab == tab ? .isSelected : [])
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 12)
            .background(
                GeometryReader { proxy in
                    Color.clear
                        .onAppear { compactTabs = proxy.size.width < 640 }
                        .onChange(of: proxy.size.width) { compactTabs = $0 < 640 }
                }
            )

            Divider().opacity(0.45)

            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    switch state.settingsTab {
                    case .dictation: dictationTab
                    case .languages: languagesTab
                    case .models: modelsTab
                    case .appearance: appearanceTab
                    case .privacy: privacyTab
                    }
                }
                .frame(maxWidth: 780, alignment: .leading)
                .padding(.horizontal, 28)
                .padding(.vertical, 22)
            }
        }
        .alert("Clear all dictation history?", isPresented: $showClearHistoryConfirmation) {
            Button("Clear All", role: .destructive) { state.clearHistory() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This permanently deletes every saved transcript on this Mac. It cannot be undone.")
        }
    }

    /// Five icon-and-title tabs do not fit the minimum window width, so narrow windows drop icons.
    @ViewBuilder
    private func tabLabel(_ tab: AppState.SettingsTab) -> some View {
        if compactTabs {
            Text(tab.title)
        } else {
            Label(tab.title, systemImage: tab.systemImage)
        }
    }

    // MARK: - Dictation

    private var dictationTab: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Dictation").font(.system(size: 24, weight: .semibold))
            GlassCard {
                HStack(spacing: 14) {
                    KeyCap(text: "⌥ Option")
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Push-to-talk shortcut")
                            .font(.system(size: 14, weight: .semibold))
                        Text("Hold Option on its own to talk and release to paste once. Two quick clean taps lock hands-free recording until one more clean tap finishes or Esc cancels. Option combinations pass through.")
                            .font(.system(size: 12.5))
                            .quietInk()
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer()
                    if state.hotkeyActive {
                        StatusBadge(text: "Active", tone: .ok)
                    } else {
                        HewnPrimaryButton("Enable Option shortcut") {
                            state.enableOptionShortcut()
                        }
                        .controlSize(.small)
                    }
                }
            }

            GlassCard {
                Toggle(isOn: $promptEnabled) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Make your prompts ambitious").font(.system(size: 13.5, weight: .semibold))
                        Text("Show Prompt after pasting. Click it to sharpen your draft before you send it.")
                            .font(.system(size: 12)).quietInk().fixedSize(horizontal: false, vertical: true)
                    }
                }
                .onChange(of: promptEnabled) { if !$0 { state.promptPanel.dismiss() } }
            }

            GlassCard {
                Toggle(isOn: $recordingStartSound) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Recording start sound")
                            .font(.system(size: 13.5, weight: .semibold))
                        Text("Play a short sound when dictation starts so you know Afterquill is listening.")
                            .font(.system(size: 12))
                            .quietInk()
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Microphone")
                                .font(.system(size: 13.5, weight: .semibold))
                            Text(microphoneHelpText)
                                .font(.system(size: 12))
                                .quietInk()
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer()
                        HStack(spacing: 6) {
                            Picker("Microphone", selection: Binding(
                                get: { preferredMicrophoneUID },
                                set: { uid in
                                    preferredMicrophoneUID = uid
                                    state.setPreferredMicrophoneUID(uid)
                                }
                            )) {
                                Text("System default").tag("")
                                ForEach(inputDevices) { device in
                                    Text(device.displayLabel).tag(device.uid)
                                }
                                if !preferredMicrophoneUID.isEmpty && !inputDevices.contains(where: { $0.uid == preferredMicrophoneUID }) {
                                    Text("Disconnected device").tag(preferredMicrophoneUID)
                                }
                            }
                            .labelsHidden()
                            .frame(minWidth: 190, maxWidth: 260)

                            Button {
                                refreshInputDevices()
                            } label: {
                                Image(systemName: "arrow.clockwise")
                            }
                            .help("Refresh microphones")
                            .accessibilityLabel("Refresh microphones")
                        }
                    }
                }
                .onAppear { refreshInputDevices() }
            }

            GlassCard {
                Toggle(isOn: Binding(
                    get: { state.appSettings.rewriteEnabled },
                    set: { enabled in
                        var next = state.appSettings
                        next.rewriteEnabled = enabled
                        state.saveAppSettings(next)
                    }
                )) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Optional local rewrites")
                            .font(.system(size: 13.5, weight: .semibold))
                        Text("When enabled with a local rewrite model, Review always opens so you can inspect changes before inserting.")
                            .font(.system(size: 12))
                            .quietInk()
                    }
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Clipboard behavior")
                        .font(.system(size: 13.5, weight: .semibold))
                    Text("Afterquill writes the transcript to the clipboard once to paste and does not automatically restore your previous clipboard, preventing races with newer copies. Explicit Copy in Dictation or Review writes once on demand.")
                        .font(.system(size: 12.5))
                        .quietInk()
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 10) {
                    Toggle(isOn: Binding(
                        get: { state.appSettings.warmSpeechHelper },
                        set: { state.setWarmSpeechHelper($0) }
                    )) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Warm speech helper (experimental)")
                                .font(.system(size: 13.5, weight: .semibold))
                            Text("Keeps the local speech model loaded between dictations to reduce release-to-text time. On by default. It uses the same pinned whisper.cpp build and weights and falls back once to whisper-cli on failure.")
                                .font(.system(size: 12))
                                .quietInk()
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .disabled(state.speechModelInstalled == nil)

                    if state.appSettings.warmSpeechHelper {
                        Divider().opacity(0.45)
                        HStack(spacing: 12) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Keep model loaded")
                                    .font(.system(size: 13, weight: .medium))
                                Text("Unloads automatically on memory pressure, model change, or quit.")
                                    .font(.system(size: 11.5))
                                    .quietInk()
                            }
                            Spacer()
                            Picker("Keep model loaded", selection: Binding(
                                get: { state.appSettings.effectiveWarmHelperIdleSecs },
                                set: { state.setWarmHelperIdleSecs($0) }
                            )) {
                                Text("30 seconds").tag(30)
                                Text("90 seconds").tag(90)
                                Text("5 minutes").tag(300)
                                Text("Until memory pressure").tag(0)
                            }
                            .labelsHidden()
                            .fixedSize()
                        }
                        .disabled(state.speechModelInstalled == nil)
                    }
                }
            }
        }
    }

    // MARK: - Languages

    private var microphoneHelpText: String {
        let selected = inputDevices.first { $0.uid == preferredMicrophoneUID }
        let hasBuiltIn = inputDevices.contains { $0.isBuiltIn }
        if !preferredMicrophoneUID.isEmpty && selected == nil {
            return "Selected microphone is disconnected — using System default until it reconnects."
        }
        if selected?.isBuiltIn == true {
            return "Using your Built-in mic — Bluetooth headphones stay in stereo playback without switching delay."
        }
        if bluetoothDefaultMic && preferredMicrophoneUID.isEmpty {
            return hasBuiltIn
                ? "Bluetooth is your system mic — pick your Built-in mic to keep headphone playback clear and avoid switching delay."
                : "Bluetooth is your system mic — pick a wired or USB mic to keep headphone playback clear and avoid switching delay."
        }
        return hasBuiltIn
            ? "Pick your Built-in mic to keep Bluetooth headphones in stereo playback without switching delay."
            : "Choose which microphone Afterquill uses for dictation."
    }

    private func refreshInputDevices() {
        let devices = AudioInputDevices.available()
        inputDevices = devices
        bluetoothDefaultMic = AudioInputDevices.isBluetoothDefault(in: devices)
    }

    private func saveOutputToggle(_ toggle: OutputModeToggle, _ isOn: Bool) {
        let next = applyingOutputModeToggle(state.preferences, toggle: toggle, isOn: isOn)
        // An off event for an already inactive toggle is a strict no-op.
        guard next != state.preferences else { return }
        state.savePreferences(next)
    }

    /// Output modes are mutually exclusive, so each choice is one save through the shared
    /// toggle policy. Same language turns off whichever mode is active.
    private func selectOutputMode(_ mode: OutputMode) {
        switch mode {
        case .translateToEnglish:
            saveOutputToggle(.translate, true)
        case .hinglish:
            saveOutputToggle(.hinglish, true)
        case .plain:
            switch effectiveOutputMode(for: state.preferences) {
            case .translateToEnglish: saveOutputToggle(.translate, false)
            case .hinglish: saveOutputToggle(.hinglish, false)
            case .plain: break
            }
        }
    }

    private var languagesTab: some View {
        let spoken = state.preferences.spokenLanguage
        let mode = effectiveOutputMode(for: state.preferences)
        let ink = accent.palette(isDark: colorScheme == .dark).primaryFill

        return VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Languages").font(.system(size: 24, weight: .semibold))
                Text(languageSummary(spoken: spoken, mode: mode))
                    .font(.system(size: 16.5, design: .serif))
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)
            }

            if state.speechModelInstalled == nil {
                GlassCard {
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Speech model needed for dictation")
                                .font(.system(size: 13, weight: .semibold))
                            Text("You can choose your languages now and download the model when you are ready.")
                                .font(.system(size: 12))
                                .quietInk()
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer()
                        Button("Open local models") { state.settingsTab = .models }
                            .controlSize(.small)
                    }
                }
            }

            spokenLanguageSection(spoken: spoken, mode: mode, ink: ink)
            outputSection(spoken: spoken, mode: mode)
            reviewSection
            appOverridesSection
        }
    }

    private func languageSummary(spoken: SpokenLanguage, mode: OutputMode) -> String {
        let speak = spoken == .auto ? "Speak any language below." : "Speak \(spoken.displayName)."
        switch mode {
        case .plain:
            return spoken == .auto ? "\(speak) Get text in that language." : "\(speak) Get \(spoken.displayName) text."
        case .translateToEnglish:
            return "\(speak) Get English text."
        case .hinglish:
            return "\(speak) Hindi is written in English letters."
        }
    }

    private func spokenLanguageSection(spoken: SpokenLanguage, mode: OutputMode, ink: Color) -> some View {
        GlassCard {
            VStack(alignment: .leading, spacing: 12) {
                Text("You speak").font(.system(size: 14, weight: .semibold))
                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: 133), spacing: 8, alignment: .leading)],
                    alignment: .leading,
                    spacing: 4
                ) {
                    ForEach(SpokenLanguage.allCases) { language in
                        LanguageCell(
                            language: language,
                            isExperimental: language.isExperimental(withLargeModel: state.hasLargeSpeechModel),
                            isSelected: language == spoken,
                            ink: ink
                        ) {
                            state.selectSpokenLanguage(language)
                        }
                    }
                }

                if spoken == .auto {
                    languageNote(
                        "If Auto guesses wrong, choose your language above."
                    )
                } else if let guidance = languageGuidance(
                    spoken: spoken,
                    mode: mode,
                    hasLargeSpeech: state.hasLargeSpeechModel,
                    hasTranslator: state.hasTranslationModel
                ) {
                    languageNote(guidance.note, needsModel: guidance.needsModel)
                }
            }
        }
    }

    private func languageNote(_ text: String, needsModel: Bool = false) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: needsModel ? "exclamationmark.triangle" : "info.circle")
                .font(.system(size: 12))
                .foregroundStyle(
                    needsModel
                        ? HewnPalette.cautionInk(isDark: colorScheme == .dark)
                        : Color.secondary
                )
                .padding(.top, 2)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 8) {
                Text(text)
                    .font(.system(size: 12))
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)
                if needsModel {
                    Button("Open local models") { state.settingsTab = .models }
                        .controlSize(.small)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(
            Color.primary.opacity(colorScheme == .dark ? 0.05 : 0.035),
            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
        )
    }

    @ViewBuilder
    private func outputSection(spoken: SpokenLanguage, mode: OutputMode) -> some View {
        let modes = spoken.availableOutputModes
        if modes.count > 1 {
            GlassCard {
                VStack(alignment: .leading, spacing: 8) {
                    Picker("Afterquill writes", selection: Binding(
                        get: { effectiveOutputMode(for: state.preferences) },
                        set: { selectOutputMode($0) }
                    )) {
                        ForEach(modes, id: \.self) { choice in
                            Text(outputLabel(choice)).tag(choice)
                        }
                    }
                    .pickerStyle(.segmented)
                    .id(spoken)
                    if mode == .hinglish {
                        Text("Hinglish writes Hindi in English letters, like kya kar rahe ho? (Beta)")
                            .font(.system(size: 12))
                            .quietInk()
                    }
                }
            }
        }
    }

    private var reviewSection: some View {
        GlassCard {
            Toggle(isOn: $reviewBeforeInsert) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Always review before pasting")
                        .font(.system(size: 14, weight: .semibold))
                    Text(reviewBeforeInsert
                         ? "Check, edit or translate your words before pasting."
                         : "You’ll still see a preview when your text needs checking.")
                        .font(.system(size: 12))
                        .quietInk()
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func outputLabel(_ mode: OutputMode) -> String {
        mode == .plain ? "Same language" : mode.displayName
    }

    private func overrideSummary(_ override: AppOverride) -> String {
        let language = override.spokenLanguage?.displayName ?? "Inherit"
        let active = outputLabel(effectiveOutputMode(global: state.preferences, override: override))
        let output = override.outputMode == nil ? "Inherit (\(active))" : active
        return "Speak: \(language). Write: \(output)."
    }

    private var appOverridesSection: some View {
        GlassCard {
            DisclosureGroup(isExpanded: $showAppOverrides) {
                VStack(alignment: .leading, spacing: 14) {
                    Text("Use different languages in specific apps. Anything left on Inherit follows your settings above.")
                        .font(.system(size: 12))
                        .quietInk()
                        .fixedSize(horizontal: false, vertical: true)

                    let sortedOverrides = state.overrides.values.sorted(by: { $0.appId < $1.appId })
                    if !sortedOverrides.isEmpty {
                        VStack(spacing: 0) {
                            ForEach(Array(sortedOverrides.enumerated()), id: \.element.id) { index, ov in
                                if index > 0 {
                                    Divider().opacity(0.45)
                                }
                                HStack(spacing: 12) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(ov.appName ?? ov.appId).font(.system(size: 13, weight: .medium))
                                        Text(ov.appId).font(.system(size: 11)).quietInk()
                                    }
                                    Spacer()
                                    Text(overrideSummary(ov))
                                        .font(.system(size: 11.5))
                                        .quietInk()
                                        .multilineTextAlignment(.trailing)
                                    Button("Remove") { state.resetAppOverride(appId: ov.appId) }
                                        .controlSize(.small)
                                }
                                .padding(.vertical, 8)
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 8) {
                            TextField("Bundle ID (e.g. com.apple.Notes)", text: $newOverrideAppId)
                                .textFieldStyle(.roundedBorder)
                            TextField("Display name", text: $newOverrideAppName)
                                .textFieldStyle(.roundedBorder)
                                .frame(width: 150)
                        }
                        HStack(spacing: 12) {
                            LanguagePicker(label: "Speak", selection: $newOverrideLang,
                                           choices: [nil] + SpokenLanguage.allCases.map(Optional.some)) { language in
                                language?.pickerLabel(withLargeModel: state.hasLargeSpeechModel) ?? "Inherit"
                            }
                            .frame(maxWidth: 200)

                            Picker("Write", selection: $newOverrideOutputMode) {
                                Text("Inherit").tag(OutputMode?.none)
                                Text(outputLabel(.plain)).tag(OutputMode?.some(.plain))
                                Text(outputLabel(.translateToEnglish)).tag(OutputMode?.some(.translateToEnglish))
                                Text(outputLabel(.hinglish)).tag(OutputMode?.some(.hinglish))
                            }
                            .frame(maxWidth: 220)

                            Spacer()

                            Button("Add", action: addAppOverride)
                                .disabled(newOverrideAppId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        }
                    }
                    .padding(.top, sortedOverrides.isEmpty ? 0 : 4)
                }
                .padding(.top, 12)
            } label: {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text("Different languages for specific apps")
                                .font(.system(size: 13.5, weight: .semibold))
                            if !state.overrides.isEmpty {
                                Text("\(state.overrides.count)")
                                    .font(.system(size: 11.5, weight: .medium))
                                    .quietInk()
                            }
                        }
                    }
                    Spacer()
                }
            }
        }
    }

    private func addAppOverride() {
        let id = newOverrideAppId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !id.isEmpty else { return }
        guard newOverrideLang != nil || newOverrideOutputMode != nil else {
            state.showToast("Choose an override", detail: "Pick a language to speak or what to write. Anything left on Inherit follows your global settings.", tone: .warn)
            return
        }
        state.setAppOverride(AppOverride(
            appId: id,
            appName: newOverrideAppName.isEmpty ? nil : newOverrideAppName,
            spokenLanguage: newOverrideLang,
            hiScript: nil,
            knScript: nil,
            outputMode: newOverrideOutputMode
        ))
        newOverrideAppId = ""
        newOverrideAppName = ""
        newOverrideLang = nil
        newOverrideOutputMode = nil
    }

    // MARK: - Local Models

    private var modelsTab: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Local models").font(.system(size: 24, weight: .semibold))
            Text("Catalog sequence \(state.catalog?.sequence ?? 1) · signed Ed25519 (\(state.catalog?.keyId ?? "dev")). All inference runs offline inside a network-denied sandbox.")
                .font(.system(size: 12))
                .quietInk()

            PromptModelPicker(models: state.promptModels)
                .onAppear { state.promptModels.refresh(state.installedModels) }
            if let models = state.catalog?.models {
                ForEach(models) { entry in
                    ModelCardView(
                        entry: entry,
                        installed: state.installedModels.first(where: { $0.id == entry.id }),
                        progress: state.activeDownloads[entry.id],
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
            }
        }
    }

    // MARK: - Appearance

    private var appearanceTab: some View {
        VStack(alignment: .leading, spacing: 18) {
            Text("Appearance").font(.system(size: 24, weight: .semibold))

            GlassCard { StudioPicker(state: state) }

            GlassCard {
                VStack(alignment: .leading, spacing: 8) {
                    Toggle(isOn: Binding(
                        get: { state.reduceMotionPref },
                        set: { state.setReduceMotion($0) }
                    )) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Reduce Motion")
                                .font(.system(size: 14, weight: .semibold))
                            Text("Holds the recording indicator steady and stops microphone amplitude animation.")
                                .font(.system(size: 12))
                                .quietInk()
                        }
                    }
                    if state.osReduceMotion {
                        Text("macOS Reduce Motion is currently enabled, so motion is paused automatically.")
                            .font(.system(size: 11.5))
                            .quietInk()
                    }
                }
            }
        }
    }

    // MARK: - Privacy

    private var privacyTab: some View {
        VStack(alignment: .leading, spacing: 18) {
            Text("Privacy").font(.system(size: 24, weight: .semibold))

            GlassCard {
                VStack(alignment: .leading, spacing: 8) {
                    Text("On-device processing")
                        .font(.system(size: 14, weight: .semibold))
                    Text("Speech recognition, transliteration, and optional rewrites run locally using bundled workers inside a network-denied macOS Seatbelt sandbox. During transcription, Afterquill writes a private 0600 temporary local WAV file and deletes it immediately after.")
                        .font(.system(size: 12.5))
                        .quietInk()
                    Text("Local data folder: \(state.dataDir)")
                        .font(.system(size: 11, design: .monospaced))
                        .quietInk()
                        .textSelection(.enabled)
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 10) {
                    Toggle(isOn: Binding(
                        get: { state.appSettings.saveHistory },
                        set: { on in state.setSaveHistory(on) }
                    )) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Save local dictation history")
                                .font(.system(size: 13.5, weight: .semibold))
                            Text("Opt-in and stored only on this Mac: transcript text and source app, never audio. Turning this off deletes saved history.")
                                .font(.system(size: 12))
                                .quietInk()
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    if state.appSettings.saveHistory {
                        HStack(spacing: 12) {
                            Text("Retention")
                                .font(.system(size: 12.5, weight: .semibold))
                            Picker("History retention", selection: Binding(
                                get: { state.appSettings.effectiveHistoryRetention },
                                set: { state.setHistoryRetention($0) }
                            )) {
                                ForEach(HistoryRetention.allCases) { retention in
                                    Text(retention.displayName).tag(retention)
                                }
                            }
                            .pickerStyle(.segmented)
                            .labelsHidden()
                            .frame(maxWidth: 220)
                            Spacer()
                            Button("Open History") { state.destination = .history }
                                .controlSize(.small)
                        }
                        Text(state.appSettings.effectiveHistoryRetention == .sevenDays
                             ? "Entries older than seven days are removed automatically."
                             : "Saved transcripts stay until you delete them, clear all history or turn history off.")
                            .font(.system(size: 11.5))
                            .quietInk()
                        if state.appSettings.historyRetention == nil && state.appSettings.saveHistory {
                            Text("Existing opted-in history is kept unchanged; nothing was purged by the update.")
                                .font(.system(size: 11.5))
                                .quietInk()
                        }
                        if !state.history.isEmpty {
                            Button("Delete all history…") { showClearHistoryConfirmation = true }
                                .controlSize(.small)
                        }
                    }
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 10) {
                    Toggle(isOn: Binding(
                        get: { state.appSettings.latencyDiagnostics },
                        set: { state.setLatencyDiagnostics($0) }
                    )) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Save local latency diagnostics")
                                .font(.system(size: 13.5, weight: .semibold))
                            Text("Opt-in numeric timings only: release-to-WAV, worker/model/inference phases, rendering, paste dispatch and confirmation. No audio, transcript text, target contents, app names or file paths are saved.")
                                .font(.system(size: 12))
                                .quietInk()
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    if state.appSettings.latencyDiagnostics {
                        HStack {
                            Text("Stored locally in this app's data folder.")
                                .font(.system(size: 11.5))
                                .quietInk()
                            Spacer()
                            Button("Clear latency log") {
                                state.clearLatencyLog()
                                state.showToast("Latency log cleared", tone: .info)
                            }
                            .controlSize(.small)
                        }
                    }
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Protected glossary terms")
                        .font(.system(size: 13.5, weight: .semibold))
                    Text("Terms here are protected during Hinglish rendering and local rewrites.")
                        .font(.system(size: 12))
                        .quietInk()

                    ForEach(state.glossary.entries) { entry in
                        HStack {
                            Text(entry.term).font(.system(size: 13, weight: .medium))
                            if let note = entry.note, !note.isEmpty {
                                Text("· \(note)").font(.system(size: 12)).quietInk()
                            }
                            Spacer()
                            Button("Remove") {
                                var next = state.glossary
                                next.entries.removeAll { $0.term == entry.term }
                                state.saveGlossary(next)
                            }
                            .controlSize(.small)
                        }
                    }

                    HStack {
                        TextField("Term (e.g. NullKind)", text: $newGlossaryTerm)
                            .textFieldStyle(.roundedBorder)
                        TextField("Optional note", text: $newGlossaryNote)
                            .textFieldStyle(.roundedBorder)
                        Button("Add") {
                            let term = newGlossaryTerm.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !term.isEmpty else { return }
                            var next = state.glossary
                            next.entries.append(GlossaryEntry(term: term, note: newGlossaryNote.isEmpty ? nil : newGlossaryNote))
                            state.saveGlossary(next)
                            newGlossaryTerm = ""
                            newGlossaryNote = ""
                        }
                    }
                }
            }
        }
    }
}

/// One entry in the language index. Selection gives a gentle tint and thickens the ink rule beneath it.
private struct LanguageCell: View {
    @Environment(\.colorScheme) private var colorScheme
    let language: SpokenLanguage
    let isExperimental: Bool
    let isSelected: Bool
    let ink: Color
    let action: () -> Void

    /// The language's name in its own script, falling back to its English name.
    private var nativeName: String {
        switch language.rawValue {
        case "auto": return "Detect for me"
        case "es": return "Español"
        case "fr": return "Français"
        case "hi": return "हिन्दी"
        case "kn": return "ಕನ್ನಡ"
        case "bn": return "বাংলা"
        case "ta": return "தமிழ்"
        case "te": return "తెలుగు"
        case "ml": return "മലയാളം"
        case "mr": return "मराठी"
        case "gu": return "ગુજરાતી"
        case "pa": return "ਪੰਜਾਬੀ"
        case "ur": return "اردو"
        case "ne": return "नेपाली"
        case "de": return "Deutsch"
        case "it": return "Italiano"
        case "pt": return "Português"
        case "ja": return "日本語"
        case "ko": return "한국어"
        case "zh": return "中文"
        case "ar": return "العربية"
        case "ru": return "Русский"
        default: return language.displayName
        }
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        return Button(action: action) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(language.displayName)
                        .font(.system(size: 13, weight: isSelected ? .semibold : .regular))
                    if isExperimental {
                        Text("Beta")
                            .font(.system(size: 10, weight: .medium))
                            .quietInk()
                            .padding(.horizontal, 5)
                            .padding(.vertical, 1)
                            .background(Color.primary.opacity(colorScheme == .dark ? 0.08 : 0.06), in: Capsule())
                    }
                }
                Text(nativeName)
                    .font(.system(size: 11.5))
                    .quietInk()
            }
            .lineLimit(1)
            .padding(.horizontal, 6)
            .padding(.vertical, 5)
            .frame(maxWidth: .infinity, minHeight: 42, alignment: .leading)
            .background(
                isSelected ? ink.opacity(colorScheme == .dark ? 0.14 : 0.08) : Color.clear,
                in: shape
            )
            .overlay(alignment: .bottom) {
                Rectangle()
                    .fill(isSelected ? ink : Color.clear)
                    .frame(height: isSelected ? 2 : 0.75)
                    .padding(.horizontal, isSelected ? 0 : 2)
            }
            .clipShape(shape)
            .contentShape(Rectangle())
        }
        .buttonStyle(QuillControlStyle())
        .accessibilityLabel(language == .auto ? "Auto, detect the language for me"
            : isExperimental ? "\(language.displayName) (experimental)" : language.displayName)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

struct ModelCardView: View {
    let entry: ModelEntry
    let installed: InstalledModel?
    let progress: DownloadProgressEvent?
    let busy: Bool
    let workerAvailable: Bool
    let onDownload: () -> Void
    let onCancel: () -> Void
    /// Nil for optional models, which only come from the signed catalog.
    let onImport: (() -> Void)?
    let onVerify: () -> Void
    let onRollback: () -> Void
    let onRemove: () -> Void

    private var isRequired: Bool { entry.kind == "speech" && entry.isDefault == true }
    private var badge: (text: String, tone: StatusBadge.Tone) {
        guard installed != nil else { return isRequired ? ("Required", .warn) : ("Optional", .neutral) }
        return workerAvailable ? ("Offline ready", .ok) : ("Worker missing", .warn)
    }

    var body: some View {
        GlassCard {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 8) {
                            Text(entry.displayName)
                                .font(.system(size: 14.5, weight: .semibold))
                            StatusBadge(
                                text: badge.text,
                                tone: badge.tone
                            )
                        }
                        Text("\(formatBytes(entry.downloadSizeBytes)) · \(entry.licenseName) · \(entry.modelVersion)")
                            .font(.system(size: 12))
                            .quietInk()
                    }
                    Spacer()
                }

                if let desc = entry.description {
                    Text(desc)
                        .font(.system(size: 12.5))
                        .quietInk()
                }

                if let progress {
                    VStack(alignment: .leading, spacing: 4) {
                        let total = Double(progress.totalBytes ?? entry.downloadSizeBytes)
                        let done = Double(progress.bytesDownloaded ?? 0)
                        ProgressView(value: total > 0 ? min(1.0, done / total) : 0)
                        HStack {
                            Text("\(progress.state.capitalized): \(formatBytes(progress.bytesDownloaded ?? 0)) / \(formatBytes(progress.totalBytes ?? entry.downloadSizeBytes))")
                                .font(.system(size: 11.5))
                                .quietInk()
                            Spacer()
                            Button("Cancel", action: onCancel)
                                .controlSize(.small)
                        }
                    }
                } else {
                    HStack(spacing: 8) {
                        if installed == nil {
                            HewnPrimaryButton("Download", action: onDownload)
                                .controlSize(.small)
                                .disabled(busy)
                            if let onImport {
                                Button("Import local file…", action: onImport)
                                    .controlSize(.small)
                                    .disabled(busy)
                            }
                        } else {
                            Button("Verify", action: onVerify).controlSize(.small).disabled(busy)
                            Button("Rollback", action: onRollback).controlSize(.small).disabled(busy)
                            Button("Remove", role: .destructive, action: onRemove).controlSize(.small).disabled(busy)
                        }
                    }
                }
            }
        }
    }
}
