import Foundation

enum SpokenLanguage: String, Codable, CaseIterable, Identifiable, Sendable {
    case auto
    case en
    case es
    case fr
    case hi
    case kn
    case bn
    case ta
    case te
    case ml
    case mr
    case gu
    case pa
    case ur
    case ne
    case de
    case it
    case pt
    case ja
    case ko
    case zh
    case ar
    case ru
    var supportsTranslationToEnglish: Bool { self != .en }

    /// Mirrors `SpokenLanguage::speech_is_reliable` in hewn-core, which decides what goes to Review.
    /// scripts/language-parity.test.mjs keeps the two lists equal.
    var isExperimental: Bool {
        switch self {
        case .kn, .bn, .te, .ml, .mr, .gu, .pa, .ur, .ne: return true
        default: return false
        }
    }

    /// The large speech model fixes Kannada, but not the other experimental languages.
    /// Mirrors `SpokenLanguage::large_speech_is_reliable` in hewn-core.
    func isExperimental(withLargeModel large: Bool) -> Bool {
        isExperimental && !(large && self == .kn)
    }

    /// Picker label. Says up front which languages the installed speech model struggles with.
    func pickerLabel(withLargeModel large: Bool) -> String {
        isExperimental(withLargeModel: large) ? "\(displayName) (experimental)" : displayName
    }

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .auto: return "Auto"
        case .en: return "English"
        case .es: return "Spanish"
        case .fr: return "French"
        case .hi: return "Hindi"
        case .kn: return "Kannada"
        case .bn: return "Bengali"
        case .ta: return "Tamil"
        case .te: return "Telugu"
        case .ml: return "Malayalam"
        case .mr: return "Marathi"
        case .gu: return "Gujarati"
        case .pa: return "Punjabi"
        case .ur: return "Urdu"
        case .ne: return "Nepali"
        case .de: return "German"
        case .it: return "Italian"
        case .pt: return "Portuguese"
        case .ja: return "Japanese"
        case .ko: return "Korean"
        case .zh: return "Chinese"
        case .ar: return "Arabic"
        case .ru: return "Russian"
        }
    }
}

/// Curated models with a special role. Mirrors hewn-runtime `models.rs`.
let defaultSpeechModelId = "whisper-small-q5_1"
let largeSpeechModelId = "whisper-large-v3-q5_0"

/// What to expect from one language with the installed models, and the model that would help.
struct LanguageGuidance: Equatable, Sendable {
    var note: String
    var needsModel: Bool = false
}

func languageGuidance(
    spoken: SpokenLanguage,
    mode: OutputMode,
    hasLargeSpeech: Bool,
    hasTranslator: Bool
) -> LanguageGuidance? {
    let name = spoken.displayName
    let toEnglish = mode == .translateToEnglish
    if spoken == .hi {
        guard !hasLargeSpeech else { return nil }
        return LanguageGuidance(
            note: toEnglish
                ? "The standard speech model got about half of our Hindi to English tests wrong, so results open in Review. The large one got most of them right."
                : "The standard speech model makes many Hindi spelling mistakes. The large one makes far fewer.",
            needsModel: true
        )
    }
    guard spoken.isExperimental || (toEnglish && spoken == .ta) else { return nil }
    if spoken == .kn && toEnglish && !hasLargeSpeech {
        return LanguageGuidance(note: "Kannada to English needs two optional models: the large speech model and the local translation model. Until you add them the English is usually wrong, so results open in Review.", needsModel: true)
    }
    if spoken == .kn && !hasLargeSpeech {
        return LanguageGuidance(note: "The standard speech model gets Kannada wrong. The large one writes it well. Until you add it, results open in Review and are never pasted for you.", needsModel: true)
    }
    if spoken == .ta && !hasLargeSpeech {
        return LanguageGuidance(note: "English made directly from Tamil speech can be wrong, so it opens in Review. The large speech model makes fewer mistakes.", needsModel: true)
    }
    if !hasLargeSpeech {
        let quality = spoken == .bn || spoken == .te ? "the standard speech model is often wrong" : "we have not tested it"
        return LanguageGuidance(note: "\(name) is experimental, and \(quality). The large speech model can do better. Results always open in Review and are never pasted for you.", needsModel: true)
    }
    if toEnglish && [.ta, .te, .bn].contains(spoken) {
        return LanguageGuidance(note: "English made from \(name) speech is often wrong, even with the large speech model. It always opens in Review, so read it before you use it.")
    }
    if toEnglish && !hasTranslator {
        return LanguageGuidance(note: "English made directly from \(name) speech can be wrong. With the local translation model, Afterquill writes your \(name) down first and then translates it. Translations open in Review.", needsModel: true)
    }
    if toEnglish {
        return LanguageGuidance(note: "Afterquill writes your \(name) down first, then translates it on this Mac. Numbers and small words can still come out wrong, so the English opens in Review.")
    }
    if spoken == .kn {
        return LanguageGuidance(note: "Kannada uses the large speech model. Expect a few small spelling mistakes.")
    }
    return LanguageGuidance(note: "\(name) is experimental, even with the large speech model. Results always open in Review and are never pasted for you.")
}

