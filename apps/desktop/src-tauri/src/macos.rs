//! macOS platform adapter: permissions, destination capture/re-verification through the
//! Accessibility API, clipboard text writes/ownership checks through NSPasteboard, and a single
//! synthetic Command-V paste event. Kept separate from session/inference logic so the policy
//! remains unit-testable in `hewn-core`.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::sync::Arc;
use std::time::Duration;

use hewn_core::insertion::{compare_focus, FocusChange, TargetRef};
use objc2::runtime::AnyClass;
use objc2::msg_send;
#[cfg(test)]
use objc2::rc::Retained;
#[cfg(test)]
use objc2::runtime::ProtocolObject;
#[cfg(test)]
use objc2_app_kit::{NSPasteboardItem, NSPasteboardWriting};
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString, NSWorkspace};
#[cfg(test)]
use objc2_foundation::{NSArray, NSData};
use objc2_foundation::NSString;

pub const APP_BUNDLE_ID: &str = "dev.nullkind.hewn";

// ---------------------------------------------------------------------------------------------
// CoreFoundation / Accessibility / CoreGraphics FFI
// ---------------------------------------------------------------------------------------------

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type AXUIElementRef = *const c_void;
type AXError = i32;
type CGEventRef = *mut c_void;
type CGEventSourceRef = *mut c_void;

#[repr(C)]
struct CFRange {
    location: isize,
    length: isize,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    static kAXTrustedCheckOptionPrompt: CFStringRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXValueGetValue(value: CFTypeRef, the_type: u32, value_ptr: *mut c_void) -> bool;
    fn AXValueGetTypeID() -> usize;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> bool;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFRelease(cf: CFTypeRef);
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut u8,
        buffer_size: isize,
        encoding: u32,
    ) -> bool;
    fn CFStringGetLength(string: CFStringRef) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: [u8; 0];
    static kCFTypeDictionaryValueCallBacks: [u8; 0];
    static kCFBooleanTrue: CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceCreate(state: i32) -> CGEventSourceRef;
    fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: u16,
        key_down: bool,
    ) -> CGEventRef;
    fn CGEventSetFlags(event: CGEventRef, flags: u64);
    fn CGEventPost(tap: u32, event: CGEventRef);
}

// Force AVFoundation to load so AVCaptureDevice can be messaged dynamically.
#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}

// ---------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------

/// Accessibility trust state. When `prompt` is true and trust is not yet granted, macOS shows
/// its standard prompt directing the user to System Settings › Privacy & Security › Accessibility.
pub fn accessibility_trusted(prompt: bool) -> bool {
    unsafe {
        if !prompt {
            return AXIsProcessTrusted();
        }
        let key = kAXTrustedCheckOptionPrompt as CFTypeRef;
        let value = kCFBooleanTrue;
        let keys = [key];
        let values = [value];
        let options = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks as *const _ as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const _ as *const c_void,
        );
        if options.is_null() {
            return AXIsProcessTrusted();
        }
        let trusted = AXIsProcessTrustedWithOptions(options);
        CFRelease(options);
        trusted
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicStatus {
    NotDetermined,
    Restricted,
    Denied,
    Authorized,
    Unavailable,
}

impl MicStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            MicStatus::NotDetermined => "notDetermined",
            MicStatus::Restricted => "restricted",
            MicStatus::Denied => "denied",
            MicStatus::Authorized => "authorized",
            MicStatus::Unavailable => "unavailable",
        }
    }
}

/// Microphone authorization via AVCaptureDevice (media type "soun"). Requesting access itself is
/// left to the first real capture attempt, which triggers the system prompt when undetermined.
pub fn microphone_status() -> MicStatus {
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
        return MicStatus::Unavailable;
    };
    let media = NSString::from_str("soun");
    let status: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*media] };
    match status {
        0 => MicStatus::NotDetermined,
        1 => MicStatus::Restricted,
        2 => MicStatus::Denied,
        3 => MicStatus::Authorized,
        _ => MicStatus::Unavailable,
    }
}

