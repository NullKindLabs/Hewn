import Foundation

/// Pure speech-pause segmentation for live 16 kHz mono Float32 dictation capture.
///
/// Finds stable split points ending inside natural pauses so the consumer can transcribe
/// earlier chunks while recording continues, without cutting mid-speech or modifying the
/// underlying sample buffer.
enum RecordingSegments {
    struct Config: Equatable, Sendable {
        var sampleRate: Int
        var frameDurationMs: Int
        var minSegmentSeconds: Double
        var maxSegmentSeconds: Double
        var minSilenceSeconds: Double
        var reserveSeconds: Double
        var trailingSilenceSeconds: Double
        var leadingSilenceSeconds: Double
        var silenceRMS: Float
        var minSpeechRMS: Float
        var minSpeechDurationSeconds: Double

        static let `default` = Config(
            sampleRate: 16_000,
            frameDurationMs: 20,
            minSegmentSeconds: 6.0,
            maxSegmentSeconds: 12.0,
            minSilenceSeconds: 0.30,
            reserveSeconds: 0.50,
            trailingSilenceSeconds: 0.15,
            leadingSilenceSeconds: 0.15,
            silenceRMS: 0.012,
            minSpeechRMS: 0.020,
            minSpeechDurationSeconds: 0.10
        )

        var frameSamples: Int {
            max(1, sampleRate * frameDurationMs / 1_000)
        }

        var minSegmentSamples: Int {
            Int((Double(sampleRate) * minSegmentSeconds).rounded())
        }

        var maxSegmentSamples: Int {
            Int((Double(sampleRate) * maxSegmentSeconds).rounded())
        }

        var minSilenceFrames: Int {
            max(1, Int((minSilenceSeconds * 1_000.0 / Double(frameDurationMs)).rounded(.up)))
        }

        var reserveSamples: Int {
            max(0, Int((Double(sampleRate) * reserveSeconds).rounded()))
        }

        var trailingSilenceSamples: Int {
            max(0, Int((Double(sampleRate) * trailingSilenceSeconds).rounded()))
        }

        var leadingSilenceSamples: Int {
            max(0, Int((Double(sampleRate) * leadingSilenceSeconds).rounded()))
        }

        var minSpeechFrames: Int {
            max(1, Int((minSpeechDurationSeconds * 1_000.0 / Double(frameDurationMs)).rounded(.up)))
        }
    }

    /// Returns the absolute sample end index of the next stable segment starting at `offset`,
    /// or `nil` when not enough audio or no natural pause is available yet.
    ///
    /// Guarantees:
    /// - Never returns a hard cut inside speech.
    /// - Returned `end` satisfies `offset + minSegmentSamples <= end <= samples.count - reserveSamples`.
    /// - Leaves at least `trailingSilenceSeconds` of silence at the end of the segment and
    ///   `leadingSilenceSeconds` of silence at the start of the reserved tail.
    /// - Prefers the latest qualifying pause within `[minSegmentSeconds, maxSegmentSeconds]`.
    ///   If continuous speech exceeds `maxSegmentSeconds`, returns the first qualifying pause
    ///   once it arrives.
    static func findStableSegmentEnd(
        in samples: [Float],
        after offset: Int = 0,
        config: Config = .default
    ) -> Int? {
        samples.withUnsafeBufferPointer { buffer in
            findStableSegmentEnd(in: buffer, after: offset, config: config)
        }
    }

    /// Zero-allocation overload operating directly on an `UnsafeBufferPointer<Float>`.
    static func findStableSegmentEnd(
        in samples: UnsafeBufferPointer<Float>,
        after offset: Int = 0,
        config: Config = .default
    ) -> Int? {
        guard offset >= 0, offset < samples.count else { return nil }

        let available = samples.count - offset
        let minCutOffset = config.minSegmentSamples
        let maxCutOffset = available - config.reserveSamples
        guard minCutOffset > 0, maxCutOffset >= minCutOffset else { return nil }

        let frameSamples = config.frameSamples
        let frameCount = available / frameSamples
        guard frameCount > 0 else { return nil }

        let minSilenceFrames = config.minSilenceFrames
        let preferredMaxCutOffset = max(minCutOffset, config.maxSegmentSamples)
        let trailingSilence = config.trailingSilenceSamples
        let leadingSilence = config.leadingSilenceSamples
        let silenceRMS = config.silenceRMS
        let minSpeechRMS = config.minSpeechRMS
        let minSpeechFrames = config.minSpeechFrames

        var speechFrames = 0
        var silenceRunStart: Int?
        var bestPreferredCut: Int?
        var earliestOverdueCut: Int?

        func considerPause(runStart: Int, runEnd: Int) {
            guard runEnd - runStart >= minSilenceFrames else { return }
            guard speechFrames >= minSpeechFrames else { return }

            let pauseStart = runStart * frameSamples
            let pauseEnd = runEnd * frameSamples
            let pauseEarliest = pauseStart + trailingSilence
            let pauseLatest = pauseEnd - leadingSilence
            guard pauseEarliest <= pauseLatest else { return }

            let earliest = max(minCutOffset, pauseEarliest)
            let latest = min(maxCutOffset, pauseLatest)
            guard earliest <= latest else { return }

            let pauseMid = pauseStart + (pauseEnd - pauseStart) / 2

            if earliest <= preferredMaxCutOffset {
                let latestPreferred = min(latest, preferredMaxCutOffset)
                let cut = min(max(pauseMid, earliest), latestPreferred)
                bestPreferredCut = cut
            } else if earliestOverdueCut == nil {
                let cut = min(max(pauseMid, earliest), latest)
                earliestOverdueCut = cut
            }
        }

        for frame in 0..<frameCount {
            let start = offset + frame * frameSamples
            let end = start + frameSamples
            var sumSq: Float = 0
            for i in start..<end {
                let s = samples[i]
                sumSq += s * s
            }
            let rms = (sumSq / Float(frameSamples)).squareRoot()
            let isSilent = rms.isFinite && rms <= silenceRMS

            if isSilent {
                if silenceRunStart == nil {
                    silenceRunStart = frame
                }
            } else {
                if let runStart = silenceRunStart {
                    considerPause(runStart: runStart, runEnd: frame)
                    silenceRunStart = nil
                }
                if rms.isFinite && rms >= minSpeechRMS {
                    speechFrames += 1
                }
            }

            // Once we already have a preferred pause in [min, max] and we've moved past the
            // preferred window, no later pause can replace it.
            if bestPreferredCut != nil && frame * frameSamples > preferredMaxCutOffset {
                break
            }
            // If speech ran past maxSegmentSeconds and we found the first valid pause after it,
            // stop scanning immediately.
            if earliestOverdueCut != nil {
                break
            }
        }

        if let runStart = silenceRunStart {
            considerPause(runStart: runStart, runEnd: frameCount)
        }

        if let cut = bestPreferredCut {
            return offset + cut
        }
        if let cut = earliestOverdueCut {
            return offset + cut
        }
        return nil
    }

    /// Returns a copy of the next stable segment starting at `offset`, or `nil` if none is ready.
    static func nextStableSegment(
        in samples: [Float],
        after offset: Int = 0,
        config: Config = .default
    ) -> [Float]? {
        guard let end = findStableSegmentEnd(in: samples, after: offset, config: config) else {
            return nil
        }
        return Array(samples[offset..<end])
    }
}
