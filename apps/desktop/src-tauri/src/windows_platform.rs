//! Windows platform adapter: Win32 foreground window/control capture and re-verification,
//! bounded cross-process `SendMessageTimeoutW` waits, UI Automation (`IUIAutomation`) password,
//! element RuntimeId, positive writability, and exact UTF-16 selection-endpoint verification for
//! non-classic controls (Chromium/Electron/WinUI/etc.), classic Edit control readback, clipboard
//! writes with `GetClipboardSequenceNumber` ownership checks (never auto-restored, never retried
//! on failure), single `SendInput` Ctrl+V injection, microphone probe, and Windows launchers.
//!
//! Safety rules:
//! - Never query `ValuePattern` or `TextPattern` (`GetSelection`/`GetText`) on password fields.
//! - Never treat empty selection text or unchanged full text as caret proof.
//! - Never treat `UIA_DocumentControlTypeId` as editable unless affirmatively writable.
//! - Separate pre-paste caret verification from post-paste identity/non-secure verification so
//!   expected post-paste caret/value changes can confirm classic Edit insertion.

#![cfg(target_os = "windows")]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait};
use hewn_core::insertion::{
    windows_post_paste_identity_ok, windows_uia_capture_safe, windows_uia_pre_paste_change,
    FocusChange, TargetRef, WindowsUiaGate,
};
use windows::core::BOOL;
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK, VARIANT_FALSE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationValuePattern, SupportedTextSelection_Single, TextPatternRangeEndpoint_End,
    TextPatternRangeEndpoint_Start, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_IsReadOnlyAttributeId, UIA_TextPatternId, UIA_ValuePatternId,
};
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HWND, RECT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Controls::EM_GETPASSWORDCHAR;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_CONTROL, VK_SHIFT, VK_SPACE, VK_V,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW, GetWindowTextW,
    GetWindowThreadProcessId, SendMessageTimeoutW, ES_PASSWORD, GUITHREADINFO, GWL_STYLE,
    SMTO_ABORTIFHUNG, SW_SHOWNORMAL,
};

const WM_GETTEXT: u32 = 0x000D;
const WM_GETTEXTLENGTH: u32 = 0x000E;
const EM_GETSEL: u32 = 0x00B0;
const FOREIGN_MSG_TIMEOUT_MS: u32 = 250;
const MAX_UIA_TEXT_UNITS: i32 = 256 * 1024;

