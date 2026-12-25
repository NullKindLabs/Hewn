import Foundation
import HewnFFI

struct HewnBridgeError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

private struct FFIEnvelope<T: Decodable>: Decodable {
    let ok: Bool
    let data: T?
    let error: String?
}

private struct EventEnvelope: Decodable {
    let event: String
    let data: DownloadProgressEvent
}

private final class CallbackBox: @unchecked Sendable {
    var onDownloadProgress: (@Sendable (DownloadProgressEvent) -> Void)?
}

private func ffiCallbackTrampoline(ctx: UnsafeMutableRawPointer?, jsonPtr: UnsafePointer<CChar>?) {
    guard let ctx, let jsonPtr else { return }
    let box = Unmanaged<CallbackBox>.fromOpaque(ctx).takeUnretainedValue()
    let text = String(cString: jsonPtr)
    guard let data = text.data(using: .utf8),
          let envelope = try? JSONDecoder().decode(EventEnvelope.self, from: data) else {
        return
    }
    if envelope.event == "downloadProgress" {
        box.onDownloadProgress?(envelope.data)
    }
}

final class HewnBridge: @unchecked Sendable {
    private let handle: OpaquePointer
    private let callbackBox = CallbackBox()
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    init(dataDir: String? = nil, workerDir: String? = nil) throws {
        guard let h = hewn_init(dataDir, workerDir) else {
            throw HewnBridgeError(message: "Failed to initialize Afterquill local runtime.")
        }
        self.handle = h
        let ctx = Unmanaged.passUnretained(callbackBox).toOpaque()
        hewn_set_event_callback(handle, ctx, ffiCallbackTrampoline)
    }

    deinit {
        hewn_set_event_callback(handle, nil, nil)
        hewn_destroy(handle)
    }

    func setDownloadProgressHandler(_ handler: @escaping @Sendable (DownloadProgressEvent) -> Void) {
        callbackBox.onDownloadProgress = handler
    }

    func cancelDownload() {
        hewn_cancel_download(handle)
    }

    func cancelWorker() {
        hewn_cancel_worker(handle)
    }

    private func invoke<T: Decodable>(_ method: String, argsData: Data? = nil) throws -> T {
        let argsString = argsData.flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        let rawPtr: UnsafeMutablePointer<CChar>? = method.withCString { mPtr in
            argsString.withCString { aPtr in
                hewn_call(handle, mPtr, aPtr)
            }
        }
        guard let rawPtr else {
            throw HewnBridgeError(message: "No response from local runtime for \(method).")
        }
        defer { hewn_free_string(rawPtr) }
        let jsonString = String(cString: rawPtr)
        guard let data = jsonString.data(using: .utf8) else {
            throw HewnBridgeError(message: "Invalid UTF-8 from local runtime for \(method).")
        }
        let envelope = try decoder.decode(FFIEnvelope<T>.self, from: data)
        if !envelope.ok {
            throw HewnBridgeError(message: envelope.error ?? "Unknown runtime error.")
        }
        guard let value = envelope.data else {
            throw HewnBridgeError(message: "Missing response payload for \(method).")
        }
        return value
    }

    private func encodeJSON<A: Encodable>(_ value: A) throws -> Data {
        try encoder.encode(value)
    }

    func bootstrap() throws -> BootstrapPayload {
        try invoke("bootstrap")
    }

    func savePreferences(_ prefs: GlobalPreferences) throws -> GlobalPreferences {
        try invoke("save_preferences", argsData: encodeJSON(prefs))
    }

    func saveAppSettings(_ settings: AppSettings) throws -> AppSettings {
        try invoke("save_app_settings", argsData: encodeJSON(settings))
    }

    func setAppOverride(_ ov: AppOverride) throws -> [String: AppOverride] {
        try invoke("set_app_override", argsData: encodeJSON(ov))
    }

    func resetAppOverride(appId: String) throws -> [String: AppOverride] {
        try invoke("reset_app_override", argsData: encodeJSON(["appId": appId]))
    }

    func saveGlossary(_ glossary: Glossary) throws -> Glossary {
        try invoke("save_glossary", argsData: encodeJSON(glossary))
    }

    func listHistory() throws -> [HistoryEntry] {
        try invoke("list_history")
    }

    func historyEpoch() throws -> UInt64 {
        struct Out: Decodable { let epoch: UInt64 }
        let out: Out = try invoke("history_epoch")
        return out.epoch
    }

    func historyState() throws -> HistoryStateResponse {
        try invoke("history_state")
    }

    func appendHistory(text: String, appName: String?, epoch: UInt64? = nil) throws -> [HistoryEntry] {
        struct Args: Encodable { let text: String; let appName: String?; let epoch: UInt64? }
        return try invoke("append_history", argsData: encodeJSON(Args(text: text, appName: appName, epoch: epoch)))
    }

    func clearHistory() throws -> [HistoryEntry] {
        try invoke("clear_history")
    }

    func deleteHistoryEntry(id: String) throws -> [HistoryEntry] {
        try invoke("delete_history_entry", argsData: encodeJSON(["id": id]))
    }

    func resolvePreferences(appId: String?) throws -> ResolvedPreferences {
        struct Args: Encodable { let appId: String? }
        return try invoke("resolve_prefs", argsData: encodeJSON(Args(appId: appId)))
    }

