import SwiftUI

/// Dictation home. The quill sits above the current status and primary action.
/// Language stays directly at hand; healthy setup details and typed testing tuck quietly
/// below, while problems, errors, receipts, and copy fallback stay in plain view.
struct DictationView: View {
    @ObservedObject var state: AppState

    @Environment(\.hewnAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    @Environment(\.accessibilityReduceTransparency) private var solidSurfaces
    @State private var scrollProgress: CGFloat = 0
    private var scrolled: Bool { scrollProgress > 0.01 }
    @State private var showSetupDetails = false
    @State private var showTypedTest = false

    var body: some View {
        GeometryReader { proxy in
            let layout = HomeLayout(paneWidth: proxy.size.width)
            let readiness = readinessItems

            ScrollView {
                Group {
                    if layout.wide {
                        HStack(alignment: .top, spacing: 36) {
                            primary(layout)
                            controls(layout, readiness)
                                .padding(22)
                                .frame(width: 360)
                                .background {
                                    if solidSurfaces {
                                        RoundedRectangle(cornerRadius: 20).fill(Color(nsColor: .controlBackgroundColor))
                                    } else {
                                        RoundedRectangle(cornerRadius: 20).fill(.thinMaterial)
                                    }
                                }
                                .overlay(RoundedRectangle(cornerRadius: 20).strokeBorder(Color.primary.opacity(0.13)))
                                .padding(.top, 54)
                        }
                    } else {
                        VStack(alignment: .leading, spacing: 22) {
                            primary(layout)
                            hairline
                            controls(layout, readiness)
                        }
                    }
                }
                .frame(width: layout.totalWidth, alignment: .leading)
                .padding(.top, layout.wide ? max(68, min(196, (proxy.size.height - 420) * 0.38)) : 54)
                .padding(.bottom, 28)
                .frame(maxWidth: .infinity)
                .background(GeometryReader { content in
                    Color.clear.preference(key: HomeScrollKey.self,
                        value: min(1, max(0, -content.frame(in: .named("homePane")).minY / max(1, content.size.height - proxy.size.height))))
                })
            }
            .coordinateSpace(name: "homePane")
            .onPreferenceChange(HomeScrollKey.self) { scrollProgress = $0 }
            .overlay(alignment: .topTrailing) {
                if !solidSurfaces && !state.effectiveReduceMotion {
                    LinearGradient(colors: [.clear, accent.theme.ink(colorScheme == .dark).opacity(0.7), .clear], startPoint: .top, endPoint: .bottom)
                        .frame(width: 2, height: 98)
                        .shadow(color: accent.theme.ink(colorScheme == .dark).opacity(0.5), radius: 7)
                        .offset(x: -13, y: 58 + (0.18 + 0.82 * scrollProgress) * max(0, proxy.size.height - 162))
                        .animation(.easeOut(duration: 0.16), value: scrollProgress)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
            .overlay(alignment: .top) {
                navigation
                    .frame(width: layout.totalWidth, height: 46)
                    .frame(maxWidth: .infinity)
                    .background {
                        if scrolled {
                            if solidSurfaces { Color(nsColor: .windowBackgroundColor) }
                            else { Rectangle().fill(.ultraThinMaterial) }
                        }
                    }
                    .overlay(alignment: .bottom) { if scrolled { hairline } }
                    .animation(state.effectiveReduceMotion ? nil : .easeOut(duration: 0.18), value: scrolled)
            }
        }
    }

    private func primary(_ layout: HomeLayout) -> some View {
        VStack(spacing: 0) {
            hero(layout)
            actionRow.padding(.top, 20)
            notice
        }
        .frame(width: layout.contentWidth, alignment: .leading)
    }

    private func controls(_ layout: HomeLayout, _ readiness: ReadinessSummary) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            languageRow(layout)
            if !showSetupDetails && !readiness.attention.isEmpty {
                attentionSection(readiness.attention).padding(.top, 20)
            }
            hairline.padding(.top, 20)
            setupDisclosure(readiness)
            hairline
            typedTestDisclosure
        }
    }

    // MARK: - Top navigation

    private var navigation: some View {
        HStack(spacing: 18) {
            Spacer(minLength: 0)
            if state.activeSession != nil {
                Button("Open Review") { state.destination = .review }
            }
            Button("History") { state.destination = .history }
        }
        .buttonStyle(QuillControlStyle())
        .font(.system(size: 13))
    }

    // MARK: - Hero

    private func hero(_ layout: HomeLayout) -> some View {
        VStack(spacing: 16) {
            QuillWaveform(
                pose: pose,
                ink: accent.theme.ink(colorScheme == .dark),
                reduceMotion: state.effectiveReduceMotion,
                voiceLevel: { state.indicatorSample(at: $0).current }
            )
            .animation(
                state.effectiveReduceMotion ? nil : .spring(response: 0.55, dampingFraction: 0.82),
                value: pose
            )
            .frame(width: layout.contentWidth * 0.92, height: layout.heroHeight)
            .shadow(color: accent.theme.ink(colorScheme == .dark).opacity(0.15), radius: 15)
            .accessibilityHidden(true)

            Text(headlineLines.joined(separator: " "))
                .font(HewnTypography.display(layout.headlineSize))
                .tracking(-0.7)
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
        }
    }

    // MARK: - Primary action & shortcut

    @ViewBuilder
    private var actionRow: some View {
        VStack(spacing: 14) {
            actionButtons
            shortcutSummary
        }
    }

    @ViewBuilder
    private var actionButtons: some View {
        HStack(spacing: 10) {
            if isRecording {
                Button("Stop & transcribe") {
                    state.stopAndProcessDictation()
                }
                .buttonStyle(GlassButtonStyle(recording: true))
                .tint(.red)
                .controlSize(.large)
                .fixedSize()
            } else {
                HewnPrimaryButton("Start dictation") {
                    state.startDictation(triggerMode: "toggle")
                }
                .controlSize(.large)
                .disabled(isWriting)
                .fixedSize()
                // Esc needs a permission that some people do not give, and the large speech
                // model can take minutes on a slow Mac.
                if state.activeSession?.stage == .transcribing {
                    Button("Cancel") { state.cancelActiveDictation() }
                        .controlSize(.large)
                        .fixedSize()
                }
            }
        }
    }

    @ViewBuilder
    private var shortcutSummary: some View {
        if !isRecording && !isWriting && state.hotkeyActive {
            HStack(spacing: 8) {
                KeyCap(text: "Option")
                Text("Hold to speak · Double-tap for hands-free")
                    .font(.system(size: 13))
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Hold Option to speak, release to finish. Double-tap for hands-free. Escape cancels.")
            .help("Release Option to finish. Press Escape to cancel.")
        } else {
            Text(guidance)
                .font(.system(size: 13))
                .lineSpacing(2)
                .quietInk()
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 420, alignment: .leading)
        }
    }

    // MARK: - Session state

    private var isRecording: Bool {
        state.activeSession?.stage == .recording
    }

    private var isWriting: Bool {
        switch state.activeSession?.stage {
        case .transcribing, .rendering, .inserting: return true
        default: return false
        }
    }

    private var pose: QuillWaveform.Pose {
        if isRecording { return .listening }
        if isWriting { return .writing }
        if let receipt = state.activeSession?.receipt {
            return receipt.outcome == .manualOnly ? .folded : .open
        }
        switch state.activeSession?.stage {
        case .error, .cancelled: return .folded
        default: return .open
        }
    }

    private var headlineLines: [String] {
        if isRecording {
            return state.isHandsFreeRecording ? ["Listening,", "hands-free."] : ["Listening."]
        }
        if isWriting { return ["Writing", "it down."] }
        if let receipt = state.activeSession?.receipt {
            if receipt.pasted { return ["Inserted."] }
            if receipt.outcome == .unconfirmed { return ["Check", "the field."] }
            return receipt.copiedToClipboard ? ["Copied."] : ["Not pasted."]
        }
        switch state.activeSession?.stage {
        case .error: return ["Dictation", "stopped."]
        case .cancelled: return ["Cancelled."]
        default: return ["Ready to listen."]
        }
    }

    private var guidance: String {
        if isRecording {
            guard state.hotkeyActive else { return "Click Stop when you finish speaking." }
            if state.isHandsFreeRecording {
                return "Tap Option once to finish · Esc cancels."
            }
            if state.activeSession?.triggerMode == "hold" {
                return "Release Option to finish · Esc cancels."
            }
            return "Click Stop when you finish speaking · Esc cancels."
        }
        if isWriting { return "Working on this Mac." }
        return "Turn on the Option shortcut below to dictate in any app."
    }

    // MARK: - Receipts and errors

    @ViewBuilder
    private var notice: some View {
        let isDark = colorScheme == .dark
        if let receipt = state.activeSession?.receipt {
            // Keep a renderer warning visible after the paste instead of hiding it in Review.
            let warning = state.activeSession?.renderResult?.warnings.first?.message
            let message = [receipt.detail, warning].compactMap { $0 }.joined(separator: " ")
            let tone: Color = {
                if warning != nil || receipt.outcome == .unconfirmed {
                    return HewnPalette.cautionInk(isDark: isDark)
                }
                if receipt.pasted {
                    return HewnPalette.positiveInk(isDark: isDark)
                }
                return Color.secondary
            }()
            noticeRow(title: receipt.headline, message: message, stripe: tone) {
                if let text = state.activeSession?.renderResult?.renderedText, !text.isEmpty {
                    Button("Copy") { state.copyTextExplicit(text) }
                        .accessibilityLabel("Copy transcript")
                }
            }
        } else if let session = state.activeSession,
                  session.stage == .error,
                  let message = session.errorMessage,
                  !message.isEmpty {
            noticeRow(title: nil, message: message, stripe: HewnPalette.errorInk(isDark: isDark)) {
                privacyButton
            }
        } else if state.activeSession?.stage == .cancelled {
            noticeRow(title: nil, message: "Nothing was inserted or saved.", stripe: Color.secondary) {
                privacyButton
            }
        }
    }

    private var privacyButton: some View {
        Button("Open Privacy") {
            state.settingsTab = .privacy
            state.destination = .settings
        }
    }

    private func noticeRow<Action: View>(
        title: String?,
        message: String,
        stripe: Color,
        @ViewBuilder action: () -> Action
    ) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 14) {
            VStack(alignment: .leading, spacing: 3) {
                if let title {
                    Text(title)
                        .font(.system(size: 13.5, weight: .semibold))
                }
                Text(message)
                    .font(.system(size: 13))
                    .quietInk(title != nil)
            }
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
            .frame(maxWidth: 540, alignment: .leading)
            Spacer(minLength: 10)
            action()
                .controlSize(.small)
                .fixedSize()
        }
        .padding(.leading, 12)
        .overlay(alignment: .leading) {
            RoundedRectangle(cornerRadius: 1)
                .fill(stripe)
                .frame(width: 2.5)
                .padding(.vertical, 2)
                .accessibilityHidden(true)
        }
        .padding(.top, 18)
    }

    // MARK: - Language

    @ViewBuilder
    private func languageRow(_ layout: HomeLayout) -> some View {
        let mode = effectiveOutputMode(for: state.preferences)
        let outputNote = Text(mode == .plain ? "Same language" : mode.displayName)
            .font(.system(size: 12.5))
            .quietInk()
        let picker = LanguagePicker(
            label: "Spoken language",
            selection: spokenLanguage,
            choices: SpokenLanguage.allCases
        ) { language in
            language.pickerLabel(withLargeModel: state.hasLargeSpeechModel)
        }
        .font(.system(size: 13))
        .frame(maxWidth: 310, alignment: .leading)

        let languagesButton = Button("Languages") {
            state.settingsTab = .languages
            state.destination = .settings
        }
        .buttonStyle(QuillControlStyle())
        .font(.system(size: 12.5))
        .fixedSize()
        .accessibilityLabel("Open language settings")

        if layout.isCompact || layout.wide {
            VStack(alignment: .leading, spacing: 8) {
                picker
                HStack(spacing: 12) {
                    outputNote
                    Spacer(minLength: 0)
                    languagesButton
                }
            }
        } else {
            HStack(alignment: .center, spacing: 16) {
                picker
                outputNote
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 8)
                languagesButton
            }
        }
    }

    private var spokenLanguage: Binding<SpokenLanguage> {
        Binding(
            get: { state.preferences.spokenLanguage },
            set: { language in
                state.selectSpokenLanguage(language)
            }
        )
    }

    // MARK: - Setup readiness

    private struct ReadinessItem: Identifiable {
        let id: String
        let title: String
        let status: String
        let level: ReadinessLevel
        let detail: String
        let actionTitle: String?
        let actionLabel: String
        let action: () -> Void
    }

    private struct ReadinessSummary {
        let all: [ReadinessItem]
        let attention: [ReadinessItem]
        let copyOnly: Bool
    }

    private var readinessItems: ReadinessSummary {
        let speechModel = state.speechModelInstalled
        let rewriteEnabled = state.appSettings.rewriteEnabled
        let rewriteMissing = rewriteEnabled && state.rewriteModelInstalled == nil
        let microphoneGranted = state.permissions.microphone == .granted
        let accessibilityGranted = state.permissions.accessibility

        let all: [ReadinessItem] = [
            ReadinessItem(
                id: "speech",
                title: "Speech model",
                status: speechModel != nil ? "Ready offline" : "Missing",
                level: speechModel != nil ? .ready : .attention,
                detail: speechModel?.displayName ?? "Download a speech model to start dictating.",
                actionTitle: "Models",
                actionLabel: "Open local models for speech",
                action: { openModels() }
            ),
            ReadinessItem(
                id: "microphone",
                title: "Microphone",
                status: microphoneGranted ? "Allowed" : "Needed",
                level: microphoneGranted ? .ready : .attention,
                detail: "Afterquill deletes the temporary recording after transcription.",
                actionTitle: microphoneGranted ? nil : "Allow",
                actionLabel: "Allow microphone",
                action: { Task { await state.requestMicrophonePermission() } }
            ),
            ReadinessItem(
                id: "shortcut",
                title: "Option shortcut",
                status: state.hotkeyActive ? "On" : "Off",
                level: state.hotkeyActive ? .ready : .attention,
                detail: state.hotkeyActive
                    ? "Hold or double-tap Option from any app."
                    : "Turn on to dictate in any app (needs Input Monitoring).",
                actionTitle: state.hotkeyActive ? nil : "Enable",
                actionLabel: "Enable Option shortcut",
                action: { state.enableOptionShortcut() }
            ),
            ReadinessItem(
                id: "accessibility",
                title: "Auto-paste",
                status: accessibilityGranted ? "On" : "Copy only",
                level: accessibilityGranted ? .ready : .optional,
                detail: accessibilityGranted
                    ? "Pastes directly where your cursor is."
                    : "Text is copied for you to paste until you allow Accessibility.",
                actionTitle: accessibilityGranted ? nil : "Allow",
                actionLabel: "Allow Accessibility",
                action: { state.requestAccessibilityPermission() }
            ),
            ReadinessItem(
                id: "rewrites",
                title: "Suggested edits",
                status: rewriteMissing ? "Missing model" : (rewriteEnabled ? "Reviewed before paste" : "Off"),
                level: rewriteMissing ? .attention : (rewriteEnabled ? .ready : .optional),
                detail: rewriteEnabled
                    ? (state.rewriteModelInstalled?.displayName ?? "Turned on, but no edit model is installed.")
                    : "Optional. Suggests edits for you to review.",
                actionTitle: rewriteMissing ? "Models" : "Settings",
                actionLabel: "Configure suggested edits",
                action: {
                    if rewriteMissing { openModels() }
                    else { state.settingsTab = .dictation; state.destination = .settings }
                }
            )
        ]

        let attention = all.filter { $0.level == .attention }
        return ReadinessSummary(all: all, attention: attention, copyOnly: !accessibilityGranted)
    }

    private func attentionSection(_ items: [ReadinessItem]) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(items) { item in
                readinessRow(item, prominent: true)
            }
        }
    }

    private func setupDisclosure(_ readiness: ReadinessSummary) -> some View {
        let isDark = colorScheme == .dark
        let summary: String = {
            if !readiness.attention.isEmpty {
                let count = readiness.attention.count
                return count == 1 ? "1 item needs attention" : "\(count) items need attention"
            }
            return readiness.copyOnly ? "Ready · Copy only" : "All ready"
        }()

        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Button {
                    withAnimation(state.effectiveReduceMotion ? nil : .easeOut(duration: 0.16)) {
                        showSetupDetails.toggle()
                    }
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "chevron.right")
                            .font(.system(size: 10, weight: .semibold))
                            .rotationEffect(.degrees(showSetupDetails ? 90 : 0))
                            .frame(width: 12)
                            .quietInk()
                            .accessibilityHidden(true)
                        Text("Setup")
                            .font(.system(size: 13, weight: .medium))
                        Text(summary)
                            .font(.system(size: 12.5))
                            .foregroundStyle(
                                readiness.attention.isEmpty
                                    ? HewnPalette.secondaryInk(isDark: isDark, increasedContrast: contrast == .increased)
                                    : HewnPalette.cautionInk(isDark: isDark)
                            )
                        Spacer(minLength: 0)
                    }
                    .padding(.vertical, 12)
                    .contentShape(Rectangle())
                }
                .buttonStyle(QuillControlStyle())
                .accessibilityLabel("Setup details, \(summary)")
                .accessibilityValue(showSetupDetails ? "Expanded" : "Collapsed")

                if readiness.copyOnly && !showSetupDetails {
                    Button("Allow auto-paste") {
                        state.requestAccessibilityPermission()
                    }
                    .controlSize(.small)
                    .fixedSize()
                    .accessibilityLabel("Allow Accessibility for automatic pasting")
                }
            }

            if showSetupDetails {
                VStack(alignment: .leading, spacing: 14) {
                    ForEach(readiness.all) { item in
                        readinessRow(item, prominent: false)
                    }
                }
                .padding(.leading, 20)
                .padding(.top, 2)
                .padding(.bottom, 16)
            }
        }
    }

    private func openModels() {
        state.settingsTab = .models
        state.destination = .settings
    }

    private enum ReadinessLevel {
        case ready, attention, optional

        var symbol: String {
            switch self {
            case .ready: return "checkmark"
            case .attention: return "exclamationmark.triangle.fill"
            case .optional: return "minus"
            }
        }
    }

    private func readinessRow(_ item: ReadinessItem, prominent: Bool) -> some View {
        let isDark = colorScheme == .dark
        return HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: item.level.symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(
                    item.level == .attention
                        ? HewnPalette.cautionInk(isDark: isDark)
                        : (item.level == .ready ? HewnPalette.positiveInk(isDark: isDark) : Color.secondary)
                )
                .frame(width: 14)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(item.title)
                        .font(.system(size: 13, weight: .semibold))
                    Text(item.status)
                        .font(.system(size: 12.5, weight: prominent ? .semibold : .regular))
                        .foregroundStyle(
                            prominent
                                ? HewnPalette.cautionInk(isDark: isDark)
                                : HewnPalette.secondaryInk(isDark: isDark, increasedContrast: contrast == .increased)
                        )
                }
                Text(item.detail)
                    .font(.system(size: 12.5))
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 12)
            if let actionTitle = item.actionTitle {
                Button(actionTitle, action: item.action)
                    .controlSize(.small)
                    .fixedSize()
                    .accessibilityLabel(item.actionLabel)
            }
        }
    }

    // MARK: - Typed test (progressive disclosure)

    private var typedTestDisclosure: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(state.effectiveReduceMotion ? nil : .easeOut(duration: 0.16)) {
                    showTypedTest.toggle()
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 10, weight: .semibold))
                        .rotationEffect(.degrees(showTypedTest ? 90 : 0))
                        .frame(width: 12)
                        .quietInk()
                        .accessibilityHidden(true)
                    Text("Test with typed text")
                        .font(.system(size: 13, weight: .medium))
                    Spacer(minLength: 0)
                }
                .padding(.vertical, 12)
                .contentShape(Rectangle())
            }
            .buttonStyle(QuillControlStyle())
            .accessibilityLabel("Test with typed text")
            .accessibilityValue(showTypedTest ? "Expanded" : "Collapsed")

            if showTypedTest {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Type a sentence to see how Afterquill formats it, without the microphone.")
                        .font(.system(size: 12.5))
                        .quietInk()
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 10) {
                        TextField("Type a sentence…", text: $state.typedInput)
                            .textFieldStyle(.roundedBorder)
                            .onSubmit { state.runTypedPreview() }
                            .accessibilityLabel("Test sentence")
                        Button("Preview") { state.runTypedPreview() }
                            .fixedSize()
                            .disabled(typedInputIsEmpty)
                            .accessibilityLabel("Preview and review typed sentence")
                    }
                }
                .padding(.leading, 20)
                .padding(.top, 2)
                .padding(.bottom, 16)
            }
        }
    }

    private var typedInputIsEmpty: Bool {
        state.typedInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    // MARK: - Helpers

    private var hairline: some View {
        Rectangle()
            .fill(HewnPalette.rule(isDark: colorScheme == .dark, increasedContrast: contrast == .increased))
            .frame(height: contrast == .increased ? 1 : 0.5)
            .accessibilityHidden(true)
    }
}

