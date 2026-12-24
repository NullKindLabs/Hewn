//! Linux platform adapter: session detection (X11 / Wayland / Headless), clipboard writes with
//! ownership checks (wl-copy / xclip / xsel / GTK3 fallback), X11 target capture & re-verification
//! via pure-Rust `x11rb` + `XTest` single Ctrl+V dispatch, honest Wayland clipboard-only fallback,
//! desktop portal/settings launchers, and local Unix-socket `--toggle` IPC for Wayland shortcuts.

#![cfg(all(unix, not(target_os = "macos")))]

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait};
use hewn_core::insertion::{FocusChange, TargetRef};
use tauri::AppHandle;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

static CLIPBOARD_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplaySession {
    X11,
    Wayland,
    Headless,
}

impl DisplaySession {
    pub fn as_str(self) -> &'static str {
        match self {
            DisplaySession::X11 => "x11",
            DisplaySession::Wayland => "wayland",
            DisplaySession::Headless => "headless",
        }
    }
}

pub fn display_session() -> DisplaySession {
    let xdg = std::env::var("XDG_SESSION_TYPE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if xdg == "wayland" || (has_wayland && xdg != "x11") {
        DisplaySession::Wayland
    } else if xdg == "x11" || has_x11 {
        DisplaySession::X11
    } else {
        DisplaySession::Headless
    }
}

pub fn command_exists(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return true;
        }
    }
    false
}

pub fn clipboard_tool_name() -> &'static str {
    match display_session() {
        DisplaySession::Wayland => {
            if command_exists("wl-copy") {
                "wl-copy"
            } else if command_exists("xclip") {
                "xclip"
            } else if command_exists("xsel") {
                "xsel"
            } else {
                "gtk"
            }
        }
        DisplaySession::X11 => {
            if command_exists("xclip") {
                "xclip"
            } else if command_exists("xsel") {
                "xsel"
            } else {
                "gtk"
            }
        }
        DisplaySession::Headless => "unavailable",
    }
}

/// Probe microphone availability without starting a full capture stream.
pub fn microphone_available() -> bool {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
        return false;
    };
    device.default_input_config().is_ok()
}

pub fn direct_paste_supported() -> bool {
    // Wayland does not allow verifying another native client's focused control/password state or
    // injecting cross-client synthetic Ctrl+V safely. Use reliable clipboard copy + Ctrl+V there.
    matches!(display_session(), DisplaySession::X11)
}

#[derive(Debug, Clone)]
pub struct CapturedTarget {
    pub info: TargetRef,
    pub active_window: u32,
    pub focus_window: u32,
}

fn x11_connect() -> Option<(RustConnection, usize)> {
    x11rb::connect(None).ok()
}

fn x11_intern(conn: &RustConnection, name: &str) -> Option<u32> {
    conn.intern_atom(false, name.as_bytes())
        .ok()?
        .reply()
        .ok()
        .map(|r| r.atom)
}

