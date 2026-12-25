import AppKit
import SwiftUI

/// Small bottom-centered, click-through, non-activating capsule shown only while a shortcut
/// dictation is actively capturing (held Option or locked hands-free). It never becomes key,
/// never shows text, receipts, checkmarks or errors, and is hidden synchronously on release,
/// Escape, chord, capture loss, limit, timeout or cancellation.
@MainActor
final class OverlayPanelController {
    private var panel: NSPanel?
    private let state: AppState

    init(state: AppState) {
        self.state = state
    }

    func setVisible(_ visible: Bool) {
        if visible {
            show()
        } else {
            panel?.orderOut(nil)
        }
    }

    func updateAppearance(_ appearance: NSAppearance?) {
        panel?.appearance = appearance
    }

    private func show() {
        let p = ensurePanel()
        p.appearance = state.effectiveNSAppearance
        position(p)
        p.orderFrontRegardless()
    }

    private func ensurePanel() -> NSPanel {
        if let panel { return panel }
        let p = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 64, height: 26),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.ignoresMouseEvents = true
        p.level = .floating
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        p.hidesOnDeactivate = false
        p.isMovable = false
        p.isReleasedWhenClosed = false
        p.becomesKeyOnlyIfNeeded = true
        p.animationBehavior = .none
        p.appearance = state.effectiveNSAppearance

        let host = NSHostingView(rootView: RecordingIndicatorView(state: state))
        host.frame = NSRect(x: 0, y: 0, width: 64, height: 26)
        host.wantsLayer = true
        host.layer?.backgroundColor = NSColor.clear.cgColor
        p.contentView = host
        self.panel = p
        return p
    }

    private func position(_ p: NSPanel) {
        let screen = NSScreen.main ?? NSScreen.screens.first
        guard let visible = screen?.visibleFrame else { return }
        let x = visible.midX - p.frame.width / 2
        let y = visible.minY + 34
        p.setFrameOrigin(NSPoint(x: x, y: y))
    }
}

/// 64 × 26 pt ink-dark capsule holding the Afterquill signature: a resting quill whose nib lays
/// down one tapered line of ink. Only the ink moves, voiced by the smoothed local RMS level: the
/// current sample drives the center of the line, a ~75 ms delayed sample drives its shoulders.
/// Quiet speech settles to a thin thread. Reduce Motion draws the approved static sample.
struct RecordingIndicatorView: View {
    @ObservedObject var state: AppState

    private static let ground = Color(red: 12.0 / 255.0, green: 13.0 / 255.0, blue: 16.0 / 255.0) // #0C0D10

    var body: some View {
        ZStack {
            Capsule(style: .continuous)
                .fill(Self.ground)
            Capsule(style: .continuous)
                .strokeBorder(Color.white.opacity(0.25), lineWidth: 1)
            if state.indicatorVisible {
                let wave = state.appSettings.accent.indicatorWave
                quillCanvas(ink: wave)
                if state.effectiveReduceMotion {
                    waveCanvas(sample: .staticShape, wave: wave)
                } else {
                    TimelineView(.animation(minimumInterval: 1.0 / 60.0, paused: !state.indicatorVisible)) { _ in
                        waveCanvas(
                            sample: state.indicatorSample(at: ProcessInfo.processInfo.systemUptime),
                            wave: wave
                        )
                    }
                }
            }
        }
        .frame(width: 64, height: 26)
        .accessibilityHidden(true)
    }

    private func waveCanvas(sample: IndicatorSample, wave: Color) -> some View {
        Canvas { context, size in
            context.fill(IndicatorWaveShape.path(sample: sample, in: size), with: .color(wave))
        }
        .frame(width: 62, height: 24)
    }

    /// Drawn outside the timeline so the quill stays still and is not redrawn per frame. It is
    /// dimmer than the ink, so the voice remains the brightest thing in the capsule.
    private func quillCanvas(ink: Color) -> some View {
        Canvas { context, size in
            let transform = IndicatorWaveShape.fitTransform(in: size)
            context.fill(IndicatorQuillShape.feather.applying(transform), with: .color(ink.opacity(0.72)))
            context.stroke(
                IndicatorQuillShape.spine.applying(transform),
                with: .color(Self.ground),
                style: StrokeStyle(lineWidth: 0.7 * transform.a, lineCap: .round)
            )
        }
        .frame(width: 62, height: 24)
    }
}

