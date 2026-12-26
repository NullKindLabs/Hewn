import AudioToolbox
import AVFoundation
import CoreAudio
import Foundation
#if canImport(HewnAudioShim)
import HewnAudioShim
#endif

/// Connected macOS audio input device exposed to the Microphone picker in Settings → Dictation.
struct AudioInputDevice: Identifiable, Equatable, Sendable {
    let uid: String
    let deviceID: AudioDeviceID
    let name: String
    let isBuiltIn: Bool
    let isBluetooth: Bool

    var id: String { uid }

    var displayLabel: String {
        if isBuiltIn { return "\(name) (Built-in)" }
        if isBluetooth { return "\(name) (Bluetooth)" }
        return name
    }
}

enum AudioInputDevices {
    static let defaultsKey = "hewn.preferredMicrophoneUID"

    static func available() -> [AudioInputDevice] {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(
            AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size
        ) == noErr, size > 0 else {
            return []
        }
        let count = Int(size) / MemoryLayout<AudioDeviceID>.size
        var ids = Array(repeating: AudioDeviceID(0), count: count)
        guard AudioObjectGetPropertyData(
            AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &ids
        ) == noErr else {
            return []
        }
        var result: [AudioInputDevice] = []
        for id in ids where hasInputChannels(id) {
            guard let uid = stringProperty(id, selector: kAudioDevicePropertyDeviceUID),
                  !uid.isEmpty,
                  let name = stringProperty(id, selector: kAudioObjectPropertyName),
                  !name.isEmpty,
                  !uid.hasPrefix("CADefaultDeviceAggregate"),
                  !name.hasPrefix("CADefaultDeviceAggregate") else {
                continue
            }
            let transport = transportType(id)
            result.append(AudioInputDevice(
                uid: uid,
                deviceID: id,
                name: name,
                isBuiltIn: transport == kAudioDeviceTransportTypeBuiltIn,
                isBluetooth: transport == kAudioDeviceTransportTypeBluetooth
                    || transport == kAudioDeviceTransportTypeBluetoothLE
            ))
        }
        return result.sorted { lhs, rhs in
            if lhs.isBuiltIn != rhs.isBuiltIn { return lhs.isBuiltIn }
            return lhs.name.localizedCaseInsensitiveCompare(rhs.name) == .orderedAscending
        }
    }

    static func defaultInputDeviceID() -> AudioDeviceID? {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultInputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var deviceID = AudioDeviceID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        guard AudioObjectGetPropertyData(
            AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &deviceID
        ) == noErr, deviceID != kAudioObjectUnknown else {
            return nil
        }
        return deviceID
    }

    static func resolve(preferredUID: String?) -> AudioInputDevice? {
        guard let preferredUID, !preferredUID.isEmpty else { return nil }
        return resolve(preferredUID: preferredUID, in: available())
    }

    static func resolve(preferredUID: String?, in devices: [AudioInputDevice]) -> AudioInputDevice? {
        guard let preferredUID, !preferredUID.isEmpty else { return nil }
        return devices.first { $0.uid == preferredUID }
    }

    static func isBluetoothDefault(in devices: [AudioInputDevice] = available()) -> Bool {
        guard let defaultID = defaultInputDeviceID() else { return false }
        return devices.first { $0.deviceID == defaultID }?.isBluetooth ?? false
    }

    /// Reads the live hardware input stream format directly from the AudioUnit because
    /// `AVAudioInputNode.outputFormat(forBus: 0)` can stay stale after switching devices.
    static func inputHardwareFormat(for inputNode: AVAudioInputNode) -> AVAudioFormat? {
        guard let audioUnit = inputNode.audioUnit else { return nil }
        var asbd = AudioStreamBasicDescription()
        var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
        let status = AudioUnitGetProperty(
            audioUnit,
            kAudioUnitProperty_StreamFormat,
            kAudioUnitScope_Input,
            1,
            &asbd,
            &size
        )
        guard status == noErr,
              asbd.mSampleRate > 0,
              asbd.mChannelsPerFrame > 0 else {
            return nil
        }
        return AVAudioFormat(streamDescription: &asbd)
    }

    @discardableResult
    static func apply(deviceID: AudioDeviceID, to inputNode: AVAudioInputNode) -> OSStatus {
        guard let audioUnit = inputNode.audioUnit else { return kAudioUnitErr_NoConnection }
        var id = deviceID
        return AudioUnitSetProperty(
            audioUnit,
            kAudioOutputUnitProperty_CurrentDevice,
            kAudioUnitScope_Global,
            0,
            &id,
            UInt32(MemoryLayout<AudioDeviceID>.size)
        )
    }