enum ScriptPreference: String, Codable, CaseIterable, Identifiable, Sendable {
    case native
    case romanized

    var id: String { rawValue }

    func label(for language: SpokenLanguage) -> String {
        switch (language, self) {
        case (.hi, .native): return "Devanagari"
        case (.hi, .romanized): return "Hinglish (Latin)"
        case (.kn, .native): return "Kannada script"
        case (.kn, .romanized): return "Kanglish (Latin)"
        default: return rawValue.capitalized
        }
    }
}

enum OutputMode: String, Codable, Equatable, Sendable {
    case plain
    case translateToEnglish
    case hinglish

    var displayName: String {
        switch self {
        case .plain: return "Plain"
        case .translateToEnglish: return "Translate to English"
        case .hinglish: return "Hinglish"
        }
    }
}

enum SpeechTask: String, Codable, Equatable, Sendable {
    case transcribe
    case translateToEnglish
}

enum ThemePreference: String, Codable, CaseIterable, Identifiable, Sendable {
    case dark
    case light
    case system

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .dark: return "Dark"
        case .light: return "Light"
        case .system: return "System"
        }
    }

    var description: String {
        switch self {
        case .dark: return "Smoked native macOS glass"
        case .light: return "Frosted native macOS glass"
        case .system: return "Follows macOS appearance live"
        }
    }
}

enum AccentPreference: String, Codable, CaseIterable, Identifiable, Sendable {
    case graphite
    case petrol
    case purple

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .graphite: return "Graphite"
        case .petrol: return "Petrol"
        case .purple: return "Purple"
        }
    }
}

enum HistoryRetention: String, Codable, CaseIterable, Identifiable, Sendable {
    case sevenDays
    case keepAll

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .sevenDays: return "7 days"
        case .keepAll: return "Keep all"
        }
    }
}

struct GlobalPreferences: Codable, Equatable, Sendable {
    var schemaVersion: Int
    var spokenLanguage: SpokenLanguage
    var hiScript: ScriptPreference
    var knScript: ScriptPreference
    var outputMode: OutputMode? = nil

    static let `default` = GlobalPreferences(
        schemaVersion: 1,
        spokenLanguage: .auto,
        hiScript: .native,
        knScript: .native,
        outputMode: nil
    )
}

struct ResolvedPreferences: Codable, Equatable, Sendable {
    var schemaVersion: Int
    var spokenLanguage: SpokenLanguage
    var hiScript: ScriptPreference
    var knScript: ScriptPreference
    var resolvedFromApp: String?
    var spokenLanguageOverridden: Bool
    var hiScriptOverridden: Bool
    var knScriptOverridden: Bool
    var outputMode: OutputMode? = nil
    var outputModeOverridden: Bool? = nil
}

struct AppOverride: Codable, Equatable, Identifiable, Sendable {
    var id: String { appId }
    var appId: String
    var appName: String?
    var spokenLanguage: SpokenLanguage?
    var hiScript: ScriptPreference?
    var knScript: ScriptPreference?
    var outputMode: OutputMode? = nil
}

