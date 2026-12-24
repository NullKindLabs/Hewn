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

extension EnvironmentValues {
    var hewnAccent: AccentPreference {
        get { self[HewnAccentKey.self] }
        set { self[HewnAccentKey.self] = newValue }
    }
}

enum HewnPalette {
    /// Solid right-hand workspace background: deep black/charcoal in Dark, soft off-white in Light.
    static func contentBackground(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.067, green: 0.071, blue: 0.086)   // #111216
            : Color(red: 0.961, green: 0.965, blue: 0.976)   // #F5F6F9
    }

    /// Elevated card surface on the right-hand pane.
    static func cardBackground(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.106, green: 0.114, blue: 0.141)   // #1B1D24
            : Color.white                                     // #FFFFFF
    }

    static func cardBorder(isDark: Bool) -> Color {
        isDark
            ? Color.white.opacity(0.085)
            : Color.black.opacity(0.085)
    }

    /// Subtle translucent tint over the glassy left sidebar so light/dark always reads clearly.
    static func sidebarTint(isDark: Bool) -> Color {
        isDark
            ? Color(red: 0.05, green: 0.055, blue: 0.07).opacity(0.32)
            : Color.white.opacity(0.28)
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

/// Exact sculpted Folded Wave brand mark matching `icon.icns` and `favicon.svg` (1280×1280 space).
struct FoldedWaveShape: Shape {
    static func buildPath(in rect: CGRect) -> Path {
        let s = min(rect.width, rect.height) / 1280.0
        let ox = rect.midX - 640.0 * s
        let oy = rect.midY - 640.0 * s
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: ox + x * s, y: oy + y * s)
        }
        var path = Path()
        path.move(to: p(274, 765))
        path.addLine(to: p(274, 566))
        path.addCurve(to: p(319, 484), control1: p(274, 531), control2: p(290, 505))
        path.addLine(to: p(470, 376))
        path.addCurve(to: p(578, 424), control1: p(518, 341), control2: p(578, 370))
        path.addLine(to: p(578, 582))
        path.addCurve(to: p(647, 616), control1: p(578, 620), control2: p(613, 636))
        path.addLine(to: p(804, 511))
        path.addCurve(to: p(840, 447), control1: p(829, 494), control2: p(840, 472))
        path.addLine(to: p(840, 431))
        path.addArc(center: p(910, 431), radius: 70 * s, startAngle: .degrees(180), endAngle: .degrees(0), clockwise: false)
        path.addLine(to: p(980, 765))
        path.addArc(center: p(910, 765), radius: 70 * s, startAngle: .degrees(0), endAngle: .degrees(180), clockwise: false)
        path.addLine(to: p(840, 718))
        path.addLine(to: p(652, 835))
        path.addCurve(to: p(551, 780), control1: p(608, 863), control2: p(551, 833))
        path.addLine(to: p(551, 633))
        path.addCurve(to: p(526, 623), control1: p(551, 620), control2: p(537, 615))
        path.addLine(to: p(422, 693))
        path.addCurve(to: p(403, 731), control1: p(410, 702), control2: p(403, 716))
        path.addLine(to: p(403, 765))
        path.addArc(center: p(338.5, 765), radius: 64.5 * s, startAngle: .degrees(0), endAngle: .degrees(180), clockwise: false)
        path.closeSubpath()
        return path
    }

    func path(in rect: CGRect) -> Path {
        Self.buildPath(in: rect)
    }
}

struct BrandMark: View {
    var size: CGFloat = 24
    var showTile: Bool = true

