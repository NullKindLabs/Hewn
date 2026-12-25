import Foundation

enum RecordingCueWave {
    private static let sampleRate: Double = 48_000
    private static let durationSeconds = 0.18

    /// A cassette key going down, a heavier latch, then the transport settling.
    /// Seeded noise keeps the mechanical texture identical on every press.
    private static func cassetteKey(frameCount: Int) -> [Double] {
        var samples = [Double](repeating: 0, count: frameCount)
        var seed: UInt32 = 0xCA55_E77E
        func noise() -> Double {
            seed = seed &* 1664525 &+ 1013904223
            return Double(seed) / Double(UInt32.max) * 2 - 1
        }
        func impact(at start: Double, strength: Double, resonance: Double, decay: Double) {
            let offset = Int(start * sampleRate)
            var filtered = 0.0
            for i in offset..<frameCount {
                let t = Double(i - offset) / sampleRate
                let phase = 2 * Double.pi * resonance * t
                filtered += 0.46 * (noise() - filtered)
                let attack = min(1, t / 0.00065)
                let shell = sin(phase) + 0.48 * sin(phase * 2.38) + 0.23 * sin(phase * 5.17)
                let snap = 2.5 * filtered * exp(-t / 0.004)
                samples[i] += strength * attack * (snap + shell * exp(-t / decay))
            }
        }
        impact(at: 0, strength: 0.62, resonance: 590, decay: 0.007)
        impact(at: 0.012, strength: 0.23, resonance: 935, decay: 0.004)
        impact(at: 0.047, strength: 1, resonance: 258, decay: 0.015)
        impact(at: 0.056, strength: 0.46, resonance: 480, decay: 0.009)
        impact(at: 0.079, strength: 0.18, resonance: 360, decay: 0.008)

        // Brief low motor whirr beneath the latch, faded out before speech.
        var motor = 0.0
        for i in samples.indices {
            let t = Double(i) / sampleRate
            motor += 0.065 * (noise() - motor)
            let u = max(0, (t - 0.045) / (durationSeconds - 0.045))
            samples[i] += sin(.pi * u) * (0.46 * motor + 0.09 * sin(2 * .pi * (16 * u + 4 * u * u)))
            samples[i] *= min(1, Double(frameCount - 1 - i) / 480)
        }
        return samples
    }

    static func makeData() -> Data {
        let frameCount = Int((sampleRate * durationSeconds).rounded())
        let dataByteCount = frameCount * MemoryLayout<Int16>.size

        var data = Data(capacity: 44 + dataByteCount)
        // RIFF header
        data.append(contentsOf: [0x52, 0x49, 0x46, 0x46]) // "RIFF"
        appendLE(UInt32(36 + dataByteCount), to: &data)
        data.append(contentsOf: [0x57, 0x41, 0x56, 0x45]) // "WAVE"
        // fmt chunk
        data.append(contentsOf: [0x66, 0x6D, 0x74, 0x20]) // "fmt "
        appendLE(UInt32(16), to: &data)                   // PCM chunk size
        appendLE(UInt16(1), to: &data)                    // PCM format
        appendLE(UInt16(1), to: &data)                    // Mono
        appendLE(UInt32(sampleRate), to: &data)           // Sample rate
        appendLE(UInt32(Int(sampleRate) * 2), to: &data)  // Byte rate
        appendLE(UInt16(2), to: &data)                    // Block align
        appendLE(UInt16(16), to: &data)                   // Bits per sample
        // data chunk
        data.append(contentsOf: [0x64, 0x61, 0x74, 0x61]) // "data"
        appendLE(UInt32(dataByteCount), to: &data)

        let samples = cassetteKey(frameCount: frameCount)
        let gain = 0.23 / max(0.001, samples.map { abs($0) }.max() ?? 0)
        for sample in samples {
            appendLE(Int16((sample * gain * Double(Int16.max)).rounded()), to: &data)
        }

        return data
    }

    private static func appendLE<T: FixedWidthInteger>(_ value: T, to data: inout Data) {
        var littleEndian = value.littleEndian
        withUnsafeBytes(of: &littleEndian) { data.append(contentsOf: $0) }
    }
}