private struct HomeScrollKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

private struct HomeLayout {
    let totalWidth: CGFloat
    let wide: Bool
    let contentWidth: CGFloat
    let isCompact: Bool
    let heroHeight: CGFloat
    let headlineSize: CGFloat

    init(paneWidth: CGFloat) {
        let margin: CGFloat = paneWidth < 680 ? 26 : 44
        totalWidth = min(1280, max(280, paneWidth - margin * 2))
        wide = totalWidth >= 980
        contentWidth = totalWidth - (wide ? 396 : 0)
        isCompact = contentWidth < 600
        heroHeight = min(196, max(142, contentWidth * 0.225))
        headlineSize = min(44, max(28, contentWidth * 0.05))
    }
}

// MARK: - Quill waveform

/// A feather whose barbs are a waveform. While listening, the voice enters at the nib and
/// travels up the vane, so the feather shows roughly the last half second of speech.
private struct QuillWaveform: View, Animatable {
    enum Pose: Equatable {
        case open, listening, writing, folded

        var spread: Double {
            switch self {
            case .open, .listening: return 1
            case .writing: return 0.62
            case .folded: return 0.25
            }
        }
    }

    private static let voiceTaps = 24
    private static let voiceTravelSeconds = 0.6

    let pose: Pose
    let ink: Color
    let reduceMotion: Bool
    let voiceLevel: (TimeInterval) -> Double
    private var spread: Double

