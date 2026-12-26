import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

struct CapturedTarget: @unchecked Sendable {
    let bundleId: String?
    let appName: String?
    let pid: pid_t
    let element: AXUIElement?
    let selectedRange: CFRange?
    let isSecure: Bool
    let isSelfApp: Bool
}

enum TextInserter {
    static func captureCurrentTarget() -> CapturedTarget? {
        guard let app = NSWorkspace.shared.frontmostApplication else { return nil }
        let bundleId = app.bundleIdentifier
        let appName = app.localizedName
        let pid = app.processIdentifier
        let isSelf = pid == ProcessInfo.processInfo.processIdentifier

        guard AXIsProcessTrusted() else {
            return CapturedTarget(
                bundleId: bundleId,
                appName: appName,
                pid: pid,
                element: nil,
                selectedRange: nil,
                isSecure: false,
                isSelfApp: isSelf
            )
        }

        let appEl = AXUIElementCreateApplication(pid)
        var focusedRef: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(appEl, kAXFocusedUIElementAttribute as CFString, &focusedRef)
        guard status == .success, let focusedRef else {
            return CapturedTarget(
                bundleId: bundleId,
                appName: appName,
                pid: pid,
                element: nil,
                selectedRange: nil,
                isSecure: false,
                isSelfApp: isSelf
            )
        }
        let element = unsafeDowncast(focusedRef, to: AXUIElement.self)
        let isSecure = isSecureElement(element)
        let range = readSelectedRange(element)
        return CapturedTarget(
            bundleId: bundleId,
            appName: appName,
            pid: pid,
            element: element,
            selectedRange: range,
            isSecure: isSecure,
            isSelfApp: isSelf
        )
    }

    /// Brings the dictation target back to the front and waits briefly for macOS to do it. Skipped
    /// when a paste could not follow anyway, so the user is not pulled out of Review for a copy.
    @MainActor
    static func reactivate(_ target: CapturedTarget?) async {
        guard let target, !target.isSelfApp, !target.isSecure, AXIsProcessTrusted(),
              let app = NSRunningApplication(processIdentifier: target.pid), !app.isTerminated else { return }
        if #available(macOS 14, *) {
            NSApp.yieldActivation(to: app)
            app.activate()
        } else {
            app.activate(options: [.activateIgnoringOtherApps])
        }
        for _ in 0..<20 {
            if NSWorkspace.shared.frontmostApplication?.processIdentifier == target.pid {
                // Let the app restore its focused field before the caret check reads it.
                try? await Task.sleep(nanoseconds: 120_000_000)
                return
            }
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
    }

    static func copyTextOnce(_ text: String) -> (success: Bool, changeCount: Int) {
        let pb = NSPasteboard.general
        pb.clearContents()
        let ok = pb.setString(text, forType: .string)
        return (ok, pb.changeCount)
    }

    static func clipboardHasText(_ changeCount: Int) -> Bool {
        let pb = NSPasteboard.general
        return pb.changeCount == changeCount && pb.string(forType: .string) != nil
    }