struct AppSettings: Codable, Equatable, Sendable {
    var schemaVersion: Int
    var theme: ThemePreference
    var onboardingComplete: Bool
    var rewriteEnabled: Bool
    var saveHistory: Bool
    var shortcut: String
    var accent: AccentPreference = .graphite
    var historyRetention: HistoryRetention? = nil
    var warmSpeechHelper: Bool = true
    /// Idle seconds before unloading the warm speech helper (`nil` → 90 s, `0` → until memory pressure).
    var warmHelperIdleSecs: Int? = nil
    var latencyDiagnostics: Bool = false

    static let `default` = AppSettings(
        schemaVersion: 1,
        theme: .dark,
        onboardingComplete: false,
        rewriteEnabled: false,
        saveHistory: false,
        shortcut: "Option",
        accent: .graphite,
        historyRetention: nil,
        warmSpeechHelper: true,
        warmHelperIdleSecs: nil,
        latencyDiagnostics: false
    )

    var effectiveWarmHelperIdleSecs: Int {
        warmHelperIdleSecs ?? 90
    }

    /// Existing opted-in records without an explicit choice keep all existing entries so an
    /// upgrade never silently purges them. New opt-ins explicitly store `.sevenDays`.
    var effectiveHistoryRetention: HistoryRetention {
        if let historyRetention { return historyRetention }
        return saveHistory ? .keepAll : .sevenDays
    }

    init(
        schemaVersion: Int,
        theme: ThemePreference,
        onboardingComplete: Bool,
        rewriteEnabled: Bool,
        saveHistory: Bool,
        shortcut: String,
        accent: AccentPreference = .graphite,
        historyRetention: HistoryRetention? = nil,
        warmSpeechHelper: Bool = true,
        warmHelperIdleSecs: Int? = nil,
        latencyDiagnostics: Bool = false
    ) {
        self.schemaVersion = schemaVersion
        self.theme = theme
        self.onboardingComplete = onboardingComplete
        self.rewriteEnabled = rewriteEnabled
        self.saveHistory = saveHistory
        self.shortcut = shortcut
        self.accent = accent
        self.historyRetention = historyRetention
        self.warmSpeechHelper = warmSpeechHelper
        self.warmHelperIdleSecs = warmHelperIdleSecs
        self.latencyDiagnostics = latencyDiagnostics
    }

    enum CodingKeys: String, CodingKey {
        case schemaVersion, theme, onboardingComplete, rewriteEnabled, saveHistory, shortcut, accent, historyRetention
        case warmSpeechHelper, warmHelperIdleSecs, latencyDiagnostics
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        schemaVersion = try container.decodeIfPresent(Int.self, forKey: .schemaVersion) ?? 1
        theme = try container.decodeIfPresent(ThemePreference.self, forKey: .theme) ?? .dark
        onboardingComplete = try container.decodeIfPresent(Bool.self, forKey: .onboardingComplete) ?? false
        rewriteEnabled = try container.decodeIfPresent(Bool.self, forKey: .rewriteEnabled) ?? false
        saveHistory = try container.decodeIfPresent(Bool.self, forKey: .saveHistory) ?? false
        shortcut = try container.decodeIfPresent(String.self, forKey: .shortcut) ?? "Option"
        accent = try container.decodeIfPresent(AccentPreference.self, forKey: .accent) ?? .graphite
        historyRetention = try container.decodeIfPresent(HistoryRetention.self, forKey: .historyRetention)
        warmSpeechHelper = try container.decodeIfPresent(Bool.self, forKey: .warmSpeechHelper) ?? true
        warmHelperIdleSecs = try container.decodeIfPresent(Int.self, forKey: .warmHelperIdleSecs)
        latencyDiagnostics = try container.decodeIfPresent(Bool.self, forKey: .latencyDiagnostics) ?? false
    }
}

struct GlossaryEntry: Codable, Equatable, Identifiable, Sendable {
    var id: String { term }
    var term: String
    var note: String?
}

struct Glossary: Codable, Equatable, Sendable {
    var schemaVersion: Int
    var entries: [GlossaryEntry]