    private static func hasInputChannels(_ deviceID: AudioDeviceID) -> Bool {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyStreamConfiguration,
            mScope: kAudioDevicePropertyScopeInput,
            mElement: kAudioObjectPropertyElementMain
        )
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(deviceID, &address, 0, nil, &size) == noErr,
              size >= MemoryLayout<AudioBufferList>.size else {
            return false
        }
        let raw = UnsafeMutableRawPointer.allocate(
            byteCount: Int(size),
            alignment: MemoryLayout<AudioBufferList>.alignment
        )
        defer { raw.deallocate() }
        guard AudioObjectGetPropertyData(deviceID, &address, 0, nil, &size, raw) == noErr else {
            return false
        }
        let list = raw.assumingMemoryBound(to: AudioBufferList.self)
        let buffers = UnsafeMutableAudioBufferListPointer(list)
        return buffers.contains { $0.mNumberChannels > 0 }
    }

    private static func transportType(_ deviceID: AudioDeviceID) -> UInt32 {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyTransportType,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        let status = AudioObjectGetPropertyData(deviceID, &address, 0, nil, &size, &value)
        return status == noErr ? value : 0
    }

    private static func stringProperty(_ deviceID: AudioDeviceID, selector: AudioObjectPropertySelector) -> String? {
        var address = AudioObjectPropertyAddress(
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var unmanaged: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        let status = withUnsafeMutablePointer(to: &unmanaged) { ptr in
            AudioObjectGetPropertyData(deviceID, &address, 0, nil, &size, ptr)
        }
        guard status == noErr, let cf = unmanaged else { return nil }
        return cf.takeRetainedValue() as String
    }
}

/// Captures microphone audio into a bounded 120-second 16 kHz mono Float32 buffer and writes
/// a private 0600 temporary WAV file when stopped. RMS amplitude is emitted only while recording.
final class AudioRecorder: @unchecked Sendable {
    struct CaptureHealth: Sendable {
        let isRecording: Bool
        let isRestarting: Bool
        let hasReceivedBuffer: Bool
        let lastBufferTime: TimeInterval
    }

    private let maxDurationSeconds = 120.0
    private let targetSampleRate = 16_000.0
    private let maxConfigRestarts = 3
    private let configRestartDelaySeconds = 0.2
    private let configResetSeconds = 3.0
    private let lock = NSLock()
    private let lifecycleQueue = DispatchQueue(label: "dev.nullkind.hewn.audio.lifecycle")
    private var engine: AVAudioEngine?
    private var tapInstalled = false
    private var samples: [Float] = []
    private var recording = false
    private var isRestarting = false
    private var hasReceivedBuffer = false
    private var steadyAudioStart: TimeInterval?
    private var captureGeneration: UInt64 = 0
    private var configRestarts = 0
    private var lastLevelEmit: TimeInterval = 0
    private var currentLevel: Float = 0
    private var lastBufferUptime: TimeInterval = 0
    private var maxDurationNotified = false
    private var configObserver: NSObjectProtocol?
    private var activeHardwareFormat: AVAudioFormat?
    private var preferredDeviceUID: String?

    var onLevel: (@Sendable (Float) -> Void)?
    var onCaptureLost: (@Sendable () -> Void)?
    var onMaxDurationReached: (@Sendable () -> Void)?

    func setPreferredDeviceUID(_ uid: String?) {
        lock.lock()
        preferredDeviceUID = (uid?.isEmpty == true) ? nil : uid
        lock.unlock()
    }

    private let targetFormat: AVAudioFormat = AVAudioFormat(
        commonFormat: .pcmFormatFloat32,
        sampleRate: 16_000.0,
        channels: 1,
        interleaved: false
    )!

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

