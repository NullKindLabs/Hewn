import AppKit
import SwiftUI

struct AccentPalette: Equatable, Sendable {
    let primaryFill: Color
    let primaryLabel: Color
    let wave: Color
}

extension AccentPreference {
    /// Prototype colors from the approved design. The recording indicator wave is the same in
    /// Light and Dark; the primary button fill/label adapt to appearance.
    func palette(isDark: Bool) -> AccentPalette {
        switch self {
        case .graphite:
            let wave = Color(red: 0.945, green: 0.953, blue: 0.965) // #F1F3F6
            if isDark {
                return AccentPalette(
                    primaryFill: wave,
                    primaryLabel: Color(red: 0.067, green: 0.071, blue: 0.086), // #111216
                    wave: wave
                )
            }
            return AccentPalette(
                primaryFill: Color(red: 0.098, green: 0.106, blue: 0.125), // #191B20
                primaryLabel: .white,
                wave: wave
            )
        case .petrol:
            let wave = Color(red: 0.565, green: 0.863, blue: 0.851) // #90DCD9
            if isDark {
                return AccentPalette(
                    primaryFill: wave,
                    primaryLabel: Color(red: 0.035, green: 0.169, blue: 0.176), // #092B2D
                    wave: wave
                )
            }
            return AccentPalette(
                primaryFill: Color(red: 0.031, green: 0.388, blue: 0.420), // #08636B
                primaryLabel: .white,
                wave: wave
            )
        case .purple:
            let wave = Color(red: 0.725, green: 0.780, blue: 1.0) // #B9C7FF
            if isDark {
                return AccentPalette(
                    primaryFill: wave,
                    primaryLabel: Color(red: 0.090, green: 0.098, blue: 0.216), // #171937
                    wave: wave
                )
            }
            return AccentPalette(
                primaryFill: Color(red: 0.227, green: 0.196, blue: 0.510), // #3A3282
                primaryLabel: .white,
                wave: wave
            )
        }
    }

    /// Indicator wave is independent of Light/Dark.
    var indicatorWave: Color { palette(isDark: true).wave }
}

private struct HewnAccentKey: EnvironmentKey {
    static let defaultValue: AccentPreference = .graphite
}

private struct HewnReduceMotionKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var hewnReduceMotion: Bool {
        get { self[HewnReduceMotionKey.self] || accessibilityReduceMotion }
        set { self[HewnReduceMotionKey.self] = newValue }
    }

    var hewnAccent: AccentPreference {
        get { self[HewnAccentKey.self] }
        set { self[HewnAccentKey.self] = newValue }
    }
}

/// Ink for supporting copy. Applied per view: overriding the secondary level for the whole window
/// also repaints the fill of standard macOS buttons.
private struct QuietInk: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let isQuiet: Bool

    func body(content: Content) -> some View {
        content.foregroundStyle(
            isQuiet
                ? HewnPalette.secondaryInk(isDark: colorScheme == .dark, increasedContrast: contrast == .increased)
                : Color.primary
        )
    }
}

extension View {
    /// Pass false for text that is quiet only in some states.
    func quietInk(_ isQuiet: Bool = true) -> some View {
        modifier(QuietInk(isQuiet: isQuiet))
    }
}