/// Open the exact macOS privacy pane for a permission. Returns an error string if `open` fails.
pub fn open_privacy_pane(pane: &str) -> Result<(), String> {
    let url = match pane {
        "microphone" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
        "inputMonitoring" => "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent",
        "accessibility" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
        _ => return Err(format!("unknown settings pane: {pane}")),
    };
    let status = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map_err(|e| format!("cannot open System Settings: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("System Settings could not be opened".into())
    }
}

// ---------------------------------------------------------------------------------------------
// Frontmost app and focused field
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontApp {
    pub bundle_id: String,
    pub pid: i32,
    pub name: Option<String>,
}

pub fn frontmost_app() -> Option<FrontApp> {
    let workspace = unsafe { NSWorkspace::sharedWorkspace() };
    let app = unsafe { workspace.frontmostApplication() }?;
    let pid = unsafe { app.processIdentifier() } as i32;
    let bundle_id = unsafe { app.bundleIdentifier() }
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("pid:{pid}"));
    let name = unsafe { app.localizedName() }.map(|s| s.to_string());
    Some(FrontApp {
        bundle_id,
        pid,
        name,
    })
}

/// Owns a retained AXUIElementRef for the focused element captured at shortcut press.
pub struct AxElement {
    raw: AXUIElementRef,
}

// CF/AX objects are safe to query across threads once retained; AX calls are serialized by the
// runtime and only read attributes.
unsafe impl Send for AxElement {}
unsafe impl Sync for AxElement {}

impl Drop for AxElement {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { CFRelease(self.raw) };
        }
    }
}

#[derive(Clone)]
pub struct CapturedTarget {
    pub info: TargetRef,
    pub element: Option<Arc<AxElement>>,
    pub trusted: bool,
}

const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
/// Upper bound for AXValue strings read through Accessibility (48 MiB of UTF-8). Text fields
/// larger than this fall back to manual clipboard paste rather than allocating unbounded memory.
const MAX_AX_STRING_BYTES: isize = 48 * 1024 * 1024;

/// Convert a CFString of any valid length (not just a fixed small buffer) to a Rust String.
fn cf_string_to_string(raw: CFStringRef) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    unsafe {
        let length = CFStringGetLength(raw);
        if length < 0 {
            return None;
        }
        if length == 0 {
            return Some(String::new());
        }
        let max_size = CFStringGetMaximumSizeForEncoding(length, CF_STRING_ENCODING_UTF8);
        if max_size < 0 || max_size > MAX_AX_STRING_BYTES {
            return None;
        }
        let buffer_len = (max_size as usize).checked_add(1)?;
        let mut buf = vec![0u8; buffer_len];
        let ok = CFStringGetCString(
            raw,
            buf.as_mut_ptr() as *mut u8,
            buffer_len as isize,
            CF_STRING_ENCODING_UTF8,
        );
        if !ok {
            return None;
        }
        let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
        String::from_utf8(buf[..end].to_vec()).ok()
    }
}

unsafe fn copy_attribute(element: AXUIElementRef, name: &str) -> Option<CFTypeRef> {
    let cf_name = core_foundation_string(name);
    if cf_name.is_null() {
        return None;
    }
    let mut value: CFTypeRef = std::ptr::null();
    let err = AXUIElementCopyAttributeValue(element, cf_name, &mut value);
    CFRelease(cf_name as CFTypeRef);
    if err == 0 && !value.is_null() {
        Some(value)
    } else {
        None
    }
}

fn core_foundation_string(s: &str) -> CFStringRef {
    // CFStringCreateWithBytes via raw FFI would need encoding constants; build through
    // CFStringCreateWithCString which is simple and stable.
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const i8,
            encoding: u32,
        ) -> CFStringRef;
    }
    let Ok(cstr) = std::ffi::CString::new(s) else {
        return std::ptr::null();
    };
    unsafe { CFStringCreateWithCString(std::ptr::null(), cstr.as_ptr(), 0x0800_0100) }
}

