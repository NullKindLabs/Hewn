import Foundation
import os

/// One speculative worker per capture. Nothing from it reaches the clipboard
/// until the ordinary whole-session rendering and delivery checks succeed.
final class LiveTranscription: Sendable {
    private let worker: Task<TranscriptPrefix, Never>
    private let cancelled = OSAllocatedUnfairLock(initialState: false)

    init(recorder: AudioRecorder, bridge: HewnBridge, directory: URL, language: SpokenLanguage) {
        worker = Task.detached(priority: .utility) {
            var prefix = TranscriptPrefix()
            try? await Task.sleep(for: .seconds(6))
            while !Task.isCancelled && recorder.isRecording() {
                if let chunk = recorder.nextStableSegment(after: prefix.count) {
                    do {
                        let url = try recorder.writeSegment(chunk, in: directory)
                        defer { try? FileManager.default.removeItem(at: url) }
                        guard !Task.isCancelled else { break }
                        let part = try bridge.transcribeWav(path: url.path, language: language, task: .transcribe)
                        guard prefix.append(part, samples: chunk.count) else { return TranscriptPrefix() }
                    } catch { return TranscriptPrefix() }
                }
                try? await Task.sleep(for: .milliseconds(450))
            }
            return prefix
        }
    }

    func cancel() {
        cancelled.withLock { $0 = true }
        worker.cancel()
    }

    func checkCancellation() throws {
        if cancelled.withLock({ $0 }) { throw CancellationError() }
    }

    func finish() async throws -> TranscriptPrefix {
        // Interrupt polling, but let any synchronous inference finish before
        // sending the tail to the same helper.
        worker.cancel()
        let prefix = await worker.value
        try checkCancellation()
        return prefix
    }
}