    static let empty = Glossary(schemaVersion: 1, entries: [])
}

struct HistoryEntry: Codable, Equatable, Identifiable, Sendable {
    var id: String
    var createdAtUnix: UInt64
    var appName: String?
    var text: String
}

struct HistoryStateResponse: Codable, Equatable, Sendable {
    var revision: UInt64
    var epoch: UInt64
    var entries: [HistoryEntry]
}

struct WorkerStatus: Codable, Equatable, Sendable {
    var whisperCliPath: String?
    var llamaCliPath: String?
    var whisperAvailable: Bool
    var llamaAvailable: Bool
}

struct ModelCompatibility: Codable, Equatable, Sendable {
    var compatible: Bool
    var reason: String?
}

struct ModelFileInfo: Codable, Equatable, Sendable {
    var installName: String
    var sizeBytes: UInt64
    var sha256: String?
    var url: String?
}

struct LicenseInfo: Codable, Equatable, Sendable {
    var name: String
    var url: String?
    var notice: String?
}

struct ModelEntry: Codable, Equatable, Identifiable, Sendable {
    var id: String
    var kind: String
    var displayName: String
    var modelVersion: String
    var license: LicenseInfo
    var downloadSizeBytes: UInt64
    var description: String?
    var statusNote: String?
    var isDefault: Bool?
    var contextTokens: Int?
    var files: [ModelFileInfo]?

    var licenseName: String { license.name }
}

struct LanguagePackInfo: Codable, Equatable, Identifiable, Sendable {
    var id: String
    var bcp47: String
    var displayName: String?
    var status: String?
    var defaultOutputScript: String?
    var optionalScript: String?
}

struct CatalogPayload: Codable, Equatable, Sendable {
    var keyId: String
    var sequence: UInt64
    var models: [ModelEntry]
    var languagePacks: [LanguagePackInfo]
    var compatibility: [String: ModelCompatibility]
}

struct InstalledModelFile: Codable, Equatable, Sendable {
    var installName: String
    var blobSha256: String
    var sizeBytes: UInt64
}

struct InstalledModel: Codable, Equatable, Identifiable, Sendable {
    var id: String
    var kind: String
    var displayName: String
    var modelVersion: String
    var runtime: String
    var promptTemplate: String?
    var installedAtUnix: UInt64
    var verifiedAtUnix: UInt64?
    var files: [InstalledModelFile]
    var licenseName: String
    var contextTokens: Int?
    var downloadSizeBytes: UInt64
    var sourceUrl: String?
}

struct BootstrapPayload: Codable, Sendable {
    var version: String
    var dataDir: String
    var tmpDir: String
    var preferences: GlobalPreferences
    var overrides: [String: AppOverride]
    var appSettings: AppSettings
    var glossary: Glossary
    var history: [HistoryEntry]
    var catalog: CatalogPayload
    var installedModels: [InstalledModel]
    var workerStatus: WorkerStatus
}

struct RenderWarning: Codable, Equatable, Sendable {
    var code: String
    var message: String
}

struct RenderErrorInfo: Codable, Equatable, Sendable {
    var code: String
    var message: String
}

struct RenderResult: Codable, Equatable, Sendable {
    var status: String
    var original: String
    var rendered: String
    var warnings: [RenderWarning]
    var errors: [RenderErrorInfo]
    var automaticInsertAllowed: Bool?
    var fallbackAvailable: Bool?

    var originalText: String { original }
    var renderedText: String { rendered }
    var detectedLanguage: String? { nil }
}

struct TranscriptionTimings: Codable, Equatable, Sendable {
    var worker: String
    var coldStart: Bool
    var queueMs: UInt64?
    var launchMs: UInt64?
    var modelLoadMs: UInt64?
    var inferenceMs: UInt64?
    var encodeMs: UInt64?
    var decodeMs: UInt64?
    var workerMs: UInt64?
    var fallbackFromHelper: Bool?
}

