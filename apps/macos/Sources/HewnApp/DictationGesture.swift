import Foundation

/// Pure, deterministic gesture state machine for the single Option dictation shortcut.
///
/// Gestures:
/// - Hold Option longer than `tapMaxHoldMs`, then release: finish and transcribe once.
/// - Two clean taps (each <= `tapMaxHoldMs`, second press within `doubleTapGapMs` of the
///   first release): the second release latches hands-free capture without transcribing.
/// - First clean short tap: discard its captured audio and do not transcribe; no audio is
///   captured during the gap before the second tap.
/// - While hands-free, one more clean Option tap/release finishes and transcribes once.
///   Escape cancels; Option chords pass through without latching or stopping.
/// - Any other input, chord, Escape, interruption or reset prevents accidental latching.
struct DictationGestureConfig: Equatable, Sendable {
    /// Maximum press duration that counts as a quick tap (inclusive).
    let tapMaxHoldMs: Int
    /// Maximum delay from the first release to the second press (inclusive).
    let doubleTapGapMs: Int

    static let `default` = DictationGestureConfig(tapMaxHoldMs: 250, doubleTapGapMs: 320)

    init(tapMaxHoldMs: Int = 250, doubleTapGapMs: Int = 320) {
        self.tapMaxHoldMs = tapMaxHoldMs
        self.doubleTapGapMs = doubleTapGapMs
    }
}

enum DictationGestureEffect: Equatable, Sendable {
    case none
    case startShortcutCapture
    case discardFirstTap
    case finishCapture
    case latchHandsFree
    case cancelCapture
    case clearPending
}

enum DictationGestureEvent: Equatable, Sendable {
    case optionDown(atMs: Int)
    case optionUp(atMs: Int)
    case optionCombination(atMs: Int)
    case otherInput(atMs: Int)
    case escape(atMs: Int)
    case tick(atMs: Int)
    case interrupt(atMs: Int)
    case forceFinish(atMs: Int)
    case reset
}

struct DictationGesture: Equatable, Sendable {
    enum PressIndex: Equatable, Sendable {
        case first
        case second
    }

    enum Phase: Equatable, Sendable {
        case idle
        case pendingDoubleTap(deadlineMs: Int)
        case pressing(startedAtMs: Int, pressIndex: PressIndex)
        case handsFree
        case handsFreePressing(startedAtMs: Int)
    }

    let config: DictationGestureConfig
    private(set) var phase: Phase = .idle

    init(config: DictationGestureConfig = .default) {
        self.config = config
    }

    var isCapturingShortcut: Bool {
        if case .pressing = phase { return true }
        return false
    }

    var isHandsFree: Bool {
        switch phase {
        case .handsFree, .handsFreePressing: return true
        default: return false
        }
    }

    var isHandsFreePressing: Bool {
        if case .handsFreePressing = phase { return true }
        return false
    }

    var isPendingDoubleTap: Bool {
        if case .pendingDoubleTap = phase { return true }
        return false
    }

    var isCapturing: Bool {
        isCapturingShortcut || isHandsFree
    }

    /// First tap candidate presses count as a held shortcut while down; hands-free keeps the
    /// indicator visible for the whole locked capture, including while stopping.
    var indicatorAllowed: Bool {
        isCapturingShortcut || isHandsFree
    }

    mutating func handle(_ event: DictationGestureEvent) -> DictationGestureEffect {
        switch event {
        case .optionDown(let at):
            return handleOptionDown(atMs: at)
        case .optionUp(let at):
            return handleOptionUp(atMs: at)
        case .optionCombination(let at):
            return handleOptionCombination(atMs: at)
        case .otherInput(let at):
            return handleOtherInput(atMs: at)
        case .escape(let at):
            return handleEscape(atMs: at)
        case .tick(let at):
            return handleTick(atMs: at)
        case .interrupt(let at):
            return handleInterrupt(atMs: at)
        case .forceFinish(let at):
            return handleForceFinish(atMs: at)
        case .reset:
            return handleReset()
        }
    }

    private mutating func handleOptionDown(atMs at: Int) -> DictationGestureEffect {
        switch phase {
        case .idle:
            phase = .pressing(startedAtMs: at, pressIndex: .first)
            return .startShortcutCapture
        case .pendingDoubleTap(let deadline):
            if at <= deadline {
                phase = .pressing(startedAtMs: at, pressIndex: .second)
            } else {
                phase = .pressing(startedAtMs: at, pressIndex: .first)
            }
            return .startShortcutCapture
        case .pressing, .handsFreePressing:
            return .none
        case .handsFree:
            phase = .handsFreePressing(startedAtMs: at)
            return .none
        }
    }

    private mutating func handleOptionUp(atMs at: Int) -> DictationGestureEffect {
        switch phase {
        case .pressing(let start, let pressIndex):
            let duration = max(0, at - start)
            switch pressIndex {
            case .first:
                if duration <= config.tapMaxHoldMs {
                    phase = .pendingDoubleTap(deadlineMs: at + config.doubleTapGapMs)
                    return .discardFirstTap
                }
                phase = .idle
                return .finishCapture
            case .second:
                if duration <= config.tapMaxHoldMs {
                    phase = .handsFree
                    return .latchHandsFree
                }
                phase = .idle
                return .finishCapture
            }
        case .handsFreePressing:
            phase = .idle
            return .finishCapture
        case .idle, .pendingDoubleTap, .handsFree:
            return .none
        }
    }