fn x11_active_window(conn: &RustConnection, root: Window) -> Option<Window> {
    let atom = x11_intern(conn, "_NET_ACTIVE_WINDOW")?;
    let reply = conn
        .get_property(false, root, atom, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let win = reply.value32()?.next()?;
    if win == 0 {
        None
    } else {
        Some(win)
    }
}

fn x11_window_pid(conn: &RustConnection, win: Window) -> Option<i32> {
    let atom = x11_intern(conn, "_NET_WM_PID")?;
    let reply = conn
        .get_property(false, win, atom, AtomEnum::CARDINAL, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let pid = reply.value32()?.next()?;
    i32::try_from(pid).ok()
}

fn x11_window_string(conn: &RustConnection, win: Window, atom_name: &str) -> Option<String> {
    let atom = x11_intern(conn, atom_name)?;
    let reply = conn
        .get_property(false, win, atom, AtomEnum::ANY, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    if reply.value.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&reply.value).trim_matches('\0').trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn x11_window_class(conn: &RustConnection, win: Window) -> Option<(String, String)> {
    let atom = x11_intern(conn, "WM_CLASS")?;
    let reply = conn
        .get_property(false, win, atom, AtomEnum::STRING, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    if reply.value.is_empty() {
        return None;
    }
    let parts: Vec<String> = reply
        .value
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).to_string())
        .collect();
    let instance = parts.first().cloned().unwrap_or_default();
    let class = parts.get(1).cloned().unwrap_or_else(|| instance.clone());
    if class.is_empty() {
        None
    } else {
        Some((class, instance))
    }
}

fn x11_input_focus(conn: &RustConnection) -> Option<Window> {
    let reply = conn.get_input_focus().ok()?.reply().ok()?;
    if reply.focus == 0 || reply.focus == 1 {
        None
    } else {
        Some(reply.focus)
    }
}

pub fn capture_target() -> Option<CapturedTarget> {
    if display_session() != DisplaySession::X11 {
        return None;
    }
    let (conn, screen_num) = x11_connect()?;
    let root = conn.setup().roots.get(screen_num)?.root;
    let active_window = x11_active_window(&conn, root)?;
    let pid = x11_window_pid(&conn, active_window).unwrap_or(0);
    if pid != 0 && pid == std::process::id() as i32 {
        return None;
    }
    let focus_window = x11_input_focus(&conn).unwrap_or(active_window);
    let (wm_class, _) = x11_window_class(&conn, active_window)
        .unwrap_or_else(|| (format!("x11:{active_window:#x}"), String::new()));
    let app_name = x11_window_string(&conn, active_window, "_NET_WM_NAME")
        .or_else(|| x11_window_string(&conn, active_window, "WM_NAME"))
        .or_else(|| Some(wm_class.clone()));
    let info = TargetRef {
        app_id: wm_class,
        pid,
        app_name,
        element_token: Some(format!("x11:{active_window:#x}:{focus_window:#x}")),
        selected_range: None,
        secure: false,
    };
    Some(CapturedTarget {
        info,
        active_window,
        focus_window,
    })
}

pub struct FocusCheck {
    pub change: FocusChange,
    pub secure_now: bool,
    pub accessible: bool,
}

/// Re-verify active X11 window, PID, WM_CLASS, and input focus window before pasting.
/// Note: X11 core protocol cannot inspect toolkit-internal password roles without AT-SPI2, so
/// callers treat paste as unconfirmed (and Wayland always falls back to clipboard copy).
pub fn verify_target(before: &CapturedTarget) -> FocusCheck {
    if display_session() != DisplaySession::X11 {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
        };
    }
    let Some((conn, screen_num)) = x11_connect() else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
        };
    };
    let Some(root) = conn.setup().roots.get(screen_num).map(|s| s.root) else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
        };
    };
    let Some(now_win) = x11_active_window(&conn, root) else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: true,
        };
    };
    let now_pid = x11_window_pid(&conn, now_win).unwrap_or(0);
    let now_focus = x11_input_focus(&conn).unwrap_or(now_win);
    let now_class = x11_window_class(&conn, now_win)
        .map(|(c, _)| c)
        .unwrap_or_else(|| format!("x11:{now_win:#x}"));
    if now_win != before.active_window
        || now_pid != before.info.pid
        || now_class != before.info.app_id
        || now_focus != before.focus_window
    {
        return FocusCheck {
            change: FocusChange::TargetChanged,
            secure_now: false,
            accessible: true,
        };
    }
    FocusCheck {
        change: FocusChange::Same,
        secure_now: false,
        accessible: true,
    }
}

fn spawn_clipboard_writer(cmd: &str, args: &[&str], text: &str) -> Result<(), String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{cmd} failed to start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("{cmd} write failed: {e}"))?;
    }
    let status = child.wait().map_err(|e| format!("{cmd} wait failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{cmd} exited with {status}"))
    }
}

fn read_clipboard_cmd(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn gtk_write_clipboard(app: &AppHandle, text: &str) -> Result<(), String> {
    let owned = text.to_string();
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
    app.run_on_main_thread(move || {
        let cb = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
        cb.set_text(&owned);
        cb.store();
        let _ = tx.send(Ok(()));
    })
    .map_err(|e| format!("GTK clipboard dispatch failed: {e}"))?;
    rx.recv_timeout(Duration::from_secs(2))
        .map_err(|_| "GTK clipboard write timed out".to_string())?
}

fn gtk_read_clipboard(app: &AppHandle) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Option<String>>(1);
    app.run_on_main_thread(move || {
        let cb = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
        let text = cb.wait_for_text().map(|g| g.to_string());
        let _ = tx.send(text);
    })
    .ok()?;
    rx.recv_timeout(Duration::from_secs(2)).ok().flatten()
}