    /// Atomic snapshot of capture state for the stall watchdog.
    func captureHealth() -> CaptureHealth {
        lock.lock()
        defer { lock.unlock() }
        return CaptureHealth(
            isRecording: recording,
            isRestarting: isRestarting,
            hasReceivedBuffer: hasReceivedBuffer,
            lastBufferTime: lastBufferUptime
        )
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
        configRestarts = 0
        isRestarting = false
        hasReceivedBuffer = false
        steadyAudioStart = nil
        activeHardwareFormat = nil
        tapInstalled = false
        captureGeneration &+= 1
        let generation = captureGeneration
        let requestedUID = preferredDeviceUID
        lock.unlock()

        let engine = AVAudioEngine()
        // Register before applying a device or starting so self-triggered or fast
        // configuration-change notifications are never missed.
        let observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: engine,
            queue: nil
        ) { [weak self] _ in
            guard let self else { return }
            self.lifecycleQueue.async { [weak self] in
                self?.handleConfigurationChange(for: engine, generation: generation)
            }
        }

        lock.lock()
        if captureGeneration != generation {
            lock.unlock()
            NotificationCenter.default.removeObserver(observer)
            return
        }
        self.engine = engine
        self.configObserver = observer
        lock.unlock()

        if let device = AudioInputDevices.resolve(preferredUID: requestedUID),
           device.deviceID != AudioInputDevices.defaultInputDeviceID() {
            let status = AudioInputDevices.apply(deviceID: device.deviceID, to: engine.inputNode)
            if status != noErr {
                NSLog("Afterquill: failed to select microphone %@ (OSStatus %d); falling back to system default", device.name, status)
            }
        }

