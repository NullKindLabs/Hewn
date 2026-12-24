import AppKit
import Combine
import Foundation
import os
import SwiftUI
import UniformTypeIdentifiers

@MainActor
final class AppState: ObservableObject {
    @Published var destination: SidebarDestination = .dictation
    @Published var preferences: GlobalPreferences = .default
    @Published var appSettings: AppSettings = .default
    @Published var overrides: [String: AppOverride] = [:]
    @Published var glossary: Glossary = .empty
    @Published var history: [HistoryEntry] = []
    @Published var catalog: CatalogPayload?
    @Published var installedModels: [InstalledModel] = []
    @Published var workerStatus = WorkerStatus(whisperCliPath: nil, llamaCliPath: nil, whisperAvailable: false, llamaAvailable: false)
    @Published var permissions = Permissions.current()
    @Published var dataDir = ""
    @Published var tmpDir = ""
    @Published var version = "0.1.0"
    @Published var bootstrapError: String?

    @Published var activeSession: ActiveSession?
    @Published var audioLevel: Double = 0
    @Published var overlayVisible = false
    @Published var hotkeyActive = false
    @Published var reduceMotionPref: Bool = UserDefaults.standard.bool(forKey: "hewn.reduceMotion")
    @Published var osReduceMotion: Bool = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    @Published var activeDownloads: [String: DownloadProgressEvent] = [:]
    @Published var toast: ToastMessage?
    @Published var settingsTab: SettingsTab = .dictation
    @Published var isBusyModelOp = false
    @Published var typedInput = "क्या कर रहे हो?"
    @Published var systemIsDark: Bool = AppState.detectSystemDark()

    enum SettingsTab: String, CaseIterable, Identifiable {
        case dictation, languages, models, appearance, privacy
        var id: String { rawValue }
        var title: String {
            switch self {
            case .dictation: return "Dictation"
            case .languages: return "Languages"
            case .models: return "Local models"
            case .appearance: return "Appearance"
            case .privacy: return "Privacy"
            }
        }
        var systemImage: String {
            switch self {
            case .dictation: return "mic"
            case .languages: return "globe"
            case .models: return "shippingbox"
            case .appearance: return "circle.lefthalf.filled"
            case .privacy: return "lock.shield"
            }
        }
    }

    var effectiveReduceMotion: Bool {
        reduceMotionPref || osReduceMotion
    }

    var effectiveColorScheme: ColorScheme? {
        switch appSettings.theme {
        case .dark: return .dark
        case .light: return .light
        case .system: return systemIsDark ? .dark : .light
        }
    }

    var effectiveNSAppearance: NSAppearance? {
        switch appSettings.theme {
        case .dark: return NSAppearance(named: .darkAqua)
        case .light: return NSAppearance(named: .aqua)
        case .system: return nil
        }
    }

    var speechModelInstalled: InstalledModel? {
        installedModels.first(where: { $0.kind == "speech" })
    }

    var rewriteModelInstalled: InstalledModel? {
        installedModels.first(where: { $0.kind == "rewrite" })
    }

    private let bridge: HewnBridge?
    private let recorder = AudioRecorder()
    private let hotkey = HotkeyMonitor()
    private let processingActive = OSAllocatedUnfairLock(initialState: false)
    private var capturedTarget: CapturedTarget?
    private var currentSessionId: String?
    private var hideOverlayTask: Task<Void, Never>?
    private var permissionTimer: Timer?
    private var toastTask: Task<Void, Never>?
    private var appearanceObserver: NSObjectProtocol?
    private var motionObserver: NSObjectProtocol?
    var onAppearanceChanged: ((NSAppearance?) -> Void)?
    var onShowMainWindow: (() -> Void)?
    var onOverlayChanged: ((Bool) -> Void)?

