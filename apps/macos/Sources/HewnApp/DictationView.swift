import SwiftUI

struct DictationView: View {
    @ObservedObject var state: AppState

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                header
                shortcutHero
                if let receipt = state.activeSession?.receipt {
                    receiptBanner(receipt)
                } else if let session = state.activeSession,
                          session.stage == .error,
                          let message = session.errorMessage,
                          !message.isEmpty {
                    sessionNotice(message)
                } else if state.activeSession?.stage == .cancelled {
                    sessionNotice("Dictation cancelled. Nothing was inserted or saved.")
                }
                statusGrid
                typedTester
                if state.appSettings.saveHistory {
                    historyPanel
                }
            }
            .frame(maxWidth: 820, alignment: .leading)
            .padding(.horizontal, 28)
            .padding(.vertical, 24)
        }
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Dictation")
                    .font(.system(size: 28, weight: .semibold))
                    .tracking(-0.5)
                Text("Hold Option, speak, and release to paste locally at your cursor. Double-tap Option for hands-free.")
                    .font(.system(size: 14))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
            if state.activeSession != nil {
                Button("Open Review") {
                    state.destination = .review
                }
                .controlSize(.small)
            }
        }
    }

    private var shortcutHero: some View {
        GlassCard(cornerRadius: 16) {
            HStack(spacing: 18) {
                PixelSwarmView(
                    mode: heroSwarmMode,
                    reduceMotion: state.effectiveReduceMotion,
                    size: 46
                )

                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 8) {
                        KeyCap(text: "⌥ Option")
                        Text(heroTitle)
                            .font(.system(size: 15, weight: .semibold))
                        if !state.hotkeyActive {
                            StatusBadge(text: "Inactive", tone: .warn)
                        }
                        if state.isHandsFreeRecording {
                            StatusBadge(text: "Hands-free", tone: .accent)
                        }
                    }
                    Text("Hold Option, speak, and release to paste. Double-tap Option for hands-free; one clean Option tap or Esc finishes or cancels.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Spacer()

                if state.activeSession?.stage == .recording {
                    Button("Stop & transcribe") {
                        state.stopAndProcessDictation()
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(.red)
                } else {
                    HewnPrimaryButton("Start dictation") {
                        state.startDictation(triggerMode: "toggle")
                    }
                }
            }
        }
    }

    private var heroTitle: String {
        guard state.activeSession?.stage == .recording else { return "Hold to talk" }
        return state.isHandsFreeRecording ? "Hands-free listening…" : "Listening…"
    }

    private func sessionNotice(_ message: String) -> some View {
        GlassCard(cornerRadius: 12) {
            HStack(alignment: .top, spacing: 12) {
                StatusBadge(text: "Dictation", tone: .warn)
                Text(message)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer()
                if state.settingsTab != .privacy {
                    Button("Open Privacy") {
                        state.settingsTab = .privacy
                        state.destination = .settings
                    }
                    .controlSize(.small)
                }
            }
        }
    }

    private var heroSwarmMode: PixelSwarmView.Mode {
        guard let stage = state.activeSession?.stage else { return .idle }
        switch stage {
        case .recording: return .listening(level: state.effectiveReduceMotion ? 0 : state.audioLevel)
        case .transcribing, .rendering, .inserting: return .resolving
        case .ready:
            if state.activeSession?.receipt?.pasted == true { return .confirmedCheck }
            if state.activeSession?.receipt?.outcome == .unconfirmed { return .unconfirmed }
            return .copied
        case .error: return state.activeSession?.receipt?.outcome == .unconfirmed ? .unconfirmed : .error
        case .cancelled: return .cancelled
        default: return .idle
        }
    }

    private func receiptBanner(_ receipt: DeliveryReceipt) -> some View {
        let tone: StatusBadge.Tone = receipt.pasted ? .ok : (receipt.outcome == .unconfirmed ? .warn : (receipt.outcome == .manualOnly ? .error : .accent))
        return GlassCard(cornerRadius: 12) {
            HStack(alignment: .top, spacing: 12) {
                StatusBadge(
                    text: receipt.pasted ? "Inserted" : (receipt.outcome == .unconfirmed ? "Unconfirmed" : (receipt.copiedToClipboard ? "Copied" : "Manual")),
                    tone: tone
                )
                VStack(alignment: .leading, spacing: 3) {
                    Text(receipt.headline)
                        .font(.system(size: 13.5, weight: .semibold))
                    Text(receipt.detail)
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                if let text = state.activeSession?.renderResult?.renderedText, !text.isEmpty {
                    Button("Copy") { state.copyTextExplicit(text) }
                        .controlSize(.small)
                }
            }
        }
    }

    private var statusGrid: some View {
        GlassCard {
            VStack(spacing: 0) {
                statusRow(
                    title: "Output",
                    value: outputStatusSummary(
                        spoken: state.preferences.spokenLanguage,
                        mode: effectiveOutputMode(for: state.preferences)
                    ),
                    badge: nil,
                    actionTitle: "Languages",
                    action: {
                        state.settingsTab = .languages
                        state.destination = .settings
                    }
                )
                Divider().opacity(0.45)
                statusRow(
                    title: "Speech model",
                    value: state.speechModelInstalled?.displayName ?? "Not installed",
                    badge: state.speechModelInstalled != nil ? ("Offline ready", .ok) : ("Required", .warn),
                    actionTitle: "Local models",
                    action: {
                        state.settingsTab = .models
                        state.destination = .settings
                    }
                )
                Divider().opacity(0.45)
                statusRow(
                    title: "Local rewrites",
                    value: state.appSettings.rewriteEnabled ? (state.rewriteModelInstalled?.displayName ?? "Enabled (no model)") : "Off (optional)",
                    badge: state.appSettings.rewriteEnabled ? ("Review required", .accent) : nil,
                    actionTitle: "Configure",
                    action: {
                        state.settingsTab = .models
                        state.destination = .settings
                    }
                )
                Divider().opacity(0.45)
                statusRow(
                    title: "Microphone",
                    value: "Writes a temporary local WAV during transcription, then deletes it.",
                    badge: state.permissions.microphone == .granted ? ("Granted", .ok) : ("Needed", .warn),
                    actionTitle: state.permissions.microphone == .granted ? nil : "Allow",
                    action: { Task { await state.requestMicrophonePermission() } }
                )
                Divider().opacity(0.45)
                statusRow(
                    title: "Accessibility",
                    value: state.permissions.accessibility ? "Safe cursor verification & ⌘V enabled." : "Falls back to clipboard copy until enabled.",
                    badge: state.permissions.accessibility ? ("Granted", .ok) : ("Fallback", .neutral),
                    actionTitle: state.permissions.accessibility ? nil : "Allow",
                    action: { state.requestAccessibilityPermission() }
                )
                Divider().opacity(0.45)
                statusRow(
                    title: "Option shortcut",
                    value: state.hotkeyActive ? "Global hold and double-tap listener running." : "Allow Input Monitoring to detect Option in other apps.",
                    badge: state.hotkeyActive ? ("Active", .ok) : ("Inactive", .warn),
                    actionTitle: state.hotkeyActive ? nil : "Enable",
                    action: { state.enableOptionShortcut() }
                )
            }
        }
    }

    private func statusRow(
        title: String,
        value: String,
        badge: (String, StatusBadge.Tone)?,
        actionTitle: String?,
        action: @escaping () -> Void
    ) -> some View {
        HStack(spacing: 12) {
            Text(title)
                .font(.system(size: 13, weight: .semibold))
                .frame(width: 118, alignment: .leading)
            Text(value)
                .font(.system(size: 12.5))
                .foregroundStyle(.secondary)
                .lineLimit(2)
            Spacer()
            if let badge {
                StatusBadge(text: badge.0, tone: badge.1)
            }
            if let actionTitle {
                Button(actionTitle, action: action)
                    .controlSize(.small)
            }
        }
        .padding(.vertical, 10)
    }

    private var typedTester: some View {
        GlassCard {
            VStack(alignment: .leading, spacing: 10) {
                Text("Offline renderer test")
                    .font(.system(size: 13.5, weight: .semibold))
                Text("Exercise Hewn's real local Rust renderer and Review view without using the microphone.")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                HStack(spacing: 10) {
                    TextField("Type a sentence…", text: $state.typedInput)
                        .textFieldStyle(.roundedBorder)
                    Button("Render & Review") {
                        state.runTypedPreview()
                    }
                    .controlSize(.regular)
                }
            }
        }
    }

    private var historyPanel: some View {
        GlassCard {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text("Local history")
                        .font(.system(size: 13.5, weight: .semibold))
                    Spacer()
                    if !state.history.isEmpty {
                        Button("Clear") { state.clearHistory() }
                            .controlSize(.small)
                    }
                }
                if state.history.isEmpty {
                    Text("No saved dictations yet.")
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(state.history.prefix(20)) { entry in
                        HStack(alignment: .top, spacing: 10) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(entry.text)
                                    .font(.system(size: 13))
                                    .textSelection(.enabled)
                                HStack(spacing: 6) {
                                    if let app = entry.appName, !app.isEmpty {
                                        Text(app)
                                    }
                                    Text(Date(timeIntervalSince1970: TimeInterval(entry.createdAtUnix)), style: .relative)
                                }
                                .font(.system(size: 11))
                                .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button("Copy") { state.copyTextExplicit(entry.text) }
                                .controlSize(.small)
                        }
                        if entry.id != state.history.prefix(20).last?.id {
                            Divider().opacity(0.4)
                        }
                    }
                }
            }
        }
    }
}
