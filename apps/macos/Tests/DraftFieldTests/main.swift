import AppKit
// Isolate the editor adapter. Tests must never send keystrokes to a live app.
struct CapturedTarget {
    let bundleId: String?
    let pid: pid_t
    let element: AXUIElement?
    var isSecure = false
    var isSelfApp = false
}
enum TextInserter {
    static func selectEditorText(in pid: pid_t) { fatalError() }
    static func postCommandV(to pid: pid_t) { fatalError() }
    static func copyTextOnce(_ text: String) -> (success: Bool, changeCount: Int) { fatalError() }
    static func clipboardHasText(_ count: Int) -> Bool { fatalError() }
    static func isSecureElement(_ element: AXUIElement) -> Bool { fatalError() }
}
let placeholder = AXUIElementCreateApplication(111)
let editor = AXUIElementCreateApplication(222)
let bundle = DraftField.t3Bundle
let original = "I think I found another bug. It's unable to edit."
let target = CapturedTarget(bundleId: bundle, pid: 222, element: placeholder)
var io = DraftField.IO.live
io.isTrusted = { true }
io.selfPid = { 333 }
io.frontmostApp = { .init(pid: 222, bundleId: bundle) }
io.focusedElement = { _ in editor }
io.role = { CFEqual($0, placeholder) ? .value("AXWindow") : .value("AXTextArea") }
io.subrole = { _ in .value("AXTextEntryArea") }
io.isFocused = { _ in .value(true) }
io.isEnabled = { _ in .value(true) }
io.isEditable = { _ in .absent }
io.value = { _ in .value(original) }
io.numberOfCharacters = { _ in .value(original.utf16.count) }
io.selectedRange = { _ in .value(CFRange(location: original.utf16.count, length: 0)) }
io.attributedString = { _,_ in .failed }
io.isValueSettable = { _ in false }
@MainActor func accepts(_ io: DraftField.IO, _ text: String = original) -> Bool {
    DraftField.capture(target: target, pasted: text, io: io) != nil
}
precondition(accepts(io))
precondition(accepts(io, original + " "))
precondition(!accepts(io, "another bug"))
precondition(!accepts(io, "something else"))
var bad = io
bad.role = { _ in .value("AXTextArea") }
precondition(!accepts(bad))
bad = io
bad.subrole = { _ in .value("AXSecureTextField") }
precondition(!accepts(bad))
bad = io
bad.isFocused = { _ in .value(false) }
precondition(!accepts(bad))
bad = io
bad.selectedRange = { _ in .value(CFRange(location: 1000, length: 0)) }
precondition(!accepts(bad))
bad = io
bad.frontmostApp = { nil }
precondition(!accepts(bad))
print("DraftFieldTests: 9 passed")
