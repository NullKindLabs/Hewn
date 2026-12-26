import AppKit
import SwiftUI

/// Compact bottom-centered, click-through, non-activating capsule shown while dictation is
/// actively capturing. It never becomes key, never shows text, receipts, checkmarks or errors,
/// and is hidden synchronously when visibility turns off.
@MainActor
final class OverlayPanelController {
    static let panelSize = NSSize(width: 138, height: 54)

    // A window can join every Space, but cannot occupy two physical displays.
    private var panels: [NSPanel] = []
    private let state: AppState
    private var visible = false

    init(state: AppState) {
        self.state = state
        NotificationCenter.default.addObserver(self, selector: #selector(refreshDisplays),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(refreshDisplays),
            name: NSWorkspace.activeSpaceDidChangeNotification, object: nil)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(refreshDisplays),
            name: NSWorkspace.screensDidWakeNotification, object: nil)
    }

    func setVisible(_ visible: Bool) {
        self.visible = visible
        if visible {
            refreshDisplays()
        } else {
            for panel in panels { panel.orderOut(nil) }
        }
    }

    func updateAppearance(_ appearance: NSAppearance?) {
        for panel in panels { panel.appearance = appearance }
    }

    @objc private func refreshDisplays() {
        guard visible else { return }
        let screens = NSScreen.screens
        while panels.count > screens.count { panels.removeLast().close() }
        for (index, screen) in screens.enumerated() {
            let area = screen.visibleFrame
            let origin = NSPoint(x: (area.midX - Self.panelSize.width / 2).rounded(),
                                 y: area.minY + 34)
            let frame = NSRect(origin: origin, size: Self.panelSize)
            if index == panels.count { panels.append(makePanel(frame: frame)) }
            let panel = panels[index]
            panel.setFrame(frame, display: true)
            panel.orderFrontRegardless()
        }
    }

    private func makePanel(frame: NSRect) -> NSPanel {
        let p = NSPanel(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.ignoresMouseEvents = true
        p.level = .statusBar
        p.canHide = false
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        p.hidesOnDeactivate = false
        p.isMovable = false
        p.isReleasedWhenClosed = false
        p.becomesKeyOnlyIfNeeded = true
        p.animationBehavior = .none
        p.appearance = state.effectiveNSAppearance

        let host = NSHostingView(rootView: RecordingIndicatorView(state: state))
        host.frame = NSRect(origin: .zero, size: frame.size)
        host.wantsLayer = true
        host.layer?.backgroundColor = NSColor.clear.cgColor
        p.contentView = host
        return p
    }
}

/// Sea Glass recording capsule. The live canvas uses a 92 × 36 coordinate system.
/// A breathing dot on the left, a tapered ink ribbon shaped by recent smoothed microphone RMS levels, and a
/// gently writing quill whose nib stays mathematically locked to the end of the ink line.
/// In silence the dot breathes, the ink keeps a gentle traveling ripple, and the quill rocks in
/// a calm writing cadence. Reduce Motion renders one crisp static frame with no timeline ticks.
struct RecordingIndicatorView: View {
    @ObservedObject var state: AppState

    @AppStorage(StudioTheme.key) private var raw = ""
    @AppStorage(StudioTheme.overrideKey) private var custom = false
    @Environment(\.accessibilityReduceTransparency) private var solid
    private static let ground = Color(red: 0.035, green: 0.10, blue: 0.135)
    private static let liveDot = Color(red: 1.0, green: 0.341, blue: 0.322) // #FF5752
    private func rimGradient(_ wave: Color) -> LinearGradient { LinearGradient(
        colors: [Color.white.opacity(0.13), Color.clear, wave.opacity(0.07)],
        startPoint: .top,
        endPoint: .bottom
    ) }