    /// Detects secure text fields whether the app exposes the secure marker as a subrole or a role.
    static func isSecureElement(_ element: AXUIElement) -> Bool {
        var subroleRef: CFTypeRef?
        if AXUIElementCopyAttributeValue(element, kAXSubroleAttribute as CFString, &subroleRef) == .success,
           let subrole = subroleRef as? String,
           subrole == "AXSecureTextField" {
            return true
        }
        var roleRef: CFTypeRef?
        if AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &roleRef) == .success,
           let role = roleRef as? String,
           role == "AXSecureTextField" {
            return true
        }
        return false
    }

    /// Safely delivers text once:
    /// - Direct paste runs only when `decidePaste` allows it (same app PID, AX trusted, non-secure,
    ///   cursor not moved to a different field, etc.).
    /// - For browser/Electron/web fields where AX baseline/range readback is unavailable but the
    ///   app and focus are unchanged, posts ⌘V once as a best-effort paste and reports an honest
    ///   `unconfirmed` receipt (never a fake verified checkmark).
    /// - Clipboard is written ONCE (never retried on failure, never automatically restored so newer
    ///   user clipboard items are never clobbered).
    /// - After posting ⌘V, reads back the field when possible and compares against `expected`.
    /// - Returns an honest `pasted`, `unconfirmed` (still on clipboard — check before pasting!),
    ///   `copied` (`⌘V`), or `manualOnly` receipt.
    static func deliver(
        text: String,
        target: CapturedTarget?,
        bridge: HewnBridge,
        allowAutoPaste: Bool,
        timing: (@Sendable (DeliveryTimingMark) -> Void)? = nil
    ) -> DeliveryReceipt {
        let appName = target?.appName

        func fallbackCopy(_ detail: String) -> DeliveryReceipt {
            let (ok, _) = copyTextOnce(text)
            if ok {
                timing?(.clipboardWrite)
                return DeliveryReceipt(
                    outcome: .copied,
                    pasted: false,
                    copiedToClipboard: true,
                    manualPasteRequired: true,
                    targetAppName: appName,
                    headline: "Copied — press ⌘V to paste",
                    detail: detail
                )
            }
            return DeliveryReceipt(
                outcome: .manualOnly,
                pasted: false,
                copiedToClipboard: false,
                manualPasteRequired: true,
                targetAppName: appName,
                headline: "Could not copy transcript",
                detail: "Clipboard write failed. Afterquill did not retry automatically; copy manually from Dictation or Review."
            )
        }

        let accessibilityTrusted = AXIsProcessTrusted()
        let frontmostApp = NSWorkspace.shared.frontmostApplication
        let samePid = target.map { frontmostApp?.processIdentifier == $0.pid } ?? false
        let targetIsSecure = target?.isSecure ?? false

        var currentIsSecure = false
        var elementMatch: ElementMatch = .unreadable
        var rangeMatch: RangeMatch = .unreadable
        var hasReadableBaselineAndExpectedChange = false
        var liveElement: AXUIElement?
        var expectedAfterPaste: String?

        let canInspectLiveField = allowAutoPaste
            && target != nil
            && !(target?.isSelfApp ?? false)
            && !targetIsSecure
            && accessibilityTrusted
            && samePid

        if canInspectLiveField, let target {
            let appEl = AXUIElementCreateApplication(target.pid)
            var focusedRef: CFTypeRef?
            if AXUIElementCopyAttributeValue(appEl, kAXFocusedUIElementAttribute as CFString, &focusedRef) == .success,
               let focusedRef {
                let nowElement = unsafeDowncast(focusedRef, to: AXUIElement.self)
                liveElement = nowElement
                currentIsSecure = isSecureElement(nowElement)

                if let originalElement = target.element {
                    elementMatch = CFEqual(nowElement, originalElement) ? .same : .different
                } else {
                    elementMatch = .unreadable
                }

                if let originalRange = target.selectedRange,
                   let nowRange = readSelectedRange(nowElement) {
                    rangeMatch = (nowRange.location == originalRange.location &&
                                  nowRange.length == originalRange.length) ? .same : .different
                } else {
                    rangeMatch = .unreadable
                }

                // Read baseline immediately before posting ⌘V when the field is AX-readable.
                if elementMatch == .same,
                   rangeMatch == .same,
                   let originalRange = target.selectedRange,
                   let baseline = readValue(nowElement),
                   let expected = try? bridge.insertionExpectedText(
                       baseline: baseline,
                       selectionStart: originalRange.location,
                       selectionLength: originalRange.length,
                       inserted: text
                   ),
                   expected != baseline {
                    expectedAfterPaste = expected
                    hasReadableBaselineAndExpectedChange = true
                }
            }
        }

        let decision = decidePaste(
            allowAutoPaste: allowAutoPaste,
            hasTarget: target != nil,
            isSelfApp: target?.isSelfApp ?? false,
            targetIsSecure: targetIsSecure,
            currentIsSecure: currentIsSecure,
            accessibilityTrusted: accessibilityTrusted,
            samePid: samePid,
            elementMatch: elementMatch,
            rangeMatch: rangeMatch,
            hasReadableBaselineAndExpectedChange: hasReadableBaselineAndExpectedChange
        )

        let pasteDecision: PasteDecision
        switch decision {
        case .fallbackCopy(let detail):
            return fallbackCopy(detail)
        case .verifiedPaste, .bestEffortPaste:
            pasteDecision = decision
        }

        // Single clipboard write; no automatic retry and no automatic restore.
        let (written, changeCount) = copyTextOnce(text)
        guard written else {
            return DeliveryReceipt(
                outcome: .manualOnly,
                pasted: false,
                copiedToClipboard: false,
                manualPasteRequired: true,
                targetAppName: appName,
                headline: "Could not write to clipboard",
                detail: "Clipboard write failed. Afterquill did not retry automatically; copy manually from Review."
            )
        }
        timing?(.clipboardWrite)

        // Brief settle so target apps (especially Chromium/Electron) observe the new pasteboard
        // before ⌘V is posted.
        Thread.sleep(forTimeInterval: 0.03)

        // Re-check the active app immediately before posting ⌘V so we never paste into the wrong app.
        guard let currentApp = NSWorkspace.shared.frontmostApplication,
              let targetPid = target?.pid,
              currentApp.processIdentifier == targetPid else {
            let stillOnClipboard = clipboardHasText(changeCount)
            return DeliveryReceipt(
                outcome: .copied,
                pasted: false,
                copiedToClipboard: stillOnClipboard,
                manualPasteRequired: true,
                targetAppName: appName,
                headline: "Copied — press ⌘V to paste",
                detail: stillOnClipboard
                    ? "Active app changed before paste. Press ⌘V where you want it."
                    : "Active app changed before paste, and your clipboard changed. Copy from Review if needed."
            )
        }

        // Final live secure-field check right before posting ⌘V.
        if let target {
            let appEl = AXUIElementCreateApplication(target.pid)
            var focusedRef: CFTypeRef?
            if AXUIElementCopyAttributeValue(appEl, kAXFocusedUIElementAttribute as CFString, &focusedRef) == .success,
               let focusedRef {
                let latestElement = unsafeDowncast(focusedRef, to: AXUIElement.self)
                if isSecureElement(latestElement) {
                    let stillOnClipboard = clipboardHasText(changeCount)
                    return DeliveryReceipt(
                        outcome: .copied,
                        pasted: false,
                        copiedToClipboard: stillOnClipboard,
                        manualPasteRequired: true,
                        targetAppName: appName,
                        headline: "Copied — press ⌘V to paste",
                        detail: "Secure field detected. Afterquill never auto-pastes into password fields."
                    )
                }
            }
        }

        // Post ⌘V once.
        timing?(.pasteDispatch)
        postCommandV()

        if pasteDecision == .verifiedPaste {
            // Poll briefly for exact expected text confirmation.
            let deadline = Date().addingTimeInterval(0.4)
            var confirmed = false
            if let liveElement, let expectedAfterPaste {
                while Date() < deadline {
                    Thread.sleep(forTimeInterval: 0.035)
                    if let after = readValue(liveElement), after == expectedAfterPaste {
                        confirmed = true
                        break
                    }
                }
            }

            let stillOnClipboard = clipboardHasText(changeCount)
            if confirmed {
                return DeliveryReceipt(
                    outcome: .pasted,
                    pasted: true,
                    copiedToClipboard: stillOnClipboard,
                    manualPasteRequired: false,
                    targetAppName: appName,
                    headline: appName.map { "Inserted in \($0)" } ?? "Inserted at cursor",
                    detail: "Transcript remains on your clipboard."
                )
            }

            // Unconfirmed verified-paste — be explicit so the user does NOT blindly paste twice!
            return DeliveryReceipt(
                outcome: .unconfirmed,
                pasted: false,
                copiedToClipboard: stillOnClipboard,
                manualPasteRequired: false,
                targetAppName: appName,
                headline: "Paste not confirmed",
                detail: stillOnClipboard
                    ? "Check the field. Paste only if text is missing."
                    : "Check the field. Another app changed your clipboard, so copy from Review if missing."
            )
        }

        // Best-effort paste: ⌘V was posted once, but the field's AX value/range is unavailable for
        // readback. Never claim a verified checkmark or encourage a blind duplicate paste.
        let stillOnClipboard = clipboardHasText(changeCount)
        return DeliveryReceipt(
            outcome: .unconfirmed,
            pasted: false,
            copiedToClipboard: stillOnClipboard,
            manualPasteRequired: false,
            targetAppName: appName,
            headline: appName.map { "Sent paste to \($0)" } ?? "Sent paste",
            detail: stillOnClipboard
                ? "Check the field. Paste only if text is missing."
                : "Check the field. Another app changed your clipboard."
        )
    }

    private static func readSelectedRange(_ element: AXUIElement) -> CFRange? {
        var valueRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, &valueRef) == .success,
              let valueRef else {
            return nil
        }
        let axValue = unsafeDowncast(valueRef, to: AXValue.self)
        guard AXValueGetType(axValue) == .cfRange else { return nil }
        var range = CFRange()
        guard AXValueGetValue(axValue, .cfRange, &range) else { return nil }
        return range
    }

    private static func readValue(_ element: AXUIElement) -> String? {
        var valueRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXValueAttribute as CFString, &valueRef) == .success else {
            return nil
        }
        return valueRef as? String
    }

    static func selectEditorText(in pid: pid_t) {
        postCommand(key: 0, to: pid)
    }

    static func postCommandV(to pid: pid_t? = nil) {
        postCommand(key: 9, to: pid)
    }

    private static func postCommand(key: CGKeyCode, to pid: pid_t?) {
        guard let source = CGEventSource(stateID: .hidSystemState)
            ?? CGEventSource(stateID: .combinedSessionState) else { return }
        let down = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: true)
        let up = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: false)
        // Explicitly set only Command so any lingering Option modifier bit from releasing ⌥ is cleared.
        down?.flags = .maskCommand
        up?.flags = .maskCommand
        if let pid { down?.postToPid(pid) } else { down?.post(tap: .cghidEventTap) }
        Thread.sleep(forTimeInterval: 0.005)
        if let pid { up?.postToPid(pid) } else { up?.post(tap: .cghidEventTap) }
    }
}
