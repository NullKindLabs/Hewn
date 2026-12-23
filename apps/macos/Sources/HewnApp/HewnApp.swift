import AppKit
import SwiftUI

@main
struct HewnMacApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    var body: some Scene {
        WindowGroup("Hewn") {
            RootView(state: delegate.state)
                .frame(minWidth: 820, minHeight: 580)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1020, height: 700)
        .commands {
            CommandGroup(replacing: .newItem) {}
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let state = AppState()
    private var overlayController: OverlayPanelController?
    private var statusItem: NSStatusItem?
    private weak var mainWindow: NSWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)

        overlayController = OverlayPanelController(state: state)
        state.onOverlayChanged = { [weak self] visible in
            self?.overlayController?.setVisible(visible)
        }
        state.onAppearanceChanged = { [weak self] appearance in
            self?.applyAppearance(appearance)
        }
        state.onShowMainWindow = { [weak self] in
            self?.showMainWindow()
        }

        setupTrayIcon()
        applyAppearance(state.effectiveNSAppearance)

        DispatchQueue.main.async { [weak self] in
            self?.configureMainWindow()
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showMainWindow()
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        state.shutdown()
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        sender.orderOut(nil)
        return false
    }

    private func applyAppearance(_ appearance: NSAppearance?) {
        NSApp.appearance = appearance
        mainWindow?.appearance = appearance
        mainWindow?.contentView?.needsDisplay = true
        overlayController?.updateAppearance(appearance)
    }

    private func configureMainWindow() {
        guard let window = NSApp.windows.first(where: { !($0 is NSPanel) }) else { return }
        mainWindow = window
        window.delegate = self
        window.isOpaque = false
        window.backgroundColor = .clear
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.styleMask.insert(.fullSizeContentView)
        window.isMovableByWindowBackground = true
        window.appearance = state.effectiveNSAppearance
        window.center()
        window.makeKeyAndOrderFront(nil)
    }

    private func showMainWindow() {
        if let window = mainWindow ?? NSApp.windows.first(where: { !($0 is NSPanel) }) {
            window.makeKeyAndOrderFront(nil)
        }
        NSApp.activate(ignoringOtherApps: true)
    }

    private func setupTrayIcon() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let button = item.button {
            let img = makeTemplateIcon(size: NSSize(width: 18, height: 18))
            img.isTemplate = true
            button.image = img
            button.toolTip = "Hewn — Local Dictation"
        }