    func render(
        text: String,
        appId: String? = nil,
        spokenLanguage: SpokenLanguage? = nil,
        hiScript: ScriptPreference? = nil,
        knScript: ScriptPreference? = nil,
        detectedLanguage: String? = nil,
        modelId: String? = nil,
        textTranslated: Bool = false,
        preferences: ResolvedPreferences? = nil,
        task: SpeechTask? = nil,
        speech: Bool = false
    ) throws -> RenderResult {
        struct Args: Encodable {
            let text: String
            let appId: String?
            let spokenLanguage: SpokenLanguage?
            let hiScript: ScriptPreference?
            let knScript: ScriptPreference?
            let detectedLanguage: String?
            let modelId: String?
            let textTranslated: Bool
            let preferences: ResolvedPreferences?
            let task: SpeechTask?
            let speech: Bool
        }
        return try invoke(
            "render",
            argsData: encodeJSON(
                Args(
                    text: text,
                    appId: appId,
                    spokenLanguage: spokenLanguage,
                    hiScript: hiScript,
                    knScript: knScript,
                    detectedLanguage: detectedLanguage,
                    modelId: modelId,
                    textTranslated: textTranslated,
                    preferences: preferences,
                    task: task,
                    speech: speech
                )
            )
        )
    }

    func transcribeWav(
        path: String,
        language: SpokenLanguage,
        task: SpeechTask? = nil
    ) throws -> TranscriptionResponse {
        struct Args: Encodable {
            let wavPath: String
            let language: SpokenLanguage
            let task: SpeechTask?
        }
        return try invoke(
            "transcribe_wav",
            argsData: encodeJSON(Args(wavPath: path, language: language, task: task))
        )
    }

    func prepareTranscription(language: SpokenLanguage, task: SpeechTask) throws -> HelperPrepareResponse {
        struct Args: Encodable { let language: SpokenLanguage; let task: SpeechTask }
        return try invoke("prepare_transcription", argsData: encodeJSON(Args(language: language, task: task)))
    }

    /// Translate text with the local translation model.
    func translateText(_ text: String, source: SpokenLanguage, target: SpokenLanguage) throws -> String {
        struct Args: Encodable { let text: String; let source: SpokenLanguage; let target: SpokenLanguage }
        struct Out: Decodable { let text: String }
        let out: Out = try invoke("translate_text", argsData: encodeJSON(Args(text: text, source: source, target: target)))
        return out.text
    }

    func releaseSpeechHelper() {
        struct Out: Decodable { let released: Bool }
        let _: Out? = try? invoke("release_speech_helper")
    }

    func rewriteText(renderedText: String, preferences: ResolvedPreferences) throws -> RewriteReview {
        struct Args: Encodable { let renderedText: String; let preferences: ResolvedPreferences }
        return try invoke("rewrite_text", argsData: encodeJSON(Args(renderedText: renderedText, preferences: preferences)))
    }

    func assembleRewrite(review: RewriteReview, acceptedHunkIds: [Int]) throws -> String {
        struct Args: Encodable { let review: RewriteReview; let acceptedHunkIds: [Int] }
        struct Out: Decodable { let text: String }
        let out: Out = try invoke("assemble_rewrite", argsData: encodeJSON(Args(review: review, acceptedHunkIds: acceptedHunkIds)))
        return out.text
    }

    func insertionExpectedText(baseline: String, selectionStart: Int, selectionLength: Int, inserted: String) throws -> String? {
        struct Args: Encodable {
            let baseline: String
            let selectionStart: Int
            let selectionLength: Int
            let inserted: String
        }
        struct Out: Decodable { let expected: String? }
        let out: Out = try invoke(
            "insertion_expected_text",
            argsData: encodeJSON(
                Args(
                    baseline: baseline,
                    selectionStart: selectionStart,
                    selectionLength: selectionLength,
                    inserted: inserted
                )
            )
        )
        return out.expected
    }

    func downloadModel(modelId: String) throws -> [InstalledModel] {
        struct Out: Decodable { let installedModels: [InstalledModel] }
        let out: Out = try invoke("download_model", argsData: encodeJSON(["modelId": modelId]))
        return out.installedModels
    }

    func importModel(kind: String, path: String, name: String?) throws -> [InstalledModel] {
        struct Args: Encodable { let kind: String; let path: String; let name: String? }
        struct Out: Decodable { let installedModels: [InstalledModel] }
        let out: Out = try invoke("import_model", argsData: encodeJSON(Args(kind: kind, path: path, name: name)))
        return out.installedModels
    }

    func verifyModel(modelId: String) throws -> [InstalledModel] {
        struct Out: Decodable { let installedModels: [InstalledModel] }
        let out: Out = try invoke("verify_model", argsData: encodeJSON(["modelId": modelId]))
        return out.installedModels
    }

    func rollbackModel(modelId: String) throws -> [InstalledModel] {
        struct Out: Decodable { let installedModels: [InstalledModel] }
        let out: Out = try invoke("rollback_model", argsData: encodeJSON(["modelId": modelId]))
        return out.installedModels
    }

    func removeModel(modelId: String) throws -> [InstalledModel] {
        struct Out: Decodable { let installedModels: [InstalledModel] }
        let out: Out = try invoke("remove_model", argsData: encodeJSON(["modelId": modelId]))
        return out.installedModels
    }

    func cleanupTemp() {
        struct Out: Decodable { let removed: Int }
        let _: Out? = try? invoke("cleanup_temp")
    }
}
