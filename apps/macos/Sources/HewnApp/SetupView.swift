import SwiftUI

struct SetupView: View {
    @ObservedObject var state: AppState
    @State private var step: Int = 0

    private let steps = ["Welcome", "Permissions", "Local models", "Try it"]

    var body: some View {
        VStack(spacing: 0) {
            // Top step indicator sitting cleanly inside the native glass window.
            HStack(spacing: 16) {
                HStack(spacing: 8) {
                    BrandMark(size: 22)
                    Text("Hewn")
                        .font(.system(size: 14, weight: .semibold))
                }

                Spacer()

                HStack(spacing: 10) {
                    ForEach(0..<steps.count, id: \.self) { i in
                        Button {
                            step = i
                        } label: {
                            HStack(spacing: 6) {
                                Text("\(i + 1)")
                                    .font(.system(size: 11, weight: .bold))
                                    .frame(width: 19, height: 19)
                                    .background(
                                        i == step ? Color.accentColor : Color.primary.opacity(0.10),
                                        in: Circle()
                                    )
                                    .foregroundStyle(i == step ? Color.white : .secondary)
                                Text(steps[i])
                                    .font(.system(size: 12, weight: i == step ? .semibold : .regular))
                                    .foregroundStyle(i == step ? .primary : .secondary)
                            }
                        }
                        .buttonStyle(.plain)
                    }
                }

                Spacer()

                Button("Skip setup") {
                    state.completeOnboarding()
                }
                .buttonStyle(.link)
                .font(.system(size: 12.5))
            }
            .padding(.leading, 84) // Clears native macOS traffic lights
            .padding(.trailing, 24)
            .padding(.vertical, 14)

            Divider().opacity(0.5)

            ScrollView {
                Group {
                    switch step {
                    case 0: welcomeStep
                    case 1: permissionsStep
                    case 2: modelsStep
                    default: tryItStep
                    }
                }
                .frame(maxWidth: 760)
                .padding(.horizontal, 36)
                .padding(.vertical, 34)
                .frame(maxWidth: .infinity)
            }

            Divider().opacity(0.5)

            HStack {
                if step > 0 {
                    Button("Back") { step -= 1 }
                        .controlSize(.large)
                }
                Spacer()
                if step < steps.count - 1 {
                    Button(step == 0 ? "Set up Hewn" : "Continue") {
                        step += 1
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                } else {
                    Button("Open Hewn") {
                        state.completeOnboarding()
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                }
            }
            .padding(.horizontal, 28)
            .padding(.vertical, 14)
        }
    }

    private var welcomeStep: some View {
        HStack(spacing: 40) {
            VStack(alignment: .leading, spacing: 14) {
                Text("LOCAL DICTATION")
                    .font(.system(size: 11, weight: .bold))
                    .tracking(1.2)
                    .foregroundStyle(Color.accentColor)

                Text("Dictate on your Mac")
                    .font(.system(size: 32, weight: .semibold))
                    .tracking(-0.6)

                Text("Hold Option in any app, speak, and release. Hewn transcribes locally on this Mac and inserts text at your cursor with no cloud calls.")
                    .font(.system(size: 14.5))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                HStack(spacing: 12) {
                    Button("Set up Hewn") { step = 1 }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                    Button("I'll set it up later") { state.completeOnboarding() }
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                }
                .padding(.top, 6)
            }

            GlassCard(cornerRadius: 20) {
                VStack(spacing: 18) {
                    BrandMark(size: 64)
                    HStack(spacing: 10) {
                        KeyCap(text: "⌥ Option")
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Hold to talk")
                                .font(.system(size: 13, weight: .semibold))
                            Text("Release to paste · Esc cancels")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    Text("Private on-device speech & transliteration.")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 14)
                .padding(.horizontal, 12)
            }
            .frame(width: 280)
        }
        .padding(.top, 36)
    }

    private var permissionsStep: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Permissions")
                    .font(.system(size: 26, weight: .semibold))
                Text("Hewn only requests the macOS permissions needed for local dictation, the Option shortcut, and safe pasting.")
                    .foregroundStyle(.secondary)
            }

            permissionRow(
                icon: "mic.fill",
                title: "Microphone",
                detail: "Captures your voice while you hold Option. Audio is written to a private temporary local WAV for transcription and deleted immediately after.",
                statusText: state.permissions.microphone == .granted ? "Granted" : (state.permissions.microphone == .denied ? "Denied" : "Not granted"),
                tone: state.permissions.microphone == .granted ? .ok : .warn,
                primaryTitle: state.permissions.microphone == .granted ? nil : "Allow microphone",
                primaryAction: { Task { await state.requestMicrophonePermission() } },
                settingsAction: { Permissions.openMicrophoneSettings() }
            )

            permissionRow(
                icon: "hand.point.up.left.fill",
                title: "Accessibility",
                detail: "Verifies the focused field and caret before pasting once. Without it, Hewn copies the transcript for manual ⌘V.",
                statusText: state.permissions.accessibility ? "Granted" : "Off",
                tone: state.permissions.accessibility ? .ok : .warn,
                primaryTitle: state.permissions.accessibility ? nil : "Allow Accessibility",
                primaryAction: { state.requestAccessibilityPermission() },
                settingsAction: { Permissions.openAccessibilitySettings() }
            )

            permissionRow(
                icon: "keyboard.fill",
                title: "Input Monitoring",
                detail: "Lets Hewn detect holding and releasing Option alone in other apps. Option key combinations pass through untouched.",
                statusText: state.permissions.inputMonitoring ? "Granted" : "Off",
                tone: state.permissions.inputMonitoring ? .ok : .warn,
                primaryTitle: state.permissions.inputMonitoring ? nil : "Enable Option shortcut",
                primaryAction: { state.enableOptionShortcut() },
                settingsAction: { Permissions.openInputMonitoringSettings() }
            )

            HStack {
                Spacer()
                Button("Re-check permissions") { state.refreshPermissions() }
            }
        }
    }

