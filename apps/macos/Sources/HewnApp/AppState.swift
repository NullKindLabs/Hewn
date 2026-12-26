import AppKit
import Combine
import Dispatch
import Foundation
import os
import SwiftUI
import UniformTypeIdentifiers

private enum DictationPipelineWork: Sendable {
    case success(TranscriptionResponse, RenderResult, TranscriptionMetrics)
    case failure(Error, TranscriptionMetrics)
}

/// Creates the sendable timing callback without relying on nested closure inference through
/// `Optional.map`, which Swift 6 fails to diagnose at the enclosing `Task` expression.
private func makeDeliveryTimingHandler(
    _ capture: DeliveryTimingCapture?
) -> (@Sendable (DeliveryTimingMark) -> Void)? {
    guard let capture else { return nil }
    return { @Sendable mark in
        capture.mark(mark)
    }
}

@MainActor
final class AppState: ObservableObject {
    @Published var destination: SidebarDestination = .dictation
    @Published var preferences: GlobalPreferences = .default
    @Published var appSettings: AppSettings = .default
    @Published var overrides: [String: AppOverride] = [:]
    @Published var glossary: Glossary = .empty
    @Published var history: [HistoryEntry] = []
    @Published var catalog: CatalogPayload?
    @Published var installedModels: [InstalledModel] = [] {
        didSet { promptModels.refresh(installedModels) }
    }
    @Published var workerStatus = WorkerStatus(whisperCliPath: nil, llamaCliPath: nil, whisperAvailable: false, llamaAvailable: false)
    @Published var permissions = Permissions.current()
    @Published var dataDir = ""
    @Published var tmpDir = ""
    @Published var version = "0.1.0"
    @Published var bootstrapError: String?

