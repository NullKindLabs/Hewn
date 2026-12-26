import AVFoundation
import Foundation

/// Captures microphone audio into a bounded 120-second 16 kHz mono Float32 buffer and writes
/// a private 0600 temporary WAV file when stopped. RMS amplitude is emitted only while recording.
final class AudioRecorder: @unchecked Sendable {
    private let maxDurationSeconds = 120.0
    private let targetSampleRate = 16_000.0
    private let lock = NSLock()
    private var engine: AVAudioEngine?
    private var samples: [Float] = []
    private var recording = false
    private var lastLevelEmit: TimeInterval = 0
    private var currentLevel: Float = 0
    private var lastBufferUptime: TimeInterval = 0
    private var startedUptime: TimeInterval = 0
    private var maxDurationNotified = false
    private var configObserver: NSObjectProtocol?

    var onLevel: (@Sendable (Float) -> Void)?
    var onCaptureLost: (@Sendable () -> Void)?
    var onMaxDurationReached: (@Sendable () -> Void)?

    func isRecording() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return recording
    }

    func latestLevel() -> Float {
        lock.lock()
        defer { lock.unlock() }
        return recording ? currentLevel : 0
    }

    /// Monotonic uptime of the most recent audio buffer (or recording start before the first
    /// buffer). Used by AppState to detect a stalled capture safely.
    func lastBufferTime() -> TimeInterval {
        lock.lock()
        defer { lock.unlock() }
        return lastBufferUptime
    }

    func start() throws {
        lock.lock()
        if recording {
            lock.unlock()
            return
        }
        samples.removeAll(keepingCapacity: true)
        samples.reserveCapacity(Int(targetSampleRate * 15))
        currentLevel = 0
        lastLevelEmit = 0
        maxDurationNotified = false
        lock.unlock()

        let engine = AVAudioEngine()
        let input = engine.inputNode
        let inputFormat = input.outputFormat(forBus: 0)
        guard inputFormat.sampleRate > 0 && inputFormat.channelCount > 0 else {
            throw NSError(
                domain: "HewnAudio",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "No microphone input device is available."]
            )
        }

        let targetFormat = AVAudioFormat(
            commonFormat: .pcmFormatFloat32,
            sampleRate: targetSampleRate,
            channels: 1,
            interleaved: false
        )!
        let converter = AVAudioConverter(from: inputFormat, to: targetFormat)
        let maxSamples = Int(targetSampleRate * maxDurationSeconds)

        input.installTap(onBus: 0, bufferSize: 1024, format: inputFormat) { [weak self] buffer, _ in
            guard let self else { return }
            let monoSamples = Self.convertTo16kMono(buffer: buffer, converter: converter, targetFormat: targetFormat)
            guard !monoSamples.isEmpty else { return }

            // Compute RMS amplitude.
            var sumSq: Float = 0
            for s in monoSamples {
                sumSq += s * s
            }
            let rms = sqrt(sumSq / Float(monoSamples.count))
            let normalized = min(1.0, max(0.0, rms * 6.5))

            let now = ProcessInfo.processInfo.systemUptime
            var emitLevel: Float?
            var notifyMaxDuration = false
            self.lock.lock()
            if self.recording {
                self.lastBufferUptime = now
                let remaining = maxSamples - self.samples.count
                if remaining > 0 {
                    if monoSamples.count <= remaining {
                        self.samples.append(contentsOf: monoSamples)
                    } else {
                        self.samples.append(contentsOf: monoSamples[0..<remaining])
                    }
                }
                if self.samples.count >= maxSamples && !self.maxDurationNotified {
                    self.maxDurationNotified = true
                    notifyMaxDuration = true
                }
                self.currentLevel = normalized
                if now - self.lastLevelEmit >= 0.05 {
                    self.lastLevelEmit = now
                    emitLevel = normalized
                }
            }
            self.lock.unlock()

            if let emitLevel {
                self.onLevel?(emitLevel)
            }
            if notifyMaxDuration {
                DispatchQueue.main.async { [weak self] in
                    self?.onMaxDurationReached?()
                }
            }
        }

        engine.prepare()
        try engine.start()

        let started = ProcessInfo.processInfo.systemUptime
        let observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: engine,
            queue: nil
        ) { [weak self] _ in
            guard let self else { return }
            self.lock.lock()
            let wasRecording = self.recording
            let elapsed = ProcessInfo.processInfo.systemUptime - self.startedUptime
            self.lock.unlock()
            // Ignore an immediate post-start notification; a real device failure stalls and is
            // caught by the buffer watchdog instead.
            if wasRecording && elapsed > 0.25 {
                self.onCaptureLost?()
            }
        }

        lock.lock()
        self.engine = engine
        self.configObserver = observer
        self.startedUptime = started
        self.lastBufferUptime = started
        self.recording = true
        lock.unlock()
    }

    /// Polls for the next stable audio chunk ending inside a natural speech pause, leaving
    /// a trailing reserve in the live buffer. `offset` is the sum of previously consumed
    /// sample counts. Performs no I/O and never touches the audio callback path.
    func nextStableSegment(after offset: Int) -> [Float]? {
        lock.lock()
        let snapshot = recording ? samples : []
        lock.unlock()
        guard let end = RecordingSegments.findStableSegmentEnd(in: snapshot, after: offset),
              snapshot[end...].contains(where: { abs($0) > 0.025 }) else { return nil }
        return Array(snapshot[offset..<end])
    }

    /// Writes a segment of 16 kHz mono Float32 samples as a private 0600 temporary WAV file.
    func writeSegment(_ samples: [Float], in directory: URL) throws -> URL {
        guard !samples.isEmpty else {
            throw NSError(
                domain: "HewnAudio",
                code: 2,
                userInfo: [NSLocalizedDescriptionKey: "Recording segment was empty."]
            )
        }
        return try writeWav(samples: samples[...], in: directory, prefix: "hewn-rec")
    }

    func writeRecording(_ captured: [Float], in directory: URL, droppingFirst: Int = 0) throws -> URL {
        let start = min(captured.count, max(0, droppingFirst))
        let slice = captured[start...]
        guard slice.count >= Int(targetSampleRate * 0.15) else {
            throw NSError(
                domain: "HewnAudio",
                code: 2,
                userInfo: [NSLocalizedDescriptionKey: "Recording was too short to transcribe."]
            )
        }
        return try writeWav(samples: slice, in: directory, prefix: "hewn-rec")
    }

    func cancel() {
        _ = stopCapture()
    }

    private func writeWav(samples: ArraySlice<Float>, in directory: URL, prefix: String) throws -> URL {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let filename = "\(prefix)-\(UUID().uuidString).wav"
        let url = directory.appendingPathComponent(filename)
        let wavData = Self.encodePCM16Wav(samples: samples, sampleRate: Int(targetSampleRate))

        let fd = open(url.path, O_WRONLY | O_CREAT | O_EXCL, 0o600)
        guard fd >= 0 else {
            throw NSError(
                domain: "HewnAudio",
                code: 3,
                userInfo: [NSLocalizedDescriptionKey: "Could not create temporary local audio file."]
            )
        }
        defer { close(fd) }
        do {
            try wavData.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return }
                var written = 0
                while written < raw.count {
                    let n = write(fd, base.advanced(by: written), raw.count - written)
                    if n < 0 && errno == EINTR { continue }
                    if n <= 0 {
                        throw NSError(
                            domain: "HewnAudio",
                            code: 4,
                            userInfo: [NSLocalizedDescriptionKey: "Failed writing temporary local audio file."]
                        )
                    }
                    written += n
                }
            }
        } catch {
            unlink(url.path)
            throw error
        }
        return url
    }

    func stopCapture() -> [Float] {
        lock.lock()
        let eng = engine
        engine = nil
        let obs = configObserver
        configObserver = nil
        recording = false
        currentLevel = 0
        let captured = samples
        samples.removeAll(keepingCapacity: false)
        lock.unlock()

        if let obs {
            NotificationCenter.default.removeObserver(obs)
        }
        if let eng {
            eng.inputNode.removeTap(onBus: 0)
            eng.stop()
        }
        return captured
    }

    private static func convertTo16kMono(
        buffer: AVAudioPCMBuffer,
        converter: AVAudioConverter?,
        targetFormat: AVAudioFormat
    ) -> [Float] {
        guard let converter else {
            if let ch = buffer.floatChannelData?[0] {
                return Array(UnsafeBufferPointer(start: ch, count: Int(buffer.frameLength)))
            }
            return []
        }
        let ratio = targetFormat.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio + 32)
        guard let outBuffer = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: capacity) else {
            return []
        }
        var provided = false
        var error: NSError?
        converter.convert(to: outBuffer, error: &error) { _, outStatus in
            if provided {
                outStatus.pointee = .noDataNow
                return nil
            }
            provided = true
            outStatus.pointee = .haveData
            return buffer
        }
        if error != nil || outBuffer.frameLength == 0 {
            return []
        }
        guard let ch = outBuffer.floatChannelData?[0] else { return [] }
        return Array(UnsafeBufferPointer(start: ch, count: Int(outBuffer.frameLength)))
    }

    private static func encodePCM16Wav(samples: ArraySlice<Float>, sampleRate: Int) -> Data {
        let numSamples = samples.count
        let dataSize = UInt32(numSamples * 2)
        let fileSize = UInt32(36) + dataSize
        var data = Data(capacity: Int(44 + dataSize))

        func appendASCII(_ s: String) {
            data.append(contentsOf: s.utf8)
        }
        func appendU32(_ v: UInt32) {
            var le = v.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }
        func appendU16(_ v: UInt16) {
            var le = v.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }

        appendASCII("RIFF")
        appendU32(fileSize)
        appendASCII("WAVE")
        appendASCII("fmt ")
        appendU32(16)
        appendU16(1) // PCM
        appendU16(1) // mono
        appendU32(UInt32(sampleRate))
        appendU32(UInt32(sampleRate * 2))
        appendU16(2) // block align
        appendU16(16) // bits per sample
        appendASCII("data")
        appendU32(dataSize)

        for s in samples {
            let clamped = max(-1.0, min(1.0, s))
            let i16 = Int16(clamped * 32767.0).littleEndian
            withUnsafeBytes(of: i16) { data.append(contentsOf: $0) }
        }
        return data
    }
}