    init() {
        let workerDir = Self.resolvePackagedWorkerDir()
        var initBridge: HewnBridge?
        do {
            initBridge = try HewnBridge(dataDir: nil, workerDir: workerDir)
        } catch {
            if let dec = error as? DecodingError {
                bootstrapError = "\(dec)"
            } else {
                bootstrapError = error.localizedDescription
            }
        }
        self.bridge = initBridge

        wireCallbacks()
        loadBootstrap()
        startObservers()
        startHotkeyIfPossible()
    }

    func shutdown() {
        permissionTimer?.invalidate()
        permissionTimer = nil
        hideOverlayTask?.cancel()
        toastTask?.cancel()
        hotkey.stop()
        recorder.cancel()
        if let obs = appearanceObserver {
            DistributedNotificationCenter.default().removeObserver(obs)
        }
        if let obs = motionObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(obs)
        }
    }

    private static func resolvePackagedWorkerDir() -> String? {
        if let res = Bundle.main.resourceURL?.appendingPathComponent("worker"),
           FileManager.default.fileExists(atPath: res.path) {
            return res.path
        }
        // Fallback during `swift run` from repo root.
        let dev = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
            .appendingPathComponent("apps/desktop/src-tauri/resources/worker")
        if FileManager.default.fileExists(atPath: dev.path) {
            return dev.path
        }
        return nil
    }

    private static func detectSystemDark() -> Bool {
        let style = UserDefaults.standard.string(forKey: "AppleInterfaceStyle")
        return style?.lowercased() == "dark"
    }

    private func wireCallbacks() {
        bridge?.setDownloadProgressHandler { [weak self] event in
            Task { @MainActor [weak self] in
                guard let self else { return }
                if event.state == "completed" || event.state == "cancelled" || event.state == "failed" {
                    self.activeDownloads.removeValue(forKey: event.modelId)
                } else {
                    self.activeDownloads[event.modelId] = event
                }
            }
        }

        recorder.onLevel = { [weak self] level in
            Task { @MainActor [weak self] in
                guard let self else { return }
                guard !self.effectiveReduceMotion,
                      self.activeSession?.stage == .recording else {
                    if self.audioLevel != 0 { self.audioLevel = 0 }
                    return
                }
                self.audioLevel = Double(level)
            }
        }

        let recorderRef = self.recorder
        let processingRef = self.processingActive
        hotkey.isSessionActive = {
            recorderRef.isRecording() || processingRef.withLock { $0 }
        }
        hotkey.onOptionDown = { [weak self] in
            Task { @MainActor [weak self] in
                self?.startDictation(triggerMode: "hold")
            }
        }
        hotkey.onOptionUp = { [weak self] in
            Task { @MainActor [weak self] in
                self?.stopAndProcessDictation()
            }
        }
        hotkey.onOptionComboCancel = { [weak self] in
            Task { @MainActor [weak self] in
                self?.cancelActiveDictation(silent: true)
            }
        }
        hotkey.onEscapeCancel = { [weak self] in
            Task { @MainActor [weak self] in
                self?.cancelActiveDictation(silent: false)
            }
        }
    }

    private func startObservers() {
        appearanceObserver = DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("AppleInterfaceThemeChangedNotification"),
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.systemIsDark = Self.detectSystemDark()
                self.onAppearanceChanged?(self.effectiveNSAppearance)
            }
        }

        motionObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.osReduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
                if self.effectiveReduceMotion {
                    self.audioLevel = 0
                }
            }
        }

        permissionTimer = Timer.scheduledTimer(withTimeInterval: 1.8, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.refreshPermissions()
            }
        }
    }

    func loadBootstrap() {
        guard let bridge else { return }
        do {
            let payload = try bridge.bootstrap()
            version = payload.version
            dataDir = payload.dataDir
            tmpDir = payload.tmpDir
            preferences = payload.preferences
            overrides = payload.overrides
            appSettings = payload.appSettings
            glossary = payload.glossary
            history = payload.history
            catalog = payload.catalog
            installedModels = payload.installedModels
            workerStatus = payload.workerStatus
            if !payload.appSettings.onboardingComplete {
                destination = .setup
            }
            onAppearanceChanged?(effectiveNSAppearance)
        } catch {
            if let dec = error as? DecodingError {
                bootstrapError = "\(dec)"
            } else {
                bootstrapError = error.localizedDescription
            }
        }
    }

    func refreshPermissions() {
        let next = Permissions.current()
        if next != permissions {
            permissions = next
            if next.inputMonitoring && !hotkeyActive {
                startHotkeyIfPossible()
            }
        }
    }

    func startHotkeyIfPossible() {
        if hotkey.start() {
            hotkeyActive = true
        } else {
            hotkeyActive = false
        }
    }

    func requestMicrophonePermission() async {
        _ = await Permissions.requestMicrophone()
        refreshPermissions()
    }

    func requestAccessibilityPermission() {
        _ = Permissions.promptAccessibility()
        refreshPermissions()
    }

    func enableOptionShortcut() {
        let granted = Permissions.requestInputMonitoring()
        refreshPermissions()
        if granted {
            startHotkeyIfPossible()
            showToast("Option shortcut enabled", detail: "Hold ⌥ Option anywhere, speak, and release.", tone: .ok)
        } else {
            Permissions.openInputMonitoringSettings()
            showToast(
                "Allow Input Monitoring",
                detail: "Enable Hewn in System Settings → Privacy & Security → Input Monitoring, then re-check.",
                tone: .info
            )
        }
    }

    // MARK: - Persistence

    func savePreferences(_ next: GlobalPreferences) {
        guard let bridge else { return }
        do {
            preferences = try bridge.savePreferences(next)
        } catch {
            showToast("Could not save languages", detail: error.localizedDescription, tone: .error)
        }
    }

    func saveAppSettings(_ next: AppSettings) {
        guard let bridge else { return }
        do {
            appSettings = try bridge.saveAppSettings(next)
            onAppearanceChanged?(effectiveNSAppearance)
            if !next.saveHistory {
                history = []
            } else {
                refreshHistory()
            }
        } catch {
            showToast("Could not save settings", detail: error.localizedDescription, tone: .error)
        }
    }

    func setReduceMotion(_ enabled: Bool) {
        reduceMotionPref = enabled
        UserDefaults.standard.set(enabled, forKey: "hewn.reduceMotion")
        if effectiveReduceMotion {
            audioLevel = 0
        }
    }

    /// Applies immediately across primary buttons and the held indicator; persists locally.
    func setAccent(_ accent: AccentPreference) {
        guard appSettings.accent != accent else { return }
        let previous = appSettings
        var next = appSettings
        next.accent = accent
        appSettings = next
        guard let bridge else { return }
        do {
            appSettings = try bridge.saveAppSettings(next)
        } catch {
            appSettings = previous
            showToast("Could not save accent", detail: error.localizedDescription, tone: .error)
        }
    }

    func setAppOverride(_ ov: AppOverride) {
        guard let bridge else { return }
        do {
            overrides = try bridge.setAppOverride(ov)
            showToast("Saved app override", detail: ov.appName ?? ov.appId, tone: .ok)
        } catch {
            showToast("Could not save override", detail: error.localizedDescription, tone: .error)
        }
    }

    func resetAppOverride(appId: String) {
        guard let bridge else { return }
        do {
            overrides = try bridge.resetAppOverride(appId: appId)
        } catch {
            showToast("Could not remove override", detail: error.localizedDescription, tone: .error)
        }
    }

    func saveGlossary(_ next: Glossary) {
        guard let bridge else { return }
        do {
            glossary = try bridge.saveGlossary(next)
            showToast("Glossary saved", tone: .ok)
        } catch {
            showToast("Glossary error", detail: error.localizedDescription, tone: .error)
        }
    }

    func refreshHistory() {
        guard let bridge, appSettings.saveHistory else {
            history = []
            return
        }
        if let entries = try? bridge.listHistory() {
            history = entries
        }
    }

    func clearHistory() {
        guard let bridge else { return }
        do {
            history = try bridge.clearHistory()
            showToast("History cleared", tone: .ok)
        } catch {
            showToast("Could not clear history", detail: error.localizedDescription, tone: .error)
        }
    }

    func completeOnboarding() {
        var next = appSettings
        next.onboardingComplete = true
        saveAppSettings(next)
        destination = .dictation
    }

    // MARK: - Models

    func downloadModel(_ modelId: String) {
        guard let bridge, !isBusyModelOp else { return }
        isBusyModelOp = true
        activeDownloads[modelId] = DownloadProgressEvent(
            jobId: nil,
            modelId: modelId,
            fileName: nil,
            fileIndex: nil,
            fileCount: nil,
            bytesDone: 0,
            bytesTotal: nil,
            overallDone: 0,
            overallTotal: nil,
            state: "starting",
            message: "Connecting…"
        )
        Task { [weak self] in
            let result = await Task.detached { () -> Result<[InstalledModel], Error> in
                Result { try bridge.downloadModel(modelId: modelId) }
            }.value
            guard let self else { return }
            switch result {
            case .success(let updated):
                self.installedModels = updated
                self.activeDownloads.removeValue(forKey: modelId)
                self.isBusyModelOp = false
                self.showToast("Model ready", detail: "Verified and stored locally for offline use.", tone: .ok)
            case .failure(let error):
                self.activeDownloads.removeValue(forKey: modelId)
                self.isBusyModelOp = false
                let msg = error.localizedDescription
                if !msg.lowercased().contains("cancel") {
                    self.showToast("Download failed", detail: msg, tone: .error)
                } else {
                    self.showToast("Download cancelled", tone: .info)
                }
            }
        }
    }

    func cancelDownload() {
        bridge?.cancelDownload()
    }

    func importModelPrompt(kind: String) {
        let panel = NSOpenPanel()
        panel.title = kind == "speech" ? "Import local speech model (.bin)" : "Import local rewrite model (.gguf)"
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let url = panel.url, let bridge else { return }
        let name = url.deletingPathExtension().lastPathComponent
        isBusyModelOp = true
        Task { [weak self] in
            let result = await Task.detached { () -> Result<[InstalledModel], Error> in
                Result { try bridge.importModel(kind: kind, path: url.path, name: name) }
            }.value
            guard let self else { return }
            switch result {
            case .success(let updated):
                self.installedModels = updated
                self.isBusyModelOp = false
                self.showToast("Model imported", detail: name, tone: .ok)
            case .failure(let error):
                self.isBusyModelOp = false
                self.showToast("Import failed", detail: error.localizedDescription, tone: .error)
            }
        }
    }

    func verifyModel(_ modelId: String) {
        guard let bridge else { return }
        isBusyModelOp = true
        Task { [weak self] in
            let result = await Task.detached { () -> Result<[InstalledModel], Error> in
                Result { try bridge.verifyModel(modelId: modelId) }
            }.value
            guard let self else { return }
            switch result {
            case .success(let updated):
                self.installedModels = updated
                self.isBusyModelOp = false
                self.showToast("Model checksum verified", tone: .ok)
            case .failure(let error):
                self.isBusyModelOp = false
                self.showToast("Verification failed", detail: error.localizedDescription, tone: .error)
            }
        }
    }

    func rollbackModel(_ modelId: String) {
        guard let bridge else { return }
        do {
            installedModels = try bridge.rollbackModel(modelId: modelId)
            showToast("Rolled back model", tone: .ok)
        } catch {
            showToast("Rollback unavailable", detail: error.localizedDescription, tone: .warn)
        }
    }

    func removeModel(_ modelId: String) {
        guard let bridge else { return }
        do {
            installedModels = try bridge.removeModel(modelId: modelId)
            showToast("Model removed", tone: .info)
        } catch {
            showToast("Could not remove model", detail: error.localizedDescription, tone: .error)
        }
    }

    // MARK: - Dictation flow

    func startDictation(triggerMode: String) {
        guard let bridge else { return }
        if recorder.isRecording() {
            stopAndProcessDictation()
            return
        }
        hideOverlayTask?.cancel()
        audioLevel = 0

        let target = TextInserter.captureCurrentTarget()
        capturedTarget = target
        let resolved = (try? bridge.resolvePreferences(appId: target?.bundleId)) ?? ResolvedPreferences(
            schemaVersion: 1,
            spokenLanguage: preferences.spokenLanguage,
            hiScript: preferences.hiScript,
            knScript: preferences.knScript,
            resolvedFromApp: nil,
            spokenLanguageOverridden: false,
            hiScriptOverridden: false,
            knScriptOverridden: false,
            outputMode: preferences.outputMode,
            outputModeOverridden: false
        )
        // Capture one immutable preference snapshot and derived speech task for the whole
        // session. Changing settings mid-recording only applies to the next session.
        let task = speechTask(for: resolved)

        let sessionId = UUID().uuidString
        currentSessionId = sessionId

        if permissions.microphone != .granted {
            activeSession = ActiveSession(
                id: sessionId,
                stage: .error,
                triggerMode: triggerMode,
                sourceAppId: target?.bundleId,
                sourceAppName: target?.appName,
                preferences: resolved,
                rawTranscript: "",
                detectedLanguage: nil,
                elapsedMs: nil,
                renderResult: nil,
                rewriteReview: nil,
                acceptedHunkIds: [],
                rewriteRunning: false,
                rewriteError: nil,
                receipt: nil,
                errorMessage: "Allow Microphone access in Setup or System Settings.",
                task: task
            )
            setOverlayVisible(true)
            scheduleOverlayHide(sessionId: sessionId, delay: 3.2)
            return
        }

        guard speechModelInstalled != nil else {
            activeSession = ActiveSession(
                id: sessionId,
                stage: .error,
                triggerMode: triggerMode,
                sourceAppId: target?.bundleId,
                sourceAppName: target?.appName,
                preferences: resolved,
                rawTranscript: "",
                detectedLanguage: nil,
                elapsedMs: nil,
                renderResult: nil,
                rewriteReview: nil,
                acceptedHunkIds: [],
                rewriteRunning: false,
                rewriteError: nil,
                receipt: nil,
                errorMessage: "No local speech model installed. Download one in Local models.",
                task: task
            )
            setOverlayVisible(true)
            scheduleOverlayHide(sessionId: sessionId, delay: 3.5)
            return
        }

        do {
            try recorder.start()
            activeSession = ActiveSession(
                id: sessionId,
                stage: .recording,
                triggerMode: triggerMode,
                sourceAppId: target?.bundleId,
                sourceAppName: target?.appName,
                preferences: resolved,
                rawTranscript: "",
                detectedLanguage: nil,
                elapsedMs: nil,
                renderResult: nil,
                rewriteReview: nil,
                acceptedHunkIds: [],
                rewriteRunning: false,
                rewriteError: nil,
                receipt: nil,
                errorMessage: nil,
                task: task
            )
            setOverlayVisible(true)
        } catch {
            activeSession = ActiveSession(
                id: sessionId,
                stage: .error,
                triggerMode: triggerMode,
                sourceAppId: target?.bundleId,
                sourceAppName: target?.appName,
                preferences: resolved,
                rawTranscript: "",
                detectedLanguage: nil,
                elapsedMs: nil,
                renderResult: nil,
                rewriteReview: nil,
                acceptedHunkIds: [],
                rewriteRunning: false,
                rewriteError: nil,
                receipt: nil,
                errorMessage: error.localizedDescription,
                task: task
            )
            setOverlayVisible(true)
            scheduleOverlayHide(sessionId: sessionId, delay: 3.5)
        }
    }

    func stopAndProcessDictation() {
        guard let bridge, var session = activeSession, session.stage == .recording else { return }
        let sessionId = session.id
        let target = capturedTarget
        let tmpDirURL = URL(fileURLWithPath: tmpDir.isEmpty ? NSTemporaryDirectory() : tmpDir)
        let language = session.preferences.spokenLanguage
        let prefs = session.preferences
        let task = session.task ?? speechTask(for: prefs)
        let outputMode = task == .translateToEnglish ? OutputMode.translateToEnglish : effectiveOutputMode(for: prefs)
        let wantsRewrite = appSettings.rewriteEnabled
            && rewriteModelInstalled != nil
            && workerStatus.llamaAvailable
            && outputMode == .plain

        audioLevel = 0
        session.stage = .transcribing
        activeSession = session
        processingActive.withLock { $0 = true }
        setOverlayVisible(true)

        let recorder = self.recorder
        let processingActive = self.processingActive
        Task { [weak self] in
            let work = await Task.detached { () -> Result<(TranscriptionResponse, RenderResult), Error> in
                var wavURL: URL?
                defer {
                    processingActive.withLock { $0 = false }
                    if let wavURL {
                        try? FileManager.default.removeItem(at: wavURL)
                    }
                }
                do {
                    wavURL = try recorder.stopAndWriteWav(in: tmpDirURL)
                    let transcription = try bridge.transcribeWav(
                        path: wavURL!.path,
                        language: language,
                        task: task
                    )
                    let renderResult = try bridge.render(
                        text: transcription.text,
                        detectedLanguage: transcription.detectedLanguage,
                        modelId: transcription.modelId,
                        preferences: prefs,
                        task: task
                    )
                    return .success((transcription, renderResult))
                } catch {
                    return .failure(error)
                }
            }.value

            guard let self, self.currentSessionId == sessionId else { return }
            if self.activeSession?.stage == .cancelled { return }

            switch work {
            case .failure(let error):
                self.activeSession?.stage = .error
                self.activeSession?.errorMessage = error.localizedDescription
                self.setOverlayVisible(true)
                self.scheduleOverlayHide(sessionId: sessionId, delay: 4.0)

            case .success(let (transcription, renderResult)):
                self.activeSession?.rawTranscript = transcription.text
                self.activeSession?.detectedLanguage = transcription.detectedLanguage
                self.activeSession?.elapsedMs = transcription.elapsedMs
                self.activeSession?.renderResult = renderResult

                let route = decideDeliveryRoute(
                    wantsRewrite: wantsRewrite,
                    renderResult: renderResult,
                    outputMode: outputMode
                )
                switch route {
                case .openReview(let runRewrite):
                    self.activeSession?.stage = .review
                    self.setOverlayVisible(false)
                    self.destination = .review
                    self.onShowMainWindow?()
                    if runRewrite {
                        await self.runRewrite(sessionId: sessionId, renderedText: renderResult.renderedText, prefs: prefs)
                    }
                    return

                case .copyOnlyNoFocusSteal(let text, let reason):
                    // Never activate Hewn or jump to Review; the overlay stays non-activating.
                    self.activeSession?.stage = .inserting
                    let baseReceipt = await Task.detached { () -> DeliveryReceipt in
                        let r = TextInserter.deliver(
                            text: text,
                            target: target,
                            bridge: bridge,
                            allowAutoPaste: false
                        )
                        if r.copiedToClipboard {
                            _ = try? bridge.appendHistory(text: text, appName: target?.appName)
                        }
                        return r
                    }.value

                    guard self.currentSessionId == sessionId else { return }
                    var receipt = baseReceipt
                    if receipt.outcome == .manualOnly {
                        self.activeSession?.errorMessage = receipt.detail
                    } else if !reason.isEmpty {
                        receipt.detail = "\(receipt.detail) \(reason)"
                        self.activeSession?.errorMessage = reason
                    }
                    self.activeSession?.receipt = receipt
                    self.activeSession?.stage = receipt.outcome == .manualOnly ? .error : .ready
                    self.refreshHistory()
                    self.setOverlayVisible(true)
                    self.scheduleOverlayHide(sessionId: sessionId, delay: 4.2)

                case .directDeliver(let text, let hasWarning):
                    // Never activate Hewn or switch destination to Review; the overlay stays non-activating.
                    self.activeSession?.stage = .inserting
                    let receipt = await Task.detached { () -> DeliveryReceipt in
                        let r = TextInserter.deliver(
                            text: text,
                            target: target,
                            bridge: bridge,
                            allowAutoPaste: true
                        )
                        if r.pasted || r.copiedToClipboard {
                            _ = try? bridge.appendHistory(text: text, appName: target?.appName)
                        }
                        return r
                    }.value

                    guard self.currentSessionId == sessionId else { return }
                    if hasWarning {
                        // renderResult warnings stay attached so Review remains available on demand.
                        self.activeSession?.errorMessage = renderResult.warnings.first?.message
                            ?? "Review note available in Hewn."
                    }
                    self.activeSession?.receipt = receipt
                    self.activeSession?.stage = receipt.outcome == .manualOnly ? .error : .ready
                    if receipt.outcome == .unconfirmed || receipt.outcome == .manualOnly {
                        self.activeSession?.errorMessage = receipt.detail
                    }
                    self.refreshHistory()
                    self.setOverlayVisible(true)
                    let delay: TimeInterval
                    if receipt.outcome == .pasted {
                        delay = 1.8
                    } else if receipt.outcome == .manualOnly {
                        delay = 4.2
                    } else {
                        delay = 3.2
                    }
                    self.scheduleOverlayHide(sessionId: sessionId, delay: delay)
                }
            }
        }
    }

    func cancelActiveDictation(silent: Bool) {
        let wasActive = recorder.isRecording() || processingActive.withLock { $0 } || activeSession?.stage == .transcribing || activeSession?.stage == .rendering
        processingActive.withLock { $0 = false }
        recorder.cancel()
        bridge?.cancelWorker()
        audioLevel = 0
        guard wasActive else { return }

        guard let sessionId = currentSessionId else { return }
        if silent {
            activeSession?.stage = .cancelled
            setOverlayVisible(false)
            return
        }
        activeSession?.stage = .cancelled
        setOverlayVisible(true)
        scheduleOverlayHide(sessionId: sessionId, delay: 1.0)
    }

    func runTypedPreview() {
        guard let bridge else { return }
        let input = typedInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.isEmpty else { return }
        do {
            let resolved = try bridge.resolvePreferences(appId: nil)
            let plan = typedPreviewPlan(for: resolved)
            let result = try bridge.render(
                text: input,
                preferences: plan.preferences,
                task: plan.task
            )
            let id = UUID().uuidString
            currentSessionId = id
            activeSession = ActiveSession(
                id: id,
                stage: .review,
                triggerMode: "typed",
                sourceAppId: nil,
                sourceAppName: "Typed test",
                preferences: plan.preferences,
                rawTranscript: input,
                detectedLanguage: result.detectedLanguage,
                elapsedMs: nil,
                renderResult: result,
                rewriteReview: nil,
                acceptedHunkIds: [],
                rewriteRunning: false,
                rewriteError: nil,
                receipt: nil,
                errorMessage: nil,
                task: plan.task
            )
            destination = .review
        } catch {
            showToast("Render failed", detail: error.localizedDescription, tone: .error)
        }
    }

    func reRenderSessionScripts(hi: ScriptPreference, kn: ScriptPreference) {
        guard let bridge, var session = activeSession else { return }
        do {
            session.preferences.hiScript = hi
            session.preferences.knScript = kn
            let task = session.task ?? speechTask(for: session.preferences)
            let result = try bridge.render(
                text: session.rawTranscript,
                hiScript: hi,
                knScript: kn,
                detectedLanguage: session.detectedLanguage,
                preferences: session.preferences,
                task: task
            )
            session.renderResult = result
            session.rewriteReview = nil
            session.acceptedHunkIds = []
            activeSession = session
        } catch {
            showToast("Could not re-render", detail: error.localizedDescription, tone: .error)
        }
    }

    func requestRewriteForSession() {
        guard let session = activeSession,
              let rendered = session.renderResult?.renderedText else { return }
        Task.detached { [weak self] in
            await self?.runRewrite(sessionId: session.id, renderedText: rendered, prefs: session.preferences)
        }
    }

    private func runRewrite(sessionId: String, renderedText: String, prefs: ResolvedPreferences) async {
        guard let bridge else { return }
        await MainActor.run {
            guard self.currentSessionId == sessionId else { return }
            self.activeSession?.rewriteRunning = true
            self.activeSession?.rewriteError = nil
        }
        do {
            let review = try bridge.rewriteText(renderedText: renderedText, preferences: prefs)
            await MainActor.run {
                guard self.currentSessionId == sessionId else { return }
                self.activeSession?.rewriteReview = review
                self.activeSession?.acceptedHunkIds = Set(review.hunks.map(\.id))
                self.activeSession?.rewriteRunning = false
            }
        } catch {
            await MainActor.run {
                guard self.currentSessionId == sessionId else { return }
                self.activeSession?.rewriteRunning = false
                self.activeSession?.rewriteError = error.localizedDescription
            }
        }
    }

    func assembledSessionText(useRewrite: Bool) -> String {
        guard let session = activeSession else { return "" }
        let rendered = session.renderResult?.renderedText ?? session.rawTranscript
        if useRewrite, let review = session.rewriteReview, let bridge {
            if let assembled = try? bridge.assembleRewrite(review: review, acceptedHunkIds: Array(session.acceptedHunkIds)) {
                return assembled
            }
            return review.rewriteText
        }
        return rendered
    }

    func commitReviewText(_ text: String, copyOnly: Bool) {
        guard let bridge else { return }
        let receipt = TextInserter.deliver(
            text: text,
            target: capturedTarget,
            bridge: bridge,
            allowAutoPaste: !copyOnly
        )
        if receipt.pasted || receipt.copiedToClipboard {
            _ = try? bridge.appendHistory(text: text, appName: activeSession?.sourceAppName)
        }
        activeSession?.receipt = receipt
        activeSession?.stage = receipt.outcome == .manualOnly ? .error : .ready
        refreshHistory()
        showToast(receipt.headline, detail: receipt.detail, tone: receipt.pasted ? .ok : (receipt.outcome == .unconfirmed ? .warn : .info))
    }

    func copyTextExplicit(_ text: String) {
        let (ok, _) = TextInserter.copyTextOnce(text)
        if ok {
            showToast("Copied to clipboard", detail: "Press ⌘V to paste.", tone: .ok)
        } else {
            showToast("Clipboard write failed", tone: .error)
        }
    }

    // MARK: - Overlay & Toast

    func setOverlayVisible(_ visible: Bool) {
        overlayVisible = visible
        onOverlayChanged?(visible)
    }

    private func scheduleOverlayHide(sessionId: String, delay: TimeInterval) {
        hideOverlayTask?.cancel()
        hideOverlayTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            guard !Task.isCancelled else { return }
            await MainActor.run {
                guard let self, self.currentSessionId == sessionId, self.activeSession?.stage != .recording else { return }
                self.setOverlayVisible(false)
            }
        }
    }

    func showToast(_ headline: String, detail: String? = nil, tone: ToastMessage.Tone = .info) {
        toastTask?.cancel()
        toast = ToastMessage(headline: headline, detail: detail, tone: tone)
        toastTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 3_600_000_000)
            guard !Task.isCancelled else { return }
            await MainActor.run {
                self?.toast = nil
            }
        }
    }
}