    @Published var activeSession: ActiveSession?
    var audioLevel: Double = 0
    @Published private(set) var indicatorVisible = false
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
        // Same order as the backend: the default model, then an import. The large model is an
        // addition for some languages, so it comes last.
        let speech = installedModels.filter { $0.kind == "speech" }
        return speech.first { $0.id == defaultSpeechModelId }
            ?? speech.first { $0.id != largeSpeechModelId }
            ?? speech.first
    }

    var hasLargeSpeechModel: Bool {
        installedModels.contains { $0.id == largeSpeechModelId }
    }

    var hasTranslationModel: Bool {
        workerStatus.llamaAvailable && installedModels.contains { $0.kind == "translate" }
    }

    var rewriteModelInstalled: InstalledModel? {
        installedModels.first(where: { $0.kind == "rewrite" })
    }

    private let bridge: HewnBridge?
    private let recorder = AudioRecorder()
    private var liveTranscription: LiveTranscription?
    private let recordingCue = RecordingCue()
    private var cueGate = RecordingCueGate()
    private let hotkey = HotkeyMonitor()
    private let processingActive = OSAllocatedUnfairLock(initialState: false)
    private(set) var capturedTarget: CapturedTarget?
    let promptModels = PromptModels()
    lazy var promptPanel = PromptPanel(models: promptModels) { [weak self] in
        self?.settingsTab = .models
        self?.destination = .settings
        self?.onShowMainWindow?()
    }
    private var currentSessionId: String?
    private var gesture = DictationGesture()
    private var indicatorSampler = IndicatorSampler()
    private var captureWatchdogTimer: Timer?
    private var recordedHistorySessionId: String?
    /// A Review draft set aside while an Option press is still ambiguous. A lone tap or a chord such
    /// as ⌥C starts a tentative capture, and must not cost the user an unsaved draft.
    private var setAsideDraft: SetAsideDraft?

    private struct SetAsideDraft {
        let session: ActiveSession
        let target: CapturedTarget?
        let recordedHistorySessionId: String?
    }
    private var historyRevisionGate = HistoryRevisionGate()
    private var lastReportedRecording: Bool?
    private var permissionTimer: Timer?
    private var toastTask: Task<Void, Never>?
    private var appearanceObserver: NSObjectProtocol?
    private var motionObserver: NSObjectProtocol?
    private var memoryPressureSource: DispatchSourceMemoryPressure?
    var onAppearanceChanged: ((NSAppearance?) -> Void)?
    var onShowMainWindow: (() -> Void)?
    var onOverlayChanged: ((Bool) -> Void)?
    var onRecordingChanged: ((Bool) -> Void)?
    var isRecording: Bool {
        activeSession?.stage == .recording && recorder.isRecording()
    }
    var isHandsFreeRecording: Bool {
        isRecording && gesture.isHandsFree
    }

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
        recorder.setPreferredDeviceUID(UserDefaults.standard.string(forKey: AudioInputDevices.defaultsKey))

        wireCallbacks()
        loadBootstrap()
        startObservers()
        startHotkeyIfPossible()
    }

    func shutdown() {
        promptPanel.dismiss()
        permissionTimer?.invalidate()
        permissionTimer = nil
        stopCaptureWatchdog()
        toastTask?.cancel()
        hotkey.stop()
        cueGate.cancel()
        recordingCue.stop()
        liveTranscription?.cancel()
        liveTranscription = nil
        recorder.cancel()
        memoryPressureSource?.cancel()
        memoryPressureSource = nil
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
            let sampleTime = ProcessInfo.processInfo.systemUptime
            Task { @MainActor [weak self] in
                guard let self else { return }
                guard self.activeSession?.stage == .recording else { return }
                if self.cueGate.consume(sampleTime: sampleTime, gesture: self.gesture,
                                        clickStarted: self.activeSession?.triggerMode == "toggle"),
                   self.recorder.isRecording(),
                   UserDefaults.standard.object(forKey: "hewn.recordingStartSound") as? Bool ?? true {
                    self.recordingCue.play()
                }
                guard !self.effectiveReduceMotion else {
                    if self.audioLevel != 0 { self.audioLevel = 0 }
                    return
                }
                let smoothed = self.indicatorSampler.ingest(level: Double(level), at: sampleTime)
                self.audioLevel = smoothed
            }
        }
        recorder.onCaptureLost = { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleCaptureFailure("Microphone capture stopped unexpectedly.")
            }
        }
        recorder.onMaxDurationReached = { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleRecordingLimitReached()
            }
        }

        let recorderRef = self.recorder
        let processingRef = self.processingActive
        hotkey.isSessionActive = {
            recorderRef.isRecording() || processingRef.withLock { $0 }
        }
        hotkey.onOptionDown = { [weak self] in
            let at = DictationClock.nowMs()
            Task { @MainActor [weak self] in
                self?.handleGestureEvent(.optionDown(atMs: at))
            }
        }
        hotkey.onOptionUp = { [weak self] in
            let at = DictationClock.nowMs()
            Task { @MainActor [weak self] in
                self?.handleGestureEvent(.optionUp(atMs: at))
            }
        }
        hotkey.onOptionComboCancel = { [weak self] in
            let at = DictationClock.nowMs()
            Task { @MainActor [weak self] in
                self?.handleGestureEvent(.optionCombination(atMs: at))
            }
        }
        hotkey.onOtherInput = { [weak self] in
            let at = DictationClock.nowMs()
            Task { @MainActor [weak self] in
                self?.handleGestureEvent(.otherInput(atMs: at))
            }
        }
        hotkey.onEscapeCancel = { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleEscape()
            }
        }
        hotkey.onMonitorInterrupted = { [weak self] in
            let at = DictationClock.nowMs()
            Task { @MainActor [weak self] in
                self?.handleMonitorInterrupted(atMs: at)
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

        // Memory pressure invalidates the optional warm speech helper promptly.
        let pressure = DispatchSource.makeMemoryPressureSource(
            eventMask: [.warning, .critical],
            queue: DispatchQueue.global(qos: .utility)
        )
        // `@Sendable` keeps this closure off the main actor: it runs on a utility queue, and Swift 6
        // traps when a main-actor closure runs anywhere else.
        pressure.setEventHandler { @Sendable [weak self] in
            Task { @MainActor [weak self] in
                self?.bridge?.releaseSpeechHelper()
            }
        }
        pressure.resume()
        memoryPressureSource = pressure
    }

    func loadBootstrap() {
        guard let bridge else { return }
        do {
            let payload = try bridge.bootstrap()
            version = payload.version
            dataDir = payload.dataDir
            tmpDir = payload.tmpDir
            let repaired = payload.preferences.selectingLanguage(payload.preferences.spokenLanguage)
            preferences = repaired
            if repaired != payload.preferences { savePreferences(repaired) }
            overrides = payload.overrides
            appSettings = payload.appSettings
            glossary = payload.glossary
            history = payload.history
            historyRevisionGate.reset()
            catalog = payload.catalog
            installedModels = payload.installedModels
            workerStatus = payload.workerStatus
            if !payload.appSettings.onboardingComplete {
                destination = .setup
            }
            onAppearanceChanged?(effectiveNSAppearance)
            refreshIndicatorVisibility()
        } catch {
            if let dec = error as? DecodingError {
                bootstrapError = "\(dec)"
            } else {
                bootstrapError = error.localizedDescription
            }
        }
    }

    /// The timer only reacts to changes. An explicit re-check also retries a shortcut that failed
    /// to start while its permission was already granted.
    func refreshPermissions(retryShortcut: Bool = false) {
        let next = Permissions.current()
        let changed = next != permissions
        if changed { permissions = next }
        if !next.inputMonitoring {
            if hotkeyActive {
                hotkey.stop()
                hotkeyActive = false
            }
        } else if !hotkeyActive && (changed || retryShortcut) {
            startHotkeyIfPossible()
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
            if hotkeyActive {
                showToast("Option shortcut enabled", detail: "Hold ⌥ Option to talk, double-tap for hands-free, or press Esc to cancel.", tone: .ok)
            } else {
                showToast(
                    "Option shortcut did not start",
                    detail: "macOS allowed Input Monitoring but refused the shortcut. Quit and reopen Afterquill, then try again.",
                    tone: .error
                )
            }
        } else {
            Permissions.openInputMonitoringSettings()
            showToast(
                "Allow Input Monitoring",
                detail: "Enable Afterquill in System Settings → Privacy & Security → Input Monitoring, then re-check.",
                tone: .info
            )
        }
    }

    // MARK: - Persistence

    func selectSpokenLanguage(_ language: SpokenLanguage) {
        let next = preferences.selectingLanguage(language)
        guard next != preferences else { return }
        savePreferences(next)
    }

    func savePreferences(_ next: GlobalPreferences) {
        guard let bridge else { return }
        do {
            preferences = try bridge.savePreferences(next.selectingLanguage(next.spokenLanguage))
        } catch {
            showToast("Could not save languages", detail: error.localizedDescription, tone: .error)
        }
    }

    func saveAppSettings(_ next: AppSettings) {
        guard let bridge else { return }
        let historyTouches = next.saveHistory != appSettings.saveHistory
            || next.historyRetention != appSettings.historyRetention
        do {
            appSettings = try bridge.saveAppSettings(next)
            onAppearanceChanged?(effectiveNSAppearance)
            if historyTouches {
                // History cleanup/pruning already ran atomically with the settings save in FFI;
                // read the revisioned snapshot after it and let the gate ignore stale replies.
                if let state = try? bridge.historyState() {
                    applyHistoryState(state)
                } else if !appSettings.saveHistory {
                    history = []
                }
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

    func setWarmSpeechHelper(_ enabled: Bool) {
        guard appSettings.warmSpeechHelper != enabled else { return }
        var next = appSettings
        next.warmSpeechHelper = enabled
        saveAppSettings(next)
    }

    func setWarmHelperIdleSecs(_ secs: Int) {
        guard appSettings.effectiveWarmHelperIdleSecs != secs else { return }
        var next = appSettings
        next.warmHelperIdleSecs = secs
        saveAppSettings(next)
    }

    func setPreferredMicrophoneUID(_ uid: String) {
        if uid.isEmpty {
            UserDefaults.standard.removeObject(forKey: AudioInputDevices.defaultsKey)
            recorder.setPreferredDeviceUID(nil)
        } else {
            UserDefaults.standard.set(uid, forKey: AudioInputDevices.defaultsKey)
            recorder.setPreferredDeviceUID(uid)
        }
    }

    func setLatencyDiagnostics(_ enabled: Bool) {
        guard appSettings.latencyDiagnostics != enabled else { return }
        var next = appSettings
        next.latencyDiagnostics = enabled
        saveAppSettings(next)
    }

    func clearLatencyLog() {
        LatencyLogWriter.clear(dataDir: dataDir)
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

    private func applyHistoryState(_ state: HistoryStateResponse) {
        guard historyRevisionGate.accept(revision: state.revision) else { return }
        history = appSettings.saveHistory ? state.entries : []
    }

    func refreshHistory() {
        guard let bridge, appSettings.saveHistory else {
            history = []
            return
        }
        if let state = try? bridge.historyState() {
            applyHistoryState(state)
        }
    }

    func setSaveHistory(_ enabled: Bool) {
        guard appSettings.saveHistory != enabled else { return }
        var next = appSettings
        next.saveHistory = enabled
        // A fresh opt-in defaults to seven-day retention; explicit/legacy KeepAll choices stay.
        if enabled && next.historyRetention == nil {
            next.historyRetention = .sevenDays
        }
        saveAppSettings(next)
    }

    func setHistoryRetention(_ retention: HistoryRetention) {
        guard appSettings.historyRetention != retention else { return }
        var next = appSettings
        next.historyRetention = retention
        saveAppSettings(next)
    }

    func deleteHistoryEntry(_ id: String) {
        guard let bridge else { return }
        do {
            _ = try bridge.deleteHistoryEntry(id: id)
            if let state = try? bridge.historyState() {
                applyHistoryState(state)
            } else {
                refreshHistory()
            }
        } catch {
            showToast("Could not delete history entry", detail: error.localizedDescription, tone: .error)
        }
    }

    func clearHistory() {
        guard let bridge else { return }
        do {
            _ = try bridge.clearHistory()
            if let state = try? bridge.historyState() {
                applyHistoryState(state)
            } else {
                history = []
            }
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
                bridge.releaseSpeechHelper()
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
                bridge.releaseSpeechHelper()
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
            bridge.releaseSpeechHelper()
            showToast("Rolled back model", tone: .ok)
        } catch {
            showToast("Rollback unavailable", detail: error.localizedDescription, tone: .warn)
        }
    }

    func removeModel(_ modelId: String) {
        guard let bridge else { return }
        do {
            installedModels = try bridge.removeModel(modelId: modelId)
            bridge.releaseSpeechHelper()
            showToast("Model removed", tone: .info)
        } catch {
            showToast("Could not remove model", detail: error.localizedDescription, tone: .error)
        }
    }

    // MARK: - Dictation flow

    /// Click/tray entry point. Hold and hands-free shortcut gestures go through
    /// `handleGestureEvent`; click-started sessions remain controllable from Home and the tray.
    func startDictation(triggerMode: String) {
        if triggerMode == "hold" {
            guard canBeginCapture(
                recorderRecording: recorder.isRecording(),
                pipelineBusy: isPipelineBusy
            ) else { return }
            beginCapture(triggerMode: triggerMode)
            return
        }
        if !recorder.isRecording() && isPipelineBusy {
            // Never let a click/toggle action replace an in-flight transcript or worker unwind.
            return
        }
        let wasHandsFree = gesture.isHandsFree
        let wasShortcutPressing = gesture.isCapturingShortcut
        let previousTriggerMode = activeSession?.triggerMode
        _ = gesture.handle(.reset)
        if recorder.isRecording() {
            if wasHandsFree || previousTriggerMode == "toggle" {
                stopAndProcessDictation()
            } else {
                cancelActiveDictation(silent: true)
            }
            return
        }
        if wasShortcutPressing {
            cancelActiveDictation(silent: true)
            return
        }
        beginCapture(triggerMode: "toggle")
    }

    private func beginCapture(triggerMode: String) {
        guard let bridge,
              canBeginCapture(
                recorderRecording: recorder.isRecording(),
                pipelineBusy: isPipelineBusy
              ) else { return }
        audioLevel = 0
        indicatorSampler.reset()
        stopCaptureWatchdog()

        if let session = activeSession, session.stage == .review {
            setAsideDraft = SetAsideDraft(
                session: session,
                target: capturedTarget,
                recordedHistorySessionId: recordedHistorySessionId
            )
        }
        promptPanel.dismiss()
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
        recordedHistorySessionId = nil

        func errorSession(_ message: String) -> ActiveSession {
            ActiveSession(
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
                errorMessage: message,
                task: task
            )
        }

        if permissions.microphone != .granted {
            activeSession = errorSession("Allow Microphone access in Setup or System Settings.")
            refreshIndicatorVisibility()
            return
        }
        guard speechModelInstalled != nil else {
            activeSession = errorSession("No local speech model installed. Download one in Local models.")
            refreshIndicatorVisibility()
            return
        }

        do {
            try recorder.start()
            cueGate.arm(at: ProcessInfo.processInfo.systemUptime)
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
            refreshIndicatorVisibility()
            prepareSpeechHelperIfEnabled(language: resolved.spokenLanguage, task: task)
            // Keep automatic detection, translation and scripts without word spaces
            // on the full-context path. Start with the measured English path.
            if resolved.spokenLanguage == .en, task == .transcribe, appSettings.warmSpeechHelper {
                liveTranscription = LiveTranscription(recorder: recorder, bridge: bridge,
                    directory: URL(fileURLWithPath: tmpDir.isEmpty ? NSTemporaryDirectory() : tmpDir),
                    language: resolved.spokenLanguage)
            }
        } catch {
            activeSession = errorSession(error.localizedDescription)
            refreshIndicatorVisibility()
        }
    }

    private func prepareSpeechHelperIfEnabled(language: SpokenLanguage, task: SpeechTask) {
        guard appSettings.warmSpeechHelper, let bridge else { return }
        Task.detached {
            _ = try? bridge.prepareTranscription(language: language, task: task)
        }
    }

    func stopAndProcessDictation(releaseAt: TimeInterval? = nil) {
        if gesture.isCapturing { _ = gesture.handle(.reset) }
        // Hide synchronously before WAV finalization, worker launch or inference.
        refreshIndicatorVisibility()
        guard let bridge, var session = activeSession, session.stage == .recording else { return }
        let sessionId = session.id
        let target = capturedTarget
        let tmpDirURL = URL(fileURLWithPath: tmpDir.isEmpty ? NSTemporaryDirectory() : tmpDir)
        let reviewBeforeInsert = UserDefaults.standard.bool(forKey: "afterquill.reviewBeforeInsert")
        let language = session.preferences.spokenLanguage
        let prefs = session.preferences
        let task = session.task ?? speechTask(for: prefs)
        let outputMode = task == .translateToEnglish ? OutputMode.translateToEnglish : effectiveOutputMode(for: prefs)
        let wantsRewrite = appSettings.rewriteEnabled
            && rewriteModelInstalled != nil
            && workerStatus.llamaAvailable
            && outputMode == .plain
        let latencyEnabled = appSettings.latencyDiagnostics
        let traceReleaseAt = releaseAt ?? ProcessInfo.processInfo.systemUptime
        let triggerMode = session.triggerMode

        audioLevel = 0
        indicatorSampler.reset()
        stopCaptureWatchdog()
        // This press became a real dictation, so it replaces the earlier draft.
        setAsideDraft = nil
        session.stage = .transcribing
        activeSession = session
        processingActive.withLock { $0 = true }
        refreshIndicatorVisibility()

        let recorder = self.recorder
        let live = liveTranscription
        let processingActive = self.processingActive
        Task { [weak self] in
            defer { self?.liveTranscription = nil; processingActive.withLock { $0 = false } }
            let work = await Task.detached { () -> DictationPipelineWork in
                var metrics = TranscriptionMetrics()
                do {
                    let captured = recorder.stopCapture()
                    let prefix = try await live?.finish() ?? TranscriptPrefix()
                    func transcribe(from offset: Int) throws -> TranscriptionResponse {
                        try live?.checkCancellation()
                        let url = try recorder.writeRecording(captured, in: tmpDirURL, droppingFirst: offset)
                        defer { try? FileManager.default.removeItem(at: url) }
                        metrics.wavDoneAt = ProcessInfo.processInfo.systemUptime
                        metrics.workerStartAt = metrics.wavDoneAt
                        try live?.checkCancellation()
                        return try bridge.transcribeWav(path: url.path, language: language, task: task)
                    }
                    let transcription = try prefix.finalize(transcribe: transcribe)
                    metrics.workerDoneAt = ProcessInfo.processInfo.systemUptime
                    metrics.timings = transcription.timings
                    // A failed translation is a plain transcript, and must be rendered as one.
                    var renderPrefs = prefs
                    if transcription.translationError != nil { renderPrefs.outputMode = .plain }
                    var renderResult = try bridge.render(
                        text: transcription.text,
                        detectedLanguage: transcription.detectedLanguage,
                        modelId: transcription.modelId,
                        textTranslated: transcription.sourceText != nil,
                        preferences: renderPrefs,
                        task: transcription.task ?? task,
                        speech: true
                    )
                    if let reason = transcription.reviewReason {
                        renderResult.warnings.insert(incompleteTranscriptWarning(reason), at: 0)
                    }
                    if let reason = transcription.translationError {
                        renderResult.warnings.insert(translationFailedWarning(reason), at: 0)
                    }
                    metrics.renderDoneAt = ProcessInfo.processInfo.systemUptime
                    return .success(transcription, renderResult, metrics)
                } catch {
                    if metrics.workerStartAt != nil && metrics.workerDoneAt == nil {
                        metrics.workerDoneAt = ProcessInfo.processInfo.systemUptime
                    }
                    return .failure(error, metrics)
                }
            }.value

            guard let self, self.currentSessionId == sessionId else { return }
            if self.activeSession?.stage == .cancelled { return }

            var trace: LatencyTrace? = latencyEnabled
                ? LatencyTrace(trigger: triggerMode, releaseAt: traceReleaseAt)
                : nil
            func applyMetrics(_ metrics: TranscriptionMetrics) {
                trace?.apply(metrics)
            }
            @MainActor func recordLatency(outcome: String) {
                guard let trace, self.appSettings.latencyDiagnostics else { return }
                LatencyLogWriter.append(trace.record(outcome: outcome), dataDir: self.dataDir)
            }
            @MainActor func finishLatency(outcome: String, confirmationAt: TimeInterval) {
                guard trace != nil else { return }
                if trace?.confirmationAt == nil {
                    trace?.confirmationAt = confirmationAt
                }
                recordLatency(outcome: outcome)
            }

            switch work {
            case .failure(let error, let metrics):
                applyMetrics(metrics)
                self.activeSession?.stage = .error
                self.activeSession?.errorMessage = error.localizedDescription
                finishLatency(outcome: "error", confirmationAt: ProcessInfo.processInfo.systemUptime)
                self.refreshIndicatorVisibility()

            case .success(let transcription, let renderResult, let metrics):
                applyMetrics(metrics)
                self.activeSession?.rawTranscript = transcription.sourceText ?? transcription.text
                self.activeSession?.task = transcription.task ?? task
                self.activeSession?.modelId = transcription.modelId
                if transcription.translationError != nil {
                    self.activeSession?.preferences.outputMode = .plain
                }
                self.activeSession?.detectedLanguage = transcription.detectedLanguage
                self.activeSession?.elapsedMs = transcription.elapsedMs
                self.activeSession?.renderResult = renderResult

                let route = decideDeliveryRoute(
                    wantsRewrite: wantsRewrite,
                    renderResult: renderResult,
                    outputMode: outputMode,
                    reviewBeforeInsert: reviewBeforeInsert
                )
                switch route {
                case .openReview(let runRewrite):
                    self.activeSession?.stage = .review
                    finishLatency(outcome: "review", confirmationAt: ProcessInfo.processInfo.systemUptime)
                    self.destination = .review
                    self.onShowMainWindow?()
                    self.refreshIndicatorVisibility()
                    if runRewrite {
                        await self.runRewrite(sessionId: sessionId, renderedText: renderResult.renderedText, prefs: prefs)
                    }
                    return

                case .copyOnlyNoFocusSteal(let text, let reason):
                    // Never activate Afterquill or jump to Review; fallback stays in-app and on clipboard.
                    self.activeSession?.stage = .inserting
                    let capture = latencyEnabled ? DeliveryTimingCapture() : nil
                    let timing = makeDeliveryTimingHandler(capture)
                    let delivery = await Task.detached { () -> (DeliveryReceipt, DeliveryTimingCapture?) in
                        let receipt = TextInserter.deliver(
                            text: text,
                            target: target,
                            bridge: bridge,
                            allowAutoPaste: false,
                            timing: timing
                        )
                        capture?.mark(.completed)
                        return (receipt, capture)
                    }.value

                    guard self.currentSessionId == sessionId,
                          self.activeSession?.stage != .cancelled else { return }
                    let baseReceipt = delivery.0
                    trace?.applyDelivery(delivery.1)
                    var receipt = baseReceipt
                    if receipt.outcome == .manualOnly {
                        self.activeSession?.errorMessage = receipt.detail
                    } else if !reason.isEmpty {
                        receipt.detail = "\(receipt.detail) \(reason)"
                        self.activeSession?.errorMessage = reason
                    }
                    self.activeSession?.receipt = receipt
                    self.activeSession?.stage = receipt.outcome == .manualOnly ? .error : .ready
                    finishLatency(outcome: receipt.outcome.rawValue, confirmationAt: ProcessInfo.processInfo.systemUptime)
                    self.recordHistoryOnce(sessionId: sessionId, text: text, appName: target?.appName)
                    self.refreshIndicatorVisibility()

                case .directDeliver(let text, let hasWarning):
                    // Never activate Afterquill or switch destination to Review automatically.
                    self.activeSession?.stage = .inserting
                    let capture = latencyEnabled ? DeliveryTimingCapture() : nil
                    let timing = makeDeliveryTimingHandler(capture)
                    let delivery = await Task.detached { () -> (DeliveryReceipt, DeliveryTimingCapture?) in
                        let receipt = TextInserter.deliver(
                            text: text,
                            target: target,
                            bridge: bridge,
                            allowAutoPaste: true,
                            timing: timing
                        )
                        capture?.mark(.completed)
                        return (receipt, capture)
                    }.value

                    guard self.currentSessionId == sessionId,
                          self.activeSession?.stage != .cancelled else { return }
                    let receipt = delivery.0
                    trace?.applyDelivery(delivery.1)
                    if hasWarning {
                        // renderResult warnings stay attached so Review remains available on demand.
                        self.activeSession?.errorMessage = renderResult.warnings.first?.message
                            ?? "Review note available in Afterquill."
                    }
                    self.activeSession?.receipt = receipt
                    self.activeSession?.stage = receipt.outcome == .manualOnly ? .error : .ready
                    if receipt.outcome == .unconfirmed || receipt.outcome == .manualOnly {
                        self.activeSession?.errorMessage = receipt.detail
                    }
                    finishLatency(outcome: receipt.outcome.rawValue, confirmationAt: ProcessInfo.processInfo.systemUptime)
                    self.offerPrompt(receipt, text: text, target: target)
                    self.recordHistoryOnce(sessionId: sessionId, text: text, appName: target?.appName)
                    self.refreshIndicatorVisibility()
                }
            }
        }
    }

    func cancelActiveDictation(silent _: Bool = true) {
        let stage = activeSession?.stage
        let wasActive = recorder.isRecording()
            || processingActive.withLock { $0 }
            || stage == .recording
            || stage == .transcribing
            || stage == .rendering
            || stage == .inserting
        // Do not clear processingActive here: the owning pipeline clears it in its defer once
        // the cancelled worker/delivery has actually unwound, keeping new captures blocked.
        stopCaptureWatchdog()
        liveTranscription?.cancel()
        liveTranscription = nil
        recorder.cancel()
        bridge?.cancelWorker()
        audioLevel = 0
        indicatorSampler.reset()
        if stage == .recording, restoreSetAsideDraft() {
            // Cancelled before any speech was processed: go back to the draft.
        } else if wasActive, activeSession?.stage != .cancelled {
            activeSession?.stage = .cancelled
            activeSession?.errorMessage = nil
        }
        refreshIndicatorVisibility()
    }

    private var isPipelineBusy: Bool {
        if processingActive.withLock({ $0 }) { return true }
        switch activeSession?.stage {
        case .transcribing, .rendering, .inserting:
            return true
        default:
            return false
        }
    }

    /// Puts back the draft that the current tentative capture replaced. Returns false when none was.
    private func restoreSetAsideDraft() -> Bool {
        guard let draft = setAsideDraft else { return false }
        setAsideDraft = nil
        var session = draft.session
        // A rewrite that finished meanwhile was dropped as stale; let the user run it again.
        session.rewriteRunning = false
        activeSession = session
        currentSessionId = session.id
        capturedTarget = draft.target
        recordedHistorySessionId = draft.recordedHistorySessionId
        return true
    }

    private func discardTentativeCapture() {
        stopCaptureWatchdog()
        liveTranscription?.cancel()
        liveTranscription = nil
        recorder.cancel()
        bridge?.cancelWorker()
        audioLevel = 0
        indicatorSampler.reset()
        let hadRecordingSession = activeSession?.stage == .recording
        if hadRecordingSession {
            if !restoreSetAsideDraft() {
                activeSession = nil
                currentSessionId = nil
            }
        } else {
            // Capture could not start (for example missing permission/model): do not leave a
            // first-tap window armed that could latch a later tap with no active capture.
            _ = gesture.handle(.reset)
        }
        refreshIndicatorVisibility()
    }

    private func handleGestureEvent(_ event: DictationGestureEvent) {
        guard shortcutGestureEventsAllowed(
            gesture: gesture,
            recorderRecording: recorder.isRecording(),
            pipelineBusy: isPipelineBusy
        ) else { return }
        let effect = gesture.handle(event)
        let eventReleaseAt: TimeInterval? = {
            if case .optionUp(let atMs) = event {
                return Double(atMs) / 1000.0
            }
            return nil
        }()
        // A no-op event (for example every unrelated global key/mouse event while idle or
        // hands-free) must not refresh presentation or update the tray.
        guard effect != .none else { return }
        // Update derived visibility before capture side effects so release/cancel hides at once.
        refreshIndicatorVisibility()
        switch effect {
        case .startShortcutCapture:
            beginCapture(triggerMode: "hold")
        case .discardFirstTap:
            discardTentativeCapture()
        case .finishCapture:
            stopAndProcessDictation(releaseAt: eventReleaseAt)
        case .latchHandsFree:
            if activeSession?.stage == .recording {
                activeSession?.triggerMode = "hands-free"
            }
            refreshIndicatorVisibility()
        case .cancelCapture:
            cancelActiveDictation(silent: true)
        case .clearPending, .none:
            break
        }
        refreshIndicatorVisibility()
    }

    private func handleEscape() {
        let effect = gesture.handle(.escape(atMs: DictationClock.nowMs()))
        if effect == .cancelCapture {
            cancelActiveDictation(silent: true)
        }
        if escapeShouldCancelCapture(
            recorderRecording: recorder.isRecording() || activeSession?.stage == .recording,
            pipelineBusy: isPipelineBusy
        ) {
            cancelActiveDictation(silent: true)
        }
        refreshIndicatorVisibility()
    }

    private func handleMonitorInterrupted(atMs: Int) {
        let effect = gesture.handle(.interrupt(atMs: atMs))
        if effect == .cancelCapture {
            cancelActiveDictation(silent: true)
        }
        refreshIndicatorVisibility()
    }

    private func handleCaptureFailure(_ message: String) {
        guard activeSession?.stage == .recording else { return }
        _ = gesture.handle(.interrupt(atMs: DictationClock.nowMs()))
        stopCaptureWatchdog()
        liveTranscription?.cancel()
        liveTranscription = nil
        recorder.cancel()
        bridge?.cancelWorker()
        audioLevel = 0
        indicatorSampler.reset()
        activeSession?.stage = .error
        activeSession?.errorMessage = message
        refreshIndicatorVisibility()
    }

    private func handleRecordingLimitReached() {
        guard activeSession?.stage == .recording else { return }
        _ = gesture.handle(.forceFinish(atMs: DictationClock.nowMs()))
        stopAndProcessDictation()
        refreshIndicatorVisibility()
    }

    // MARK: - Recording presentation, watchdog and history persistence

    func refreshIndicatorVisibility() {
        let activeCapture = activeSession?.stage == .recording && recorder.isRecording()
        let visible = dictationIndicatorVisible(activeCapture: activeCapture, gesture: gesture,
                                                 clickStarted: activeSession?.triggerMode == "toggle")
        if indicatorVisible != visible {
            indicatorVisible = visible
            onOverlayChanged?(visible)
        }
        if lastReportedRecording != activeCapture {
            if !activeCapture {
                cueGate.cancel()
                recordingCue.stop()
            }
            lastReportedRecording = activeCapture
            onRecordingChanged?(activeCapture)
        }
        if activeCapture {
            if captureWatchdogTimer == nil {
                startCaptureWatchdog()
            }
        } else {
            stopCaptureWatchdog()
        }
    }

    func indicatorSample(at time: TimeInterval) -> IndicatorSample {
        indicatorSampler.animationSample(at: time)
    }

    private func startCaptureWatchdog() {
        guard captureWatchdogTimer == nil else { return }
        let timer = Timer(timeInterval: 0.4, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.checkCaptureHealth()
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        captureWatchdogTimer = timer
    }

    private func stopCaptureWatchdog() {
        captureWatchdogTimer?.invalidate()
        captureWatchdogTimer = nil
    }

    private func checkCaptureHealth() {
        let health = recorder.captureHealth()
        guard activeSession?.stage == .recording, health.isRecording else {
            stopCaptureWatchdog()
            return
        }
        let timeout: TimeInterval = health.isRestarting ? 5.0 : (health.hasReceivedBuffer ? 2.0 : 4.0)
        let now = ProcessInfo.processInfo.systemUptime
        if now - health.lastBufferTime > timeout {
            handleCaptureFailure("Microphone stopped delivering audio.")
        }
    }

    private func recordHistoryOnce(sessionId: String, text: String, appName: String?) {
        guard appSettings.saveHistory else { return }
        guard currentSessionId == sessionId,
              let session = activeSession,
              session.id == sessionId,
              session.stage != .cancelled,
              session.triggerMode != "typed" else { return }
        guard recordedHistorySessionId != sessionId else { return }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        guard let bridge else { return }
        // Capture the whole-history epoch synchronously in call order (atomic, no file I/O),
        // then perform the blocking append/snapshot off the paste path. Clear/disable bumps
        // the epoch under the FFI lock, so this queued append can never resurrect deleted data.
        guard let epoch = try? bridge.historyEpoch() else { return }
        recordedHistorySessionId = sessionId
        Task.detached { [weak self] in
            _ = try? bridge.appendHistory(text: trimmed, appName: appName, epoch: epoch)
            let state = try? bridge.historyState()
            await MainActor.run { [weak self] in
                guard let self, self.appSettings.saveHistory, let state else { return }
                self.applyHistoryState(state)
            }
        }
    }

    func runTypedPreview() {
        guard let bridge else { return }
        guard !recorder.isRecording(), !isPipelineBusy else {
            showToast("Finish your dictation first", detail: "A typed test would replace it.", tone: .warn)
            return
        }
        let input = typedInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.isEmpty else {
            showToast("Enter a sample sentence first", tone: .info)
            return
        }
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
            recordedHistorySessionId = nil
            capturedTarget = nil
            setAsideDraft = nil
            _ = gesture.handle(.reset)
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
            refreshIndicatorVisibility()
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
                modelId: session.modelId,
                preferences: session.preferences,
                task: task,
                speech: session.triggerMode != "typed"
            )
            let aboutDictation = session.renderResult?.warnings.filter { dictationWarningCodes.contains($0.code) } ?? []
            session.renderResult = result
            session.renderResult?.warnings.insert(contentsOf: aboutDictation, at: 0)
            session.rewriteReview = nil
            session.acceptedHunkIds = []
            activeSession = session
        } catch {
            showToast("Could not re-render", detail: error.localizedDescription, tone: .error)
        }
    }

    /// Translate a Review draft with the local translation model.
    func translateDraft(_ text: String, source: SpokenLanguage, target: SpokenLanguage) async throws -> String {
        guard let bridge else { throw HewnBridgeError(message: "The local runtime is not available.") }
        return try await Task.detached { try bridge.translateText(text, source: source, target: target) }.value
    }

    func cancelDraftTranslation() {
        bridge?.cancelWorker()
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

    /// Review may deliver or copy only while its session is still the reviewed one. A live recording
    /// or running pipeline owns the session instead, and ending it here would leave the mic on.
    func canCommitReview(_ text: String) -> Bool {
        reviewCommitAllowed(
            text: text,
            stage: activeSession?.stage,
            recorderRecording: recorder.isRecording(),
            pipelineBusy: isPipelineBusy
        )
    }

    func commitReviewText(_ text: String) {
        guard let bridge, let sessionId = activeSession?.id, canCommitReview(text) else { return }
        let target = capturedTarget
        activeSession?.stage = .inserting
        Task { [weak self] in
            // Review made Afterquill frontmost. Return to the app the user dictated into, or the
            // same-app check in `deliver` can only ever copy.
            await TextInserter.reactivate(target)
            guard let self, self.currentSessionId == sessionId,
                  self.activeSession?.stage == .inserting else { return }
            let receipt = await Task.detached {
                TextInserter.deliver(text: text, target: target, bridge: bridge, allowAutoPaste: true)
            }.value
            guard self.currentSessionId == sessionId,
                  self.activeSession?.stage == .inserting else { return }
            self.finishReviewCommit(receipt, text: text)
        }
    }

    private func offerPrompt(_ receipt: DeliveryReceipt, text: String, target: CapturedTarget?) {
        guard receipt.outcome == .pasted || receipt.outcome == .unconfirmed,
              let target, !target.isSecure, !target.isSelfApp, !text.isEmpty,
              UserDefaults.standard.object(forKey: PromptPanel.enabledKey) as? Bool != false else { return }
        promptPanel.offer(target: target, pasted: text)
    }

    private func finishReviewCommit(_ receipt: DeliveryReceipt, text: String) {
        offerPrompt(receipt, text: text, target: capturedTarget)
        activeSession?.receipt = receipt
        activeSession?.stage = receipt.outcome == .manualOnly ? .error : .ready
        if let session = activeSession, receipt.outcome != .manualOnly {
            recordHistoryOnce(sessionId: session.id, text: text, appName: session.sourceAppName)
        }
        showToast(receipt.headline, detail: receipt.detail, tone: receipt.pasted ? .ok : (receipt.outcome == .unconfirmed ? .warn : .info))
    }

    /// Explicit Copy in Review also counts as once-only approval for the completed dictation.
    func copyReviewText(_ text: String) {
        guard canCommitReview(text) else { return }
        let (ok, _) = TextInserter.copyTextOnce(text)
        if ok {
            if let session = activeSession {
                recordHistoryOnce(sessionId: session.id, text: text, appName: session.sourceAppName)
            }
            showToast("Copied to clipboard", detail: "Press ⌘V to paste.", tone: .ok)
        } else {
            showToast("Clipboard write failed", tone: .error)
        }
    }

    func copyTextExplicit(_ text: String) {
        let (ok, _) = TextInserter.copyTextOnce(text)
        if ok {
            showToast("Copied to clipboard", detail: "Press ⌘V to paste.", tone: .ok)
        } else {
            showToast("Clipboard write failed", tone: .error)
        }
    }

    // MARK: - Toast

    func showToast(_ headline: String, detail: String? = nil, tone: ToastMessage.Tone = .info) {
        toastTask?.cancel()
        toast = ToastMessage(headline: headline, detail: detail, tone: tone)
        NSAccessibility.post(
            element: NSApp as Any,
            notification: .announcementRequested,
            userInfo: [
                .announcement: [headline, detail].compactMap { $0 }.joined(separator: ". "),
                .priority: NSAccessibilityPriorityLevel.high.rawValue,
            ]
        )
        toastTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 3_600_000_000)
            guard !Task.isCancelled else { return }
            await MainActor.run {
                self?.toast = nil
            }
        }
    }
}