    var body: some View {
        let theme = StudioTheme.resolve(raw)
        let wave = custom || (raw.isEmpty && state.appSettings.accent != .graphite)
            ? state.appSettings.accent.indicatorWave : theme.ink(true)
        ZStack {
            if !solid {
                VisualEffectView(material: .hudWindow, blendingMode: .behindWindow,
                    state: .active, appearance: NSAppearance(named: .darkAqua))
                    .clipShape(Capsule())
            }
            Capsule(style: .circular)
                .fill(theme.base(true).opacity(solid ? 1 : 0.85))
            Capsule(style: .circular)
                .fill(rimGradient(wave))
            Capsule(style: .circular)
                .strokeBorder(LinearGradient(colors: [wave.opacity(0.85), Color.white.opacity(0.22),
                    wave.opacity(0.56)], startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 1)
            if state.indicatorVisible {
                if state.effectiveReduceMotion {
                    indicatorCanvas(
                        sample: .staticShape,
                        trailingLevel: IndicatorSample.staticShape.delayed,
                        motion: .staticPose,
                        wave: wave
                    )
                } else {
                    TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: !state.indicatorVisible)) { _ in
                        let now = ProcessInfo.processInfo.systemUptime
                        let live = state.indicatorSample(at: now)
                        let trail = state.indicatorSample(at: now - 0.14).current
                        let motion = IndicatorMotion.live(at: now, sample: live)
                        indicatorCanvas(
                            sample: live,
                            trailingLevel: trail,
                            motion: motion,
                            wave: wave
                        )
                    }
                }
            }
        }
        .frame(width: OverlayPanelController.panelSize.width, height: OverlayPanelController.panelSize.height)
        .accessibilityHidden(true)
    }

    private func indicatorCanvas(
        sample: IndicatorSample,
        trailingLevel: Double,
        motion: IndicatorMotion,
        wave: Color
    ) -> some View {
        Canvas { context, size in
            let transform = IndicatorWaveShape.fitTransform(in: size)
            let scale = transform.a

            // Live recording dot with a soft breathing halo on the left.
            let dotCenter = IndicatorWaveShape.recordingDotCenter.applying(transform)
            let haloRadius = motion.haloRadius * scale
            context.fill(
                Path(ellipseIn: CGRect(
                    x: dotCenter.x - haloRadius,
                    y: dotCenter.y - haloRadius,
                    width: haloRadius * 2,
                    height: haloRadius * 2
                )),
                with: .color(Self.liveDot.opacity(motion.haloOpacity))
            )
            let coreRadius: CGFloat = 3.1 * scale
            context.fill(
                Path(ellipseIn: CGRect(
                    x: dotCenter.x - coreRadius,
                    y: dotCenter.y - coreRadius,
                    width: coreRadius * 2,
                    height: coreRadius * 2
                )),
                with: .color(Self.liveDot.opacity(motion.dotOpacity))
            )

            // Tapered cut-nib ink waveform ending exactly at the quill's nib point.
            context.fill(
                IndicatorWaveShape.path(
                    sample: sample,
                    trailingLevel: trailingLevel,
                    nib: motion.nib,
                    wavePhase: motion.wavePhase,
                    idleAmplitude: motion.idleAmplitude,
                    in: size
                ),
                with: .color(wave)
            )

            // Tiny wet-ink bead grounding the nib cleanly onto the ribbon endpoint.
            let nibWorld = motion.nib.applying(transform)
            let beadRadius = motion.nibBeadRadius * scale
            context.fill(
                Path(ellipseIn: CGRect(
                    x: nibWorld.x - beadRadius,
                    y: nibWorld.y - beadRadius,
                    width: beadRadius * 2,
                    height: beadRadius * 2
                )),
                with: .color(wave)
            )

            // Quill pivoted strictly around its nib (0, 0) in design space.
            var quillContext = context
            quillContext.concatenate(transform)
            quillContext.translateBy(x: motion.nib.x, y: motion.nib.y)
            quillContext.rotate(by: .radians(motion.rotation))
            quillContext.fill(
                IndicatorQuillShape.localFeather,
                with: .linearGradient(Gradient(colors: [wave, .white.opacity(motion.quillOpacity), wave]),
                    startPoint: .zero, endPoint: CGPoint(x: 18, y: -17))
            )
            quillContext.stroke(
                IndicatorQuillShape.localSpine,
                with: .color(Self.ground),
                style: StrokeStyle(lineWidth: 0.95, lineCap: .round)
            )
        }
        .frame(width: OverlayPanelController.panelSize.width, height: OverlayPanelController.panelSize.height)
    }
}