/// "Quiet ink studio" surfaces: matte ink in Dark, matte paper in Light. Hierarchy comes from
/// type, space and fine rules rather than elevation, tint or glow.
enum HewnPalette {
    /// Solid right-hand workspace background.
    static func contentBackground(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.063, green: 0.071, blue: 0.078)   // #101214
            : Color(red: 0.957, green: 0.953, blue: 0.937)   // #F4F3EF
    }

    /// Opaque sheet for the few surfaces that really sit above the page (toasts, key caps).
    static func cardBackground(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.098, green: 0.106, blue: 0.118)   // #191B1E
            : Color(red: 0.988, green: 0.984, blue: 0.973)   // #FCFBF8
    }

    static func cardBorder(isDark: Bool) -> Color {
        rule(isDark: isDark)
    }

    /// Near-opaque tint over the sidebar material, so it reads as a matte margin beside the
    /// page while keeping a trace of the native window material.
    static func sidebarTint(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.043, green: 0.051, blue: 0.059).opacity(0.90)
            : Color(red: 0.922, green: 0.914, blue: 0.890).opacity(0.90)
    }

    /// Fine rule separating passages of a page. Strengthens with Increase Contrast.
    static func rule(isDark: Bool, increasedContrast: Bool = false) -> Color {
        isDark
            ? Color.white.opacity(increasedContrast ? 0.55 : 0.18)
            : Color.black.opacity(increasedContrast ? 0.60 : 0.18)
    }

    /// Quiet text. The system secondary label is only 3.9:1 on Light paper, under the 4.5:1 that
    /// small text needs.
    static func secondaryInk(isDark: Bool, increasedContrast: Bool) -> Color {
        if increasedContrast { return Color.primary.opacity(0.88) }
        return isDark ? Color(nsColor: .secondaryLabelColor) : Color.primary.opacity(0.68)
    }

    /// Status inks, dark enough for small text on paper and light enough on ink.
    static func positiveInk(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.498, green: 0.796, blue: 0.651)   // #7FCBA6
            : Color(red: 0.122, green: 0.400, blue: 0.282)   // #1F6648
    }

    static func cautionInk(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.890, green: 0.710, blue: 0.396)   // #E3B565
            : Color(red: 0.502, green: 0.294, blue: 0.000)   // #804B00
    }

    static func errorInk(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.941, green: 0.569, blue: 0.608)   // #F0919B
            : Color(red: 0.639, green: 0.165, blue: 0.227)   // #A32A3A
    }
}

/// Type roles: a serif voice for titles and marginal notes, the system sans for controls.
enum HewnTypography {
    /// Page and passage titles.
    static func display(_ size: CGFloat) -> Font {
        .system(size: size, weight: .regular, design: .serif)
    }

    /// Short annotations beside content, such as status notes.
    static func marginalia(_ size: CGFloat) -> Font {
        .system(size: size, weight: .medium, design: .serif).italic()
    }

    /// Buttons and keys.
    static func control(_ size: CGFloat) -> Font {
        .system(size: size, weight: .semibold)
    }
}

/// A single pen stroke: slanted entry like a cut nib, swelling at the start and tapering to
/// a point along the top edge.
private struct QuillStroke: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to: CGPoint(x: rect.minX + min(rect.height, rect.width), y: rect.minY))
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
        path.addQuadCurve(
            to: CGPoint(x: rect.minX, y: rect.maxY),
            control: CGPoint(x: rect.minX + rect.width * 0.38, y: rect.minY + rect.height * 0.30)
        )
        path.closeSubpath()
        return path
    }
}

/// Almond-shaped ink mark, pointed at both ends and leaning like a held nib.
private struct NibMark: Shape {
    func path(in rect: CGRect) -> Path {
        let start = CGPoint(x: rect.minX, y: rect.maxY)
        let end = CGPoint(x: rect.maxX, y: rect.minY)
        var path = Path()
        path.move(to: start)
        path.addQuadCurve(to: end, control: CGPoint(x: rect.minX, y: rect.minY))
        path.addQuadCurve(to: start, control: CGPoint(x: rect.maxX, y: rect.maxY))
        path.closeSubpath()
        return path
    }
}

/// Crisp rectangle with its lower trailing corner cut on the slant, like a trimmed quill.
private struct QuillCutShape: Shape {
    var cut: CGFloat = 6

    func path(in rect: CGRect) -> Path {
        let radius = min(2, rect.width / 2, rect.height / 2)
        let cut = min(self.cut, rect.width / 2, rect.height / 2)
        var path = Path()
        path.move(to: CGPoint(x: rect.minX + radius, y: rect.minY))
        path.addArc(
            tangent1End: CGPoint(x: rect.maxX, y: rect.minY),
            tangent2End: CGPoint(x: rect.maxX, y: rect.maxY),
            radius: radius
        )
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY - cut))
        path.addLine(to: CGPoint(x: rect.maxX - cut, y: rect.maxY))
        path.addArc(
            tangent1End: CGPoint(x: rect.minX, y: rect.maxY),
            tangent2End: CGPoint(x: rect.minX, y: rect.minY),
            radius: radius
        )
        path.addArc(
            tangent1End: CGPoint(x: rect.minX, y: rect.minY),
            tangent2End: CGPoint(x: rect.maxX, y: rect.minY),
            radius: radius
        )
        path.closeSubpath()
        return path
    }
}