unsafe fn attribute_string(element: AXUIElementRef, name: &str) -> Option<String> {
    let value = copy_attribute(element, name)?;
    let string = if CFGetTypeID(value) == string_type_id() {
        cf_string_to_string(value as CFStringRef)
    } else {
        None
    };
    CFRelease(value);
    string
}

fn string_type_id() -> usize {
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringGetTypeID() -> usize;
    }
    unsafe { CFStringGetTypeID() }
}

/// The focused element of the system-wide Accessibility tree. Falls back to the focused
/// application's own focused element when the system-wide object does not expose it directly.
unsafe fn focused_element() -> Option<AxElement> {
    let system = AXUIElementCreateSystemWide();
    if system.is_null() {
        return None;
    }
    if let Some(value) = copy_attribute(system, "AXFocusedUIElement") {
        CFRelease(system);
        return Some(AxElement { raw: value as AXUIElementRef });
    }
    if let Some(app_value) = copy_attribute(system, "AXFocusedApplication") {
        let app = app_value as AXUIElementRef;
        let inner = copy_attribute(app, "AXFocusedUIElement");
        CFRelease(app_value);
        CFRelease(system);
        if let Some(value) = inner {
            return Some(AxElement { raw: value as AXUIElementRef });
        }
        return None;
    }
    CFRelease(system);
    None
}

/// Read the focused element's AXValue when it is exposed as text. Used both at capture time and
/// after a synthetic paste to confirm the field's content matches the expected text exactly.
unsafe fn element_value(element: AXUIElementRef) -> Option<String> {
    let value = copy_attribute(element, "AXValue")?;
    let text = if CFGetTypeID(value) == string_type_id() {
        cf_string_to_string(value as CFStringRef)
    } else {
        None
    };
    CFRelease(value);
    text
}

/// Value of the still-focused original element, if it can be read. Returns None when the
/// original element is no longer focused or does not expose an AXValue string.
pub fn observed_value(before: &CapturedTarget) -> Option<String> {
    let now = unsafe { focused_element() }?;
    let before_el = before.element.as_ref()?;
    let same = unsafe { CFEqual(before_el.raw as CFTypeRef, now.raw as CFTypeRef) };
    if !same {
        return None;
    }
    unsafe { element_value(now.raw) }
}

unsafe fn selected_range(element: AXUIElementRef) -> Option<(i64, i64)> {
    let value = copy_attribute(element, "AXSelectedTextRange")?;
    let mut result = None;
    if CFGetTypeID(value) == AXValueGetTypeID() {
        let mut range = CFRange { location: 0, length: 0 };
        let ok = AXValueGetValue(
            value,
            4, // kAXValueCFRangeType
            &mut range as *mut CFRange as *mut c_void,
        );
        if ok {
            result = Some((range.location as i64, range.length as i64));
        }
    }
    CFRelease(value);
    result
}

unsafe fn is_secure(element: AXUIElementRef) -> bool {
    if let Some(subrole) = attribute_string(element, "AXSubrole") {
        if subrole == "AXSecureTextField" {
            return true;
        }
    }
    if let Some(role) = attribute_string(element, "AXRole") {
        if role == "AXSecureTextField" {
            return true;
        }
    }
    false
}

/// Capture the current destination before recording starts. Must be called before any Afterquill
/// window is shown so frontmostApplication still belongs to the user's app.
pub fn capture_target() -> Option<CapturedTarget> {
    let app = frontmost_app()?;
    if app.bundle_id == APP_BUNDLE_ID {
        // Afterquill itself is frontmost; there is no external destination to verify.
        return None;
    }
    let trusted = accessibility_trusted(false);
    let element = if trusted {
        unsafe { focused_element() }
    } else {
        None
    };
    // Only the target identity and caret are captured here. The field's baseline text is read
    // immediately before paste dispatch in `execute_delivery`, never from this stale snapshot.
    let (selected, secure) = match &element {
        Some(el) => unsafe { (selected_range(el.raw), is_secure(el.raw)) },
        None => (None, false),
    };
    let info = TargetRef {
        app_id: app.bundle_id,
        pid: app.pid,
        app_name: app.name,
        element_token: element.as_ref().map(|_| "ax:focused-ui-element".to_string()),
        selected_range: selected,
        secure,
    };
    Some(CapturedTarget {
        info,
        element: element.map(Arc::new),
        trusted,
    })
}

