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

/// 64 × 26 pt dark capsule around the approved 62 × 24 continuous two-stroke wave. The wave
/// is voiced by the smoothed local RMS level: current sample drives the center, a ~75 ms
/// delayed sample drives the shoulders. Reduce Motion draws the approved static shape.
struct RecordingIndicatorView: View {
    @ObservedObject var state: AppState

    var body: some View {
        ZStack {
            Capsule(style: .continuous)
                .fill(Color(red: 12.0 / 255.0, green: 13.0 / 255.0, blue: 16.0 / 255.0)) // #0C0D10
            Capsule(style: .continuous)
                .strokeBorder(Color.white.opacity(0.25), lineWidth: 1)
            if state.indicatorVisible {
                let wave = state.appSettings.accent.indicatorWave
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
            let path = IndicatorWaveShape.path(sample: sample, in: size)
            context.stroke(
                path,
                with: .color(wave),
                style: StrokeStyle(lineWidth: 2.2, lineCap: .round, lineJoin: .round)
            )
        }
        .frame(width: 62, height: 24)
    }
}

enum IndicatorWaveShape {
    /// Continuous line with two rising strokes inspired by the folded-wave Afterquill mark. Path
    /// coordinates follow the approved 62 × 24 prototype with a 2.2 pt round stroke.
    static func path(sample: IndicatorSample, in size: CGSize) -> Path {
        let scale = min(size.width / 62.0, size.height / 24.0)
        let ox = (size.width - 62.0 * scale) / 2.0
        let oy = (size.height - 24.0 * scale) / 2.0
        func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: ox + x * scale, y: oy + y * scale)
        }
        let a = CGFloat(1.0 + 6.0 * sample.delayed)
        let b = CGFloat(1.0 + 7.0 * sample.current)
        let top = 12.0 - a
        let low = 12.0 + b

        var path = Path()
        path.move(to: point(9, 12))
        path.addLine(to: point(14, 12))
        path.addCurve(to: point(24, top), control1: point(18, 12), control2: point(20, top))
        path.addCurve(to: point(28, low), control1: point(27, top), control2: point(25, low))
        // SVG smooth curve S36 (12-b) 39 (12-b): reflected first control from (25, low) about (28, low).
        path.addCurve(to: point(39, 12 - b), control1: point(31, low), control2: point(36, 12 - b))
        path.addCurve(to: point(43, 12 + a), control1: point(42, 12 - b), control2: point(40, 12 + a))
        path.addCurve(to: point(51, 12), control1: point(46, 12 + a), control2: point(47, 12))
        path.addLine(to: point(53, 12))
        return path
    }
}
