//! Windows platform adapter: Win32 foreground window/control capture and re-verification,
//! password-style detection (`ES_PASSWORD` / `EM_GETPASSWORDCHAR`), classic Edit control readback,
//! clipboard writes with `GetClipboardSequenceNumber` ownership checks (never auto-restored,
//! never retried on failure), single `SendInput` Ctrl+V injection, microphone probe, and
//! Windows Settings / Explorer launchers.

#![cfg(target_os = "windows")]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait};
use hewn_core::insertion::{FocusChange, TargetRef};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalFree, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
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
    GetWindowThreadProcessId, SendMessageW, ES_PASSWORD, GUITHREADINFO, GWL_STYLE, SW_SHOWNORMAL,
};

const WM_GETTEXT: u32 = 0x000D;
const WM_GETTEXTLENGTH: u32 = 0x000E;
const EM_GETSEL: u32 = 0x00B0;

fn wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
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

/// Detect password-masked controls via Win32 style (`ES_PASSWORD`) and `EM_GETPASSWORDCHAR`.
fn is_secure_hwnd(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
    if is_classic_edit(hwnd) && (style & ES_PASSWORD) != 0 {
        return true;
    }
    if is_classic_edit(hwnd) {
        let ch = unsafe { SendMessageW(hwnd, EM_GETPASSWORDCHAR, 0, 0) };
        if ch != 0 {
            return true;
        }
    }
    false
}

fn read_edit_text(hwnd: HWND) -> Option<String> {
    if !is_classic_edit(hwnd) || is_secure_hwnd(hwnd) {
        return None;
    }
    let len = unsafe { SendMessageW(hwnd, WM_GETTEXTLENGTH, 0, 0) };
    if len < 0 || len > 4 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = unsafe {
        SendMessageW(
            hwnd,
            WM_GETTEXT,
            buf.len(),
            buf.as_mut_ptr() as isize,
        )
    };
    if copied < 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..copied as usize]))
}

fn read_edit_selection(hwnd: HWND) -> Option<(i64, i64)> {
    if !is_classic_edit(hwnd) {
        return None;
    }
    let mut start: u32 = 0;
    let mut end: u32 = 0;
    unsafe {
        SendMessageW(
            hwnd,
            EM_GETSEL,
            &mut start as *mut u32 as usize,
            &mut end as *mut u32 as isize,
        );
    }
    let len = end.saturating_sub(start);
    Some((start as i64, len as i64))
}

#[derive(Clone)]
pub struct CapturedTarget {
    pub info: TargetRef,
    pub hwnd: isize,
    pub focus_hwnd: isize,
    pub caret_rect: Option<(i32, i32, i32, i32)>,
}

fn rect_tuple(r: &RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

fn gui_thread_focus(thread_id: u32) -> Option<(HWND, Option<(i32, i32, i32, i32)>)> {
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    let ok = unsafe { GetGUIThreadInfo(thread_id, &mut info) };
    if ok == 0 {
        return None;
    }
    let rect = if !info.hwndCaret.is_null() {
        Some(rect_tuple(&info.rcCaret))
    } else {
        None
    };
    Some((info.hwndFocus, rect))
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
    let (focus_hwnd, caret_rect) = gui_thread_focus(thread_id).unwrap_or((hwnd, None));
    let secure = is_secure_hwnd(focus_hwnd);
    let selected_range = read_edit_selection(focus_hwnd);
    let exe = process_exe_name(pid).unwrap_or_else(|| format!("pid:{pid}"));
    let app_name = window_text(hwnd).or_else(|| Some(exe.clone()));
    let info = TargetRef {
        app_id: exe,
        pid: pid as i32,
        app_name,
        element_token: Some(format!("win32:{:#x}:{:#x}", hwnd as usize, focus_hwnd as usize)),
        selected_range,
        secure,
    };
    Some(CapturedTarget {
        info,
        hwnd: hwnd as isize,
        focus_hwnd: focus_hwnd as isize,
        caret_rect,
    })
}

pub struct FocusCheck {
    pub change: FocusChange,
    pub secure_now: bool,
    pub accessible: bool,
    pub readable_baseline: bool,
}

pub fn verify_target(before: &CapturedTarget) -> FocusCheck {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: true,
            readable_baseline: false,
        };
    }
    let mut pid: u32 = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let (focus_hwnd, now_caret) = gui_thread_focus(thread_id).unwrap_or((hwnd, None));
    let secure_now = is_secure_hwnd(focus_hwnd);
    if hwnd as isize != before.hwnd
        || pid as i32 != before.info.pid
        || focus_hwnd as isize != before.focus_hwnd
    {
        return FocusCheck {
            change: FocusChange::TargetChanged,
            secure_now,
            accessible: true,
            readable_baseline: false,
        };
    }
    if let (Some(prev), Some(curr)) = (before.caret_rect, now_caret) {
        if prev != curr {
            return FocusCheck {
                change: FocusChange::CaretMoved,
                secure_now,
                accessible: true,
                readable_baseline: false,
            };
        }
    }
    if let (Some(prev_sel), Some(now_sel)) = (before.info.selected_range, read_edit_selection(focus_hwnd)) {
        if prev_sel != now_sel {
            return FocusCheck {
                change: FocusChange::CaretMoved,
                secure_now,
                accessible: true,
                readable_baseline: false,
            };
        }
    }
    let readable_baseline = read_edit_text(focus_hwnd).is_some() && before.info.selected_range.is_some();
    FocusCheck {
        change: FocusChange::Same,
        secure_now,
        accessible: true,
        readable_baseline,
    }
}

pub fn observed_value(before: &CapturedTarget) -> Option<String> {
    let check = verify_target(before);
    if check.change != FocusChange::Same || check.secure_now {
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
    unsafe { GetClipboardSequenceNumber() == expected_seq } && clipboard_has_text(text)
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
    // Explorer returns 0 or 1 even when opening a folder successfully.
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