pub struct FocusCheck {
    pub change: FocusChange,
    pub secure_now: bool,
    pub accessible: bool,
}

/// Re-check the destination at commit time: same frontmost app, same focused AX element, and
/// (when Accessibility exposes it) the same caret/selection range.
pub fn verify_target(before: &CapturedTarget) -> FocusCheck {
    let trusted = accessibility_trusted(false);
    let Some(app) = frontmost_app() else {
        return FocusCheck { change: FocusChange::Unknown, secure_now: false, accessible: trusted };
    };
    if app.bundle_id != before.info.app_id || app.pid != before.info.pid {
        return FocusCheck {
            change: FocusChange::TargetChanged,
            secure_now: false,
            accessible: trusted,
        };
    }
    if !trusted || !before.trusted {
        return FocusCheck { change: FocusChange::Unknown, secure_now: false, accessible: false };
    }
    let now_element = unsafe { focused_element() };
    let (Some(before_el), Some(now_el)) = (&before.element, &now_element) else {
        return FocusCheck { change: FocusChange::Unknown, secure_now: false, accessible: true };
    };
    let same = unsafe { CFEqual(before_el.raw as CFTypeRef, now_el.raw as CFTypeRef) };
    if !same {
        return FocusCheck { change: FocusChange::TargetChanged, secure_now: unsafe { is_secure(now_el.raw) }, accessible: true };
    }
    let secure_now = unsafe { is_secure(now_el.raw) };
    let now_range = unsafe { selected_range(now_el.raw) };
    let now_info = TargetRef {
        app_id: app.bundle_id.clone(),
        pid: app.pid,
        app_name: app.name,
        element_token: before.info.element_token.clone(),
        selected_range: now_range,
        secure: secure_now,
    };
    // compare_focus checks caret range equality when both exist. If either side lacks a range,
    // we cannot prove the cursor is unchanged, so require both to be present for direct paste.
    let change = if before.info.selected_range.is_none() || now_range.is_none() {
        FocusChange::Unknown
    } else {
        compare_focus(&before.info, &now_info)
    };
    FocusCheck {
        change,
        secure_now,
        accessible: true,
    }
}

// ---------------------------------------------------------------------------------------------
// Clipboard text writes and ownership (NSPasteboard)
// ---------------------------------------------------------------------------------------------

/// Test-only snapshot of every pasteboard item and its type/data pairs, used by adapter tests to
/// preserve and restore the developer's real clipboard around pasteboard assertions. Production
/// delivery never snapshots or automatically restores the clipboard.
#[cfg(test)]
#[derive(Clone)]
pub struct ClipboardSnapshot {
    items: Vec<Vec<(String, Vec<u8>)>>,
    pub complete: bool,
}

#[cfg(test)]
pub fn snapshot_clipboard() -> ClipboardSnapshot {
    let pb = unsafe { NSPasteboard::generalPasteboard() };
    let items = unsafe { pb.pasteboardItems() };
    let Some(items) = items else {
        // Empty clipboard (no items) is faithfully restorable by clearing.
        return ClipboardSnapshot { items: Vec::new(), complete: true };
    };
    let mut snapshot = Vec::new();
    for item in items.iter() {
        let mut pairs = Vec::new();
        let types = item.types();
        for ty in types.iter() {
            if let Some(data) = item.dataForType(&ty) {
                pairs.push((ty.to_string(), data.to_vec()));
            } else {
                return ClipboardSnapshot { items: Vec::new(), complete: false };
            }
        }
        snapshot.push(pairs);
    }
    ClipboardSnapshot { items: snapshot, complete: true }
}