fn wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Bounded cross-process SendMessage so a hung target window can never block Afterquill.
fn send_message_bounded(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> Option<isize> {
    if hwnd.is_null() {
        return None;
    }
    let mut result: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            FOREIGN_MSG_TIMEOUT_MS,
            &mut result,
        )
    };
    if ok == 0 {
        None
    } else {
        Some(result as isize)
    }
}

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Option<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Some(Self { should_uninit: true })
        } else if hr == RPC_E_CHANGED_MODE {
            Some(Self { should_uninit: false })
        } else {
            None
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn read_safearray_i32(psa: *mut SAFEARRAY) -> Option<Vec<i32>> {
    if psa.is_null() {
        return None;
    }
    let result = unsafe {
        let lo = SafeArrayGetLBound(psa, 1).ok()?;
        let hi = SafeArrayGetUBound(psa, 1).ok()?;
        if hi < lo || hi - lo > 128 {
            return None;
        }
        let count = (hi - lo + 1) as usize;
        let mut raw: *mut core::ffi::c_void = ptr::null_mut();
        if SafeArrayAccessData(psa, &mut raw).is_err() || raw.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(raw as *const i32, count);
        let out = slice.to_vec();
        let _ = SafeArrayUnaccessData(psa);
        Some(out)
    };
    unsafe {
        let _ = SafeArrayDestroy(psa);
    }
    result
}

fn variant_bool(v: &VARIANT) -> Option<bool> {
    unsafe {
        if v.Anonymous.Anonymous.vt == VT_BOOL {
            Some(v.Anonymous.Anonymous.Anonymous.boolVal != VARIANT_FALSE)
        } else {
            None
        }
    }
}

fn probe_uia_focused() -> Option<WindowsUiaGate> {
    let _com = ComGuard::init()?;
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()? };
    let element: IUIAutomationElement = unsafe { automation.GetFocusedElement().ok()? };
    let pid = unsafe { element.CurrentProcessId().ok()? };
    let runtime_psa = unsafe { element.GetRuntimeId().ok()? };
    let runtime_id = read_safearray_i32(runtime_psa)?;
    if runtime_id.is_empty() {
        return None;
    }
    let control_type = unsafe { element.CurrentControlType().ok()? };
    // Fail closed if CurrentIsPassword() errors.
    let is_password = unsafe { element.CurrentIsPassword().ok()? } != BOOL(0);
    let is_enabled = unsafe { element.CurrentIsEnabled().ok()? } != BOOL(0);

    let is_edit_control = control_type == UIA_EditControlTypeId;
    let is_document_control = control_type == UIA_DocumentControlTypeId;

    // Never inspect ValuePattern or TextPattern (GetSelection/GetText) on known password fields.
    if is_password {
        return Some(WindowsUiaGate {
            pid,
            runtime_id,
            control_type: control_type.0,
            is_password: true,
            is_enabled,
            is_edit_control,
            is_document_control,
            is_writable: Some(false),
            selection_range_u16: None,
        });
    }

    let vp_writable = unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()
            .and_then(|vp| vp.CurrentIsReadOnly().ok().map(|ro| ro == BOOL(0)))
    };

    // Inspect single TextPattern selection endpoints relative to DocumentRange (UTF-16 units)
    // and check UIA_IsReadOnlyAttributeId when ValuePattern isn't present.
    let mut text_writable: Option<bool> = None;
    let mut selection_range_u16: Option<(i64, i64)> = None;
    if let Ok(tp) =
        unsafe { element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
    {
        if unsafe { tp.SupportedTextSelection().ok() } == Some(SupportedTextSelection_Single) {
            if let Ok(arr) = unsafe { tp.GetSelection() } {
                if unsafe { arr.Length().ok() } == Some(1) {
                    if let Ok(sel_range) = unsafe { arr.GetElement(0) } {
                        if let Ok(ro_var) =
                            unsafe { sel_range.GetAttributeValue(UIA_IsReadOnlyAttributeId) }
                        {
                            if let Some(ro) = variant_bool(&ro_var) {
                                text_writable = Some(!ro);
                            }
                        }
                        if let (Ok(doc_range), Ok(sel_text)) = unsafe {
                            (
                                tp.DocumentRange(),
                                sel_range.GetText(MAX_UIA_TEXT_UNITS + 1),
                            )
                        } {
                            let sel_len = sel_text.len();
                            if sel_len <= MAX_UIA_TEXT_UNITS as usize {
                                if let Ok(prefix) = unsafe { doc_range.Clone() } {
                                    if unsafe {
                                        prefix
                                            .MoveEndpointByRange(
                                                TextPatternRangeEndpoint_End,
                                                &sel_range,
                                                TextPatternRangeEndpoint_Start,
                                            )
                                            .is_ok()
                                    } {
                                        if let Ok(prefix_text) =
                                            unsafe { prefix.GetText(MAX_UIA_TEXT_UNITS + 1) }
                                        {
                                            let start_len = prefix_text.len();
                                            if start_len <= MAX_UIA_TEXT_UNITS as usize {
                                                selection_range_u16 =
                                                    Some((start_len as i64, sel_len as i64));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Prefer explicit read-only from either pattern; only mark positively writable when known.
    let is_writable = match (vp_writable, text_writable) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), _) | (_, Some(true)) => Some(true),
        (None, None) => None,
    };

    Some(WindowsUiaGate {
        pid,
        runtime_id,
        control_type: control_type.0,
        is_password: false,
        is_enabled,
        is_edit_control,
        is_document_control,
        is_writable,
        selection_range_u16,
    })
}

pub fn microphone_available() -> bool {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
        return false;
    };
    device.default_input_config().is_ok()
}

fn process_exe_name(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(handle) };
    if ok == 0 || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&full)
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
}

fn window_text(hwnd: HWND) -> Option<String> {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..n as usize]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn is_classic_edit(hwnd: HWND) -> bool {
    let cls = window_class(hwnd).to_ascii_lowercase();
    cls == "edit" || cls.starts_with("richedit")
}

/// Returns `Some(true)` if masked/password, `Some(false)` if affirmatively non-password,
/// or `None` if status could not be checked (e.g. timed out or non-classic without UIA).
fn classic_edit_secure_state(hwnd: HWND) -> Option<bool> {
    if hwnd.is_null() || !is_classic_edit(hwnd) {
        return None;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
    if (style & ES_PASSWORD) != 0 {
        return Some(true);
    }
    let ch = send_message_bounded(hwnd, EM_GETPASSWORDCHAR, 0, 0)?;
    Some(ch != 0)
}

fn read_edit_text(hwnd: HWND) -> Option<String> {
    if classic_edit_secure_state(hwnd) != Some(false) {
        return None;
    }
    let len = send_message_bounded(hwnd, WM_GETTEXTLENGTH, 0, 0)?;
    if len < 0 || len > 4 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = send_message_bounded(
        hwnd,
        WM_GETTEXT,
        buf.len(),
        buf.as_mut_ptr() as isize,
    )?;
    if copied < 0 || copied as usize > buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..copied as usize]))
}

fn read_edit_selection(hwnd: HWND) -> Option<(i64, i64)> {
    if classic_edit_secure_state(hwnd) != Some(false) {
        return None;
    }
    let mut start: u32 = 0;
    let mut end: u32 = 0;
    send_message_bounded(
        hwnd,
        EM_GETSEL,
        &mut start as *mut u32 as usize,
        &mut end as *mut u32 as isize,
    )?;
    if end < start {
        return None;
    }
    Some((start as i64, (end - start) as i64))
}

#[derive(Clone)]
pub struct CapturedTarget {
    pub info: TargetRef,
    pub hwnd: isize,
    pub focus_hwnd: isize,
    pub caret: Option<(isize, (i32, i32, i32, i32))>,
    pub classic_edit: bool,
    pub uia: Option<WindowsUiaGate>,
    pub verifiable_nonsecure: bool,
}

fn rect_tuple(r: &RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

fn gui_thread_focus(thread_id: u32) -> Option<(HWND, Option<(isize, (i32, i32, i32, i32))>)> {
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    let ok = unsafe { GetGUIThreadInfo(thread_id, &mut info) };
    if ok == 0 {
        return None;
    }
    let caret = if !info.hwndCaret.is_null() {
        Some((info.hwndCaret as isize, rect_tuple(&info.rcCaret)))
    } else {
        None
    };
    Some((info.hwndFocus, caret))
}

pub fn capture_target() -> Option<CapturedTarget> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    let (focus_hwnd, caret) = gui_thread_focus(thread_id).unwrap_or((hwnd, None));
    let caret_matches_focus = caret.is_some_and(|(ch, _)| ch == focus_hwnd as isize);
    let classic = is_classic_edit(focus_hwnd);
    let classic_sec = if classic {
        classic_edit_secure_state(focus_hwnd)
    } else {
        None
    };
    let uia = probe_uia_focused().filter(|u| u.pid == pid as i32);
    let uia_sec = uia.as_ref().map(|u| u.is_password);

    let secure = classic_sec == Some(true) || uia_sec == Some(true);
    let selected_range = if classic && classic_sec == Some(false) {
        read_edit_selection(focus_hwnd)
    } else {
        uia.as_ref().and_then(|u| u.selection_range_u16)
    };

    let classic_ok = classic && classic_sec == Some(false) && uia_sec != Some(true) && selected_range.is_some();
    let uia_ok = uia
        .as_ref()
        .is_some_and(|u| windows_uia_capture_safe(u, caret_matches_focus));
    let verifiable_nonsecure = !secure && (classic_ok || uia_ok);

    let exe = process_exe_name(pid).unwrap_or_else(|| format!("pid:{pid}"));
    let app_name = window_text(hwnd).or_else(|| Some(exe.clone()));
    let element_token = if let Some(ref u) = uia {
        format!("win32:{:#x}:{:#x}:uia:{:?}", hwnd as usize, focus_hwnd as usize, u.runtime_id)
    } else {
        format!("win32:{:#x}:{:#x}", hwnd as usize, focus_hwnd as usize)
    };
    let info = TargetRef {
        app_id: exe,
        pid: pid as i32,
        app_name,
        element_token: Some(element_token),
        selected_range,
        secure,
    };
    Some(CapturedTarget {
        info,
        hwnd: hwnd as isize,
        focus_hwnd: focus_hwnd as isize,
        caret,
        classic_edit: classic,
        uia,
        verifiable_nonsecure,
    })
}

pub struct FocusCheck {
    pub change: FocusChange,
    pub secure_now: bool,
    pub accessible: bool,
    pub verifiable_field: bool,
    pub readable_baseline: bool,
}

/// Pre-paste check: requires identical foreground/focus HWND, PID, non-password, affirmative
/// writability, identical UIA RuntimeId (if captured), and unchanged caret/selection endpoints.
pub fn verify_target(before: &CapturedTarget) -> FocusCheck {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: true,
            verifiable_field: false,
            readable_baseline: false,
        };
    }
    let mut pid: u32 = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let (focus_hwnd, now_caret) = gui_thread_focus(thread_id).unwrap_or((hwnd, None));
    if hwnd as isize != before.hwnd
        || pid as i32 != before.info.pid
        || focus_hwnd as isize != before.focus_hwnd
    {
        return FocusCheck {
            change: FocusChange::TargetChanged,
            secure_now: false,
            accessible: true,
            verifiable_field: false,
            readable_baseline: false,
        };
    }

    let classic_sec = if before.classic_edit {
        classic_edit_secure_state(focus_hwnd)
    } else {
        None
    };
    let uia_now = probe_uia_focused().filter(|u| u.pid == pid as i32);
    if classic_sec == Some(true) || uia_now.as_ref().is_some_and(|u| u.is_password) {
        return FocusCheck {
            change: FocusChange::Same,
            secure_now: true,
            accessible: true,
            verifiable_field: false,
            readable_baseline: false,
        };
    }

    let mut uia_verified = false;
    if let Some(ref prev_u) = before.uia {
        let Some(ref now_u) = uia_now else {
            return FocusCheck {
                change: FocusChange::Unknown,
                secure_now: false,
                accessible: false,
                verifiable_field: false,
                readable_baseline: false,
            };
        };
        let (change, sec) = windows_uia_pre_paste_change(prev_u, now_u, before.caret, now_caret);
        if sec || change != FocusChange::Same {
            return FocusCheck {
                change,
                secure_now: sec,
                accessible: true,
                verifiable_field: false,
                readable_baseline: false,
            };
        }
        let caret_matches_focus = now_caret.is_some_and(|(ch, _)| ch == focus_hwnd as isize);
        uia_verified = windows_uia_capture_safe(now_u, caret_matches_focus);
    }

    if let (Some(prev), Some(curr)) = (before.caret, now_caret) {
        if prev != curr {
            return FocusCheck {
                change: FocusChange::CaretMoved,
                secure_now: false,
                accessible: true,
                verifiable_field: false,
                readable_baseline: false,
            };
        }
    }
    if before.classic_edit {
        let Some(now_sel) = read_edit_selection(focus_hwnd) else {
            return FocusCheck {
                change: FocusChange::Unknown,
                secure_now: false,
                accessible: true,
                verifiable_field: false,
                readable_baseline: false,
            };
        };
        if let Some(prev_sel) = before.info.selected_range {
            if prev_sel != now_sel {
                return FocusCheck {
                    change: FocusChange::CaretMoved,
                    secure_now: false,
                    accessible: true,
                    verifiable_field: false,
                    readable_baseline: false,
                };
            }
        }
    }

    let classic_verified =
        before.classic_edit && classic_sec == Some(false) && before.info.selected_range.is_some();
    let verifiable_field = before.verifiable_nonsecure && (classic_verified || uia_verified);
    let readable_baseline =
        classic_verified && read_edit_text(focus_hwnd).is_some() && before.info.selected_range.is_some();
    FocusCheck {
        change: FocusChange::Same,
        secure_now: false,
        accessible: true,
        verifiable_field,
        readable_baseline,
    }
}

/// Post-paste identity & security check: verifies the same foreground/focus HWND, PID, UIA
/// RuntimeId (when captured), and non-password state WITHOUT rejecting expected caret/value moves.
pub fn verify_same_secure_target(before: &CapturedTarget) -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return false;
    }
    let mut pid: u32 = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let (focus_hwnd, _) = gui_thread_focus(thread_id).unwrap_or((hwnd, None));
    let classic_sec = if before.classic_edit {
        classic_edit_secure_state(focus_hwnd)
    } else {
        None
    };
    let uia_now = if before.uia.is_some() {
        probe_uia_focused().filter(|u| u.pid == pid as i32)
    } else {
        None
    };
    let secure_now = (before.classic_edit && classic_sec != Some(false))
        || uia_now.as_ref().is_some_and(|u| u.is_password);
    windows_post_paste_identity_ok(
        hwnd as isize == before.hwnd,
        pid as i32 == before.info.pid,
        focus_hwnd as isize == before.focus_hwnd,
        secure_now,
        before.uia.as_ref().map(|u| u.runtime_id.as_slice()),
        uia_now.as_ref(),
    )
}