/// Real native macOS behind-the-window glass using `NSVisualEffectView`.
/// Blurs the user's actual desktop wallpaper and windows — no fake wallpaper gradients.
struct VisualEffectView: NSViewRepresentable {
    var material: NSVisualEffectView.Material = .underWindowBackground
    var blendingMode: NSVisualEffectView.BlendingMode = .behindWindow
    var state: NSVisualEffectView.State = .active
    var emphasized: Bool = false
    var cornerRadius: CGFloat = 0
    var appearance: NSAppearance? = nil

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = material
        view.blendingMode = blendingMode
        view.state = state
        view.isEmphasized = emphasized
        view.appearance = appearance
        view.wantsLayer = true
        if cornerRadius > 0 {
            view.layer?.cornerRadius = cornerRadius
            view.layer?.cornerCurve = .continuous
            view.layer?.masksToBounds = true
        }
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {
        view.material = material
        view.blendingMode = blendingMode
        view.state = state
        view.isEmphasized = emphasized
        view.appearance = appearance
        if cornerRadius > 0 {
            view.layer?.cornerRadius = cornerRadius
            view.layer?.cornerCurve = .continuous
            view.layer?.masksToBounds = true
        } else {
            view.layer?.cornerRadius = 0
            view.layer?.masksToBounds = false
        }
        view.needsDisplay = true
    }
}

/// Afterquill app mark: approved quill-A tile (#191B20 with #F5F6F9 mark, 768 × 768
/// design with the 552 × 448 mark at translate(108 160)). Inline vector keeps the sidebar,
/// Setup and Review independent of remote or generated assets.
struct BrandMark: View {
    var size: CGFloat = 24
    var showTile: Bool = true

    var body: some View {
        let side = max(1, size)
        let scale = side / 768.0
        let markRect = showTile
            ? CGRect(x: 108 * scale, y: 160 * scale, width: 552 * scale, height: 448 * scale)
            : aspectFitRect(in: CGRect(x: 0, y: 0, width: side, height: side))
        ZStack(alignment: .topLeading) {
            if showTile {
                RoundedRectangle(cornerRadius: 172 * scale, style: .continuous)
                    .fill(Color(red: 25.0 / 255.0, green: 27.0 / 255.0, blue: 32.0 / 255.0))
                    .frame(width: side, height: side)
            }
            AfterquillMarkShape()
                .fill(showTile ? markColor : Color.primary, style: FillStyle(eoFill: true))
                .frame(width: markRect.width, height: markRect.height)
                .offset(x: markRect.minX, y: markRect.minY)
            AfterquillMarkDotShape()
                .fill(showTile ? markColor : Color.primary)
                .frame(width: markRect.width, height: markRect.height)
                .offset(x: markRect.minX, y: markRect.minY)
        }
        .frame(width: side, height: side)
        .accessibilityHidden(true)
    }

    private var markColor: Color {
        Color(red: 245.0 / 255.0, green: 246.0 / 255.0, blue: 249.0 / 255.0)
    }

    private func aspectFitRect(in rect: CGRect) -> CGRect {
        let scale = min(rect.width / AfterquillMark.viewBox.width, rect.height / AfterquillMark.viewBox.height)
        let width = AfterquillMark.viewBox.width * scale
        let height = AfterquillMark.viewBox.height * scale
        return CGRect(x: rect.midX - width / 2, y: rect.midY - height / 2, width: width, height: height)
    }
}

/// Matte key: one fine outline with a slightly heavier foot.
struct KeyCap: View {
    let text: String

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let isDark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: 3, style: .continuous)
        let line = Color.primary.opacity(contrast == .increased ? 0.75 : 0.34)
        Text(text)
            .font(HewnTypography.control(11.5))
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(HewnPalette.cardBackground(isDark: isDark), in: shape)
            .overlay(alignment: .bottom) {
                Rectangle()
                    .fill(line)
                    .frame(height: 1.5)
            }
            .clipShape(shape)
            .overlay(shape.strokeBorder(line, lineWidth: 0.5))
    }
}

private struct ControlMotion: ViewModifier {
    let pressed: Bool
    @Environment(\.hewnReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var enabled
    @State private var hovered = false

    func body(content: Content) -> some View {
        let down = enabled && pressed
        let over = enabled && hovered
        return content
            .brightness(over && !down ? 0.035 : 0)
            .scaleEffect(reduceMotion ? 1 : down ? 0.975 : over ? 1.012 : 1)
            .animation(reduceMotion ? nil : .easeOut(duration: down ? 0.08 : 0.16), value: down)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: over)
            .onHover { hovered = $0 }
    }
}

