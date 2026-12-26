import Darwin
import Foundation

private let sampleRate = 16_000
@MainActor private enum Tally {
    static var passed = 0
    static var failed = 0

    static func expect(_ condition: @autoclosure () -> Bool, _ message: String, line: Int = #line) {
        if condition() {
            passed += 1
        } else {
            failed += 1
            print("FAIL [line \(line)]: \(message)")
        }
    }
}

@MainActor private func expect(_ condition: @autoclosure () -> Bool, _ message: String, line: Int = #line) {
    Tally.expect(condition(), message, line: line)
}

private func samples(seconds: Double) -> Int {
    Int((seconds * Double(sampleRate)).rounded())
}

private func appendTone(to buf: inout [Float], seconds: Double, amplitude: Float = 0.2, freq: Double = 220) {
    let count = samples(seconds: seconds)
    buf.reserveCapacity(buf.count + count)
    for i in 0..<count {
        let t = Double(i) / Double(sampleRate)
        buf.append(amplitude * Float(sin(2.0 * .pi * freq * t)))
    }
}

private func appendSilence(to buf: inout [Float], seconds: Double, noise: Float = 0.0) {
    let count = samples(seconds: seconds)
    buf.reserveCapacity(buf.count + count)
    if noise == 0 {
        buf.append(contentsOf: repeatElement(0, count: count))
        return
    }
    var seed: UInt32 = 0x1234_5678
    for _ in 0..<count {
        seed = seed &* 1_664_525 &+ 1_013_904_223
        let unit = Float(seed) / Float(UInt32.max) * 2.0 - 1.0
        buf.append(unit * noise)
    }
}

private func readLE16(_ data: Data, at offset: Int) -> UInt16 {
    UInt16(data[offset]) | (UInt16(data[offset + 1]) << 8)
}

private func readLE32(_ data: Data, at offset: Int) -> UInt32 {
    UInt32(data[offset])
        | (UInt32(data[offset + 1]) << 8)
        | (UInt32(data[offset + 2]) << 16)
        | (UInt32(data[offset + 3]) << 24)
}

// 1. Short audio returns nil.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 5.5)
    appendSilence(to: &buf, seconds: 0.8)
    expect(
        RecordingSegments.findStableSegmentEnd(in: buf) == nil,
        "Short capture (< 6.0s + 0.5s reserve) must return nil"
    )
}

// 2. Natural 300ms pause after >= 6s with >= 0.5s reserve emits cleanly inside the pause.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 6.5)
    appendSilence(to: &buf, seconds: 0.4)
    appendTone(to: &buf, seconds: 0.6)
    let end = RecordingSegments.findStableSegmentEnd(in: buf)
    expect(end != nil, "Should emit at 400ms pause past 6s")
    if let end {
        expect(end >= samples(seconds: 6.65), "Should keep >= 150ms silence at end of segment, got \(end)")
        expect(end <= samples(seconds: 6.75), "Should keep >= 150ms silence before resumed speech, got \(end)")
        expect(buf.count - end >= samples(seconds: 0.50), "Should reserve >= 0.5s tail")
    }
    let seg = RecordingSegments.nextStableSegment(in: buf, after: 0)
    expect(seg?.count == end, "nextStableSegment length must match findStableSegmentEnd")
}

// 3. Exact 300ms pause emits at midpoint once reserve is met.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 6.5)
    appendSilence(to: &buf, seconds: 0.30)
    appendTone(to: &buf, seconds: 0.50)
    let end = RecordingSegments.findStableSegmentEnd(in: buf)
    expect(end == samples(seconds: 6.65), "Exact 300ms pause should cut at 6.65s, got \(String(describing: end))")
}

// 4. Short breath pause (200ms < 300ms) must NOT trigger a cut.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 7.0)
    appendSilence(to: &buf, seconds: 0.20)
    appendTone(to: &buf, seconds: 2.0)
    expect(
        RecordingSegments.findStableSegmentEnd(in: buf) == nil,
        "200ms pause is shorter than 300ms minimum and must not cut"
    )
}

// 5. Continuous speech past 12s produces NO hard speech cut.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 15.0)
    expect(
        RecordingSegments.findStableSegmentEnd(in: buf) == nil,
        "Continuous speech without a 300ms pause must never hard-cut"
    )
}

// 6. Continuous speech past 12s cuts cleanly once a pause arrives.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 14.0)
    appendSilence(to: &buf, seconds: 0.50)
    appendTone(to: &buf, seconds: 0.50)
    let end = RecordingSegments.findStableSegmentEnd(in: buf)
    expect(end != nil, "Overdue continuous speech should emit once a pause arrives")
    if let end {
        expect(end >= samples(seconds: 14.15) && end <= samples(seconds: 14.35), "Overdue cut should fall inside pause")
    }
}

