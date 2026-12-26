import SwiftUI

// Resolve hovered bounds in a shared coordinate space so a single lens can
// travel between controls, even across gaps between rows.
private struct GlassTarget {
    let bounds: Anchor<CGRect>
    let settled: Bool
}

private struct GlassTargetKey: PreferenceKey {
    static var defaultValue: GlassTarget? { nil }
    static func reduce(value: inout GlassTarget?, nextValue: () -> GlassTarget?) {
        value = nextValue() ?? value
    }
}

struct ControlMotion: ViewModifier {
    let pressed: Bool
    @Environment(\.isEnabled) private var enabled
    @State private var hovered = false
    @State private var settled = false

    func body(content: Content) -> some View {
        content
            .onHover { inside in
                hovered = inside
                if !inside { settled = false }
            }
            .onChange(of: pressed) { if $0 && hovered { settled = true } }
            .anchorPreference(key: GlassTargetKey.self, value: .bounds) {
                enabled && hovered ? GlassTarget(bounds: $0, settled: pressed || settled) : nil
            }
    }
}

extension View {
    func glassTracking() -> some View {
        overlayPreferenceValue(GlassTargetKey.self) { target in
            GeometryReader { proxy in
                GlassFollower(target: target.map { proxy[$0.bounds] }, settled: target?.settled ?? false)
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
        .transformPreference(GlassTargetKey.self) { $0 = nil }
    }
}

private struct GlassFollower: View {
    let target: CGRect?
    let settled: Bool
    @Environment(\.hewnReduceMotion) private var reduced
    @Environment(\.accessibilityReduceMotion) private var systemReduced
    @State private var rect = CGRect.zero
    @State private var visible = false
    @State private var still = false

    var body: some View {
        let animate = !reduced && !systemReduced
        GlassLens(moving: animate && visible && !still)
            .frame(width: rect.width, height: rect.height)
            .position(x: rect.midX, y: rect.midY)
            .opacity(visible ? 1 : 0)
            .onChange(of: settled) { if target != nil { still = $0 } }
            .task(id: target) {
                guard let target else {
                    // Bridge small hit-test gaps without flashing between tabs.
                    if animate { try? await Task.sleep(for: .milliseconds(85)) }
                    guard !Task.isCancelled else { return }
                    withAnimation(animate ? .easeOut(duration: 0.13) : nil) { visible = false }
                    return
                }
                still = settled
                let travel = hypot(rect.midX - target.midX, rect.midY - target.midY)
                let glide = animate && visible && travel < 360 && !settled
                withAnimation(glide ? .spring(response: 0.31, dampingFraction: 0.69) : nil) {
                    rect = target
                }
                withAnimation(animate ? .easeOut(duration: 0.10) : nil) { visible = true }
            }
    }
}

struct GlassLens: View {
    var moving = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var solid
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.hewnAccent) private var accent

    var body: some View {
        let tint = (accent == .purple ? AccentPreference.purple : .petrol).palette(isDark: scheme == .dark).primaryFill
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: !moving || solid)) { time in
            let phase = moving && !solid ? time.date.timeIntervalSinceReferenceDate * 4.2 : 0
            let wave = sin(phase)
            let shape = LiquidOutline(wave: wave)
            let rim = solid || contrast == .increased ? 0.78 : 0.40
            shape.fill(tint.opacity(moving ? 0.105 : 0.13))
                .overlay {
                    if !solid {
                        shape.fill(LinearGradient(colors: [.clear, .white.opacity(0.13), .clear],
                            startPoint: UnitPoint(x: wave * 0.35 - 0.1, y: 0),
                            endPoint: UnitPoint(x: wave * 0.35 + 1.1, y: 0.8)))
                    }
                }
                .overlay(shape.stroke(LinearGradient(colors: [tint.opacity(rim), tint.opacity(rim * 0.28), tint.opacity(rim)],
                    startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 1))
                .offset(y: wave * 1.25)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

// Opposing crests flex only the reflective surface. Text and hit areas stay fixed.
private struct LiquidOutline: Shape {
    let wave: Double
    func path(in rect: CGRect) -> Path {
        let w = rect.width, h = rect.height
        let r = min(10, min(w, h) * 0.36)
        let d = CGFloat(wave) * min(4, h * 0.14)
        var p = Path()
        p.move(to: CGPoint(x: r, y: 0))
        p.addCurve(to: CGPoint(x: w-r, y: 0), control1: CGPoint(x: w*0.32, y: d), control2: CGPoint(x: w*0.68, y: -d))
        p.addQuadCurve(to: CGPoint(x: w, y: r), control: CGPoint(x: w, y: 0))
        p.addLine(to: CGPoint(x: w, y: h-r))
        p.addQuadCurve(to: CGPoint(x: w-r, y: h), control: CGPoint(x: w, y: h))
        p.addCurve(to: CGPoint(x: r, y: h), control1: CGPoint(x: w*0.68, y: h-d), control2: CGPoint(x: w*0.32, y: h+d))
        p.addQuadCurve(to: CGPoint(x: 0, y: h-r), control: CGPoint(x: 0, y: h))
        p.addLine(to: CGPoint(x: 0, y: r))
        p.addQuadCurve(to: CGPoint(x: r, y: 0), control: .zero)
        p.closeSubpath()
        return p
    }
}

struct GlassButtonStyle: ButtonStyle {
    @Environment(\.controlSize) private var size
    @Environment(\.isEnabled) private var enabled
    var recording = false
    func makeBody(configuration: Configuration) -> some View {
        let large = size == .large
        let shape = RoundedRectangle(cornerRadius: large ? 11 : 8, style: .continuous)
        configuration.label
            .font(.system(size: large ? 14 : size == .small ? 11.5 : 13, weight: .medium))
            .padding(.horizontal, large ? 16 : 9)
            .padding(.vertical, large ? 9 : 4)
            .foregroundStyle(recording ? Color.white : configuration.role == .destructive ? Color.red : Color.primary)
            .background(recording ? Color(red: 0.73, green: 0.14, blue: 0.19) : Color.primary.opacity(0.07), in: shape)
            .overlay(shape.strokeBorder(Color.primary.opacity(0.11)))
            .opacity(!enabled ? 0.45 : configuration.isPressed ? 0.76 : 1)
            .contentShape(Rectangle())
            .modifier(ControlMotion(pressed: configuration.isPressed))
    }
}