    var body: some View {
        ZStack {
            if showTile {
                RoundedRectangle(cornerRadius: size * 0.22, style: .continuous)
                    .fill(Color.black)
                    .overlay(
                        RoundedRectangle(cornerRadius: size * 0.22, style: .continuous)
                            .strokeBorder(Color.white.opacity(0.16), lineWidth: 0.75)
                    )
            }
            FoldedWaveShape()
                .fill(showTile ? Color.white : Color.primary)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

struct KeyCap: View {
    let text: String
    var body: some View {
        Text(text)
            .font(.system(size: 11.5, weight: .semibold))
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.20), lineWidth: 0.75)
            )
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
            .font(.system(size: metrics.fontSize, weight: .semibold))
            .multilineTextAlignment(.center)
            .foregroundStyle(label)
            .padding(.horizontal, metrics.horizontalPadding)
            .padding(.vertical, metrics.verticalPadding)
            .background(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(fill)
                    .brightness(configuration.isPressed ? -0.12 : 0)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(Color.black.opacity(0.10), lineWidth: 0.75)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .strokeBorder(Color(nsColor: .keyboardFocusIndicatorColor), lineWidth: 3)
                    .padding(-4)
                    .opacity(isFocused ? 1 : 0)
                    .allowsHitTesting(false)
            )
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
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
            return HewnPrimaryMetrics(fontSize: 11, horizontalPadding: 8, verticalPadding: 3.5)
        case .small:
            return HewnPrimaryMetrics(fontSize: 12, horizontalPadding: 10, verticalPadding: 4)
        case .large:
            return HewnPrimaryMetrics(fontSize: 14, horizontalPadding: 16, verticalPadding: 8)
        case .regular:
            return HewnPrimaryMetrics(fontSize: 13, horizontalPadding: 13, verticalPadding: 6)
        @unknown default:
            return HewnPrimaryMetrics(fontSize: 13, horizontalPadding: 13, verticalPadding: 6)
        }
    }
}

