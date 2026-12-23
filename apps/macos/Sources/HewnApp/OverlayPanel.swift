import AppKit
import SwiftUI

/// Borderless, transparent, non-activating floating NSPanel for the Pixel Swarm recording HUD.
/// Uses real behind-window `NSVisualEffectView` glass clipped to a continuous pill — NO square plate!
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
            contentRect: NSRect(x: 0, y: 0, width: 420, height: 84),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.ignoresMouseEvents = true
        p.level = .floating
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        p.hidesOnDeactivate = false
        p.isMovable = false
        p.appearance = state.effectiveNSAppearance

        let host = NSHostingView(rootView: OverlayHUDView(state: state))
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

struct OverlayHUDView: View {
    @ObservedObject var state: AppState

    var body: some View {
        let content = hudContent
        HStack(spacing: 14) {
            PixelSwarmView(
                mode: content.mode,
                reduceMotion: state.effectiveReduceMotion,
                size: 36
            )

            VStack(alignment: .leading, spacing: 2) {
                Text(content.title)
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(content.titleColor)
                    .fixedSize(horizontal: false, vertical: true)

                if let hint = content.hint {
                    // Never clamp unconfirmed-paste instructions so duplicate pastes are avoided!
                    Text(hint)
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Spacer(minLength: 4)

            if let badge = content.trailingKeys {
                HStack(spacing: 3) {
                    ForEach(badge, id: \.self) { k in
                        KeyCap(text: k)
                    }
                }
            }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 12)
        .frame(maxWidth: 400, minHeight: 62)
        .background(
            VisualEffectView(
                material: .hudWindow,
                blendingMode: .behindWindow,
                state: .active,
                cornerRadius: 24,
                appearance: state.effectiveNSAppearance
            )
        )
        .overlay(
            RoundedRectangle(cornerRadius: 24, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.18), lineWidth: 0.9)
        )
        .clipShape(RoundedRectangle(cornerRadius: 24, style: .continuous))
        .padding(10)
        .preferredColorScheme(state.effectiveColorScheme)
    }

    private struct HUDContent {
        var mode: PixelSwarmView.Mode
        var title: String
        var hint: String?
        var titleColor: Color
        var trailingKeys: [String]?
    }

    private var hudContent: HUDContent {
        guard let session = state.activeSession else {
            return HUDContent(
                mode: .idle,
                title: "Hewn",
                hint: "Hold ⌥ Option in any text field.",
                titleColor: .primary,
                trailingKeys: ["⌥"]
            )
        }

        switch session.stage {
        case .idle:
            return HUDContent(
                mode: .idle,
                title: "Hewn",
                hint: "Hold ⌥ Option in any text field.",
                titleColor: .primary,
                trailingKeys: ["⌥"]
            )
        case .recording:
            return HUDContent(
                mode: .listening(level: state.effectiveReduceMotion ? 0 : state.audioLevel),
                title: "Listening",
                hint: session.triggerMode == "toggle" ? "Click Stop to transcribe · Esc cancels" : "Release ⌥ Option to transcribe · Esc cancels",
                titleColor: .primary,
                trailingKeys: nil
            )
        case .transcribing:
            return HUDContent(
                mode: .resolving,
                title: "Transcribing locally…",
                hint: "Esc cancels",
                titleColor: .primary,
                trailingKeys: nil
            )
        case .rendering:
            return HUDContent(
                mode: .resolving,
                title: "Rendering script…",
                hint: nil,
                titleColor: .primary,
                trailingKeys: nil
            )
        case .inserting:
            return HUDContent(
                mode: .resolving,
                title: "Inserting at cursor…",
                hint: nil,
                titleColor: .primary,
                trailingKeys: nil
            )
        case .review:
            return HUDContent(
                mode: .copied,
                title: "Ready for review",
                hint: "Opened in Hewn",
                titleColor: .primary,
                trailingKeys: nil
            )
        case .ready:
            if let receipt = session.receipt {
                if receipt.pasted {
                    return HUDContent(
                        mode: .confirmedCheck,
                        title: receipt.headline,
                        hint: "Transcript remains on clipboard.",
                        titleColor: Color(red: 0.34, green: 0.84, blue: 0.64),
                        trailingKeys: nil
                    )
                }
                if receipt.outcome == .unconfirmed {
                    return HUDContent(
                        mode: .unconfirmed,
                        title: receipt.headline,
                        hint: receipt.detail,
                        titleColor: Color(red: 0.96, green: 0.72, blue: 0.28),
                        trailingKeys: nil
                    )
                }
                if receipt.copiedToClipboard {
                    return HUDContent(
                        mode: .copied,
                        title: receipt.headline,
                        hint: receipt.detail,
                        titleColor: .primary,
                        trailingKeys: ["⌘", "V"]
                    )
                }
            }
            return HUDContent(
                mode: .copied,
                title: "Ready",
                hint: session.receipt?.detail,
                titleColor: .primary,
                trailingKeys: nil
            )
        case .error:
            if session.receipt?.outcome == .unconfirmed {
                return HUDContent(
                    mode: .unconfirmed,
                    title: session.receipt?.headline ?? "Paste not confirmed",
                    hint: session.receipt?.detail ?? "Check the field. Paste only if text is missing.",
                    titleColor: Color(red: 0.96, green: 0.72, blue: 0.28),
                    trailingKeys: nil
                )
            }
            return HUDContent(
                mode: .error,
                title: "Could not complete",
                hint: session.errorMessage ?? session.receipt?.detail ?? "Open Hewn for details.",
                titleColor: Color(red: 0.96, green: 0.46, blue: 0.56),
                trailingKeys: nil
            )
        case .cancelled:
            return HUDContent(
                mode: .cancelled,
                title: "Cancelled",
                hint: "Nothing inserted.",
                titleColor: .secondary,
                trailingKeys: nil
            )
        }
    }
}