    private func permissionRow(
        icon: String,
        title: String,
        detail: String,
        statusText: String,
        tone: StatusBadge.Tone,
        primaryTitle: String?,
        primaryAction: @escaping () -> Void,
        settingsAction: @escaping () -> Void
    ) -> some View {
        GlassCard {
            HStack(alignment: .top, spacing: 14) {
                Image(systemName: icon)
                    .font(.system(size: 16))
                    .frame(width: 34, height: 34)
                    .background(Color.accentColor.opacity(0.14), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                    .foregroundStyle(Color.accentColor)

                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Text(title).font(.system(size: 14.5, weight: .semibold))
                        StatusBadge(text: statusText, tone: tone)
                    }
                    Text(detail)
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)

                    HStack(spacing: 10) {
                        if let primaryTitle {
                            Button(primaryTitle, action: primaryAction)
                                .buttonStyle(.borderedProminent)
                                .controlSize(.small)
                        }
                        Button("Open System Settings", action: settingsAction)
                            .buttonStyle(.link)
                            .font(.system(size: 12))
                    }
                    .padding(.top, 4)
                }
                Spacer()
            }
        }
    }

    private var modelsStep: some View {
        VStack(alignment: .leading, spacing: 18) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Local models")
                    .font(.system(size: 26, weight: .semibold))
                Text("Speech and rewrites run on this device. Nothing downloads until you click Download.")
                    .foregroundStyle(.secondary)
            }

            if let models = state.catalog?.models {
                ForEach(models) { entry in
                    let installed = state.installedModels.first(where: { $0.id == entry.id })
                    let progress = state.activeDownloads[entry.id]
                    ModelCardView(
                        entry: entry,
                        installed: installed,
                        progress: progress,
                        busy: state.isBusyModelOp,
                        onDownload: { state.downloadModel(entry.id) },
                        onCancel: { state.cancelDownload() },
                        onImport: { state.importModelPrompt(kind: entry.kind) },
                        onVerify: { state.verifyModel(entry.id) },
                        onRollback: { state.rollbackModel(entry.id) },
                        onRemove: { state.removeModel(entry.id) }
                    )
                }
            } else {
                GlassCard {
                    Text("Model catalog unavailable.")
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private var tryItStep: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Ready to dictate")
                    .font(.system(size: 26, weight: .semibold))
                Text("Place your cursor in TextEdit, Notes, or any text field. Hold Option, speak, and release.")
                    .foregroundStyle(.secondary)
            }

            GlassCard {
                HStack(spacing: 16) {
                    KeyCap(text: "⌥ Option")
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Hold to speak · Release to paste")
                            .font(.system(size: 14, weight: .semibold))
                        Text("Press Esc while recording or transcribing to cancel.")
                            .font(.system(size: 12.5))
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    StatusBadge(
                        text: state.hotkeyActive ? "Shortcut active" : "Needs Input Monitoring",
                        tone: state.hotkeyActive ? .ok : .warn
                    )
                }
            }

            GlassCard {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Test offline Hinglish rendering")
                        .font(.system(size: 13.5, weight: .semibold))
                    TextField("Enter a sample sentence", text: $state.typedInput)
                        .textFieldStyle(.roundedBorder)
                    HStack {
                        Text("Current Hindi script: \(state.preferences.hiScript.label(for: .hi))")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button("Run in Review") {
                            state.completeOnboarding()
                            state.runTypedPreview()
                        }
                    }
                }
            }
        }
    }
}