/// Read classic Edit baseline BEFORE sending paste (enforces strict caret/selection check).
pub fn observed_value_pre_paste(before: &CapturedTarget) -> Option<String> {
    let check = verify_target(before);
    if check.change != FocusChange::Same || check.secure_now || !check.verifiable_field {
        return None;
    }
    read_edit_text(before.focus_hwnd as HWND)
}

/// Read classic Edit value AFTER sending paste (checks target identity + non-secure state only,
/// allowing the expected caret/value change caused by the paste itself).
pub fn observed_value_after_paste(before: &CapturedTarget) -> Option<String> {
    if !verify_same_secure_target(before) {
        return None;
    }
    read_edit_text(before.focus_hwnd as HWND)
}

/// Write UTF-16 text to the Windows clipboard once and return `GetClipboardSequenceNumber()`.
/// Never retries blindly on failure and never auto-restores previous clipboard contents.
pub fn write_clipboard_text(text: &str) -> Result<u32, String> {
    let wide = wide_null(text);
    let byte_len = wide.len().checked_mul(2).ok_or("text too large for clipboard")?;
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return Err("Windows refused to open the clipboard".into());
        }
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err("Windows refused to clear the clipboard".into());
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            CloseClipboard();
            return Err("Could not allocate clipboard buffer".into());
        }
        let locked = GlobalLock(hmem) as *mut u16;
        if locked.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("Could not lock clipboard buffer".into());
        }
        ptr::copy_nonoverlapping(wide.as_ptr(), locked, wide.len());
        GlobalUnlock(hmem);
        if SetClipboardData(CF_UNICODETEXT as u32, hmem).is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("Windows refused the clipboard write".into());
        }
        CloseClipboard();
        Ok(GetClipboardSequenceNumber())
    }
}

