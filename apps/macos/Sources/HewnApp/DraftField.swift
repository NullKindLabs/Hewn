import AppKit
import ApplicationServices
import Foundation

/// A verified snapshot of an unsent, plain, focused text draft captured via Accessibility
/// immediately after an explicit button click.
///
/// Only the target application's focused element is inspected; no sibling, parent, window,
/// or unrelated fields are ever read. A verified selection can be pasted over in editors
/// that do not support a direct value write. Never trigger Send.
@MainActor
struct DraftField {
    let text: String

    private let targetPid: pid_t
    private let targetBundleId: String?
    private let element: AXUIElement
    private let selectedRange: CFRange?
    private let io: IO

    private init(
        text: String,
        targetPid: pid_t,
        targetBundleId: String?,
        element: AXUIElement,
        selectedRange: CFRange?,
        io: IO
    ) {
        self.text = text
        self.targetPid = targetPid
        self.targetBundleId = targetBundleId
        self.element = element
        self.selectedRange = selectedRange
        self.io = io
    }

    static let t3Bundle = "com.t3tools.t3code"

    // Electron may expose only a window until an accessibility client requests its tree.
    // Request it after paste so building the tree cannot delay microphone start or delivery.
    static func prepareEditor(_ target: CapturedTarget) {
        guard target.bundleId == t3Bundle, AXIsProcessTrusted(), !target.isSecure,
              NSWorkspace.shared.frontmostApplication?.processIdentifier == target.pid else { return }
        AXUIElementSetAttributeValue(AXUIElementCreateApplication(target.pid),
                                     "AXManualAccessibility" as CFString, kCFBooleanTrue)
    }

    // Query only role and length while the chip is visible. Never read AXValue here.
    static func focusedLength(_ target: CapturedTarget) -> Int? {
        let io = IO.live
        guard !target.isSecure, io.isTrusted(), let field = io.focusedElement(target.pid),
              !TextInserter.isSecureElement(field), case .value(let role) = io.role(field),
              allowedRoles.contains(role) || (target.bundleId == t3Bundle && role == "AXGroup" && isTrue(io.isEditable(field))),
              case .value(let count) = io.numberOfCharacters(field) else { return nil }
        return count
    }

    private static func normalized(_ text: String) -> String {
        text.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
    }

    /// Captures the entire plain, editable, focused draft from `target` if it still matches
    /// the original element, is non-secure, and contains `pasted`.
    /// Call only in response to an explicit user button click.
    static func capture(target: CapturedTarget, pasted: String) -> DraftField? {
        capture(target: target, pasted: pasted, io: .live)
    }

    static func capture(target: CapturedTarget, pasted: String, io: IO) -> DraftField? {
        guard io.isTrusted() else { return nil }
        guard !target.isSelfApp, !target.isSecure, target.pid > 0, target.pid != io.selfPid() else {
            return nil
        }
        let web = target.bundleId == t3Bundle
        guard !pasted.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }

        guard let frontmost = io.frontmostApp(),
              frontmost.pid == target.pid,
              frontmost.bundleId == target.bundleId else {
            return nil
        }
        guard let focused = io.focusedElement(target.pid) else { return nil }
        let unchanged = target.element.map { io.elementsEqual(focused, $0) } ?? false
        if !unchanged {
            guard web else { return nil }
            // The initial Electron placeholder can be replaced by the real composer.
            // Do not redirect an edit away from a previously identified text field.
            if let prior = target.element, case .value(let role) = io.role(prior),
               !["AXWindow", "AXWebArea", "AXGroup", "AXApplication"].contains(role) { return nil }
        }
        guard let snapshot = inspect(element: focused, io: io, web: web) else { return nil }
        let match = snapshot.text.contains(pasted) || (web && normalized(snapshot.text).contains(normalized(pasted)))
        guard match, unchanged || normalized(snapshot.text) == normalized(pasted) else { return nil }