/// Quill in the 62 × 24 indicator space. The nib rests exactly where the ink line ends, and the
/// vane carries one notch, echoing the barb of the Afterquill mark.
enum IndicatorQuillShape {
    static let nib = CGPoint(x: 41.5, y: 17)

    static let feather: Path = {
        var path = Path()
        path.move(to: nib)
        path.addLine(to: CGPoint(x: 44.5, y: 12.7))
        path.addCurve(
            to: CGPoint(x: 54.6, y: 3.6),
            control1: CGPoint(x: 44.6, y: 7.8),
            control2: CGPoint(x: 48.4, y: 4.4)
        )
        path.addCurve(
            to: CGPoint(x: 53.2, y: 8.7),
            control1: CGPoint(x: 54.6, y: 5.6),
            control2: CGPoint(x: 54.1, y: 7.3)
        )
        path.addLine(to: CGPoint(x: 50.9, y: 9.2))
        path.addLine(to: CGPoint(x: 52.2, y: 10))
        path.addCurve(
            to: CGPoint(x: 45.3, y: 13.4),
            control1: CGPoint(x: 50.4, y: 12),
            control2: CGPoint(x: 48, y: 13.2)
        )
        path.closeSubpath()
        return path
    }()

    static let spine: Path = {
        var path = Path()
        path.move(to: CGPoint(x: 44.9, y: 13.05))
        path.addQuadCurve(to: CGPoint(x: 51.6, y: 6.3), control: CGPoint(x: 47.6, y: 9))
        return path
    }()
}

enum IndicatorWaveShape {
    private static let start = CGPoint(x: 8.5, y: 12)
    private static let segments = 72

    /// Aspect-fit the 62 × 24 indicator space inside `size`.
    static func fitTransform(in size: CGSize) -> CGAffineTransform {
        let scale = min(size.width / 62.0, size.height / 24.0)
        return CGAffineTransform(
            a: scale,
            b: 0,
            c: 0,
            d: scale,
            tx: (size.width - 62.0 * scale) / 2.0,
            ty: (size.height - 24.0 * scale) / 2.0
        )
    }

    /// Filled outline of one pen stroke running from a hairline entry to the quill's nib. Like a
    /// cut nib, it is broader on downstrokes and finer on upstrokes. Fill with the nonzero rule.
    static func path(sample: IndicatorSample, in size: CGSize) -> Path {
        let line = centerline(sample: sample)
        var upper: [CGPoint] = []
        var lower: [CGPoint] = []
        upper.reserveCapacity(line.count)
        lower.reserveCapacity(line.count)

        for i in line.indices {
            let before = line[max(0, i - 1)]
            let after = line[min(line.count - 1, i + 1)]
            let dx = after.x - before.x
            let dy = after.y - before.y
            let length = max(0.001, (dx * dx + dy * dy).squareRoot())
            let tx = dx / length
            let ty = dy / length

            let s = CGFloat(i) / CGFloat(segments)
            let taper = smoothstep(s / 0.4) * smoothstep((1 - s) / 0.3)
            let halfWidth = 0.2 + taper * (0.6 + 0.35 * ty)
            let point = line[i]
            upper.append(CGPoint(x: point.x + ty * halfWidth, y: point.y - tx * halfWidth))
            lower.append(CGPoint(x: point.x - ty * halfWidth, y: point.y + tx * halfWidth))
        }

        var path = Path()
        path.addLines(upper + lower.reversed())
        path.closeSubpath()
        return path.applying(fitTransform(in: size))
    }

    /// Two and a half waves inside a sine envelope, easing down onto the nib.
    private static func centerline(sample: IndicatorSample) -> [CGPoint] {
        let current = CGFloat(sample.current)
        let delayed = CGFloat(sample.delayed)
        let end = IndicatorQuillShape.nib
        return (0...segments).map { i in
            let s = CGFloat(i) / CGFloat(segments)
            let envelope = sin(CGFloat.pi * s)
            let level = delayed + (current - delayed) * envelope
            let amplitude = envelope * (0.7 + 6.6 * level)
            let descent = (end.y - start.y) * smoothstep((s - 0.5) / 0.5)
            let x = start.x + (end.x - start.x) * s
            let y = start.y - amplitude * sin(5 * CGFloat.pi * s) + descent
            return CGPoint(x: x, y: y)
        }
    }

    private static func smoothstep(_ value: CGFloat) -> CGFloat {
        let t = min(1, max(0, value))
        return t * t * (3 - 2 * t)
    }
}