/// Write plain text to the clipboard once and return a local monotonic sequence counter.
/// Never retries blindly on failure and never auto-restores previous clipboard contents.
pub fn write_clipboard_text(app: &AppHandle, text: &str) -> Result<u64, String> {
    let session = display_session();
    let result = match session {
        DisplaySession::Wayland => {
            if command_exists("wl-copy") {
                spawn_clipboard_writer("wl-copy", &[], text)
            } else {
                gtk_write_clipboard(app, text).or_else(|_| {
                    if command_exists("xclip") {
                        spawn_clipboard_writer("xclip", &["-selection", "clipboard"], text)
                    } else if command_exists("xsel") {
                        spawn_clipboard_writer("xsel", &["--clipboard", "--input"], text)
                    } else {
                        Err("No Wayland/X11 clipboard helper available (install wl-clipboard or xclip).".into())
                    }
                })
            }
        }
        DisplaySession::X11 => {
            if command_exists("xclip") {
                spawn_clipboard_writer("xclip", &["-selection", "clipboard"], text)
            } else if command_exists("xsel") {
                spawn_clipboard_writer("xsel", &["--clipboard", "--input"], text)
            } else {
                gtk_write_clipboard(app, text)
            }
        }
        DisplaySession::Headless => Err("No display session is available for clipboard access.".into()),
    };
    result?;
    Ok(CLIPBOARD_SEQ.fetch_add(1, Ordering::SeqCst) + 1)
}

pub fn read_clipboard_text(app: &AppHandle) -> Option<String> {
    match display_session() {
        DisplaySession::Wayland => {
            if command_exists("wl-paste") {
                read_clipboard_cmd("wl-paste", &["--no-newline"])
            } else {
                gtk_read_clipboard(app).or_else(|| {
                    command_exists("xclip")
                        .then(|| read_clipboard_cmd("xclip", &["-selection", "clipboard", "-o"]))
                        .flatten()
                })
            }
        }
        DisplaySession::X11 => {
            if command_exists("xclip") {
                read_clipboard_cmd("xclip", &["-selection", "clipboard", "-o"])
            } else if command_exists("xsel") {
                read_clipboard_cmd("xsel", &["--clipboard", "--output"])
            } else {
                gtk_read_clipboard(app)
            }
        }
        DisplaySession::Headless => None,
    }
}

pub fn still_owns_clipboard(app: &AppHandle, expected_seq: u64, text: &str) -> bool {
    if CLIPBOARD_SEQ.load(Ordering::SeqCst) != expected_seq {
        return false;
    }
    clipboard_has_text(app, text)
}

pub fn clipboard_has_text(app: &AppHandle, text: &str) -> bool {
    match read_clipboard_text(app) {
        Some(actual) => actual == text,
        None => false,
    }
}