/// Write plain text to the clipboard once and return the pasteboard changeCount for ownership
/// checks. Callers must not blindly retry after `Err`: `clearContents` has already run once and
/// another attempt could clear newer clipboard contents again.
pub fn write_clipboard_text(text: &str) -> Result<isize, String> {
    let pb = unsafe { NSPasteboard::generalPasteboard() };
    unsafe { pb.clearContents() };
    let ns = NSString::from_str(text);
    let ok = unsafe { pb.setString_forType(&ns, NSPasteboardTypeString) };
    if ok {
        Ok(unsafe { pb.changeCount() })
    } else {
        Err("macOS refused the clipboard write".into())
    }
}

/// True only if Afterquill's clipboard write is still the current pasteboard content.
pub fn still_owns_clipboard(expected_change_count: isize, text: &str) -> bool {
    let pb = unsafe { NSPasteboard::generalPasteboard() };
    if unsafe { pb.changeCount() } != expected_change_count {
        return false;
    }
    clipboard_has_text(text)
}

/// True when the pasteboard's current plain text exactly equals `text`, regardless of which app
/// wrote it. Used to report the actual clipboard state truthfully.
pub fn clipboard_has_text(text: &str) -> bool {
    let pb = unsafe { NSPasteboard::generalPasteboard() };
    let current = unsafe { pb.stringForType(NSPasteboardTypeString) };
    matches!(current, Some(s) if s.to_string() == text)
}

/// Test-only restore helper for adapter tests; never used by production delivery. Returns false
/// when the snapshot is incomplete or the pasteboard rejected the write.
#[cfg(test)]
pub fn restore_clipboard(snapshot: &ClipboardSnapshot) -> bool {
    if !snapshot.complete {
        return false;
    }
    let pb = unsafe { NSPasteboard::generalPasteboard() };
    unsafe { pb.clearContents() };
    if snapshot.items.is_empty() {
        return true;
    }
    let mut writing: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
    for pairs in &snapshot.items {
        let item = unsafe { NSPasteboardItem::new() };
        for (ty, bytes) in pairs {
            let data = NSData::with_bytes(bytes);
            let ty_ns = NSString::from_str(ty);
            unsafe { item.setData_forType(&data, &ty_ns) };
        }
        writing.push(ProtocolObject::from_retained(item));
    }
    let array = NSArray::from_retained_slice(&writing);
    unsafe { pb.writeObjects(&array) }
}

/// Post one synthetic Command-V key event pair to the current frontmost app. Caller must have
/// already verified that the original destination is still focused and that Afterquill owns the
/// clipboard. Returns false if the event could not be created.
pub fn send_paste_shortcut() -> bool {
    const KVK_ANSI_V: u16 = 9;
    const CMD_FLAG: u64 = 0x0010_0000;
    const HID_SYSTEM_STATE: i32 = 1;
    const HID_EVENT_TAP: u32 = 0;
    unsafe {
        let source = CGEventSourceCreate(HID_SYSTEM_STATE);
        if source.is_null() {
            return false;
        }
        let down = CGEventCreateKeyboardEvent(source, KVK_ANSI_V, true);
        let up = CGEventCreateKeyboardEvent(source, KVK_ANSI_V, false);
        if down.is_null() || up.is_null() {
            if !down.is_null() {
                CFRelease(down as CFTypeRef);
            }
            if !up.is_null() {
                CFRelease(up as CFTypeRef);
            }
            CFRelease(source as CFTypeRef);
            return false;
        }
        CGEventSetFlags(down, CMD_FLAG);
        CGEventSetFlags(up, CMD_FLAG);
        CGEventPost(HID_EVENT_TAP, down);
        std::thread::sleep(Duration::from_millis(18));
        CGEventPost(HID_EVENT_TAP, up);
        CFRelease(down as CFTypeRef);
        CFRelease(up as CFTypeRef);
        CFRelease(source as CFTypeRef);
        true
    }
}