struct TranscriptionResponse: Codable, Sendable {
    var text: String
    var detectedLanguage: String?
    var elapsedMs: UInt64
    var modelId: String
    /// What `text` really is. A translation that failed comes back as a transcription.
    var task: SpeechTask? = nil
    var timings: TranscriptionTimings? = nil
    /// The transcript behind a translation made by the local translation model.
    var sourceText: String? = nil
    var translationError: String? = nil
    /// Why the user must read `text` first, for example because some words are missing.
    var reviewReason: String? = nil
}

struct HelperPrepareResponse: Codable, Sendable {
    var prepared: Bool
    var worker: String
    var warm: Bool?
    var queueMs: UInt64?
    var launchMs: UInt64?
    var modelLoadMs: UInt64?
    var reason: String?
}

struct HunkFlag: Codable, Equatable, Sendable {
    var kind: String
    var category: String?
    var detail: String
}

struct DiffHunk: Codable, Equatable, Identifiable, Sendable {
    var id: Int
    var renderedStart: Int
    var renderedEnd: Int
    var rewriteStart: Int
    var rewriteEnd: Int
    var renderedText: String
    var rewriteText: String
    var flags: [HunkFlag]?
    var sensitive: Bool?

    var original: String { renderedText }
    var proposed: String { rewriteText }
}

struct ProtectedChange: Codable, Equatable, Sendable {
    var category: String
    var kind: String
    var renderedValue: String?
    var rewriteValue: String?
}

struct ScriptViolation: Codable, Equatable, Sendable {
    var script: String?
    var message: String?
}

struct RewriteReview: Codable, Equatable, Sendable {
    var rendered: String
    var rewrite: String
    var hunks: [DiffHunk]
    var protectedChanges: [ProtectedChange]?
    var scriptViolations: [ScriptViolation]?
    var requiresExplicitCommit: Bool?

    var renderedText: String { rendered }
    var rewriteText: String { rewrite }
}

struct DownloadProgressEvent: Codable, Equatable, Sendable {
    var jobId: String?
    var modelId: String
    var fileName: String?
    var fileIndex: Int?
    var fileCount: Int?
    var bytesDone: UInt64?
    var bytesTotal: UInt64?
    var overallDone: UInt64?
    var overallTotal: UInt64?
    var state: String
    var message: String?

    var bytesDownloaded: UInt64? { overallDone ?? bytesDone }
    var totalBytes: UInt64? { overallTotal ?? bytesTotal }
}

enum SessionStage: String, Equatable, Sendable {
    case idle
    case recording
    case transcribing
    case rendering
    case inserting
    case review
    case ready
    case error
    case cancelled
}

enum DeliveryOutcome: String, Equatable, Sendable {
    case pasted
    case copied
    case unconfirmed
    case manualOnly
}

struct DeliveryReceipt: Equatable, Sendable {
    var outcome: DeliveryOutcome
    var pasted: Bool
    var copiedToClipboard: Bool
    var manualPasteRequired: Bool
    var targetAppName: String?
    var headline: String
    var detail: String
}

struct ActiveSession: Equatable, Sendable {
    var id: String
    var stage: SessionStage
    var triggerMode: String
    var sourceAppId: String?
    var sourceAppName: String?
    var preferences: ResolvedPreferences
    var rawTranscript: String
    var detectedLanguage: String?
    var elapsedMs: UInt64?
    var renderResult: RenderResult?
    var rewriteReview: RewriteReview?
    var acceptedHunkIds: Set<Int>
    var rewriteRunning: Bool
    var rewriteError: String?
    var receipt: DeliveryReceipt?
    var errorMessage: String?
    var task: SpeechTask? = nil
    /// Speech model that wrote the transcript.
    var modelId: String? = nil
}

// MARK: - Output mode resolution

extension SpokenLanguage {
    var availableOutputModes: [OutputMode] {
        var modes: [OutputMode] = [.plain]
        if supportsTranslationToEnglish { modes.append(.translateToEnglish) }
        if self == .hi || self == .auto { modes.append(.hinglish) }
        return modes
    }
}

extension GlobalPreferences {
    /// Apply a language change and repair older saved combinations in one write.
    func selectingLanguage(_ language: SpokenLanguage) -> Self {
        var next = self
        next.spokenLanguage = language
        let mode = effectiveOutputMode(for: next)
        guard !language.availableOutputModes.contains(mode) else { return next }
        return applyingOutputModeToggle(next, toggle: mode == .hinglish ? .hinglish : .translate, isOn: false)
    }
}