/// Frame-by-frame motion state for the floating recording indicator in the 92 × 36 design space.
private struct IndicatorMotion {
    let nib: CGPoint
    let rotation: Double
    let wavePhase: CGFloat
    let idleAmplitude: CGFloat
    let quillOpacity: Double
    let dotOpacity: Double
    let haloRadius: CGFloat
    let haloOpacity: Double
    let nibBeadRadius: CGFloat

    static let staticPose = IndicatorMotion(
        nib: IndicatorQuillShape.nib,
        rotation: 0,
        wavePhase: 0,
        idleAmplitude: 0.95,
        quillOpacity: 0.92,
        dotOpacity: 1.0,
        haloRadius: 4.2,
        haloOpacity: 0.18,
        nibBeadRadius: 0.95
    )

    static func live(at time: TimeInterval, sample: IndicatorSample) -> IndicatorMotion {
        let voice = pow(min(1.0, max(0.0, sample.current)), 0.78)
        let writing = time * 4.4       // ~0.70 Hz gentle writing glide
        let flourish = time * 7.8 + 0.9 // subtle organic secondary cadence
        let pulse = 0.5 + 0.5 * sin(time * 5.2) // ~0.83 Hz live breathing dot

        let dx = max(-2.2, min(2.2, 1.65 * sin(writing) + 0.55 * sin(flourish) * voice))
        let dy = max(-2.5, min(1.4, 1.15 * sin(writing * 2.0 + 0.4) - 2.35 * voice + 0.75 * sin(flourish) * voice))
        let angle = max(-0.16, min(0.11, 0.085 * sin(writing - 0.55) + 0.025 * sin(flourish) - 0.11 * voice))

        return IndicatorMotion(
            nib: CGPoint(
                x: IndicatorQuillShape.nib.x + CGFloat(dx),
                y: IndicatorQuillShape.nib.y + CGFloat(dy)
            ),
            rotation: angle,
            wavePhase: CGFloat(time * 4.8),
            idleAmplitude: 1.65,
            quillOpacity: 0.84 + 0.16 * voice,
            dotOpacity: 0.86 + 0.14 * pulse,
            haloRadius: CGFloat(3.6 + 2.1 * pulse + 0.45 * voice),
            haloOpacity: 0.28 - 0.14 * pulse + 0.10 * voice,
            nibBeadRadius: CGFloat(0.95 + 0.25 * voice)
        )
    }
}

/// Quill geometry in the 92 × 36 indicator space. Local paths put the sharp nib tip at (0, 0)
/// so rotation and translation always pivot around the ink contact point.
enum IndicatorQuillShape {
    static let nib = CGPoint(x: 60.0, y: 27.0)

    static let localFeather: Path = {
        var path = Path()
        path.move(to: .zero)
        path.addLine(to: CGPoint(x: 1.1, y: -3.6))
        path.addLine(to: CGPoint(x: 3.7, y: -4.2))
        path.addLine(to: CGPoint(x: 4.1, y: -5.2))
        path.addCurve(
            to: CGPoint(x: 18.0, y: -17.0),
            control1: CGPoint(x: 3.9, y: -11.4),
            control2: CGPoint(x: 9.0, y: -16.1)
        )
        path.addCurve(
            to: CGPoint(x: 16.0, y: -10.2),
            control1: CGPoint(x: 18.2, y: -14.2),
            control2: CGPoint(x: 17.3, y: -12.0)
        )
        path.addLine(to: CGPoint(x: 11.6, y: -10.0))
        path.addLine(to: CGPoint(x: 14.8, y: -8.3))
        path.addCurve(
            to: CGPoint(x: 5.2, y: -4.2),
            control1: CGPoint(x: 12.2, y: -5.8),
            control2: CGPoint(x: 8.6, y: -4.3)
        )
        path.addLine(to: CGPoint(x: 4.3, y: -3.4))
        path.addLine(to: CGPoint(x: 3.7, y: -1.2))
        path.closeSubpath()
        return path
    }()

    static let localSpine: Path = {
        var path = Path()
        path.move(to: CGPoint(x: 0.6, y: -0.6))
        path.addLine(to: CGPoint(x: 2.5, y: -2.5))
        path.move(to: CGPoint(x: 4.65, y: -4.7))
        path.addQuadCurve(to: CGPoint(x: 15.0, y: -13.6), control: CGPoint(x: 8.8, y: -9.8))
        return path
    }()

