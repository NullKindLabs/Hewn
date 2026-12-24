import SwiftUI

struct SettingsView: View {
    @ObservedObject var state: AppState
    @State private var newOverrideAppId = ""
    @State private var newOverrideAppName = ""
    @State private var newOverrideLang: SpokenLanguage? = nil
    @State private var newOverrideOutputMode: OutputMode? = nil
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
                        Label(tab.title, systemImage: tab.systemImage)
                            .font(.system(size: 12.5, weight: state.settingsTab == tab ? .semibold : .regular))
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .background(
                                state.settingsTab == tab ? Color.primary.opacity(0.11) : Color.clear,
                                in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                            )
                    }
                    .buttonStyle(.plain)
                }
                Spacer()
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 12)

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
                            .foregroundStyle(.secondary)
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
                            .foregroundStyle(.secondary)
                    }
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Clipboard behavior")
                        .font(.system(size: 13.5, weight: .semibold))
                    Text("Afterquill writes the transcript to the clipboard once to paste and does not automatically restore your previous clipboard, preventing races with newer copies. Explicit Copy in Dictation or Review writes once on demand.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                }
            }

            GlassCard {
                Toggle(isOn: Binding(
                    get: { state.appSettings.warmSpeechHelper },
                    set: { state.setWarmSpeechHelper($0) }
                )) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Warm speech helper (experimental)")
                            .font(.system(size: 13.5, weight: .semibold))
                        Text("Keeps the local speech model loaded between dictations to reduce release-to-text time. Off by default pending benchmark validation; uses the same pinned whisper.cpp build and weights and falls back once to whisper-cli on failure.")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .disabled(state.speechModelInstalled == nil)
            }
        }
    }

    // MARK: - Languages

    private func saveOutputToggle(_ toggle: OutputModeToggle, _ isOn: Bool) {
        let next = applyingOutputModeToggle(state.preferences, toggle: toggle, isOn: isOn)
        // An off event for an already inactive toggle is a strict no-op.
        guard next != state.preferences else { return }
        state.savePreferences(next)
    }

    private var languagesTab: some View {
        VStack(alignment: .leading, spacing: 18) {
            Text("Languages").font(.system(size: 24, weight: .semibold))

            GlassCard {
                VStack(alignment: .leading, spacing: 14) {
                    Picker("Spoken language", selection: Binding(
                        get: { state.preferences.spokenLanguage },
                        set: { lang in
                            var next = state.preferences
                            next.spokenLanguage = lang
                            state.savePreferences(next)
                        }
                    )) {
                        ForEach(SpokenLanguage.allCases.filter { $0 != .kn }) { lang in
                            Text(lang.displayName).tag(lang)
                        }
                    }
                    .frame(maxWidth: 320)

                    Text("One shared local multilingual speech model serves English, Spanish, French, and Hindi.")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                }
            }

            // Output modes are mutually exclusive. Translate and Hinglish switches stay enabled
            // so switching directly takes one click and one save.
            VStack(alignment: .leading, spacing: 8) {
                Text("Translate")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .textCase(.uppercase)
                    .tracking(0.6)
                GlassCard {
                    HStack(alignment: .top, spacing: 14) {
                        VStack(alignment: .leading, spacing: 4) {
                            Text("Translate to English")
                                .font(.system(size: 13.5, weight: .semibold))
                            HStack(spacing: 6) {
                                Text("Target")
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(.secondary)
                                Text("To English")
                                    .font(.system(size: 12, weight: .medium))
                            }
                            Text("Translates speech to English on this Mac using the local speech model.")
                                .font(.system(size: 12))
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { effectiveOutputMode(for: state.preferences) == .translateToEnglish },
                            set: { on in saveOutputToggle(.translate, on) }
                        ))
                        .labelsHidden()
                    }
                }
            }

            VStack(alignment: .leading, spacing: 8) {
                Text("Write in another script")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .textCase(.uppercase)
                    .tracking(0.6)
                GlassCard {
                    HStack(alignment: .top, spacing: 14) {
                        VStack(alignment: .leading, spacing: 4) {
                            Text("Hinglish — Hindi in English letters")
                                .font(.system(size: 13.5, weight: .semibold))
                            Text("क्या कर रहे हो? → kya kar rahe ho?")
                                .font(.system(size: 12.5))
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { effectiveOutputMode(for: state.preferences) == .hinglish },
                            set: { on in saveOutputToggle(.hinglish, on) }
                        ))
                        .labelsHidden()
                    }
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Per-app overrides")
                        .font(.system(size: 13.5, weight: .semibold))
                    Text("Fields left on Inherit follow your global setting.")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)

                    ForEach(state.overrides.values.sorted(by: { $0.appId < $1.appId })) { ov in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(ov.appName ?? ov.appId).font(.system(size: 13, weight: .semibold))
                                Text(ov.appId).font(.system(size: 11)).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Text("Lang: \(ov.spokenLanguage?.displayName ?? "Inherit") · Output: \(overrideOutputModeSummary(global: state.preferences, override: ov))")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
                            Button("Remove") { state.resetAppOverride(appId: ov.appId) }
                                .controlSize(.small)
                        }
                    }

                    Divider().opacity(0.4)

                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 8) {
                            TextField("Bundle ID (e.g. com.apple.Notes)", text: $newOverrideAppId)
                                .textFieldStyle(.roundedBorder)
                            TextField("Display name", text: $newOverrideAppName)
                                .textFieldStyle(.roundedBorder)
                                .frame(width: 140)
                        }
                        HStack(spacing: 12) {
                            Picker("Spoken language override", selection: $newOverrideLang) {
                                Text("Inherit").tag(SpokenLanguage?.none)
                                ForEach(SpokenLanguage.allCases.filter { $0 != .kn }) { lang in
                                    Text(lang.displayName).tag(SpokenLanguage?.some(lang))
                                }
                            }
                            .frame(maxWidth: 230)

                            Picker("Output mode override", selection: $newOverrideOutputMode) {
                                Text("Inherit").tag(OutputMode?.none)
                                Text("Plain transcription").tag(OutputMode?.some(.plain))
                                Text("Translate to English").tag(OutputMode?.some(.translateToEnglish))
                                Text("Hinglish").tag(OutputMode?.some(.hinglish))
                            }
                            .frame(maxWidth: 250)

                            Spacer()

                            Button("Add") {
                                let id = newOverrideAppId.trimmingCharacters(in: .whitespacesAndNewlines)
                                guard !id.isEmpty else { return }
                                guard newOverrideLang != nil || newOverrideOutputMode != nil else {
                                    state.showToast("Choose an override", detail: "Pick a spoken language or an output mode; unset fields inherit global settings.", tone: .warn)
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
                            .disabled(newOverrideAppId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        }
                    }
                }
            }
        }
    }

    // MARK: - Local Models

    private var modelsTab: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Local models").font(.system(size: 24, weight: .semibold))
            Text("Catalog sequence \(state.catalog?.sequence ?? 1) · signed Ed25519 (\(state.catalog?.keyId ?? "dev")). All inference runs offline inside a network-denied sandbox.")
                .font(.system(size: 12))
                .foregroundStyle(.secondary)

            if let models = state.catalog?.models {
                ForEach(models) { entry in
                    ModelCardView(
                        entry: entry,
                        installed: state.installedModels.first(where: { $0.id == entry.id }),
                        progress: state.activeDownloads[entry.id],
                        busy: state.isBusyModelOp,
                        onDownload: { state.downloadModel(entry.id) },
                        onCancel: { state.cancelDownload() },
                        onImport: { state.importModelPrompt(kind: entry.kind) },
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

            GlassCard {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Primary accent")
                        .font(.system(size: 14, weight: .semibold))
                    Text("Colors primary action buttons and the recording indicator. Independent of Light and Dark; standard controls keep your macOS accent.")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)

                    Picker("Primary accent", selection: Binding(
                        get: { state.appSettings.accent },
                        set: { state.setAccent($0) }
                    )) {
                        ForEach(AccentPreference.allCases) { accent in
                            Text(accent.displayName).tag(accent)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(maxWidth: 360)

                    HStack(spacing: 14) {
                        ForEach(AccentPreference.allCases) { accent in
                            let palette = accent.palette(isDark: (state.effectiveColorScheme ?? .dark) == .dark)
                            HStack(spacing: 6) {
                                Circle()
                                    .fill(palette.primaryFill)
                                    .frame(width: 12, height: 12)
                                Circle()
                                    .fill(accent.indicatorWave)
                                    .frame(width: 12, height: 12)
                                Text(accent.displayName)
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(state.appSettings.accent == accent ? .primary : .secondary)
                            }
                        }
                    }
                    .accessibilityHidden(true)
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Window glass theme")
                        .font(.system(size: 14, weight: .semibold))

                    Picker("Theme", selection: Binding(
                        get: { state.appSettings.theme },
                        set: { theme in
                            var next = state.appSettings
                            next.theme = theme
                            state.saveAppSettings(next)
                        }
                    )) {
                        ForEach(ThemePreference.allCases) { theme in
                            Text("\(theme.displayName) — \(theme.description)").tag(theme)
                        }
                    }
                    .pickerStyle(.radioGroup)
                }
            }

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
                                .foregroundStyle(.secondary)
                        }
                    }
                    if state.osReduceMotion {
                        Text("macOS Reduce Motion is currently enabled, so motion is paused automatically.")
                            .font(.system(size: 11.5))
                            .foregroundStyle(.secondary)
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
                        .foregroundStyle(.secondary)
                    Text("Local data folder: \(state.dataDir)")
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(.secondary)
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
                                .foregroundStyle(.secondary)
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
                            .foregroundStyle(.secondary)
                        if state.appSettings.historyRetention == nil && state.appSettings.saveHistory {
                            Text("Existing opted-in history is kept unchanged; nothing was purged by the update.")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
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
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    if state.appSettings.latencyDiagnostics {
                        HStack {
                            Text("Stored locally in this app's data folder.")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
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
                        .foregroundStyle(.secondary)

                    ForEach(state.glossary.entries) { entry in
                        HStack {
                            Text(entry.term).font(.system(size: 13, weight: .medium))
                            if let note = entry.note, !note.isEmpty {
                                Text("· \(note)").font(.system(size: 12)).foregroundStyle(.secondary)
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

struct ModelCardView: View {
    let entry: ModelEntry
    let installed: InstalledModel?
    let progress: DownloadProgressEvent?
    let busy: Bool
    let onDownload: () -> Void
    let onCancel: () -> Void
    let onImport: () -> Void
    let onVerify: () -> Void
    let onRollback: () -> Void
    let onRemove: () -> Void

    var body: some View {
        GlassCard {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 8) {
                            Text(entry.displayName)
                                .font(.system(size: 14.5, weight: .semibold))
                            StatusBadge(
                                text: installed != nil ? "Offline ready" : (entry.kind == "speech" ? "Required" : "Optional"),
                                tone: installed != nil ? .ok : (entry.kind == "speech" ? .warn : .neutral)
                            )
                        }
                        Text("\(formatBytes(entry.downloadSizeBytes)) · \(entry.licenseName) · v\(entry.modelVersion)")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                }

                if let desc = entry.description {
                    Text(desc)
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                }

                if let progress {
                    VStack(alignment: .leading, spacing: 4) {
                        let total = Double(progress.totalBytes ?? entry.downloadSizeBytes)
                        let done = Double(progress.bytesDownloaded ?? 0)
                        ProgressView(value: total > 0 ? min(1.0, done / total) : 0)
                        HStack {
                            Text("\(progress.state.capitalized): \(formatBytes(progress.bytesDownloaded ?? 0)) / \(formatBytes(progress.totalBytes ?? entry.downloadSizeBytes))")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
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
                            Button("Import local file…", action: onImport)
                                .controlSize(.small)
                                .disabled(busy)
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