/// Show the overlay NSWindow without activating Afterquill or making the window key, and make it
/// ignore mouse events so a stray click can never steal focus from the destination field.
pub fn order_front_without_activating(ns_window: *mut c_void) {
    if ns_window.is_null() {
        return;
    }
    use objc2::runtime::AnyObject;
    unsafe {
        let obj = ns_window as *mut AnyObject;
        let _: () = msg_send![obj, setIgnoresMouseEvents: true];
        let _: () = msg_send![obj, orderFrontRegardless];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Clipboard tests mutate the shared system pasteboard, so they run one at a time and always
    /// restore the exact test-only snapshot they started with. Production delivery never restores.
    static CLIPBOARD_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn clipboard_text() -> Option<String> {
        let pb = unsafe { NSPasteboard::generalPasteboard() };
        unsafe { pb.stringForType(NSPasteboardTypeString) }.map(|s| s.to_string())
    }

    #[test]
    fn cf_string_roundtrip_handles_ascii_indic_text_and_long_documents() {
        for original in ["Hello Afterquill", "नमस्ते दोस्त", "ನಾಳೆ meeting ಇದೆ"] {
            let raw = core_foundation_string(original);
            assert!(!raw.is_null(), "CFString creation failed for {original}");
            let back = cf_string_to_string(raw).expect("CFString -> Rust string");
            unsafe { CFRelease(raw as CFTypeRef) };
            assert_eq!(back, original);
        }
        // AXValue strings in long text fields exceed the old fixed 512-byte buffer.
        let long = format!("{}\n{}\n{}", "a".repeat(4_096), "नमस्ते दोस्त ".repeat(400), "tail ✓");
        assert!(long.len() > 6_000);
        let raw = core_foundation_string(&long);
        assert!(!raw.is_null());
        let back = cf_string_to_string(raw).expect("long CFString must not be truncated");
        unsafe { CFRelease(raw as CFTypeRef) };
        assert_eq!(back.len(), long.len());
        assert_eq!(back, long);
    }

    #[test]
    fn pasteboard_snapshot_write_ownership_and_restore_roundtrip() {
        let _guard = CLIPBOARD_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let original_text = clipboard_text();
        let snapshot = snapshot_clipboard();
        assert!(snapshot.complete, "the live clipboard must be snapshot-complete for safe auto-paste");

        let probe = format!("hewn clipboard probe {}", std::process::id());
        let count = write_clipboard_text(&probe).expect("write probe");
        assert!(still_owns_clipboard(count, &probe), "ownership check must see our write");
        assert!(!still_owns_clipboard(count, "different text"), "ownership must be content-checked");
        assert_eq!(clipboard_text().as_deref(), Some(probe.as_str()));

        assert!(restore_clipboard(&snapshot), "snapshot restore must succeed");
        assert_eq!(clipboard_text(), original_text, "previous clipboard text must be restored exactly");
        // Restoring is a new pasteboard write, so the probe's changeCount no longer owns it.
        assert!(!still_owns_clipboard(count, &probe));
    }

    #[test]
    fn a_second_write_breaks_ownership_of_the_first() {
        let _guard = CLIPBOARD_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let baseline = snapshot_clipboard();
        assert!(baseline.complete);
        let original_text = clipboard_text();

        let first = write_clipboard_text("hewn ownership probe one").expect("write one");
        let first_snapshot = snapshot_clipboard();
        let second = write_clipboard_text("hewn ownership probe two").expect("write two");
        assert_ne!(first, second);
        assert!(!still_owns_clipboard(first, "hewn ownership probe one"));
        assert!(still_owns_clipboard(second, "hewn ownership probe two"));

        // Restoring the probe-one snapshot must be possible, then restore the user's baseline.
        assert!(restore_clipboard(&first_snapshot));
        assert_eq!(clipboard_text().as_deref(), Some("hewn ownership probe one"));
        assert!(restore_clipboard(&baseline));
        assert_eq!(clipboard_text(), original_text);
    }
}

// A passive session tap handles modifier-only shortcuts without swallowing OS shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionAction {
    Press,
    Release,
    ComboCancel,
    OtherInput,
    Escape,
    Interrupt,
}