struct QuillControlStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .opacity(configuration.isPressed ? 0.82 : 1)
            .modifier(ControlMotion(pressed: configuration.isPressed))
    }
}

private struct HewnPrimaryMetrics {
    let fontSize: CGFloat
    let horizontalPadding: CGFloat
    let verticalPadding: CGFloat
}

private struct HewnPrimaryButtonStyle: ButtonStyle {
    let fill: Color
    let label: Color
    let metrics: HewnPrimaryMetrics
    let isFocused: Bool
    let isEnabled: Bool

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(HewnTypography.control(metrics.fontSize))
            .multilineTextAlignment(.center)
            .foregroundStyle(label)
            .padding(.horizontal, metrics.horizontalPadding)
            .padding(.vertical, metrics.verticalPadding)
            .background(
                QuillCutShape(cut: metrics.verticalPadding)
                    .fill(fill.opacity(configuration.isPressed ? 0.82 : 1))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(Color(nsColor: .keyboardFocusIndicatorColor), lineWidth: 3)
                    .padding(-4)
                    .opacity(isFocused ? 1 : 0)
                    .allowsHitTesting(false)
            )
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Rectangle())
            .modifier(ControlMotion(pressed: configuration.isPressed))
    }
}

/// Shared principal action button. Uses the persisted Graphite/Petrol/Purple accent
/// independently of Light/Dark while keeping native Button keyboard activation, focus,
/// disabled state and accessibility semantics. Secondary and destructive controls stay native.
struct HewnPrimaryButton: View {
    let title: String
    let shortcut: KeyboardShortcut?
    let action: () -> Void

    @Environment(\.hewnAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlSize) private var controlSize
    @Environment(\.controlActiveState) private var controlActiveState
    @FocusState private var isFocused: Bool

    init(_ title: String, shortcut: KeyboardShortcut? = nil, action: @escaping () -> Void) {
        self.title = title
        self.shortcut = shortcut
        self.action = action
    }

    @ViewBuilder
    var body: some View {
        if let shortcut {
            button.keyboardShortcut(shortcut)
        } else {
            button
        }
    }

    private var button: some View {
        let palette = accent.palette(isDark: colorScheme == .dark)
        return Button(title, action: action)
            .buttonStyle(
                HewnPrimaryButtonStyle(
                    fill: palette.primaryFill,
                    label: palette.primaryLabel,
                    metrics: metrics,
                    isFocused: isFocused && controlActiveState == .key,
                    isEnabled: isEnabled
                )
            )
            .focused($isFocused)
    }

    private var metrics: HewnPrimaryMetrics {
        switch controlSize {
        case .mini:
            return HewnPrimaryMetrics(fontSize: 11, horizontalPadding: 9, verticalPadding: 3.5)
        case .small:
            return HewnPrimaryMetrics(fontSize: 12, horizontalPadding: 12, verticalPadding: 4)
        case .large:
            return HewnPrimaryMetrics(fontSize: 14, horizontalPadding: 20, verticalPadding: 8)
        case .regular:
            return HewnPrimaryMetrics(fontSize: 13, horizontalPadding: 16, verticalPadding: 6)
        default:
            return HewnPrimaryMetrics(fontSize: 13, horizontalPadding: 16, verticalPadding: 6)
        }
    }
}

/// 75 ink dots driven by real local microphone RMS amplitude only during listening.
/// - `idle`: a quiet stippled quill
/// - `listening`: the quill's barbs open and stir with live mic RMS
/// - `transcribing` / `rendering` / `inserting`: resolves into 3 neat horizontal text lines
/// - `pasted` (`inserted` ONLY when confirmed!): 10 green dots forming a swelling checkmark
/// - `copied`: 3 even text lines in the accent ink
/// - `unconfirmed`: amber exclamation mark
/// - `error`: rose cross
/// - `cancelled`: quiet horizontal line
struct PixelSwarmView: View {
    enum Mode: Equatable {
        case idle
        case listening(level: Double)
        case resolving
        case confirmedCheck
        case copied
        case unconfirmed
        case error
        case cancelled
    }

    let mode: Mode
    let reduceMotion: Bool
    var size: CGFloat = 34

    private static let particleCount = 75

