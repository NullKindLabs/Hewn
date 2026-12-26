import AppKit
import SwiftUI

/// Compact bottom-centered, click-through, non-activating capsule shown while dictation is
/// actively capturing. It never becomes key, never shows text, receipts, checkmarks or errors,
/// and is hidden synchronously when visibility turns off.
@MainActor
final class OverlayPanelController {
    static let panelSize = NSSize(width: 192, height: 36)

    private var panel: NSPanel?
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
            panel?.orderOut(nil)
        }
    }

    func updateAppearance(_ appearance: NSAppearance?) {
        panel?.appearance = appearance
    }

    @objc private func refreshDisplays() {
        guard visible else { return }
        guard let area = TargetDisplay.screen(for: state.capturedTarget)?.visibleFrame else { panel?.orderOut(nil); return }
        let origin = NSPoint(x: (area.midX - Self.panelSize.width / 2).rounded(), y: area.minY + 34)
        let frame = NSRect(origin: origin, size: Self.panelSize)
        if panel == nil { panel = makePanel(frame: frame) }
        panel?.setFrame(frame, display: true)
        panel?.orderFrontRegardless()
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

struct RecordingIndicatorView: View {
    @ObservedObject var state: AppState
    @AppStorage(StudioTheme.key) private var raw = ""
    @AppStorage(StudioTheme.overrideKey) private var custom = false
    @Environment(\.accessibilityReduceTransparency) private var solid

    var body: some View {
        let theme = StudioTheme.resolve(raw)
        let wave = custom || (raw.isEmpty && state.appSettings.accent != .graphite)
            ? state.appSettings.accent.indicatorWave : theme.ink(true)
        let still = state.effectiveReduceMotion
        ZStack {
            Capsule().fill(theme.base(true).opacity(solid ? 1 : 0.94))
            Capsule().fill(LinearGradient(colors: [wave.opacity(0.16), .clear], startPoint: .top, endPoint: .bottom))
            Capsule().strokeBorder(wave.opacity(0.44), lineWidth: 1)
            if state.indicatorVisible {
                TimelineView(.animation(minimumInterval: 1.0 / 30, paused: still)) { _ in
                    let now = ProcessInfo.processInfo.systemUptime
                    let heights = (0..<33).map { index in
                        let age = Double(32 - index) * 0.018
                        let volume = still ? 0.46 : state.indicatorSample(at: now - age).current
                        return ListeningMeter.height(index: index, level: volume)
                    }
                    Canvas { context, size in
                        let mid = size.height / 2
                        let live = Color(red: 1, green: 0.45, blue: 0.44)
                        context.fill(Path(ellipseIn: CGRect(x: 11, y: mid-7, width: 14, height: 14)), with: .color(live.opacity(0.15)))
                        context.fill(Path(ellipseIn: CGRect(x: 14.5, y: mid-3.5, width: 7, height: 7)), with: .color(live))
                        for (index, height) in heights.enumerated() {
                            let bar = CGRect(x: 34 + CGFloat(index) * 4.45, y: mid-height/2, width: 2.6, height: height)
                            context.fill(Path(roundedRect: bar, cornerRadius: 1.3), with: .color(wave.opacity(0.5 + min(0.5, height / 20))))
                        }
                    }
                }
            }
        }
        .frame(width: OverlayPanelController.panelSize.width, height: OverlayPanelController.panelSize.height)
        .accessibilityHidden(true)
    }
}
