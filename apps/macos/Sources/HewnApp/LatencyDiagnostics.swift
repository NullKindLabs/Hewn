import Foundation

/// Pure, opt-in local latency diagnostics. Records only numeric monotonic intervals and fixed
/// outcome/worker labels; never audio, transcript text, target contents, app names or file paths.
enum DeliveryTimingMark: Hashable, Sendable {
    case clipboardWrite
    case pasteDispatch
    case completed
}

/// Thread-safe timing marks collected on the delivery thread.
final class DeliveryTimingCapture: @unchecked Sendable {
    private let lock = NSLock()
    private var marks: [DeliveryTimingMark: TimeInterval] = [:]

    func mark(_ mark: DeliveryTimingMark, at time: TimeInterval? = nil) {
        let stamp = time ?? ProcessInfo.processInfo.systemUptime
        lock.lock()
        defer { lock.unlock() }
        if marks[mark] == nil {
            marks[mark] = stamp
        }
    }

    func time(for mark: DeliveryTimingMark) -> TimeInterval? {
        lock.lock()
        defer { lock.unlock() }
        return marks[mark]
    }
}

/// Monotonic timestamps captured around WAV finalization, worker call and rendering.
struct TranscriptionMetrics: Equatable, Sendable {
    var wavDoneAt: TimeInterval?
    var workerStartAt: TimeInterval?
    var workerDoneAt: TimeInterval?
    var renderDoneAt: TimeInterval?
    var timings: TranscriptionTimings?
}

struct LatencyRecord: Codable, Equatable, Sendable {
    var schemaVersion: Int = 1
    var createdAtUnix: UInt64
    var trigger: String
    var outcome: String
    var pasteDispatched: Bool
    var worker: String?
    var coldStart: Bool?
    var fallbackFromHelper: Bool?
    var releaseToWavMs: UInt64?
    var releaseToDispatchMs: UInt64?
    var releaseToPasteMs: UInt64?
    var releaseToConfirmationMs: UInt64?
    var dispatchToConfirmationMs: UInt64?
    var workerCallMs: UInt64?
    var renderMs: UInt64?
    var queueMs: UInt64?
    var launchMs: UInt64?
    var modelLoadMs: UInt64?
    var inferenceMs: UInt64?
    var encodeMs: UInt64?
    var decodeMs: UInt64?
    var workerMs: UInt64?
}

struct LatencyTrace: Equatable, Sendable {
    let trigger: String
    let releaseAt: TimeInterval
    var wavDoneAt: TimeInterval?
    var workerStartAt: TimeInterval?
    var workerDoneAt: TimeInterval?
    var renderDoneAt: TimeInterval?
    var dispatchAt: TimeInterval?
    var confirmationAt: TimeInterval?
    var pasteDispatched = false
    var timings: TranscriptionTimings?

    init(trigger: String, releaseAt: TimeInterval) {
        self.trigger = trigger
        self.releaseAt = releaseAt
    }

    mutating func apply(_ metrics: TranscriptionMetrics) {
        if let wavDoneAt = metrics.wavDoneAt { self.wavDoneAt = wavDoneAt }
        if let workerStartAt = metrics.workerStartAt { self.workerStartAt = workerStartAt }
        if let workerDoneAt = metrics.workerDoneAt { self.workerDoneAt = workerDoneAt }
        if let renderDoneAt = metrics.renderDoneAt { self.renderDoneAt = renderDoneAt }
        if let timings = metrics.timings { self.timings = timings }
    }

    mutating func applyDelivery(_ capture: DeliveryTimingCapture?) {
        guard let capture else { return }
        if let completed = capture.time(for: .completed) {
            confirmationAt = completed
        }
        if let paste = capture.time(for: .pasteDispatch) {
            pasteDispatched = true
            dispatchAt = paste
        } else if let copy = capture.time(for: .clipboardWrite) {
            dispatchAt = copy
        }
    }

    func record(outcome: String, createdAtUnix: UInt64 = UInt64(Date().timeIntervalSince1970)) -> LatencyRecord {
        func milliseconds(from start: TimeInterval?, to end: TimeInterval?) -> UInt64? {
            guard let start, let end else { return nil }
            let delta = end - start
            guard delta.isFinite, delta >= 0 else { return nil }
            return UInt64((delta * 1000.0).rounded())
        }
        let releaseToWav = milliseconds(from: releaseAt, to: wavDoneAt)
        let releaseToDispatch = milliseconds(from: releaseAt, to: dispatchAt)
        let releaseToPaste = pasteDispatched ? releaseToDispatch : nil
        let releaseToConfirmation = milliseconds(from: releaseAt, to: confirmationAt)
        let dispatchToConfirmation = milliseconds(from: dispatchAt, to: confirmationAt)
        let workerCall = milliseconds(from: workerStartAt, to: workerDoneAt)
        let render = milliseconds(from: workerDoneAt, to: renderDoneAt)
        return LatencyRecord(
            createdAtUnix: createdAtUnix,
            trigger: trigger,
            outcome: outcome,
            pasteDispatched: pasteDispatched,
            worker: timings?.worker,
            coldStart: timings?.coldStart,
            fallbackFromHelper: timings?.fallbackFromHelper,
            releaseToWavMs: releaseToWav,
            releaseToDispatchMs: releaseToDispatch,
            releaseToPasteMs: releaseToPaste,
            releaseToConfirmationMs: releaseToConfirmation,
            dispatchToConfirmationMs: dispatchToConfirmation,
            workerCallMs: workerCall,
            renderMs: render,
            queueMs: timings?.queueMs,
            launchMs: timings?.launchMs,
            modelLoadMs: timings?.modelLoadMs,
            inferenceMs: timings?.inferenceMs,
            encodeMs: timings?.encodeMs,
            decodeMs: timings?.decodeMs,
            workerMs: timings?.workerMs
        )
    }
}

enum LatencyLogWriter {
    /// Append one JSON line to `<dataDir>/logs/latency.jsonl` with owner-only permissions.
    /// Only called when the local, opt-in latency diagnostics setting is enabled.
    static func append(_ record: LatencyRecord, dataDir: String) {
        guard !dataDir.isEmpty else { return }
        guard let data = try? JSONEncoder().encode(record) else { return }
        let directory = URL(fileURLWithPath: dataDir).appendingPathComponent("logs", isDirectory: true)
        let file = directory.appendingPathComponent("latency.jsonl")
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            if !FileManager.default.fileExists(atPath: file.path) {
                try FileManager.default.createFile(
                    atPath: file.path,
                    contents: nil,
                    attributes: [.posixPermissions: 0o600]
                )
            }
            var line = data
            line.append(0x0A)
            let handle = try FileHandle(forWritingTo: file)
            defer { try? handle.close() }
            _ = try handle.seekToEnd()
            try handle.write(contentsOf: line)
        } catch {
            // Diagnostics never interfere with dictation.
        }
    }

    static func clear(dataDir: String) {
        guard !dataDir.isEmpty else { return }
        let file = URL(fileURLWithPath: dataDir)
            .appendingPathComponent("logs", isDirectory: true)
            .appendingPathComponent("latency.jsonl")
        try? FileManager.default.removeItem(at: file)
    }
}