    init(
        pose: Pose,
        ink: Color,
        reduceMotion: Bool,
        voiceLevel: @escaping (TimeInterval) -> Double
    ) {
        self.pose = pose
        self.ink = ink
        self.reduceMotion = reduceMotion
        self.voiceLevel = voiceLevel
        self.spread = pose.spread
    }

    nonisolated var animatableData: Double {
        get { spread }
        set { spread = newValue }
    }

    private var isMoving: Bool {
        !reduceMotion && (pose == .listening || pose == .writing)
    }

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 60.0, paused: !isMoving)) { timeline in
            let gains = barbGains(at: timeline.date)
            Canvas { context, size in
                let feather = FeatherGeometry(size: size, spread: spread, gains: gains)
                context.fill(feather.vane(.leading), with: .color(ink))
                context.fill(feather.vane(.trailing), with: .color(ink.opacity(0.62)))
                context.fill(feather.shaft(), with: .color(ink))
                feather.drawNib(in: &context, ink: ink)
            }
        }
    }

    /// Length multipliers from nib to tip. Empty means the resting contour.
    private func barbGains(at date: Date) -> [Double] {
        guard isMoving else { return [] }
        let last = Double(Self.voiceTaps - 1)
        if pose == .listening {
            let now = ProcessInfo.processInfo.systemUptime
            return (0..<Self.voiceTaps).map { tap in
                let lag = Double(tap) / last * Self.voiceTravelSeconds
                let level = min(1, max(0, voiceLevel(now - lag)))
                return 0.28 + 0.82 * level
            }
        }
        let time = date.timeIntervalSinceReferenceDate
        return (0..<Self.voiceTaps).map { tap in
            let position = Double(tap) / last
            return 0.84 + 0.16 * sin(position * 7 - time * 3.4)
        }
    }
}