    /// Each dot rests on the quill's curved shaft (`x`, `y`) and is pushed out along its barb
    /// (`barbX`, `barbY`). The lowest dots stay on the shaft and form the nib.
    private static let seeds: [(x: Double, y: Double, barbX: Double, barbY: Double, phase: Double, radius: Double)] = {
        (0..<particleCount).map { i in
            let step = i / 5
            let barb: Double = Double(i % 5 - 2) / 2.0
            let along: Double = Double(step) / 14.0
            let rest: Double = 1.0 - along
            // Quadratic curve from the nib (0.20, 0.86) through (0.40, 0.46) to the tip (0.82, 0.14).
            let startWeight: Double = rest * rest
            let middleWeight: Double = 2.0 * rest * along
            let endWeight: Double = along * along
            let x: Double = startWeight * 0.20 + middleWeight * 0.40 + endWeight * 0.82
            let y: Double = startWeight * 0.86 + middleWeight * 0.46 + endWeight * 0.14
            let dx: Double = rest * 0.40 + along * 0.84
            let dy: Double = rest * -0.80 - along * 0.64
            let length: Double = sqrt(dx * dx + dy * dy)
            let vane: Double = max(0.0, (along - 0.2) / 0.8)
            let width: Double = 0.17 * sin(Double.pi * pow(vane, 0.75))
            let across: Double = barb * width / length
            let sweep: Double = abs(barb) * width * 0.35 / length
            return (
                x: x,
                y: y,
                barbX: dx * sweep - dy * across,
                barbY: dy * sweep + dx * across,
                phase: along * 5.0 + barb * 0.8,
                radius: 0.72 + Double(i % 3) * 0.16
            )
        }
    }()

    // 10 deterministic points forming a crisp checkmark.
    private static let checkPoints: [(Double, Double)] = [
        (0.20, 0.54), (0.28, 0.62), (0.36, 0.70), (0.43, 0.75),
        (0.50, 0.66), (0.57, 0.56), (0.64, 0.46), (0.71, 0.37),
        (0.77, 0.28), (0.83, 0.21)
    ]