        return DraftField(
            text: snapshot.text,
            targetPid: target.pid,
            targetBundleId: target.bundleId,
            element: focused,
            selectedRange: snapshot.selectedRange,
            io: io
        )
    }

    /// Rechecks trust, focus, plain/non-secure editability, and untouched content & selection,
    /// then replaces the entire draft via AX `kAXValueAttribute` and verifies readback.
    func replace(with newText: String) -> Bool {
        guard !newText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        guard !newText.contains("\u{FFFC}") else { return false }
        guard io.isTrusted() else { return false }
        guard targetPid > 0, targetPid != io.selfPid() else { return false }

        guard let frontmost = io.frontmostApp(),
              frontmost.pid == targetPid,
              frontmost.bundleId == targetBundleId else {
            return false
        }
        guard let focused = io.focusedElement(targetPid),
              io.elementsEqual(focused, element) else {
            return false
        }
        guard let snapshot = Self.inspect(element: focused, io: io) else { return false }
        guard snapshot.text.utf16.elementsEqual(text.utf16) else { return false }

        switch (selectedRange, snapshot.selectedRange) {
        case (nil, nil):
            break
        case let (expected?, actual?):
            guard expected.location == actual.location && expected.length == actual.length else {
                return false
            }
        default:
            return false
        }

        if newText.utf16.elementsEqual(text.utf16) {
            return true
        }

        guard io.isValueSettable(focused), io.setValue(focused, newText) else { return false }
        guard case .value(let after) = io.value(focused),
              after.utf16.elementsEqual(newText.utf16) else {
            return false
        }
        switch io.numberOfCharacters(focused) {
        case .absent:
            break
        case .value(let count):
            guard count == (newText as NSString).length else { return false }
        case .failed:
            return false
        }
        return true
    }

    /// Browser editors often expose a readable value and writable selection only.
    /// Never use a global Select All or retry a write that might already have landed.
    func apply(_ replacement: String) async -> Bool {
        guard !Task.isCancelled else { return false }
        let web = targetBundleId == Self.t3Bundle
        if !web && io.isValueSettable(element) { return replace(with: replacement) }
        guard let prior = selectedRange, !replacement.isEmpty, !replacement.contains("\u{FFFC}"),
              matches(prior), !TextInserter.isSecureElement(element) else { return false }
        let all = CFRange(location: 0, length: text.utf16.count)
        let requested = select(all)
        if web && !matches(all) {
            // Wait for the renderer to reflect the selection before posting a paste.
            // If AX cannot select, use the editor shortcut only in this verified field.
            if !requested && matches(prior) {
                TextInserter.selectEditorText(in: targetPid)
            }
            for _ in 0..<12 {
                if matches(all) { break }
                guard !Task.isCancelled, sameField() else { return false }
                try? await Task.sleep(for: .milliseconds(20))
            }
        } else if !requested && !web { return false }
        var attempted = false
        defer { if !attempted && matches(all) { _ = select(prior) } }
        guard !Task.isCancelled, matches(all) else { return false }
        let selected = kAXSelectedTextAttribute as CFString
        var writable: DarwinBoolean = false
        if !web && AXUIElementIsAttributeSettable(element, selected, &writable) == .success && writable.boolValue {
            attempted = AXUIElementSetAttributeValue(element, selected, replacement as CFString) == .success
        } else {
            let copy = TextInserter.copyTextOnce(replacement)
            guard copy.success, matches(all), TextInserter.clipboardHasText(copy.changeCount) else { return false }
            TextInserter.postCommandV(to: targetPid)
            attempted = true
        }
        guard attempted else { return false }
        for _ in 0..<15 {
            guard !Task.isCancelled, sameField(), case .value(let value) = io.value(element) else { return false }
            if value.utf16.elementsEqual(replacement.utf16) || (web && Self.normalized(value) == Self.normalized(replacement)) { return true }
            try? await Task.sleep(for: .milliseconds(25))
        }
        return false
    }

    private func sameField() -> Bool {
        guard io.isTrusted(), let app = io.frontmostApp(), app.pid == targetPid,
              app.bundleId == targetBundleId, let focused = io.focusedElement(targetPid) else { return false }
        return io.elementsEqual(focused, element)
    }

    private func matches(_ range: CFRange) -> Bool {
        guard sameField(), let snapshot = Self.inspect(element: element, io: io, web: targetBundleId == Self.t3Bundle),
              let selection = snapshot.selectedRange else { return false }
        return snapshot.text.utf16.elementsEqual(text.utf16) &&
            selection.location == range.location && selection.length == range.length
    }

    private func select(_ range: CFRange) -> Bool {
        var range = range
        guard let value = AXValueCreate(.cfRange, &range) else { return false }
        return AXUIElementSetAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, value) == .success
    }

    // MARK: - Inspection

    private struct Snapshot {
        let text: String
        let selectedRange: CFRange?
    }

    private static let allowedRoles: Set<String> = ["AXTextField", "AXTextArea"]
    private static let allowedSubroles: Set<String> = ["", "AXUnknown", "AXTextField", "AXTextArea"]
    private static let objectReplacementCharacter = "\u{FFFC}"

    private static let forbiddenAttributes: [String] = [
        "AXAttachment",
        "AXLink",
        "AXListItemPrefix",
        "AXListItemIndex",
        "AXListItemLevel"
    ]
    private static let zeroOnlyAttributes: [String] = [
        "AXUnderline",
        "AXStrikethrough",
        "AXSuperscript",
        "AXShadow"
    ]

    private static func inspect(element: AXUIElement, io: IO, web: Bool = false) -> Snapshot? {
        guard case .value(let role) = io.role(element), allowedRoles.contains(role) || (web && role == "AXGroup" && isTrue(io.isEditable(element))) else {
            return nil
        }

        switch io.subrole(element) {
        case .absent:
            break
        case .value(let subrole):
            guard subrole != "AXSecureTextField",
                  subrole != "AXSearchField",
                  allowedSubroles.contains(subrole) || (web && ["AXTextEntryArea", "AXContentEditable"].contains(subrole)) else {
                return nil
            }
        case .failed:
            return nil
        }

        guard requireTrueIfPresent(io.isFocused(element)),
              requireTrueIfPresent(io.isEnabled(element)),
              requireTrueIfPresent(io.isEditable(element)) else {
            return nil
        }

        guard case .value(let text) = io.value(element),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !text.contains(objectReplacementCharacter) else {
            return nil
        }

        let utf16Length = (text as NSString).length

        switch io.numberOfCharacters(element) {
        case .absent:
            break
        case .value(let count):
            guard count == utf16Length else { return nil }
        case .failed:
            return nil
        }

        let range: CFRange?
        switch io.selectedRange(element) {
        case .absent:
            range = nil
        case .value(let r):
            guard r.location >= 0,
                  r.length >= 0,
                  r.location <= utf16Length,
                  r.length <= utf16Length - r.location else {
                return nil
            }
            range = r
        case .failed:
            return nil
        }

        // A web composer can expose spelling, theme and font runs that are not
        // document formatting. Only allow a selection-backed text edit here.
        if web {
            guard range != nil else { return nil }
            if case .value(let attributed) = io.attributedString(element, CFRange(location: 0, length: utf16Length)) {
                var rich = false
                attributed.enumerateAttributes(in: NSRange(location: 0, length: attributed.length)) { attrs, _, stop in
                    if forbiddenAttributes.contains(where: { attrs[NSAttributedString.Key($0)] != nil }) {
                        rich = true
                        stop.pointee = true
                    }
                }
                if rich { return nil }
            }
            return Snapshot(text: text, selectedRange: range)
        }
        let fullRange = CFRange(location: 0, length: utf16Length)
        switch io.attributedString(element, fullRange) {
        case .absent:
            break
        case .value(let attr):
            guard attr.length == utf16Length,
                  attr.string.utf16.elementsEqual(text.utf16),
                  isPlainAttributedString(attr) else {
                return nil
            }
        case .failed:
            return nil
        }

        return Snapshot(text: text, selectedRange: range)
    }

    private static func isTrue(_ result: ReadResult<Bool>) -> Bool {
        if case .value(true) = result { return true }
        return false
    }

    private static func requireTrueIfPresent(_ result: ReadResult<Bool>) -> Bool {
        switch result {
        case .absent:
            return true
        case .value(let flag):
            return flag
        case .failed:
            return false
        }
    }

    private static func isPlainAttributedString(_ attributed: NSAttributedString) -> Bool {
        var plain = true
        var runIndex = 0
        var sawForeground = false
        var expectedForeground: CFTypeRef?
        var sawBackground = false
        var expectedBackground: CFTypeRef?
        var sawFont = false
        var expectedFontSize: Double?
        var fontNameByFamily: [String: String] = [:]

        attributed.enumerateAttributes(in: NSRange(location: 0, length: attributed.length), options: []) { attrs, _, stop in
            for key in forbiddenAttributes where attrs[NSAttributedString.Key(key)] != nil {
                plain = false
                stop.pointee = true
                return
            }
            for key in zeroOnlyAttributes {
                if let value = attrs[NSAttributedString.Key(key)], isActiveStyleValue(value) {
                    plain = false
                    stop.pointee = true
                    return
                }
            }

            let fg = attrs[NSAttributedString.Key("AXForegroundColor")].map { $0 as CFTypeRef }
            if !checkUniformColor(current: fg, runIndex: runIndex, saw: &sawForeground, expected: &expectedForeground) {
                plain = false
                stop.pointee = true
                return
            }

            let bg = attrs[NSAttributedString.Key("AXBackgroundColor")].map { $0 as CFTypeRef }
            if !checkUniformColor(current: bg, runIndex: runIndex, saw: &sawBackground, expected: &expectedBackground) {
                plain = false
                stop.pointee = true
                return
            }

            let fontRaw = attrs[NSAttributedString.Key("AXFont")]
            if runIndex == 0 {
                sawFont = fontRaw != nil
            } else if (fontRaw != nil) != sawFont {
                plain = false
                stop.pointee = true
                return
            }
            if let fontRaw {
                guard let fontDict = fontRaw as? NSDictionary else {
                    plain = false
                    stop.pointee = true
                    return
                }
                let sizeRaw = fontDict["AXFontSize"]
                if let sizeRaw {
                    guard CFGetTypeID(sizeRaw as CFTypeRef) == CFNumberGetTypeID(),
                          let sizeNumber = sizeRaw as? NSNumber else {
                        plain = false
                        stop.pointee = true
                        return
                    }
                    let size = sizeNumber.doubleValue
                    guard size.isFinite else {
                        plain = false
                        stop.pointee = true
                        return
                    }
                    if let expected = expectedFontSize {
                        if abs(size - expected) > 0.01 {
                            plain = false
                            stop.pointee = true
                            return
                        }
                    } else if runIndex == 0 {
                        expectedFontSize = size
                    } else {
                        plain = false
                        stop.pointee = true
                        return
                    }
                } else if expectedFontSize != nil {
                    plain = false
                    stop.pointee = true
                    return
                }

                // Compare font name only within the same font family so multilingual
                // fallback fonts (e.g., Devanagari, Kannada, emoji) remain plain.
                if let familyRaw = fontDict["AXFontFamily"],
                   let nameRaw = fontDict["AXFontName"],
                   CFGetTypeID(familyRaw as CFTypeRef) == CFStringGetTypeID(),
                   CFGetTypeID(nameRaw as CFTypeRef) == CFStringGetTypeID(),
                   let family = familyRaw as? String, !family.isEmpty,
                   let name = nameRaw as? String, !name.isEmpty {
                    if let existing = fontNameByFamily[family], existing != name {
                        plain = false
                        stop.pointee = true
                        return
                    }
                    fontNameByFamily[family] = name
                }
            }

            runIndex += 1
        }

        return plain
    }

    private static func checkUniformColor(
        current: CFTypeRef?,
        runIndex: Int,
        saw: inout Bool,
        expected: inout CFTypeRef?
    ) -> Bool {
        if runIndex == 0 {
            saw = current != nil
            expected = current
            return true
        }
        guard (current != nil) == saw else { return false }
        if let current, let expected {
            return CFEqual(current, expected)
        }
        return true
    }

    private static func isActiveStyleValue(_ value: Any) -> Bool {
        let cf = value as CFTypeRef
        if CFGetTypeID(cf) == CFBooleanGetTypeID() {
            return CFBooleanGetValue(unsafeDowncast(cf, to: CFBoolean.self))
        }
        if CFGetTypeID(cf) == CFNumberGetTypeID(), let number = value as? NSNumber {
            return number.doubleValue != 0
        }
        // Unexpected non-nil value for a rich-text style attribute fails closed.
        return true
    }

    // MARK: - Accessibility IO

    struct AppIdentity: Equatable {
        let pid: pid_t
        let bundleId: String?
    }

    enum ReadResult<T> {
        case value(T)
        case absent
        case failed
    }

    @MainActor
    struct IO {
        var isTrusted: () -> Bool
        var selfPid: () -> pid_t
        var frontmostApp: () -> AppIdentity?
        var focusedElement: (pid_t) -> AXUIElement?
        var elementsEqual: (AXUIElement, AXUIElement) -> Bool
        var role: (AXUIElement) -> ReadResult<String>
        var subrole: (AXUIElement) -> ReadResult<String>
        var isFocused: (AXUIElement) -> ReadResult<Bool>
        var isEnabled: (AXUIElement) -> ReadResult<Bool>
        var isEditable: (AXUIElement) -> ReadResult<Bool>
        var isValueSettable: (AXUIElement) -> Bool
        var value: (AXUIElement) -> ReadResult<String>
        var numberOfCharacters: (AXUIElement) -> ReadResult<Int>
        var selectedRange: (AXUIElement) -> ReadResult<CFRange>
        var attributedString: (AXUIElement, CFRange) -> ReadResult<NSAttributedString>
        var setValue: (AXUIElement, String) -> Bool

        static let live = IO(
            isTrusted: { AXIsProcessTrusted() },
            selfPid: { ProcessInfo.processInfo.processIdentifier },
            frontmostApp: {
                guard let app = NSWorkspace.shared.frontmostApplication else { return nil }
                return AppIdentity(pid: app.processIdentifier, bundleId: app.bundleIdentifier)
            },
            focusedElement: { pid in
                let appElement = AXUIElementCreateApplication(pid)
                var ref: CFTypeRef?
                guard AXUIElementCopyAttributeValue(
                    appElement,
                    kAXFocusedUIElementAttribute as CFString,
                    &ref
                ) == .success,
                let ref,
                CFGetTypeID(ref) == AXUIElementGetTypeID() else {
                    return nil
                }
                return unsafeDowncast(ref, to: AXUIElement.self)
            },
            elementsEqual: { CFEqual($0, $1) },
            role: { readString($0, attribute: kAXRoleAttribute as CFString) },
            subrole: { readString($0, attribute: kAXSubroleAttribute as CFString) },
            isFocused: { readBool($0, attribute: kAXFocusedAttribute as CFString) },
            isEnabled: { readBool($0, attribute: kAXEnabledAttribute as CFString) },
            isEditable: { readBool($0, attribute: kAXIsEditableAttribute as CFString) },
            isValueSettable: { element in
                var settable: DarwinBoolean = false
                return AXUIElementIsAttributeSettable(
                    element,
                    kAXValueAttribute as CFString,
                    &settable
                ) == .success && settable.boolValue
            },
            value: { readString($0, attribute: kAXValueAttribute as CFString) },
            numberOfCharacters: { readInt($0, attribute: kAXNumberOfCharactersAttribute as CFString) },
            selectedRange: { readRange($0, attribute: kAXSelectedTextRangeAttribute as CFString) },
            attributedString: { readAttributedString($0, range: $1) },
            setValue: { element, newText in
                AXUIElementSetAttributeValue(
                    element,
                    kAXValueAttribute as CFString,
                    newText as CFString
                ) == .success
            }
        )

        private static func readString(_ element: AXUIElement, attribute: CFString) -> ReadResult<String> {
            var ref: CFTypeRef?
            switch AXUIElementCopyAttributeValue(element, attribute, &ref) {
            case .success:
                guard let ref, CFGetTypeID(ref) == CFStringGetTypeID() else { return .failed }
                return .value(unsafeDowncast(ref, to: CFString.self) as String)
            case .attributeUnsupported, .noValue:
                return .absent
            default:
                return .failed
            }
        }

        private static func readBool(_ element: AXUIElement, attribute: CFString) -> ReadResult<Bool> {
            var ref: CFTypeRef?
            switch AXUIElementCopyAttributeValue(element, attribute, &ref) {
            case .success:
                guard let ref, CFGetTypeID(ref) == CFBooleanGetTypeID() else { return .failed }
                return .value(CFBooleanGetValue(unsafeDowncast(ref, to: CFBoolean.self)))
            case .attributeUnsupported, .noValue:
                return .absent
            default:
                return .failed
            }
        }

        private static func readInt(_ element: AXUIElement, attribute: CFString) -> ReadResult<Int> {
            var ref: CFTypeRef?
            switch AXUIElementCopyAttributeValue(element, attribute, &ref) {
            case .success:
                guard let ref, CFGetTypeID(ref) == CFNumberGetTypeID() else { return .failed }
                let number = unsafeDowncast(ref, to: CFNumber.self)
                guard !CFNumberIsFloatType(number) else { return .failed }
                var raw: Int64 = 0
                guard CFNumberGetValue(number, .sInt64Type, &raw),
                      let value = Int(exactly: raw) else {
                    return .failed
                }
                return .value(value)
            case .attributeUnsupported, .noValue:
                return .absent
            default:
                return .failed
            }
        }

        private static func readRange(_ element: AXUIElement, attribute: CFString) -> ReadResult<CFRange> {
            var ref: CFTypeRef?
            switch AXUIElementCopyAttributeValue(element, attribute, &ref) {
            case .success:
                guard let ref, CFGetTypeID(ref) == AXValueGetTypeID() else { return .failed }
                let axValue = unsafeDowncast(ref, to: AXValue.self)
                guard AXValueGetType(axValue) == .cfRange else { return .failed }
                var range = CFRange()
                guard AXValueGetValue(axValue, .cfRange, &range) else { return .failed }
                return .value(range)
            case .attributeUnsupported, .noValue:
                return .absent
            default:
                return .failed
            }
        }

        private static func readAttributedString(_ element: AXUIElement, range: CFRange) -> ReadResult<NSAttributedString> {
            var mutableRange = range
            guard let rangeValue = AXValueCreate(.cfRange, &mutableRange) else { return .failed }
            var ref: CFTypeRef?
            switch AXUIElementCopyParameterizedAttributeValue(
                element,
                kAXAttributedStringForRangeParameterizedAttribute as CFString,
                rangeValue,
                &ref
            ) {
            case .success:
                guard let ref, CFGetTypeID(ref) == CFAttributedStringGetTypeID() else { return .failed }
                return .value(unsafeDowncast(ref, to: CFAttributedString.self) as NSAttributedString)
            case .attributeUnsupported, .parameterizedAttributeUnsupported, .noValue:
                return .absent
            default:
                return .failed
            }
        }
    }
}