/// Pure feather geometry in canvas coordinates, with the nib lower left and the tip upper right.
private struct FeatherGeometry {
    enum Side {
        case leading, trailing
    }

    let size: CGSize
    let spread: Double
    let gains: [Double]

    /// Share of the shaft left bare below the vane.
    private static let quillLength = 0.26

    private var controlPoints: (CGPoint, CGPoint, CGPoint, CGPoint) {
        let w = size.width
        let h = size.height
        return (
            CGPoint(x: 0.02 * w, y: 0.90 * h),
            CGPoint(x: 0.30 * w, y: 0.82 * h),
            CGPoint(x: 0.64 * w, y: 0.62 * h),
            CGPoint(x: 0.98 * w, y: 0.08 * h)
        )
    }

    private func point(_ t: CGFloat) -> CGPoint {
        let (p0, p1, p2, p3) = controlPoints
        let s: CGFloat = 1 - t
        let a: CGFloat = s * s * s
        let b: CGFloat = 3 * s * s * t
        let c: CGFloat = 3 * s * t * t
        let d: CGFloat = t * t * t
        let x: CGFloat = a * p0.x + b * p1.x + c * p2.x + d * p3.x
        let y: CGFloat = a * p0.y + b * p1.y + c * p2.y + d * p3.y
        return CGPoint(x: x, y: y)
    }