pub fn clipboard_has_text(text: &str) -> bool {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) == 0 {
            return false;
        }
        if OpenClipboard(ptr::null_mut()) == 0 {
            return false;
        }
        let mut matched = false;
        let handle = GetClipboardData(CF_UNICODETEXT as u32);
        if !handle.is_null() {
            let locked = GlobalLock(handle) as *const u16;
            if !locked.is_null() {
                let mut len = 0usize;
                while *locked.add(len) != 0 {
                    len += 1;
                    if len > 8 * 1024 * 1024 {
                        break;
                    }
                }
                let actual = String::from_utf16_lossy(std::slice::from_raw_parts(locked, len));
                matched = actual == text;
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        matched
    }
}

pub fn still_owns_clipboard(expected_seq: u32, text: &str) -> bool {
    (unsafe { GetClipboardSequenceNumber() == expected_seq }) && clipboard_has_text(text)
}

fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Send one synthetic Ctrl+V pair, releasing Shift/Space first if the user's global shortcut
/// is still physically settling.
pub fn send_paste_shortcut() -> bool {
    let mut inputs: Vec<INPUT> = Vec::with_capacity(6);
    unsafe {
        if (GetAsyncKeyState(VK_SHIFT as i32) as u16) & 0x8000 != 0 {
            inputs.push(key_input(VK_SHIFT, true));
        }
        if (GetAsyncKeyState(VK_SPACE as i32) as u16) & 0x8000 != 0 {
            inputs.push(key_input(VK_SPACE, true));
        }
    }
    inputs.push(key_input(VK_CONTROL, false));
    inputs.push(key_input(VK_V, false));
    let sent1 = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    std::thread::sleep(Duration::from_millis(18));
    let ups = [key_input(VK_V, true), key_input(VK_CONTROL, true)];
    let sent2 = unsafe {
        SendInput(
            ups.len() as u32,
            ups.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    sent1 == inputs.len() as u32 && sent2 == ups.len() as u32
}

pub fn open_data_folder(path: &Path) -> Result<(), String> {
    let status = std::process::Command::new("explorer.exe")
        .arg(path)
        .status()
        .map_err(|e| format!("Could not open Explorer: {e}"))?;
    if status.success() || status.code() == Some(1) {
        Ok(())
    } else {
        Err("Could not open the local data folder".into())
    }
}

pub fn open_privacy_pane(pane: &str) -> Result<(), String> {
    let uri = match pane {
        "microphone" => "ms-settings:privacy-microphone",
        "accessibility" => "ms-settings:easeofaccess",
        "inputMonitoring" | "shortcuts" => "ms-settings:keyboard",
        other => return Err(format!("unknown settings pane: {other}")),
    };
    let op = wide_null("open");
    let target = wide_null(uri);
    let rc = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("Windows could not open Settings ({uri})"))
    }
}