    @Environment(\.hewnAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let color = activeColor
        TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: reduceMotion || !isAnimated)) { timeline in
            let t = reduceMotion ? 0.0 : timeline.date.timeIntervalSinceReferenceDate
            Canvas { context, canvasSize in
                let w = Double(canvasSize.width)
                let h = Double(canvasSize.height)
                let unit = min(w, h) / 34.0

                for i in 0..<Self.particleCount {
                    let seed = Self.seeds[i]
                    var nx = seed.x
                    var ny = seed.y
                    var alpha = 0.88
                    var r = seed.radius * unit

                    switch mode {
                    case .idle:
                        nx = seed.x + seed.barbX
                        ny = seed.y + seed.barbY
                        alpha = 0.72

                    case .listening(let level):
                        // Level changes amplitude only: scaling the clock by a live level would
                        // make the phase jump between frames.
                        let amp = max(0.08, min(1.0, level))
                        let sway = reduceMotion ? 0.0 : sin(t * 4.2 - seed.phase)
                        let lift = reduceMotion ? 0.0 : cos(t * 3.1 - seed.phase * 1.3)
                        let spread = 0.80 + amp * 0.75 + sway * amp * 0.25
                        nx = seed.x + seed.barbX * spread + lift * amp * 0.03
                        ny = seed.y + seed.barbY * spread + sway * amp * 0.04
                        alpha = 0.70 + 0.30 * min(1.0, amp + 0.25)

                    case .resolving:
                        let row = i / 25
                        let col = i % 25
                        let rowLengths: [Double] = [0.76, 0.64, 0.50]
                        let len = rowLengths[row]
                        let scan = reduceMotion ? 0.0 : sin(t * 4.5 - Double(row) * 0.9 - Double(col) * 0.22)
                        nx = 0.12 + (Double(col) / 24.0) * len
                        ny = 0.28 + Double(row) * 0.22
                        alpha = reduceMotion ? 0.82 : (0.35 + 0.65 * max(0.0, scan * 0.5 + 0.5))
                        r = 0.95 * unit

                    case .confirmedCheck:
                        if i < Self.checkPoints.count {
                            let pt = Self.checkPoints[i]
                            nx = pt.0
                            ny = pt.1
                            alpha = 1.0
                            r = (1.4 + Double(i) * 0.12) * unit
                        } else {
                            alpha = 0.0
                        }

                    case .copied:
                        let row = i / 25
                        let col = i % 25
                        nx = 0.22 + (Double(col) / 24.0) * 0.56
                        ny = 0.30 + Double(row) * 0.20
                        alpha = 0.72
                        r = 0.95 * unit

                    case .unconfirmed:
                        if i < 6 {
                            nx = 0.50
                            ny = 0.20 + Double(i) * 0.08
                            alpha = 1.0
                            r = 2.0 * unit
                        } else if i < 8 {
                            nx = 0.50
                            ny = 0.78
                            alpha = 1.0
                            r = 2.2 * unit
                        } else {
                            alpha = 0.0
                        }

                    case .error:
                        let diag = i % 2 == 0
                        let idx = Double((i / 2) % 9) / 8.0
                        if i < 18 {
                            nx = 0.24 + idx * 0.52
                            ny = diag ? (0.24 + idx * 0.52) : (0.76 - idx * 0.52)
                            alpha = 0.95
                            r = 1.8 * unit
                        } else {
                            alpha = 0.0
                        }

                    case .cancelled:
                        if i < 15 {
                            nx = 0.20 + (Double(i) / 14.0) * 0.60
                            ny = 0.50
                            alpha = 0.65
                            r = 1.1 * unit
                        } else {
                            alpha = 0.0
                        }
                    }

                    guard alpha > 0.01 else { continue }
                    let rect = CGRect(
                        x: nx * w - r,
                        y: ny * h - r,
                        width: r * 2,
                        height: r * 2
                    )
                    context.fill(Path(ellipseIn: rect), with: .color(color.opacity(alpha)))
                }
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private var isAnimated: Bool {
        switch mode {
        case .listening, .resolving:
            return true
        default:
            return false
        }
    }

    private var activeColor: Color {
        let isDark = colorScheme == .dark
        switch mode {
        case .idle, .cancelled:
            return Color.secondary
        case .listening, .resolving, .copied:
            return accent.palette(isDark: isDark).primaryFill
        case .confirmedCheck:
            return HewnPalette.positiveInk(isDark: isDark)
        case .unconfirmed:
            return HewnPalette.cautionInk(isDark: isDark)
        case .error:
            return HewnPalette.errorInk(isDark: isDark)
        }
    }
}

/// An open passage on the page, set off by a fine rule and a short quill stroke instead of a box.
///
/// `cornerRadius` no longer rounds anything. It is kept for existing call sites as a measure of
/// prominence: 16 and above marks a lead passage, with a longer stroke, a closing rule and more air.
struct GlassCard<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    var cornerRadius: CGFloat = 14
    @ViewBuilder var content: () -> Content

    var body: some View {
        content()
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, isLead ? 28 : 20)
            .padding(.bottom, isLead ? 28 : 10)
            .overlay(alignment: .topLeading) {
                ZStack(alignment: .topLeading) {
                    fineRule
                    QuillStroke()
                        .fill(Color.primary.opacity(isLead ? 0.90 : 0.62))
                        .frame(width: isLead ? 112 : 36, height: isLead ? 4 : 2.5)
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            .overlay(alignment: .bottom) {
                if isLead {
                    fineRule
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
    }

    private var isLead: Bool { cornerRadius >= 16 }

    private var fineRule: some View {
        Rectangle()
            .fill(HewnPalette.rule(isDark: colorScheme == .dark, increasedContrast: contrast == .increased))
            .frame(height: contrast == .increased ? 1 : 0.5)
    }
}

/// Status set as a marginal note: a nib mark and a short italic label. The wording always
/// carries the meaning; color only supports it.
struct StatusBadge: View {
    let text: String
    let tone: Tone

    enum Tone { case neutral, ok, warn, error, accent }

    @Environment(\.hewnAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        HStack(spacing: 5) {
            NibMark()
                .fill(ink)
                .frame(width: 7, height: 7)
                .accessibilityHidden(true)
            Text(text)
                .font(HewnTypography.marginalia(12.5))
                .foregroundStyle(ink)
        }
    }

    private var ink: Color {
        let isDark = colorScheme == .dark
        switch tone {
        case .neutral: return Color.primary.opacity(0.68)
        case .ok: return HewnPalette.positiveInk(isDark: isDark)
        case .warn: return HewnPalette.cautionInk(isDark: isDark)
        case .error: return HewnPalette.errorInk(isDark: isDark)
        case .accent: return accent.palette(isDark: isDark).primaryFill
        }
    }
}