/// Dispatch one synthetic Ctrl+V on X11 via XTest, releasing lingering Shift/Space first.
/// Never called on Wayland.
pub fn send_paste_shortcut() -> bool {
    if display_session() != DisplaySession::X11 {
        return false;
    }
    let Some((conn, screen_num)) = x11_connect() else {
        return false;
    };
    let Some(root) = conn.setup().roots.get(screen_num).map(|s| s.root) else {
        return false;
    };
    // Resolve X11 keycodes dynamically from keysyms (works across layouts when mapped).
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(min_kc).saturating_add(1);
    let Ok(mapping) = conn.get_keyboard_mapping(min_kc, count).ok().and_then(|c| c.reply().ok()).ok_or(()) else {
        return false;
    };
    let per_key = mapping.keysyms_per_keycode as usize;
    if per_key == 0 {
        return false;
    }
    let find_keycode = |target_syms: &[u32]| -> Option<u8> {
        for (idx, chunk) in mapping.keysyms.chunks(per_key).enumerate() {
            if chunk.iter().any(|sym| target_syms.contains(sym)) {
                return Some(min_kc.saturating_add(idx as u8));
            }
        }
        None
    };
    // X11 keysyms: Control_L=0xffe3, Shift_L=0xffe1, Shift_R=0xffe2, space=0x0020, v=0x0076, V=0x0056.
    let (Some(ctrl_kc), Some(v_kc)) = (find_keycode(&[0xffe3]), find_keycode(&[0x0076, 0x0056])) else {
        return false;
    };
    const KEY_PRESS: u8 = 2;
    const KEY_RELEASE: u8 = 3;
    let fake = |kind: u8, detail: u8| -> bool {
        conn.xtest_fake_input(kind, detail, 0, root, 0, 0, 0).is_ok()
    };
    // Release Shift/Space if held by the Ctrl+Shift+Space shortcut so target receives clean Ctrl+V.
    for syms in [&[0xffe1u32, 0xffe2][..], &[0x0020][..]] {
        if let Some(kc) = find_keycode(syms) {
            let _ = fake(KEY_RELEASE, kc);
        }
    }
    let ok = fake(KEY_PRESS, ctrl_kc)
        && fake(KEY_PRESS, v_kc)
        && conn.flush().is_ok();
    std::thread::sleep(Duration::from_millis(18));
    let ok2 = fake(KEY_RELEASE, v_kc)
        && fake(KEY_RELEASE, ctrl_kc)
        && conn.flush().is_ok();
    ok && ok2
}

pub fn open_data_folder(path: &Path) -> Result<(), String> {
    let status = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not run xdg-open: {e}"))?
        .wait()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not open the local data folder".into())
    }
}

pub fn open_privacy_pane(pane: &str) -> Result<(), String> {
    let candidates: &[(&str, &[&str])] = match pane {
        "microphone" => &[
            ("gnome-control-center", &["sound"]),
            ("systemsettings", &["kcm_pulseaudio"]),
            ("pavucontrol", &[]),
        ],
        "accessibility" => &[
            ("gnome-control-center", &["universal-access"]),
            ("systemsettings", &["kcm_access"]),
        ],
        "inputMonitoring" | "shortcuts" => &[
            ("gnome-control-center", &["keyboard"]),
            ("systemsettings", &["kcm_keys"]),
        ],
        other => return Err(format!("unknown settings pane: {other}")),
    };
    for (bin, args) in candidates {
        if command_exists(bin) {
            Command::new(bin)
                .args(*args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Could not open {bin}: {e}"))?;
            return Ok(());
        }
    }
    Err("No compatible desktop settings app was found. Open your desktop's Sound or Keyboard settings manually.".into())
}

/// Private per-user Unix domain socket path for `afterquill --toggle` (useful on Wayland where
/// global shortcuts can be bound in GNOME/KDE Settings to run `hewn-desktop --toggle`).
pub fn control_socket_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
    Some(runtime.join("afterquill-control.sock"))
}

pub fn send_toggle_to_running_instance() -> bool {
    let Some(path) = control_socket_path() else {
        return false;
    };
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    stream.write_all(b"toggle\n").is_ok()
}

pub fn spawn_control_listener<F>(on_toggle: F)
where
    F: Fn() + Send + 'static,
{
    let Some(path) = control_socket_path() else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    let _ = std::thread::Builder::new()
        .name("hewn-control-sock".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = stream;
                let mut buf = [0u8; 32];
                if let Ok(n) = reader.read(&mut buf) {
                    if buf[..n].starts_with(b"toggle") {
                        on_toggle();
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_session_and_clipboard_tool_report_known_values() {
        let s = display_session();
        assert!(matches!(s, DisplaySession::X11 | DisplaySession::Wayland | DisplaySession::Headless));
        let tool = clipboard_tool_name();
        assert!(["wl-copy", "xclip", "xsel", "gtk", "unavailable"].contains(&tool));
    }

    #[test]
    fn wayland_never_claims_direct_paste_support() {
        if display_session() == DisplaySession::Wayland {
            assert!(!direct_paste_supported());
            assert!(capture_target().is_none());
        }
    }
}