    static let feather: Path = localFeather.applying(CGAffineTransform(translationX: nib.x, y: nib.y))
    static let spine: Path = localSpine.applying(CGAffineTransform(translationX: nib.x, y: nib.y))
}

enum IndicatorWaveShape {
    static let canvasSize = CGSize(width: 92.0, height: 36.0)
    static let recordingDotCenter = CGPoint(x: 13.0, y: 18.0)

    private static let start = CGPoint(x: 22.5, y: 18.0)
    private static let segments = 72

    /// Aspect-fit the 92 × 36 indicator space inside `size`.
    static func fitTransform(in size: CGSize) -> CGAffineTransform {
        let scale = min(size.width / canvasSize.width, size.height / canvasSize.height)
        return CGAffineTransform(
            a: scale,
            b: 0,
            c: 0,
            d: scale,
            tx: (size.width - canvasSize.width * scale) / 2.0,
            ty: (size.height - canvasSize.height * scale) / 2.0
        )
    }

    /// Compatibility overload returning the resting-nib waveform path.
    static func path(sample: IndicatorSample, in size: CGSize) -> Path {
        path(
            sample: sample,
            trailingLevel: sample.delayed,
            nib: IndicatorQuillShape.nib,
            wavePhase: 0,
            idleAmplitude: 0.95,
            in: size
        )
    }

    /// Filled outline of one calligraphic pen stroke running from a hairline entry to `nib`.
    /// Broader on downstrokes and finer on upstrokes, filled with the nonzero rule.
    static func path(
        sample: IndicatorSample,
        trailingLevel: Double,
        nib: CGPoint,
        wavePhase: CGFloat,
        idleAmplitude: CGFloat,
        in size: CGSize
    ) -> Path {
        let line = centerline(
            sample: sample,
            trailingLevel: trailingLevel,
            end: nib,
            wavePhase: wavePhase,
            idleAmplitude: idleAmplitude
        )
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
            let taper = smoothstep(s / 0.36) * smoothstep((1 - s) / 0.24)
            let halfWidth = 0.35 + taper * (0.85 + 0.48 * ty)
            let point = line[i]
            upper.append(CGPoint(x: point.x + ty * halfWidth, y: point.y - tx * halfWidth))
            lower.append(CGPoint(x: point.x - ty * halfWidth, y: point.y + tx * halfWidth))
        }

        var path = Path()
        path.addLines(upper + lower.reversed())
        path.closeSubpath()
        return path.applying(fitTransform(in: size))
    }

    /// Traveling ink wave inside a sine envelope, easing smoothly down onto `end` so the
    /// waveform stays visibly alive in silence and terminates cleanly beneath the nib.
    private static func centerline(
        sample: IndicatorSample,
        trailingLevel: Double,
        end: CGPoint,
        wavePhase: CGFloat,
        idleAmplitude: CGFloat
    ) -> [CGPoint] {
        let current = perceptual(sample.current)
        let delayed = perceptual(sample.delayed)
        let trail = perceptual(trailingLevel)

        return (0...segments).map { i in
            let s = CGFloat(i) / CGFloat(segments)
            let envelope = sin(CGFloat.pi * s)
            let level: CGFloat
            if s >= 0.55 {
                let u = (s - 0.55) / 0.45
                level = delayed + (current - delayed) * u
            } else {
                let u = s / 0.55
                level = trail + (delayed - trail) * u
            }
            let amplitude = envelope * (idleAmplitude + 7.2 * level)
            let descent = (end.y - start.y) * smoothstep((s - 0.42) / 0.58)
            let x = start.x + (end.x - start.x) * s
            let y = start.y - amplitude * sin(5.0 * CGFloat.pi * s + wavePhase) + descent
            return CGPoint(x: x, y: y)
        }
    }

    private static func perceptual(_ raw: Double) -> CGFloat {
        CGFloat(pow(min(1.0, max(0.0, raw)), 0.78))
    }

    private static func smoothstep(_ value: CGFloat) -> CGFloat {
        let t = min(1, max(0, value))
        return t * t * (3 - 2 * t)
    }
}