        let menu = NSMenu()
        let dictateItem = NSMenuItem(title: "Start / Stop Dictation", action: #selector(toggleDictation), keyEquivalent: "")
        dictateItem.target = self
        menu.addItem(dictateItem)

        let openItem = NSMenuItem(title: "Open Hewn", action: #selector(openHewn), keyEquivalent: "")
        openItem.target = self
        menu.addItem(openItem)

        let reviewItem = NSMenuItem(title: "Open Review", action: #selector(openReview), keyEquivalent: "")
        reviewItem.target = self
        menu.addItem(reviewItem)

        menu.addItem(NSMenuItem.separator())

        let quitItem = NSMenuItem(title: "Quit Hewn", action: #selector(quitHewn), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)

        item.menu = menu
        statusItem = item
    }

    @objc private func toggleDictation() {
        state.startDictation(triggerMode: "toggle")
    }

    @objc private func openHewn() {
        showMainWindow()
    }

    @objc private func openReview() {
        state.destination = .review
        showMainWindow()
    }

    @objc private func quitHewn() {
        NSApp.terminate(nil)
    }

    private func makeTemplateIcon(size: NSSize) -> NSImage {
        let image = NSImage(size: size)
        image.lockFocus()
        let path = NSBezierPath()
        let w = size.width
        let h = size.height
        path.move(to: NSPoint(x: w * 0.14, y: h * 0.28))
        path.line(to: NSPoint(x: w * 0.30, y: h * 0.72))
        path.line(to: NSPoint(x: w * 0.50, y: h * 0.42))
        path.line(to: NSPoint(x: w * 0.70, y: h * 0.72))
        path.line(to: NSPoint(x: w * 0.86, y: h * 0.28))
        path.lineWidth = 2.1
        path.lineCapStyle = .round
        path.lineJoinStyle = .round
        NSColor.black.setStroke()
        path.stroke()
        image.unlockFocus()
        return image
    }
}

struct RootView: View {
    @ObservedObject var state: AppState

    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let isDark = (state.effectiveColorScheme ?? colorScheme) == .dark
        ZStack(alignment: .bottomTrailing) {
            if state.destination == .setup {
                SetupView(state: state)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(HewnPalette.contentBackground(isDark: isDark).ignoresSafeArea())
            } else {
                HStack(spacing: 0) {
                    sidebar
                    Divider()
                        .overlay(isDark ? Color.white.opacity(0.08) : Color.black.opacity(0.08))
                    detailContent
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(HewnPalette.contentBackground(isDark: isDark))
                }
            }

            if let toast = state.toast {
                toastView(toast, isDark: isDark)
                    .padding(20)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .background(Color.clear)
        .ignoresSafeArea(.container, edges: .top)
        .preferredColorScheme(state.effectiveColorScheme)
        .animation(state.effectiveReduceMotion ? nil : .easeOut(duration: 0.18), value: state.toast)
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 6) {
            // Clears native macOS traffic lights cleanly.
            Spacer().frame(height: 30)

            Button {
                state.destination = .dictation
            } label: {
                HStack(spacing: 9) {
                    BrandMark(size: 24)
                    Text("Hewn")
                        .font(.system(size: 15, weight: .semibold))
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
            }
            .buttonStyle(.plain)
            .padding(.bottom, 10)

            navButton(.dictation, title: "Dictation", icon: "waveform")
            navButton(.languages, title: "Languages", icon: "globe")
            navButton(.models, title: "Local models", icon: "shippingbox")
            navButton(.settings, title: "Settings", icon: "gearshape")

            if state.activeSession != nil {
                navButton(.review, title: "Review", icon: "doc.text.magnifyingglass")
            }

            Spacer()

            navButton(.setup, title: "Setup", icon: "sparkles")

            HStack(spacing: 6) {
                Circle()
                    .fill(state.speechModelInstalled != nil ? Color(red: 0.30, green: 0.80, blue: 0.58) : Color(red: 0.94, green: 0.68, blue: 0.24))
                    .frame(width: 7, height: 7)
                Text(state.speechModelInstalled != nil ? "Offline ready" : "Model needed")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 12)
            .padding(.top, 6)
            .padding(.bottom, 14)
        }
        .padding(.horizontal, 10)
        .frame(width: 210)
        .background(
            ZStack {
                VisualEffectView(
                    material: .sidebar,
                    blendingMode: .behindWindow,
                    state: .active,
                    appearance: state.effectiveNSAppearance
                )
                HewnPalette.sidebarTint(isDark: (state.effectiveColorScheme ?? colorScheme) == .dark)
            }
            .ignoresSafeArea()
        )
    }

    private func navButton(_ target: SidebarDestination, title: String, icon: String) -> some View {
        let selected: Bool = {
            if target == .languages { return state.destination == .settings && state.settingsTab == .languages }
            if target == .models { return state.destination == .settings && state.settingsTab == .models }
            if target == .settings { return state.destination == .settings && state.settingsTab != .languages && state.settingsTab != .models }
            return state.destination == target
        }()

        return Button {
            switch target {
            case .languages:
                state.settingsTab = .languages
                state.destination = .settings
            case .models:
                state.settingsTab = .models
                state.destination = .settings
            case .settings:
                if state.settingsTab == .languages || state.settingsTab == .models {
                    state.settingsTab = .dictation
                }
                state.destination = .settings
            default:
                state.destination = target
            }
        } label: {
            HStack(spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: 13))
                    .frame(width: 18)
                Text(title)
                    .font(.system(size: 13, weight: selected ? .semibold : .regular))
                Spacer()
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(
                selected ? Color.primary.opacity(0.11) : Color.clear,
                in: RoundedRectangle(cornerRadius: 8, style: .continuous)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder
    private var detailContent: some View {
        if let err = state.bootstrapError {
            VStack(spacing: 12) {
                Text("Could not start Hewn runtime")
                    .font(.system(size: 18, weight: .semibold))
                Text(err).foregroundStyle(.secondary)
            }
            .padding(32)
        } else {
            switch state.destination {
            case .dictation:
                DictationView(state: state)
            case .settings, .languages, .models:
                SettingsView(state: state)
            case .review:
                ReviewView(state: state)
            case .setup:
                SetupView(state: state)
            }
        }
    }

    private func toastView(_ toast: ToastMessage, isDark: Bool) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(toast.headline)
                    .font(.system(size: 12.5, weight: .semibold))
                if let detail = toast.detail {
                    Text(detail)
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(HewnPalette.cardBackground(isDark: isDark))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(HewnPalette.cardBorder(isDark: isDark), lineWidth: 0.8)
        )
        .shadow(color: .black.opacity(isDark ? 0.40 : 0.14), radius: 14, y: 6)
        .frame(maxWidth: 360)
    }
}
