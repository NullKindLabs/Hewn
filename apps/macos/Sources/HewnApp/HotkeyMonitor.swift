import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

/// Global hold-Option (⌥) monitor using a listen-only CGEventTap.
/// - Hold either Option key alone to start dictation; release to transcribe and deliver.
/// - Pressing any other key while Option is held (e.g. ⌥C) cancels the pending dictation
///   so macOS shortcuts keep working untouched.
/// - Pressing Escape while recording or transcribing cancels the active session.
final class HotkeyMonitor: @unchecked Sendable {
    var onOptionDown: (@Sendable () -> Void)?
    var onOptionUp: (@Sendable () -> Void)?
    var onOptionComboCancel: (@Sendable () -> Void)?
    var onEscapeCancel: (@Sendable () -> Void)?
    var onOtherInput: (@Sendable () -> Void)?
    var onMonitorInterrupted: (@Sendable () -> Void)?
    var isSessionActive: (@Sendable () -> Bool)?

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var thread: Thread?
    private var runLoop: CFRunLoop?
    private let stateLock = NSLock()
    private var optionHeld = false
    private var optionCancelledByCombo = false
    private var isRunning = false

    func start() -> Bool {
        stateLock.lock()
        if isRunning {
            stateLock.unlock()
            return true
        }
        stateLock.unlock()

        guard CGPreflightListenEventAccess() else {
            return false
        }

        let mask: CGEventMask =
            (1 << CGEventType.flagsChanged.rawValue) |
            (1 << CGEventType.keyDown.rawValue) |
            (1 << CGEventType.leftMouseDown.rawValue) |
            (1 << CGEventType.rightMouseDown.rawValue) |
            (1 << CGEventType.otherMouseDown.rawValue) |
            (1 << CGEventType.tapDisabledByTimeout.rawValue) |
            (1 << CGEventType.tapDisabledByUserInput.rawValue)

        let refcon = Unmanaged.passUnretained(self).toOpaque()
        guard let tap = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .listenOnly,
            eventsOfInterest: mask,
            callback: { _, type, event, userInfo -> Unmanaged<CGEvent>? in
                guard let userInfo else { return Unmanaged.passUnretained(event) }
                let monitor = Unmanaged<HotkeyMonitor>.fromOpaque(userInfo).takeUnretainedValue()
                monitor.handle(type: type, event: event)
                return Unmanaged.passUnretained(event)
            },
            userInfo: refcon
        ) else {
            return false
        }

        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        stateLock.lock()
        eventTap = tap
        runLoopSource = source
        isRunning = true
        stateLock.unlock()

        let t = Thread { [weak self] in
            guard let self else { return }
            let rl = CFRunLoopGetCurrent()
            self.stateLock.lock()
            self.runLoop = rl
            let src = self.runLoopSource
            let activeTap = self.eventTap
            self.stateLock.unlock()
            if let src {
                CFRunLoopAddSource(rl, src, .commonModes)
            }
            if let activeTap {
                CGEvent.tapEnable(tap: activeTap, enable: true)
            }
            CFRunLoopRun()
        }
        t.name = "dev.nullkind.hewn.hotkey"
        t.qualityOfService = .userInteractive
        thread = t
        t.start()
        return true
    }

    func stop() {
        stateLock.lock()
        let tap = eventTap
        let src = runLoopSource
        let rl = runLoop
        eventTap = nil
        runLoopSource = nil
        runLoop = nil
        isRunning = false
        optionHeld = false
        optionCancelledByCombo = false
        stateLock.unlock()

        if let tap {
            CGEvent.tapEnable(tap: tap, enable: false)
        }
        if let rl, let src {
            CFRunLoopRemoveSource(rl, src, .commonModes)
            CFRunLoopStop(rl)
        }
        thread = nil
    }

    deinit {
        stop()
    }

    private func handle(type: CGEventType, event: CGEvent) {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            stateLock.lock()
            let tap = eventTap
            // Reset held state so a missed release cannot leave a stale latch armed.
            optionHeld = false
            optionCancelledByCombo = false
            stateLock.unlock()
            if let tap {
                CGEvent.tapEnable(tap: tap, enable: true)
            }
            onMonitorInterrupted?()
            return
        }

        if type == .leftMouseDown || type == .rightMouseDown || type == .otherMouseDown {
            onOtherInput?()
            return
        }

        let flags = event.flags
        let keyCode = event.getIntegerValueField(.keyboardEventKeycode)

        if type == .flagsChanged {
            let isOption = flags.contains(.maskAlternate)
            let hasOtherMods =
                flags.contains(.maskCommand) ||
                flags.contains(.maskControl) ||
                flags.contains(.maskShift)

            var action: (() -> Void)?
            stateLock.lock()
            if isOption && !hasOtherMods && !optionHeld {
                optionHeld = true
                optionCancelledByCombo = false
                let cb = onOptionDown
                action = { cb?() }
            } else if isOption && hasOtherMods && optionHeld && !optionCancelledByCombo {
                optionCancelledByCombo = true
                let cb = onOptionComboCancel
                action = { cb?() }
            } else if !isOption && optionHeld {
                let wasCancelled = optionCancelledByCombo
                optionHeld = false
                optionCancelledByCombo = false
                if !wasCancelled {
                    let cb = onOptionUp
                    action = { cb?() }
                }
            } else if !isOption && !optionHeld {
                // A non-Option modifier or FlagsChanged while no Option press is active is
                // "other input" for clearing a pending first tap; idle taps ignore it.
                let cb = onOtherInput
                action = { cb?() }
            }
            stateLock.unlock()
            action?()
            return
        }

        if type == .keyDown {
            // Escape always reaches AppState so it can cancel capture, stop hands-free, clear a
            // pending first tap and cancel active transcription without being swallowed.
            if keyCode == 53 {
                onEscapeCancel?()
                return
            }
            // Pure modifier keyDowns are represented by flagsChanged.
            let modifierOnly: Set<Int64> = [54, 55, 56, 57, 58, 59, 60, 61, 62, 63]
            if modifierOnly.contains(keyCode) {
                return
            }
            var action: (() -> Void)?
            stateLock.lock()
            if optionHeld {
                if !optionCancelledByCombo {
                    optionCancelledByCombo = true
                    let cb = onOptionComboCancel
                    action = { cb?() }
                }
            } else {
                let cb = onOtherInput
                action = { cb?() }
            }
            stateLock.unlock()
            action?()
        }
    }
}
