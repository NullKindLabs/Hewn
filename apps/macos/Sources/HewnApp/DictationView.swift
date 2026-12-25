import SwiftUI

/// Dictation home. One quill crosses the page: the headline sits above its shaft and the nib
/// lands on the primary action. Everything below is plain type on the page, without cards.
struct DictationView: View {
    @ObservedObject var state: AppState

    @Environment(\.hewnAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        GeometryReader { proxy in
            let layout = HomeLayout(paneWidth: proxy.size.width)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    navigation
                    hero(layout)
                    actionRow
                        .padding(.top, 14)
                    notice
                    VStack(alignment: .leading, spacing: layout.isCompact ? 32 : 40) {
                        languageSection(layout)
                        readinessSection(layout)
                        typedSection(layout)
                    }
                    .padding(.top, 44)
                }
                .frame(width: layout.contentWidth, alignment: .leading)
                .padding(.horizontal, layout.margin)
                .padding(.top, 24)
                .padding(.bottom, 40)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    // MARK: - Hero

    private var navigation: some View {
        HStack(spacing: 18) {
            Spacer(minLength: 0)
            if state.activeSession != nil {
                Button("Open Review") { state.destination = .review }
            }
            Button("History") { state.destination = .history }
        }
        .buttonStyle(.borderless)
        .font(.system(size: 13))
    }

    private func hero(_ layout: HomeLayout) -> some View {
        ZStack(alignment: .topLeading) {
            QuillWaveform(
                pose: pose,
                ink: accent.palette(isDark: colorScheme == .dark).primaryFill,
                reduceMotion: state.effectiveReduceMotion,
                voiceLevel: { state.indicatorSample(at: $0).current }
            )
            .animation(
                state.effectiveReduceMotion ? nil : .spring(response: 0.55, dampingFraction: 0.82),
                value: pose
            )
            .accessibilityHidden(true)

            headline(size: layout.headlineSize)
        }
        .frame(width: layout.contentWidth, height: layout.heroHeight)
    }

    private func headline(size: CGFloat) -> some View {
        let lines = headlineLines
        return VStack(alignment: .leading, spacing: -size * 0.15) {
            ForEach(Array(lines.enumerated()), id: \.offset) { index, line in
                Text(line)
                    .font(HewnTypography.display(size))
                    .tracking(-0.8)
                    .lineLimit(1)
                    .padding(.leading, CGFloat(index) * size * 1.05)
            }
        }
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(lines.joined(separator: " "))
        .accessibilityAddTraits(.isHeader)
    }

    private var actionRow: some View {
        HStack(alignment: .center, spacing: 18) {
            if isRecording {
                Button("Stop & transcribe") {
                    state.stopAndProcessDictation()
                }
                .buttonStyle(.borderedProminent)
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
            Text(guidance)
                .font(.system(size: 13))
                .lineSpacing(2)
                .quietInk()
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 430, alignment: .leading)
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
        default: return [state.hotkeyActive ? "Hold Option" : "Press Start", "and speak."]
        }
    }

    private var guidance: String {
        if isRecording {
            guard state.hotkeyActive else { return "Stop when you have finished speaking." }
            if state.isHandsFreeRecording {
                return "Tap Option once to finish, or press Esc to cancel."
            }
            if state.activeSession?.triggerMode == "hold" {
                return "Release Option to finish, or press Esc to cancel."
            }
            return "Stop when you have finished speaking, or press Esc to cancel."
        }
        if isWriting { return "Your speech is being transcribed on this Mac." }
        if state.hotkeyActive {
            return "Release Option to paste at your cursor. Double-tap for hands-free, then tap once to finish. Esc cancels."
        }
        return "To dictate from any app, enable the Option shortcut below."
    }

    // MARK: - Receipts and errors

    @ViewBuilder
    private var notice: some View {
        if let receipt = state.activeSession?.receipt {
            // Keep a renderer warning visible after the paste instead of hiding it in Review.
            let warning = state.activeSession?.renderResult?.warnings.first?.message
            noticeRow(title: receipt.headline, message: [receipt.detail, warning].compactMap { $0 }.joined(separator: " ")) {
                if let text = state.activeSession?.renderResult?.renderedText, !text.isEmpty {
                    Button("Copy") { state.copyTextExplicit(text) }
                        .accessibilityLabel("Copy transcript")
                }
            }
        } else if let session = state.activeSession,
                  session.stage == .error,
                  let message = session.errorMessage,
                  !message.isEmpty {
            noticeRow(title: nil, message: message) { privacyButton }
        } else if state.activeSession?.stage == .cancelled {
            noticeRow(title: nil, message: "Nothing was inserted or saved.") { privacyButton }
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
        @ViewBuilder action: () -> Action
    ) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 18) {
            VStack(alignment: .leading, spacing: 3) {
                if let title {
                    Text(title)
                        .font(.system(size: 14, weight: .semibold))
                }
                Text(message)
                    .font(.system(size: 13))
                    .quietInk(title != nil)
            }
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
            .frame(maxWidth: 520, alignment: .leading)
            action()
                .controlSize(.small)
                .fixedSize()
        }
        .padding(.top, 24)
    }