        do {
            try installTapAndStart(engine: engine, generation: generation)
            let started = ProcessInfo.processInfo.systemUptime
            var aborted = false
            lock.lock()
            if captureGeneration != generation || self.engine !== engine {
                aborted = true
            } else {
                self.lastBufferUptime = started
                self.recording = true
            }
            lock.unlock()
            if aborted {
                tearDown(engine: engine, observer: observer)
            } else {
                // Re-check once in case a Bluetooth config change fired while engine.start() was
                // blocking (before `recording` became true). No-op when the engine is healthy.
                lifecycleQueue.async { [weak self] in
                    self?.handleConfigurationChange(for: engine, generation: generation)
                }
            }
        } catch let error as NSError where error.domain == "HewnAudio" && error.code == 5 {
            // Device sample rate is mid-switch right after selecting a non-default microphone.
            // Keep the session active and let the lifecycle retry loop attach once formats align.
            let started = ProcessInfo.processInfo.systemUptime
            var aborted = false
            lock.lock()
            if captureGeneration != generation || self.engine !== engine {
                aborted = true
            } else {
                self.lastBufferUptime = started
                self.recording = true
                self.isRestarting = true
                self.configRestarts = 1
            }
            lock.unlock()
            if aborted {
                tearDown(engine: engine, observer: observer)
                return
            }
            lifecycleQueue.asyncAfter(deadline: .now() + configRestartDelaySeconds) { [weak self] in
                self?.attemptRestart(engine: engine, generation: generation, attempt: 1)
            }
        } catch {
            lock.lock()
            if captureGeneration == generation && self.engine === engine {
                recording = false
                isRestarting = false
                self.engine = nil
                self.configObserver = nil
                self.tapInstalled = false
                self.activeHardwareFormat = nil
            }
            lock.unlock()
            tearDown(engine: engine, observer: observer)
            throw error
        }
    }

    private func installTapAndStart(engine: AVAudioEngine, generation: UInt64) throws {
        lock.lock()
        let stillCurrent = captureGeneration == generation && self.engine === engine
        lock.unlock()
        guard stillCurrent else { return }

        let input = engine.inputNode
        let hwFormat = AudioInputDevices.inputHardwareFormat(for: input)
        let busFormat = input.outputFormat(forBus: 0)
        if let hwFormat,
           abs(hwFormat.sampleRate - busFormat.sampleRate) >= 1.0 || hwFormat.channelCount != busFormat.channelCount {
            NSLog(
                "Afterquill: input format hw=%.0fHz/%uch bus=%.0fHz/%uch",
                hwFormat.sampleRate,
                hwFormat.channelCount,
                busFormat.sampleRate,
                busFormat.channelCount
            )
        }
        // Build the tap from the live hardware format (not the potentially stale bus format)
        // because installing the tap is what updates AVAudioInputNode's bus format after a switch.
        let source = hwFormat ?? busFormat
        guard source.sampleRate > 0 && source.channelCount > 0 else {
            throw NSError(
                domain: "HewnAudio",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "No microphone input device is available."]
            )
        }

        // Cap at stereo so 3/4/8-channel interfaces produce a valid standard PCM format.
        guard let tapFormat = AVAudioFormat(
            standardFormatWithSampleRate: source.sampleRate,
            channels: min(source.channelCount, 2)
        ) else {
            throw NSError(
                domain: "HewnAudio",
                code: 5,
                userInfo: [NSLocalizedDescriptionKey: "Could not negotiate microphone format."]
            )
        }

        let targetFormat = self.targetFormat
        let maxSamples = Int(targetSampleRate * maxDurationSeconds)
        let tapConverter = TapConverter(targetFormat: targetFormat)

        input.removeTap(onBus: 0)
        var tapError: NSError?
        let installed = HewnInstallTapSafely(input, 0, 1024, tapFormat, { [weak self] buffer, _ in
            guard let self else { return }
            let monoSamples = tapConverter.convert(buffer)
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
            if self.recording && self.captureGeneration == generation {
                self.lastBufferUptime = now
                self.hasReceivedBuffer = true
                if let steadyStart = self.steadyAudioStart {
                    if self.configRestarts > 0 && now - steadyStart >= self.configResetSeconds {
                        self.configRestarts = 0
                    }
                } else {
                    self.steadyAudioStart = now
                }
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
        }, &tapError)
        guard installed else {
            throw tapError ?? NSError(
                domain: "HewnAudio",
                code: 5,
                userInfo: [NSLocalizedDescriptionKey: "Audio device format changed while starting capture."]
            )
        }

        lock.lock()
        if captureGeneration == generation && self.engine === engine {
            self.tapInstalled = true
            self.activeHardwareFormat = hwFormat ?? tapFormat
        }
        lock.unlock()

        engine.prepare()
        do {
            try engine.start()
        } catch {
            input.removeTap(onBus: 0)
            lock.lock()
            if captureGeneration == generation && self.engine === engine {
                self.tapInstalled = false
            }
            lock.unlock()
            throw error
        }
    }

    /// Bluetooth headphones routinely trigger a configuration change while switching from A2DP to
    /// HFP/SCO, and `AudioUnitSetProperty` itself posts one ~120 ms later. Ignore no-op
    /// notifications and otherwise reinstall the tap on the same engine without re-applying the
    /// device property.
    private func handleConfigurationChange(for changedEngine: AVAudioEngine, generation: UInt64) {
        lock.lock()
        guard recording, captureGeneration == generation, engine === changedEngine, !isRestarting else {
            lock.unlock()
            return
        }
        lock.unlock()

        // Read CoreAudio/engine state outside the lock so slow audio calls cannot block the tap
        // callback or main-thread status checks.
        let isRunning = changedEngine.isRunning
        let hwFormat = AudioInputDevices.inputHardwareFormat(for: changedEngine.inputNode)

        lock.lock()
        guard recording, captureGeneration == generation, engine === changedEngine, !isRestarting else {
            lock.unlock()
            return
        }
        if isRunning, Self.hardwareFormatsMatch(hwFormat, activeHardwareFormat) {
            lock.unlock()
            return
        }
        guard configRestarts < maxConfigRestarts else {
            recording = false
            isRestarting = false
            currentLevel = 0
            let oldObserver = configObserver
            let hadTap = tapInstalled
            configObserver = nil
            engine = nil
            tapInstalled = false
            activeHardwareFormat = nil
            lock.unlock()
            tearDown(engine: changedEngine, observer: oldObserver, removeTap: hadTap)
            onCaptureLost?()
            return
        }
        configRestarts += 1
        let attempt = configRestarts
        isRestarting = true
        hasReceivedBuffer = false
        steadyAudioStart = nil
        lastBufferUptime = ProcessInfo.processInfo.systemUptime
        lock.unlock()

        attemptRestart(engine: changedEngine, generation: generation, attempt: attempt)
    }

    private func attemptRestart(engine changedEngine: AVAudioEngine, generation: UInt64, attempt: Int) {
        lock.lock()
        guard recording, captureGeneration == generation, engine === changedEngine else {
            lock.unlock()
            return
        }
        let hadTap = tapInstalled
        tapInstalled = false
        lock.unlock()

        if hadTap {
            changedEngine.inputNode.removeTap(onBus: 0)
        }
        changedEngine.stop()

        do {
            try installTapAndStart(engine: changedEngine, generation: generation)
            let now = ProcessInfo.processInfo.systemUptime
            var shouldTearDown = false
            var orphanObserver: NSObjectProtocol?
            lock.lock()
            if captureGeneration == generation && engine === changedEngine && recording {
                isRestarting = false
                hasReceivedBuffer = false
                steadyAudioStart = nil
                lastBufferUptime = now
            } else {
                shouldTearDown = true
                orphanObserver = (engine === changedEngine) ? configObserver : nil
            }
            lock.unlock()
            if shouldTearDown {
                tearDown(engine: changedEngine, observer: orphanObserver)
            }
        } catch {
            lock.lock()
            guard recording, captureGeneration == generation, engine === changedEngine else {
                lock.unlock()
                return
            }
            if attempt < maxConfigRestarts {
                let nextAttempt = attempt + 1
                configRestarts = nextAttempt
                lock.unlock()
                lifecycleQueue.asyncAfter(deadline: .now() + configRestartDelaySeconds) { [weak self] in
                    self?.attemptRestart(engine: changedEngine, generation: generation, attempt: nextAttempt)
                }
                return
            }
            recording = false
            isRestarting = false
            currentLevel = 0
            let oldObserver = configObserver
            let removeTap = tapInstalled
            configObserver = nil
            engine = nil
            tapInstalled = false
            activeHardwareFormat = nil
            lock.unlock()
            tearDown(engine: changedEngine, observer: oldObserver, removeTap: removeTap)
            onCaptureLost?()
        }
    }

    private func tearDown(engine: AVAudioEngine, observer: NSObjectProtocol?, removeTap: Bool = true) {
        if let observer {
            NotificationCenter.default.removeObserver(observer)
        }
        if removeTap {
            engine.inputNode.removeTap(onBus: 0)
        }
        engine.stop()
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
        captureGeneration &+= 1
        let eng = engine
        let hadTap = tapInstalled
        engine = nil
        tapInstalled = false
        let obs = configObserver
        configObserver = nil
        activeHardwareFormat = nil
        recording = false
        isRestarting = false
        hasReceivedBuffer = false
        steadyAudioStart = nil
        currentLevel = 0
        let captured = samples
        samples.removeAll(keepingCapacity: false)
        lock.unlock()

        if let eng {
            tearDown(engine: eng, observer: obs, removeTap: hadTap)
        } else if let obs {
            NotificationCenter.default.removeObserver(obs)
        }
        return captured
    }

    /// Per-tap converter so a late callback from a removed tap can never share mutable state
    /// with a newly installed tap.
    private final class TapConverter: @unchecked Sendable {
        private let targetFormat: AVAudioFormat
        private var converter: AVAudioConverter?
        private var inputFormat: AVAudioFormat?

        init(targetFormat: AVAudioFormat) {
            self.targetFormat = targetFormat
        }

        func convert(_ buffer: AVAudioPCMBuffer) -> [Float] {
            let format = buffer.format
            guard buffer.frameLength > 0, format.sampleRate > 0, format.channelCount > 0 else {
                return []
            }
            if format.commonFormat == .pcmFormatFloat32,
               format.channelCount == 1,
               format.sampleRate == targetFormat.sampleRate,
               let ch = buffer.floatChannelData?[0] {
                return Array(UnsafeBufferPointer(start: ch, count: Int(buffer.frameLength)))
            }

            let activeConverter: AVAudioConverter?
            if let existing = converter,
               let cachedFormat = inputFormat,
               AudioRecorder.formatsMatch(cachedFormat, format) {
                activeConverter = existing
            } else {
                let created = AVAudioConverter(from: format, to: targetFormat)
                converter = created
                inputFormat = created == nil ? nil : format
                activeConverter = created
            }

            guard let activeConverter else { return [] }
            let ratio = targetFormat.sampleRate / format.sampleRate
            guard ratio.isFinite, ratio > 0 else { return [] }
            let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio + 32)
            guard capacity > 0,
                  let outBuffer = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: capacity) else {
                return []
            }
            var provided = false
            var error: NSError?
            activeConverter.convert(to: outBuffer, error: &error) { _, outStatus in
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
    }

    private static func hardwareFormatsMatch(_ a: AVAudioFormat?, _ b: AVAudioFormat?) -> Bool {
        guard let a, let b else { return false }
        return abs(a.sampleRate - b.sampleRate) < 1.0 && a.channelCount == b.channelCount
    }

    private static func formatsMatch(_ a: AVAudioFormat, _ b: AVAudioFormat) -> Bool {
        a.sampleRate == b.sampleRate &&
        a.channelCount == b.channelCount &&
        a.commonFormat == b.commonFormat &&
        a.isInterleaved == b.isInterleaved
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