    /// Unit direction toward the tip.
    private func tangent(_ t: CGFloat) -> CGVector {
        let (p0, p1, p2, p3) = controlPoints
        let s: CGFloat = 1 - t
        let a: CGFloat = 3 * s * s
        let b: CGFloat = 6 * s * t
        let c: CGFloat = 3 * t * t
        let dx: CGFloat = a * (p1.x - p0.x) + b * (p2.x - p1.x) + c * (p3.x - p2.x)
        let dy: CGFloat = a * (p1.y - p0.y) + b * (p2.y - p1.y) + c * (p3.y - p2.y)
        let length: CGFloat = max(0.0001, hypot(dx, dy))
        return CGVector(dx: dx / length, dy: dy / length)
    }

    private func gain(at u: Double) -> Double {
        guard gains.count > 1 else { return gains.first ?? 1 }
        let position = min(1, max(0, u)) * Double(gains.count - 1)
        let lower = min(gains.count - 2, Int(position))
        let fraction = position - Double(lower)
        return gains[lower] + (gains[lower + 1] - gains[lower]) * fraction
    }

    func vane(_ side: Side) -> Path {
        let sign: CGFloat = side == .leading ? 1 : -1
        let phase: Double = side == .leading ? 0 : 1.7
        let reach: Double = side == .leading ? 0.21 : 0.26
        let count = Int(min(130, max(64, size.width / 6.2)))
        let halfWidth: CGFloat = max(0.65, size.width / CGFloat(count) * 0.28)

        var path = Path()
        for index in 0..<count {
            let u = (Double(index) + 0.5) / Double(count)
            let t = CGFloat(Self.quillLength + (1 - Self.quillLength) * u * 0.985)
            let base = point(t)
            let along = tangent(t)

            // Full near the quill, drawn out to a fine point at the tip.
            let taper = pow(max(0, sin(Double.pi * pow(u, 0.62))), 0.7)
            let ripple = 0.5 + 0.5 * sin(u * 31 + phase) * sin(u * 11.5 + 0.6 + phase)
            let contour = 0.62 + 0.38 * ripple
            let extent = Double(size.height) * reach * taper * contour * gain(at: u) * spread

            let degrees = (64 - 40 * u) * (0.45 + 0.55 * spread)
            let angle = degrees * Double.pi / 180
            let length = CGFloat(extent / max(sin(angle), 0.42))
            let cosine = CGFloat(cos(angle))
            let sine = CGFloat(sin(angle)) * sign
            let dx: CGFloat = along.dx * cosine + along.dy * sine
            let dy: CGFloat = along.dy * cosine - along.dx * sine

            // The end bends toward the tip, as a real barb does.
            let end = CGPoint(
                x: base.x + (dx + along.dx * 0.16) * length,
                y: base.y + (dy + along.dy * 0.16) * length
            )
            let middle = CGPoint(x: base.x + dx * length * 0.55, y: base.y + dy * length * 0.55)
            let ox: CGFloat = -dy * halfWidth
            let oy: CGFloat = dx * halfWidth

            path.move(to: CGPoint(x: base.x - ox * 0.6, y: base.y - oy * 0.6))
            path.addQuadCurve(to: end, control: CGPoint(x: middle.x - ox, y: middle.y - oy))
            path.addQuadCurve(
                to: CGPoint(x: base.x + ox * 0.6, y: base.y + oy * 0.6),
                control: CGPoint(x: middle.x + ox, y: middle.y + oy)
            )
            path.closeSubpath()
        }
        return path
    }