// 7. Multiple pauses inside 6-12s picks the latest valid pause in [6s, 12s].
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 7.0)
    appendSilence(to: &buf, seconds: 0.40) // 7.0-7.4
    appendTone(to: &buf, seconds: 2.6)     // 7.4-10.0
    appendSilence(to: &buf, seconds: 0.40) // 10.0-10.4
    appendTone(to: &buf, seconds: 2.6)     // 10.4-13.0
    appendSilence(to: &buf, seconds: 0.40) // 13.0-13.4
    appendTone(to: &buf, seconds: 0.6)     // 13.4-14.0
    let end = RecordingSegments.findStableSegmentEnd(in: buf)
    expect(end != nil, "Should select a pause in [6s, 12s]")
    if let end {
        expect(end >= samples(seconds: 10.15) && end <= samples(seconds: 10.25), "Should pick latest pause in [6s, 12s], got \(Double(end) / Double(sampleRate))s")
    }
}

// 8. Reserve and trailing-silence guard while still paused.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 6.5)
    appendSilence(to: &buf, seconds: 0.60) // total 7.1s -> maxCutEnd 6.6s < 6.65s
    expect(
        RecordingSegments.findStableSegmentEnd(in: buf) == nil,
        "Must wait until trailing silence and 0.5s reserve are both satisfied"
    )
    appendSilence(to: &buf, seconds: 0.10) // total 7.2s -> maxCutEnd 6.7s >= 6.65s
    let end = RecordingSegments.findStableSegmentEnd(in: buf)
    expect(end != nil, "Should emit once 0.15s trailing silence + 0.5s reserve exist")
    if let end {
        expect(end >= samples(seconds: 6.65) && end <= samples(seconds: 6.70), "Cut should stay in [6.65s, 6.70s]")
    }
}

// 9. Sequential polling consumes contiguous non-overlapping chunks.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 6.5)
    appendSilence(to: &buf, seconds: 0.5)  // pause 1: 6.5-7.0
    appendTone(to: &buf, seconds: 6.5)     // 7.0-13.5
    appendSilence(to: &buf, seconds: 0.5)  // pause 2: 13.5-14.0
    appendTone(to: &buf, seconds: 0.6)     // 14.0-14.6

    var offset = 0
    guard let seg1 = RecordingSegments.nextStableSegment(in: buf, after: offset) else {
        fatalError("Expected first segment")
    }
    expect(seg1 == Array(buf[0..<seg1.count]), "First segment must match prefix")
    offset += seg1.count

    guard let seg2 = RecordingSegments.nextStableSegment(in: buf, after: offset) else {
        fatalError("Expected second segment")
    }
    expect(seg2 == Array(buf[offset..<(offset + seg2.count)]), "Second segment must match slice after offset")
    offset += seg2.count

    expect(
        RecordingSegments.nextStableSegment(in: buf, after: offset) == nil,
        "Remaining short tail should return nil"
    )
    expect(buf.count - offset >= samples(seconds: 0.50), "Reserved tail remains >= 0.5s")
}

// 10. Pure silence and leading-silence-only do not emit.
do {
    var pureSilence: [Float] = []
    appendSilence(to: &pureSilence, seconds: 9.0)
    expect(RecordingSegments.findStableSegmentEnd(in: pureSilence) == nil, "Pure silence must return nil")

    var leadingSilence: [Float] = []
    appendSilence(to: &leadingSilence, seconds: 7.0)
    appendTone(to: &leadingSilence, seconds: 1.0)
    expect(
        RecordingSegments.findStableSegmentEnd(in: leadingSilence) == nil,
        "Must not emit a pure-silence leading segment when speech only began at 7s"
    )
}

// 11. Room-tone pause is detected; continuous quiet speech is not cut.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 6.5, amplitude: 0.18)
    appendSilence(to: &buf, seconds: 0.40, noise: 0.010)
    appendTone(to: &buf, seconds: 0.60, amplitude: 0.18)
    expect(
        RecordingSegments.findStableSegmentEnd(in: buf) != nil,
        "Quiet room-tone pause should be detected as silence"
    )

    var quietContinuous: [Float] = []
    // Amplitude 0.017 sine -> RMS ~ 0.012 (at silence threshold), no real speech above minSpeechRMS.
    appendTone(to: &quietContinuous, seconds: 9.0, amplitude: 0.017)
    expect(
        RecordingSegments.findStableSegmentEnd(in: quietContinuous) == nil,
        "Continuous low-level audio must not emit a cut"
    )
}