/// 75-particle Pixel Swarm driven by real local microphone RMS amplitude only during listening.
/// - `idle`: tight dim cluster
/// - `listening`: lively 75-pixel swarm pulsing with live mic RMS
/// - `transcribing` / `rendering` / `inserting`: resolves into 3 neat horizontal text lines
/// - `pasted` (`inserted` ONLY when confirmed!): 10 mint pixels forming a checkmark
/// - `copied`: muted accent cluster
/// - `unconfirmed`: warm amber warning cluster
/// - `error`: muted rose cluster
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

    private static let seeds: [(x: Double, y: Double, phase: Double, radius: Double)] = {
        (0..<particleCount).map { i in
            let fi = Double(i)
            let angle = fi * 2.399963229728653 // golden angle
            let r = sqrt((fi + 0.5) / Double(particleCount)) * 0.44
            return (
                x: 0.5 + cos(angle) * r,
                y: 0.5 + sin(angle) * r,
                phase: fi * 0.6180339 * .pi * 2,
                radius: 1.3 + (fi.truncatingRemainder(dividingBy: 3)) * 0.35
            )
        }
    }()

    // 10 deterministic points forming a crisp checkmark.
    private static let checkPoints: [(Double, Double)] = [
        (0.20, 0.54), (0.28, 0.62), (0.36, 0.70), (0.43, 0.75),
        (0.50, 0.66), (0.57, 0.56), (0.64, 0.46), (0.71, 0.37),
        (0.77, 0.28), (0.83, 0.21)
    ]

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: reduceMotion || !isAnimated)) { timeline in
            let t = reduceMotion ? 0.0 : timeline.date.timeIntervalSinceReferenceDate
            Canvas { context, canvasSize in
                let w = Double(canvasSize.width)
                let h = Double(canvasSize.height)
                let color = activeColor

                for i in 0..<Self.particleCount {
                    let seed = Self.seeds[i]
                    var nx = seed.x
                    var ny = seed.y
                    var alpha = 0.88
                    var r = seed.radius * (min(w, h) / 34.0)

                    switch mode {
                    case .idle:
                        nx = 0.5 + (seed.x - 0.5) * 0.68
                        ny = 0.5 + (seed.y - 0.5) * 0.68
                        alpha = 0.45 + 0.15 * sin(seed.phase)
                        r *= 0.85

                    case .listening(let level):
                        let amp = max(0.08, min(1.0, level))
                        let wave = reduceMotion ? 0.0 : sin(t * (3.2 + amp * 5.0) + seed.phase)
                        let drift = reduceMotion ? 0.0 : cos(t * (2.4 + amp * 3.8) + seed.phase * 1.3)
                        let spread = 0.72 + amp * 0.48
                        nx = 0.5 + (seed.x - 0.5) * spread + drift * (0.04 + amp * 0.07)
                        ny = 0.5 + (seed.y - 0.5) * spread + wave * (0.04 + amp * 0.08)
                        alpha = 0.58 + 0.42 * min(1.0, amp + 0.25)

                    case .resolving:
                        let row = i / 25
                        let col = i % 25
                        let rowLengths: [Double] = [0.76, 0.64, 0.50]
                        let len = rowLengths[row]
                        let scan = reduceMotion ? 0.0 : sin(t * 4.5 - Double(row) * 0.9 - Double(col) * 0.22)
                        nx = 0.12 + (Double(col) / 24.0) * len
                        ny = 0.28 + Double(row) * 0.22
                        alpha = reduceMotion ? 0.82 : (0.35 + 0.65 * max(0.0, scan * 0.5 + 0.5))
                        r *= 0.78

                    case .confirmedCheck:
                        if i < Self.checkPoints.count {
                            let pt = Self.checkPoints[i]
                            nx = pt.0
                            ny = pt.1
                            alpha = 1.0
                            r *= 1.45
                        } else {
                            alpha = 0.0
                        }

                    case .copied:
                        let row = i / 25
                        let col = i % 25
                        nx = 0.22 + (Double(col) / 24.0) * 0.56
                        ny = 0.30 + Double(row) * 0.20
                        alpha = 0.72
                        r *= 0.78

                    case .unconfirmed:
                        if i < 6 {
                            nx = 0.50
                            ny = 0.20 + Double(i) * 0.08
                            alpha = 1.0
                            r *= 1.35
                        } else if i < 8 {
                            nx = 0.50
                            ny = 0.78
                            alpha = 1.0
                            r *= 1.45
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
                            r *= 1.25
                        } else {
                            alpha = 0.0
                        }

                    case .cancelled:
                        if i < 15 {
                            nx = 0.20 + (Double(i) / 14.0) * 0.60
                            ny = 0.50
                            alpha = 0.65
                            r *= 0.95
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
        switch mode {
        case .idle, .cancelled:
            return Color.secondary
        case .listening, .resolving, .copied:
            return Color(red: 0.72, green: 0.78, blue: 1.0)
        case .confirmedCheck:
            return Color(red: 0.36, green: 0.86, blue: 0.66)
        case .unconfirmed:
            return Color(red: 0.98, green: 0.76, blue: 0.36)
        case .error:
            return Color(red: 0.98, green: 0.52, blue: 0.60)
        }
    }
}

/// Crisp elevated surface card sitting on the solid dark/light content pane.
struct GlassCard<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    var cornerRadius: CGFloat = 14
    @ViewBuilder var content: () -> Content

    var body: some View {
        let isDark = colorScheme == .dark
        content()
            .padding(16)
            .background(
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .fill(HewnPalette.cardBackground(isDark: isDark))
            )
            .overlay(
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .strokeBorder(HewnPalette.cardBorder(isDark: isDark), lineWidth: 0.75)
            )
    }
}

/// Pill status badge.
struct StatusBadge: View {
    let text: String
    let tone: Tone

    enum Tone { case neutral, ok, warn, error, accent }

    var body: some View {
        Text(text)
            .font(.system(size: 11, weight: .semibold))
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .foregroundStyle(fgColor)
            .background(bgColor, in: Capsule())
            .overlay(Capsule().strokeBorder(fgColor.opacity(0.28), lineWidth: 0.6))
    }

    private var fgColor: Color {
        switch tone {
        case .neutral: return .secondary
        case .ok: return Color(red: 0.25, green: 0.76, blue: 0.56)
        case .warn: return Color(red: 0.94, green: 0.68, blue: 0.22)
        case .error: return Color(red: 0.95, green: 0.42, blue: 0.50)
        case .accent: return .accentColor
        }
    }

    private var bgColor: Color {
        fgColor.opacity(0.13)
    }
}