const OPTION_FLAG: u64 = 1 << 19;
const OTHER_MODIFIERS: u64 = (1 << 17) | (1 << 18) | (1 << 20) | (1 << 23);
const FLAGS_CHANGED: u32 = 12;
const KEY_DOWN: u32 = 10;
const KEYCODE_ESCAPE: i64 = 53;
const TAP_DISABLED_TIMEOUT: u32 = u32::MAX - 1;
const TAP_DISABLED_INPUT: u32 = u32::MAX;

#[derive(Default)]
struct OptionGesture {
    tracker: hewn_core::gesture::HotkeyModifierState,
}

impl OptionGesture {
    fn handle(&mut self, kind: u32, flags: u64, key_code: i64) -> Option<OptionAction> {
        use hewn_core::gesture::HotkeyTransition;
        if matches!(kind, TAP_DISABLED_TIMEOUT | TAP_DISABLED_INPUT) {
            self.tracker.reset();
            return Some(OptionAction::Interrupt);
        }
        if kind == FLAGS_CHANGED {
            let is_option = (flags & OPTION_FLAG) != 0;
            let has_other_mods = (flags & OTHER_MODIFIERS) != 0;
            // Ignore non-Option modifier events when Option is not down -> OtherInput.
            if is_option && !matches!(key_code, 58 | 61) && has_other_mods {
                return match self.tracker.handle_flags_changed(true, true) {
                    HotkeyTransition::ComboCancel => Some(OptionAction::ComboCancel),
                    _ => None,
                };
            }
            return match self.tracker.handle_flags_changed(is_option, has_other_mods) {
                HotkeyTransition::ModifierDown => Some(OptionAction::Press),
                HotkeyTransition::ModifierUp => Some(OptionAction::Release),
                HotkeyTransition::ComboCancel => Some(OptionAction::ComboCancel),
                HotkeyTransition::OtherInput => Some(OptionAction::OtherInput),
                HotkeyTransition::None => None,
            };
        }
        if kind == KEY_DOWN {
            if key_code == KEYCODE_ESCAPE {
                self.tracker.invalidate_press_for_escape();
                return Some(OptionAction::Escape);
            }
            // Ignore pure modifier key codes represented via FLAGS_CHANGED.
            if matches!(key_code, 54..=63) {
                return None;
            }
            return match self.tracker.handle_key_down() {
                HotkeyTransition::ComboCancel => Some(OptionAction::ComboCancel),
                HotkeyTransition::OtherInput => Some(OptionAction::OtherInput),
                _ => None,
            };
        }
        // Mouse clicks (left/right/other down).
        match self.tracker.handle_other_input() {
            HotkeyTransition::ComboCancel => Some(OptionAction::ComboCancel),
            HotkeyTransition::OtherInput => Some(OptionAction::OtherInput),
            _ => None,
        }
    }
}

type TapCallback = unsafe extern "C" fn(*mut c_void, u32, CGEventRef, *mut c_void) -> CGEventRef;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventTapCreate(
        location: u32, placement: u32, options: u32, events: u64, callback: TapCallback, data: *mut c_void,
    ) -> CFTypeRef;
    fn CGEventTapEnable(tap: CFTypeRef, enabled: bool);
    fn CGEventGetFlags(event: CGEventRef) -> u64;
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(allocator: CFTypeRef, port: CFTypeRef, order: isize) -> CFTypeRef;
    fn CFMachPortInvalidate(port: CFTypeRef);
    fn CFRunLoopGetMain() -> CFTypeRef;
    fn CFRunLoopAddSource(run_loop: CFTypeRef, source: CFTypeRef, mode: CFStringRef);
    static kCFRunLoopCommonModes: CFStringRef;
}

struct OptionTap {
    port: CFTypeRef,
    gesture: OptionGesture,
    dispatch: Box<dyn Fn(OptionAction)>,
}

impl Drop for OptionTap {
    fn drop(&mut self) {
        if !self.port.is_null() {
            unsafe {
                CFMachPortInvalidate(self.port);
                CFRelease(self.port);
            }
        }
    }
}