// 12. Silence spanning across minSegmentSeconds cuts cleanly inside [min, pauseEnd - leading].
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 5.8)
    appendSilence(to: &buf, seconds: 0.70) // 5.8-6.5
    appendTone(to: &buf, seconds: 0.60)    // 6.5-7.1
    let end = RecordingSegments.findStableSegmentEnd(in: buf)
    expect(end != nil, "Pause spanning across 6.0s should be usable")
    if let end {
        expect(end >= samples(seconds: 6.0) && end <= samples(seconds: 6.35), "Cut should stay within [6.0s, 6.35s]")
    }
}

// 13. Single-frame click in silence does not trigger speech emission.
do {
    var buf: [Float] = []
    appendSilence(to: &buf, seconds: 3.0)
    buf.append(contentsOf: repeatElement(Float(0.5), count: 160)) // 10ms click
    appendSilence(to: &buf, seconds: 6.0)
    expect(
        RecordingSegments.findStableSegmentEnd(in: buf) == nil,
        "A brief click during silence must not count as speech"
    )
}

// 14. Invalid offsets return nil.
do {
    var buf: [Float] = []
    appendTone(to: &buf, seconds: 6.5)
    appendSilence(to: &buf, seconds: 0.5)
    appendTone(to: &buf, seconds: 0.5)
    expect(RecordingSegments.findStableSegmentEnd(in: buf, after: -1) == nil, "Negative offset returns nil")
    expect(RecordingSegments.findStableSegmentEnd(in: buf, after: buf.count) == nil, "Offset == count returns nil")
    expect(RecordingSegments.findStableSegmentEnd(in: buf, after: buf.count + 100) == nil, "Offset > count returns nil")
}

// 15. AudioRecorder API & private temporary WAV writing (no microphone needed).
do {
    let recorder = AudioRecorder()
    expect(recorder.nextStableSegment(after: 0) == nil, "Idle recorder returns nil segment")

    let tmpDir = FileManager.default.temporaryDirectory
        .appendingPathComponent("afterquill-seg-tests-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: tmpDir) }

    let pcmSamples: [Float] = [0.0, 0.5, -0.5, 2.0, -2.0]
    let url = try recorder.writeSegment(pcmSamples, in: tmpDir)
    var st = stat()
    let statResult = url.path.withCString { stat($0, &st) }
    expect(statResult == 0, "Segment WAV file must exist on disk")
    expect((st.st_mode & 0o777) == 0o600, "Segment WAV must have 0600 permissions, got \(String(st.st_mode & 0o777, radix: 8))")

    let data = try Data(contentsOf: url)
    expect(data.count == 44 + pcmSamples.count * 2, "WAV size must be header + PCM16 bytes")
    expect(String(decoding: data[0..<4], as: UTF8.self) == "RIFF", "RIFF header present")
    expect(String(decoding: data[8..<12], as: UTF8.self) == "WAVE", "WAVE header present")
    expect(readLE16(data, at: 22) == 1, "Mono channel")
    expect(readLE32(data, at: 24) == 16_000, "16 kHz sample rate")
    expect(readLE16(data, at: 34) == 16, "16-bit PCM")
    expect(readLE32(data, at: 40) == UInt32(pcmSamples.count * 2), "Data chunk byte count")
    expect(Int16(bitPattern: readLE16(data, at: 44)) == 0, "Sample 0 == 0")
    expect(Int16(bitPattern: readLE16(data, at: 50)) == 32_767, "Positive clipping clamped to Int16.max")
    expect(Int16(bitPattern: readLE16(data, at: 52)) == -32_767, "Negative clipping clamped")

    var emptyThrew = false
    do {
        _ = try recorder.writeSegment([], in: tmpDir)
    } catch let error as NSError {
        emptyThrew = error.domain == "HewnAudio" && error.code == 2
    }
    expect(emptyThrew, "Empty writeSegment must throw HewnAudio code 2")

    var stopDefaultThrew = false
    do {
        _ = try recorder.writeRecording(recorder.stopCapture(), in: tmpDir)
    } catch let error as NSError {
        stopDefaultThrew = error.domain == "HewnAudio" && error.code == 2
    }
    expect(stopDefaultThrew, "writeRecording default droppingFirst=0 throws code 2 when idle")

    var stopDropThrew = false
    do {
        _ = try recorder.writeRecording(recorder.stopCapture(), in: tmpDir, droppingFirst: 1234)
    } catch let error as NSError {
        stopDropThrew = error.domain == "HewnAudio" && error.code == 2
    }
    expect(stopDropThrew, "writeRecording(in:droppingFirst:) throws code 2 when idle")
}

print("RecordingSegmentsTests: \(Tally.passed) passed, \(Tally.failed) failed")
if Tally.failed > 0 {
    exit(1)
}