    private mutating func handleOptionCombination(atMs _: Int) -> DictationGestureEffect {
        switch phase {
        case .pressing:
            phase = .idle
            return .cancelCapture
        case .pendingDoubleTap:
            phase = .idle
            return .clearPending
        case .handsFreePressing:
            // Preserve the Option chord and keep hands-free recording alive. The chord press is
            // dirty, so its release will not stop capture.
            phase = .handsFree
            return .none
        case .handsFree, .idle:
            return .none
        }
    }

    private mutating func handleOtherInput(atMs _: Int) -> DictationGestureEffect {
        switch phase {
        case .pendingDoubleTap:
            phase = .idle
            return .clearPending
        case .pressing:
            phase = .idle
            return .cancelCapture
        case .handsFreePressing:
            // Dirty stop-tap press: keep hands-free recording going.
            phase = .handsFree
            return .none
        case .handsFree, .idle:
            // Normal typing/shortcuts while locked hands-free do not stop the recording.
            return .none
        }
    }

    private mutating func handleEscape(atMs _: Int) -> DictationGestureEffect {
        switch phase {
        case .idle:
            return .none
        case .pendingDoubleTap:
            phase = .idle
            return .clearPending
        case .pressing, .handsFree, .handsFreePressing:
            phase = .idle
            return .cancelCapture
        }
    }

    private mutating func handleTick(atMs at: Int) -> DictationGestureEffect {
        if case .pendingDoubleTap(let deadline) = phase, at > deadline {
            phase = .idle
            return .clearPending
        }
        return .none
    }

    private mutating func handleInterrupt(atMs _: Int) -> DictationGestureEffect {
        switch phase {
        case .idle:
            return .none
        case .pendingDoubleTap:
            phase = .idle
            return .clearPending
        case .pressing, .handsFree, .handsFreePressing:
            phase = .idle
            return .cancelCapture
        }
    }

    private mutating func handleForceFinish(atMs _: Int) -> DictationGestureEffect {
        switch phase {
        case .pressing, .handsFree, .handsFreePressing:
            phase = .idle
            return .finishCapture
        case .pendingDoubleTap:
            phase = .idle
            return .clearPending
        case .idle:
            return .none
        }
    }

    private mutating func handleReset() -> DictationGestureEffect {
        let previous = phase
        phase = .idle
        switch previous {
        case .pressing, .handsFree, .handsFreePressing:
            return .cancelCapture
        case .pendingDoubleTap:
            return .clearPending
        case .idle:
            return .none
        }
    }
}

/// Monotonic millisecond clock for gesture timing. Tests inject deterministic timestamps.
enum DictationClock {
    static func nowMs() -> Int {
        Int((ProcessInfo.processInfo.systemUptime * 1000.0).rounded(.down))
    }
}

/// Shortcut release hides the panel before the recorder finishes closing.
func dictationIndicatorVisible(activeCapture: Bool, gesture: DictationGesture, clickStarted: Bool = false) -> Bool {
    activeCapture && (clickStarted || gesture.indicatorAllowed)
}

/// Consume the cue once, on a real audio buffer. A tentative Option press
/// may still be a discarded tap or the start of a keyboard shortcut.
struct RecordingCueGate {
    private var armedAt: TimeInterval?

    mutating func arm(at time: TimeInterval) { armedAt = time }
    mutating func cancel() { armedAt = nil }

    mutating func consume(sampleTime: TimeInterval, gesture: DictationGesture, clickStarted: Bool) -> Bool {
        guard let armedAt, sampleTime >= armedAt else { return false }
        if !clickStarted && !gesture.isHandsFree {
            guard case .pressing(let start, _) = gesture.phase,
                  Int(sampleTime * 1000) - start > gesture.config.tapMaxHoldMs else { return false }
        }
        cancel()
        return true
    }
}

/// Shortcut events may advance the gesture only when no unrelated click/toggle recording owns
/// the microphone and no transcription/render/delivery pipeline (or its worker unwind) is active.
/// A shortcut gesture already in progress (pressed or locked hands-free) always receives its own
/// events so release/Escape/chords can finish or cancel it.
func shortcutGestureEventsAllowed(
    gesture: DictationGesture,
    recorderRecording: Bool,
    pipelineBusy: Bool
) -> Bool {
    if gesture.isCapturing { return true }
    if pipelineBusy || recorderRecording { return false }
    return true
}

/// Starting a capture requires the microphone to be free and no in-flight pipeline or worker
/// unwind to protect. This prevents Option chords or click actions from replacing the session
/// that owns an in-flight transcript.
func canBeginCapture(recorderRecording: Bool, pipelineBusy: Bool) -> Bool {
    !recorderRecording && !pipelineBusy
}

/// Escape must cancel click-started recordings and busy processing/delivery pipelines too, not
/// just shortcut-held captures.
func escapeShouldCancelCapture(recorderRecording: Bool, pipelineBusy: Bool) -> Bool {
    recorderRecording || pipelineBusy
}