thread_local! {
    static OPTION_TAP: std::cell::RefCell<Option<Box<OptionTap>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "C" fn option_event(
    _: *mut c_void, kind: u32, event: CGEventRef, data: *mut c_void,
) -> CGEventRef {
    // The boxed context stays on the main thread for the tap's lifetime.
    let tap = &mut *data.cast::<OptionTap>();
    let disabled = matches!(kind, TAP_DISABLED_TIMEOUT | TAP_DISABLED_INPUT);
    if !disabled && event.is_null() {
        return event;
    }
    let flags = if disabled { 0 } else { CGEventGetFlags(event) };
    let key_code = if disabled { 0 } else { CGEventGetIntegerValueField(event, 9) };
    if let Some(action) = tap.gesture.handle(kind, flags, key_code) {
        (tap.dispatch)(action);
    }
    if disabled {
        CGEventTapEnable(tap.port, true);
    }
    event
}

// Call on the main thread. Explicit user action is required to request Input Monitoring.
pub fn start_option_shortcut(request_access: bool, dispatch: impl Fn(OptionAction) + 'static) -> bool {
    OPTION_TAP.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            return true;
        }
        unsafe {
            if !CGPreflightListenEventAccess() && !(request_access && CGRequestListenEventAccess()) {
                return false;
            }
            let mut tap = Box::new(OptionTap {
                port: std::ptr::null(),
                gesture: OptionGesture::default(),
                dispatch: Box::new(dispatch),
            });
            // Session tap, head placement, listen-only. The mouse-down events only cancel an
            // Option-click gesture. Ordinary keyboard characters are never read, logged or stored.
            let mask = (1 << FLAGS_CHANGED) | (1 << KEY_DOWN) | (1 << 1) | (1 << 3) | (1 << 25);
            let port = CGEventTapCreate(1, 0, 1, mask, option_event, (&mut *tap as *mut OptionTap).cast());
            if port.is_null() {
                return false;
            }
            tap.port = port;
            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
            if source.is_null() {
                return false;
            }
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
            CFRelease(source);
            CGEventTapEnable(port, true);
            *slot = Some(tap);
            true
        }
    })
}

#[cfg(test)]
mod option_tests {
    use super::*;

    #[test]
    fn standalone_option_holds_and_releases_once() {
        let mut gesture = OptionGesture::default();
        assert_eq!(gesture.handle(FLAGS_CHANGED, OPTION_FLAG, 58), Some(OptionAction::Press));
        assert_eq!(gesture.handle(FLAGS_CHANGED, OPTION_FLAG, 58), None);
        assert_eq!(gesture.handle(FLAGS_CHANGED, 0, 58), Some(OptionAction::Release));
        assert_eq!(gesture.handle(FLAGS_CHANGED, 0, 58), Some(OptionAction::OtherInput));
    }

    #[test]
    fn option_chord_cancels_without_transcribing_or_rearming_while_held() {
        let mut gesture = OptionGesture::default();
        assert_eq!(gesture.handle(FLAGS_CHANGED, OPTION_FLAG | (1 << 20), 58), None);
        assert_eq!(gesture.handle(FLAGS_CHANGED, OPTION_FLAG, 55), None);
        assert_eq!(gesture.handle(FLAGS_CHANGED, 0, 58), None);
        assert_eq!(gesture.handle(FLAGS_CHANGED, OPTION_FLAG, 58), Some(OptionAction::Press));
        assert_eq!(gesture.handle(KEY_DOWN, OPTION_FLAG, 8), Some(OptionAction::ComboCancel));
        assert_eq!(gesture.handle(FLAGS_CHANGED, OPTION_FLAG, 58), None);
        assert_eq!(gesture.handle(FLAGS_CHANGED, 0, 58), None);
    }

    #[test]
    fn escape_invalidates_active_option_press_and_emits_escape() {
        let mut gesture = OptionGesture::default();
        assert_eq!(gesture.handle(FLAGS_CHANGED, OPTION_FLAG, 58), Some(OptionAction::Press));
        assert_eq!(gesture.handle(KEY_DOWN, OPTION_FLAG, KEYCODE_ESCAPE), Some(OptionAction::Escape));
        assert_eq!(gesture.handle(FLAGS_CHANGED, 0, 58), None);
    }
}