    // MARK: - Language

    private func languageSection(_ layout: HomeLayout) -> some View {
        section("Language", layout: layout) {
            HStack(alignment: .firstTextBaseline, spacing: 16) {
                VStack(alignment: .leading, spacing: 7) {
                    Picker("Spoken language", selection: spokenLanguage) {
                        Text(SpokenLanguage.auto.displayName).tag(SpokenLanguage.auto)
                        Divider()
                        ForEach(SpokenLanguage.allCases.filter { $0 != .auto }) { language in
                            Text(language.pickerLabel(withLargeModel: state.hasLargeSpeechModel)).tag(language)
                        }
                    }
                    .pickerStyle(.menu)
                    .font(.system(size: 13))
                    .frame(maxWidth: 290, alignment: .leading)

                    Text("Output: \(effectiveOutputMode(for: state.preferences).displayName)")
                        .font(.system(size: 12.5))
                        .quietInk()
                }
                Spacer(minLength: 0)
                Button("Languages") {
                    state.settingsTab = .languages
                    state.destination = .settings
                }
                .controlSize(.small)
                .fixedSize()
                .accessibilityLabel("Open language settings")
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

    // MARK: - Readiness

    private func readinessSection(_ layout: HomeLayout) -> some View {
        let speechModel = state.speechModelInstalled
        let rewriteEnabled = state.appSettings.rewriteEnabled
        let microphoneGranted = state.permissions.microphone == .granted
        let accessibilityGranted = state.permissions.accessibility

        return section("On this Mac", layout: layout) {
            VStack(alignment: .leading, spacing: 18) {
                readinessRow(
                    title: "Speech model",
                    status: speechModel != nil ? "Offline ready" : "Required",
                    level: speechModel != nil ? .ready : .attention,
                    detail: speechModel?.displayName ?? "Install a model to start dictating.",
                    actionTitle: "Local models",
                    actionLabel: "Open local models for speech",
                    action: { openModels() }
                )
                readinessRow(
                    title: "Microphone",
                    status: microphoneGranted ? "Granted" : "Needed",
                    level: microphoneGranted ? .ready : .attention,
                    detail: "Writes a temporary local WAV during transcription, then deletes it.",
                    actionTitle: microphoneGranted ? nil : "Allow",
                    actionLabel: "Allow microphone",
                    action: { Task { await state.requestMicrophonePermission() } }
                )
                readinessRow(
                    title: "Option shortcut",
                    status: state.hotkeyActive ? "Active" : "Inactive",
                    level: state.hotkeyActive ? .ready : .attention,
                    detail: state.hotkeyActive
                        ? "Hold or double-tap Option from any app."
                        : "Allow Input Monitoring to detect Option in other apps.",
                    actionTitle: state.hotkeyActive ? nil : "Enable",
                    actionLabel: "Enable Option shortcut",
                    action: { state.enableOptionShortcut() }
                )
                readinessRow(
                    title: "Accessibility",
                    status: accessibilityGranted ? "Granted" : "Copy only",
                    level: accessibilityGranted ? .ready : .optional,
                    detail: accessibilityGranted
                        ? "Checks the cursor before pasting with ⌘V."
                        : "Text is copied to the clipboard until you allow this.",
                    actionTitle: accessibilityGranted ? nil : "Allow",
                    actionLabel: "Allow Accessibility",
                    action: { state.requestAccessibilityPermission() }
                )
                readinessRow(
                    title: "Local rewrites",
                    status: rewriteEnabled ? "Review required" : "Off",
                    level: rewriteEnabled && state.rewriteModelInstalled != nil ? .ready : .optional,
                    detail: rewriteEnabled
                        ? (state.rewriteModelInstalled?.displayName ?? "Enabled, but no model is installed.")
                        : "Optional. Suggests edits for you to review.",
                    actionTitle: "Configure",
                    actionLabel: "Configure local rewrites",
                    action: { openModels() }
                )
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

    private func readinessRow(
        title: String,
        status: String,
        level: ReadinessLevel,
        detail: String,
        actionTitle: String?,
        actionLabel: String,
        action: @escaping () -> Void
    ) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: level.symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(
                    level == .attention
                        ? HewnPalette.cautionInk(isDark: colorScheme == .dark)
                        : Color.secondary
                )
                .frame(width: 16)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(title)
                        .font(.system(size: 13, weight: .semibold))
                    Text(status)
                        .font(.system(size: 12.5, weight: level == .attention ? .semibold : .regular))
                        .quietInk(level != .attention)
                }
                Text(detail)
                    .font(.system(size: 12.5))
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 12)
            if let actionTitle {
                Button(actionTitle, action: action)
                    .controlSize(.small)
                    .fixedSize()
                    .accessibilityLabel(actionLabel)
            }
        }
    }

    // MARK: - Typed test

    private func typedSection(_ layout: HomeLayout) -> some View {
        section("Try it typed", layout: layout) {
            VStack(alignment: .leading, spacing: 10) {
                Text("Type a sentence to see how Afterquill writes it, without the microphone.")
                    .font(.system(size: 12.5))
                    .quietInk()
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 10) {
                    TextField("Type a sentence…", text: $state.typedInput)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { state.runTypedPreview() }
                        .accessibilityLabel("Test sentence")
                    Button("Render & Review") { state.runTypedPreview() }
                        .fixedSize()
                        .disabled(typedInputIsEmpty)
                }
            }
        }
    }

    private var typedInputIsEmpty: Bool {
        state.typedInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    // MARK: - Section layout

    /// Titles hang in a narrow left column, and move above their content in small windows.
    @ViewBuilder
    private func section<Content: View>(
        _ title: String,
        layout: HomeLayout,
        @ViewBuilder content: () -> Content
    ) -> some View {
        let heading = Text(title)
            .font(HewnTypography.display(20))
            .accessibilityAddTraits(.isHeader)
        if layout.isCompact {
            VStack(alignment: .leading, spacing: 12) {
                heading
                content()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            HStack(alignment: .firstTextBaseline, spacing: 28) {
                heading.frame(width: 148, alignment: .leading)
                content().frame(maxWidth: 620, alignment: .leading)
            }
        }
    }
}

private struct HomeLayout {
    let margin: CGFloat
    let contentWidth: CGFloat
    let isCompact: Bool
    let heroHeight: CGFloat
    let headlineSize: CGFloat

    init(paneWidth: CGFloat) {
        isCompact = paneWidth < 720
        margin = isCompact ? 30 : 44
        contentWidth = min(1040, max(280, paneWidth - margin * 2))
        heroHeight = min(400, max(250, contentWidth * 0.5))
        headlineSize = min(60, max(36, contentWidth * 0.076))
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
    private static let quillLength = 0.17

    private var controlPoints: (CGPoint, CGPoint, CGPoint, CGPoint) {
        let w = size.width
        let h = size.height
        return (
            CGPoint(x: 0.015 * w, y: 0.93 * h),
            CGPoint(x: 0.30 * w, y: 0.80 * h),
            CGPoint(x: 0.66 * w, y: 0.62 * h),
            CGPoint(x: 0.985 * w, y: 0.07 * h)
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
        let reach: Double = side == .leading ? 0.185 : 0.25
        let count = Int(min(130, max(64, size.width / 6.2)))
        let halfWidth: CGFloat = max(0.7, size.width / CGFloat(count) * 0.30)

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

    /// Fine at the nib, thickest where the vane begins, then thinning to the tip.
    func shaft() -> Path {
        let steps = 60
        var upper: [CGPoint] = []
        var lower: [CGPoint] = []
        for step in 0...steps {
            let t = CGFloat(step) / CGFloat(steps)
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