/// Explicit outputMode wins; legacy records with Romanized Hindi map to Hinglish, else Plain.
func effectiveOutputMode(for prefs: ResolvedPreferences) -> OutputMode {
    if let explicit = prefs.outputMode { return explicit }
    return prefs.hiScript == .romanized ? .hinglish : .plain
}

func effectiveOutputMode(for prefs: GlobalPreferences) -> OutputMode {
    if let explicit = prefs.outputMode { return explicit }
    return prefs.hiScript == .romanized ? .hinglish : .plain
}

/// Preview an app override's effective output mode against the current global preferences.
func effectiveOutputMode(global: GlobalPreferences, override: AppOverride?) -> OutputMode {
    if let explicit = override?.outputMode { return explicit }
    if let globalMode = global.outputMode { return globalMode }
    let hi = override?.hiScript ?? global.hiScript
    return hi == .romanized ? .hinglish : .plain
}

func speechTask(for prefs: ResolvedPreferences) -> SpeechTask {
    effectiveOutputMode(for: prefs) == .translateToEnglish ? .translateToEnglish : .transcribe
}

enum OutputModeToggle {
    case translate
    case hinglish
}

/// Mutually exclusive Translate / Hinglish toggle transition. Turning one on turns the other
/// off in the same save; turning the active toggle off resets to Plain; an off event for an
/// already inactive toggle is a strict no-op. Spoken language is always preserved.
func applyingOutputModeToggle(_ prefs: GlobalPreferences, toggle: OutputModeToggle, isOn: Bool) -> GlobalPreferences {
    var next = prefs
    let current = effectiveOutputMode(for: prefs)
    if isOn {
        switch toggle {
        case .translate:
            guard current != .translateToEnglish else { return next }
            next.outputMode = .translateToEnglish
        case .hinglish:
            guard current != .hinglish else { return next }
            next.outputMode = .hinglish
        }
    } else {
        switch toggle {
        case .translate:
            guard current == .translateToEnglish else { return next }
        case .hinglish:
            guard current == .hinglish else { return next }
        }
        next.outputMode = .plain
    }
    switch effectiveOutputMode(for: next) {
    case .translateToEnglish, .plain:
        next.hiScript = .native
        next.knScript = .native
    case .hinglish:
        next.hiScript = .romanized
        next.knScript = .native
    }
    return next
}

func outputStatusSummary(spoken: SpokenLanguage, mode: OutputMode) -> String {
    "\(spoken.displayName) · \(mode.displayName)"
}

func overrideOutputModeSummary(global: GlobalPreferences, override: AppOverride) -> String {
    let active = effectiveOutputMode(global: global, override: override)
    if override.outputMode != nil {
        return active.displayName
    }
    return "Inherit (\(active.displayName))"
}

struct PermissionStatus: Equatable, Sendable {
    var microphone: PermissionState
    var accessibility: Bool
    var inputMonitoring: Bool

    enum PermissionState: String, Equatable, Sendable {
        case granted
        case denied
        case notDetermined
    }
}

enum SidebarDestination: String, CaseIterable, Identifiable {
    case dictation
    case history
    case languages
    case models
    case settings
    case setup
    case review

    var id: String { rawValue }
}

struct ToastMessage: Equatable, Identifiable {
    var id = UUID()
    var headline: String
    var detail: String?
    var tone: Tone

    enum Tone { case info, ok, warn, error }
}

func formatBytes(_ bytes: UInt64) -> String {
    let formatter = ByteCountFormatter()
    formatter.allowedUnits = [.useMB, .useGB, .useKB]
    formatter.countStyle = .file
    return formatter.string(fromByteCount: Int64(bytes))
}

enum StudioTheme: String, CaseIterable, Codable, Sendable {
    case seaGlass, graphite, iris, ember, tide

    static func resolve(_ raw: String) -> Self { Self(rawValue: raw) ?? .seaGlass }
}
