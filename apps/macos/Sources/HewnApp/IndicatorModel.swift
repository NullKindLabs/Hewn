import Foundation

struct IndicatorSample: Equatable, Sendable {
    var current: Double
    var delayed: Double

    static let silence = IndicatorSample(current: 0, delayed: 0)
    /// Static shape used when Reduce Motion is enabled (a=5, b=7 in the approved prototype).
    static let staticShape = IndicatorSample(
        current: 6.0 / 7.0,
        delayed: 2.0 / 3.0
    )
}

/// Fast-attack, slower-decay envelope over the existing normalized microphone RMS level.
struct VoiceLevelEnvelope: Equatable, Sendable {
    private(set) var value: Double = 0
    var attackSeconds: Double = 0.035
    var releaseSeconds: Double = 0.18

    mutating func ingest(_ rawSample: Double, deltaTime: Double) {
        let target = min(1.0, max(0.0, rawSample))
        let dt = max(0.0, deltaTime)
        if dt == 0 {
            value = target
            return
        }
        let tau = target > value ? attackSeconds : releaseSeconds
        let alpha = 1.0 - exp(-dt / max(0.001, tau))
        value += (target - value) * alpha
        value = min(1.0, max(0.0, value))
    }

    mutating func reset() {
        value = 0
    }
}

/// Bounded history of smoothed microphone levels with linear interpolation and a 75 ms delayed
/// shoulder sample. Pure value type for deterministic testing.
struct IndicatorSampler: Sendable {
    static let shoulderDelaySeconds: Double = 0.075
    static let historySeconds: Double = 0.75

    private(set) var envelope = VoiceLevelEnvelope()
    private var samples: [(time: Double, level: Double)] = []
    private var lastIngestTime: Double?

    mutating func reset() {
        envelope.reset()
        samples.removeAll(keepingCapacity: true)
        lastIngestTime = nil
    }

    /// Ingests one local RMS level (already normalized by AudioRecorder) and returns the
    /// smoothed envelope value. Times use a monotonic clock in seconds.
    @discardableResult
    mutating func ingest(level: Double, at time: Double) -> Double {
        let delta: Double
        if let last = lastIngestTime {
            delta = max(0, time - last)
        } else {
            delta = 0.05
        }
        envelope.ingest(level, deltaTime: delta)
        lastIngestTime = time
        if let last = samples.last, time <= last.time {
            // Replace an equal/out-of-order sample rather than corrupting interpolation.
            samples[samples.count - 1] = (time, envelope.value)
        } else {
            samples.append((time, envelope.value))
        }
        let cutoff = time - Self.historySeconds
        if samples.count > 2, samples.first!.time < cutoff {
            samples.removeAll { $0.time < cutoff }
        }
        return envelope.value
    }

    /// Draw one microphone buffer behind live time so animation frames can
    /// interpolate between samples instead of jumping on each audio callback.
    func animationSample(at time: Double) -> IndicatorSample {
        sample(at: time - 0.10)
    }

    func sample(at time: Double) -> IndicatorSample {
        guard !samples.isEmpty else { return .silence }
        return IndicatorSample(
            current: level(at: time),
            delayed: level(at: time - Self.shoulderDelaySeconds)
        )
    }

    private func level(at time: Double) -> Double {
        guard let first = samples.first, let last = samples.last else { return 0 }
        if time < first.time { return 0 }
        if time >= last.time { return last.level }
        var lower = first
        for sample in samples.dropFirst() {
            if sample.time >= time {
                let span = sample.time - lower.time
                guard span > 0 else { return sample.level }
                let t = (time - lower.time) / span
                return lower.level + (sample.level - lower.level) * t
            }
            lower = sample
        }
        return last.level
    }
}

enum ListeningMeter {
    // Recent RMS samples move right to left. Keep silence flat and let soft speech register.
    static func height(index: Int, level: Double) -> CGFloat {
        let energy = sqrt(min(1, max(0, level - 0.003) / 0.997))
        let contour = 0.52 + 0.48 * abs(sin(Double(index) * 1.24))
        return 2.6 + 22 * energy * contour
    }
}