    // Split metal nib with a breather hole, fitted along the shaft tangent.
    func drawNib(in context: inout GraphicsContext, ink: Color) {
        let tip = point(0), collar = point(0.115)
        let length = hypot(collar.x - tip.x, collar.y - tip.y)
        var pen = context
        pen.translateBy(x: tip.x, y: tip.y)
        pen.rotate(by: .radians(atan2(collar.y - tip.y, collar.x - tip.x)))
        pen.scaleBy(x: length / 64, y: min(1.18, length / 55))
        var nib = Path()
        nib.move(to: .zero)
        nib.addQuadCurve(to: CGPoint(x: 33, y: -12), control: CGPoint(x: 18, y: -3))
        nib.addLine(to: CGPoint(x: 54, y: -5))
        nib.addLine(to: CGPoint(x: 54, y: 5))
        nib.addLine(to: CGPoint(x: 33, y: 12))
        nib.addQuadCurve(to: .zero, control: CGPoint(x: 18, y: 3))
        nib.closeSubpath()
        nib.addEllipse(in: CGRect(x: 28, y: -3.4, width: 6.8, height: 6.8))
        nib.addRect(CGRect(x: 3, y: -0.85, width: 25.1, height: 1.7))
        pen.fill(nib, with: .linearGradient(Gradient(colors: [ink, ink.opacity(0.65), ink]),
            startPoint: CGPoint(x: 0, y: -10), endPoint: CGPoint(x: 0, y: 10)), style: FillStyle(eoFill: true))
        for x in [56, 62] {
            pen.fill(Path(roundedRect: CGRect(x: x, y: -6, width: 4, height: 12), cornerRadius: 1.5), with: .color(ink))
        }
    }

    /// Start inside the collar and taper toward the end of the vane.
    func shaft() -> Path {
        let steps = 60
        var upper: [CGPoint] = []
        var lower: [CGPoint] = []
        for step in 0...steps {
            let t = 0.112 + 0.888 * CGFloat(step) / CGFloat(steps)
            let center = point(t)
            let along = tangent(t)
            let nib: CGFloat = min(1, t / 0.10 + 0.06)
            let half: CGFloat = size.height * 0.0125 * pow(1 - t, 0.8) * nib + 0.35
            upper.append(CGPoint(x: center.x + along.dy * half, y: center.y - along.dx * half))
            lower.append(CGPoint(x: center.x - along.dy * half, y: center.y + along.dx * half))
        }
        var path = Path()
        path.addLines(upper + Array(lower.reversed()))
        path.closeSubpath()
        return path
    }
}
