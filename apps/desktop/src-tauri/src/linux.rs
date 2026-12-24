//! Linux platform adapter:
//! - Session detection (X11 / Wayland / Headless)
//! - Clipboard writes with local monotonic sequence + readback ownership checks
//!   (wl-copy / xclip / xsel / GTK3 fallback; never retries on failure, never auto-restores)
//! - X11 target capture & re-verification combining `x11rb` (`_NET_ACTIVE_WINDOW`, `_NET_WM_PID`,
//!   `WM_CLASS`, `XGetInputFocus`) with **AT-SPI2** over GDBus (`gtk::gio`) for password role,
//!   editable/read-only state, focused object identity, caret offset, selection, and text baseline
//! - Fail-closed safety rule: never send synthetic XTest Ctrl+V unless AT-SPI2 affirmatively
//!   verifies the exact same focused, editable, non-read-only, non-password field and caret
//!   immediately before sending; otherwise fall back cleanly to clipboard copy
//! - Wayland: clipboard-only delivery (never blind keystrokes), private `0600` Unix socket
//!   `--toggle` IPC, and background `org.freedesktop.portal.GlobalShortcuts` press/release support
//!   where provided by the compositor / xdg-desktop-portal

#![cfg(all(unix, not(target_os = "macos")))]

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait};
use gtk::gio::{
    self, BusType, Cancellable, DBusCallFlags, DBusConnection, DBusConnectionFlags, DBusSignalFlags,
};
use gtk::glib::{self, prelude::ToVariant};
use hewn_core::insertion::{
    atspi_caret_valid, classify_atspi_selection, FocusChange, SelectionReadResult, TargetRef,
};
use tauri::AppHandle;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

static CLIPBOARD_SEQ: AtomicU64 = AtomicU64::new(0);
static PORTAL_TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

// Exact AT-SPI2 constants verified from /usr/include/at-spi-2.0/atspi/atspi-constants.h.
const ATSPI_ROLE_PASSWORD_TEXT: u32 = 40;
const ATSPI_STATE_EDITABLE: u32 = 7;
const ATSPI_STATE_FOCUSED: u32 = 12;
const ATSPI_STATE_READ_ONLY: u32 = 43;

const DBUS_TIMEOUT_MS: i32 = 250;
const ATSPI_MAX_NODES: usize = 200;
const ATSPI_BUDGET: Duration = Duration::from_millis(400);
const ATSPI_MAX_TEXT_BYTES: usize = 256 * 1024;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardBackend {
    WlCopy,
    Xclip,
    Xsel,
    Gtk,
    Unavailable,
}

impl ClipboardBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            ClipboardBackend::WlCopy => "wl-copy",
            ClipboardBackend::Xclip => "xclip",
            ClipboardBackend::Xsel => "xsel",
            ClipboardBackend::Gtk => "gtk",
            ClipboardBackend::Unavailable => "unavailable",
        }
    }
}

/// Choose exactly ONE clipboard backend before performing a write so a timed-out GTK main-thread
/// write is never followed by a second destructive xclip/xsel write.
pub fn select_clipboard_backend(
    session: DisplaySession,
    has_wl_copy: bool,
    has_xclip: bool,
    has_xsel: bool,
) -> ClipboardBackend {
    match session {
        DisplaySession::Wayland => {
            if has_wl_copy {
                ClipboardBackend::WlCopy
            } else {
                ClipboardBackend::Gtk
            }
        }
        DisplaySession::X11 => {
            if has_xclip {
                ClipboardBackend::Xclip
            } else if has_xsel {
                ClipboardBackend::Xsel
            } else {
                ClipboardBackend::Gtk
            }
        }
        DisplaySession::Headless => ClipboardBackend::Unavailable,
    }
}

pub fn clipboard_tool_name() -> &'static str {
    select_clipboard_backend(
        display_session(),
        command_exists("wl-copy"),
        command_exists("xclip"),
        command_exists("xsel"),
    )
    .as_str()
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
    // Wayland disallows inspecting another client's focused control/password role and safe
    // cross-client synthetic keystrokes. Use reliable clipboard copy + Ctrl+V on Wayland.
    matches!(display_session(), DisplaySession::X11)
}

// ---------------------------------------------------------------------------------------------
// AT-SPI2 focus, password, editable, caret, selection & text baseline verification over GDBus
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AtSpiObject {
    pub bus_name: String,
    pub path: String,
    pub role: u32,
    pub focused: bool,
    pub editable: bool,
    pub read_only: bool,
    pub is_password: bool,
    pub caret_offset: Option<i32>,
    pub selection: SelectionReadResult,
    pub text_baseline: Option<String>,
}

fn state_has_bit(states: &[u32], bit: u32) -> bool {
    let word = (bit / 32) as usize;
    let mask = 1u32 << (bit % 32);
    states.get(word).is_some_and(|w| (w & mask) != 0)
}

fn atspi_connect() -> Option<DBusConnection> {
    let session = gio::bus_get_sync(BusType::Session, Cancellable::NONE).ok()?;
    let reply = session
        .call_sync(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            "org.a11y.Bus",
            "GetAddress",
            None,
            None,
            DBusCallFlags::NONE,
            DBUS_TIMEOUT_MS,
            Cancellable::NONE,
        )
        .ok()?;
    let addr: String = reply.child_value(0).get()?;
    if addr.is_empty() {
        return None;
    }
    DBusConnection::for_address_sync(
        &addr,
        DBusConnectionFlags::AUTHENTICATION_CLIENT | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        Cancellable::NONE,
    )
    .ok()
}

fn atspi_bus_pid(conn: &DBusConnection, bus_name: &str) -> Option<u32> {
    let params = (bus_name,).to_variant();
    let reply = conn
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            Some(&params),
            None,
            DBusCallFlags::NONE,
            DBUS_TIMEOUT_MS,
            Cancellable::NONE,
        )
        .ok()?;
    reply.child_value(0).get::<u32>()
}

fn atspi_get_children(conn: &DBusConnection, bus_name: &str, path: &str) -> Vec<(String, String)> {
    let Ok(reply) = conn.call_sync(
        Some(bus_name),
        path,
        "org.a11y.atspi.Accessible",
        "GetChildren",
        None,
        None,
        DBusCallFlags::NONE,
        DBUS_TIMEOUT_MS,
        Cancellable::NONE,
    ) else {
        return Vec::new();
    };
    reply
        .child_value(0)
        .get::<Vec<(String, glib::variant::ObjectPath)>>()
        .map(|items| {
            items
                .into_iter()
                .map(|(b, p)| (b, p.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn atspi_get_states(conn: &DBusConnection, bus_name: &str, path: &str) -> Option<Vec<u32>> {
    let reply = conn
        .call_sync(
            Some(bus_name),
            path,
            "org.a11y.atspi.Accessible",
            "GetState",
            None,
            None,
            DBusCallFlags::NONE,
            DBUS_TIMEOUT_MS,
            Cancellable::NONE,
        )
        .ok()?;
    reply.child_value(0).get::<Vec<u32>>()
}

fn atspi_get_role(conn: &DBusConnection, bus_name: &str, path: &str) -> Option<u32> {
    let reply = conn
        .call_sync(
            Some(bus_name),
            path,
            "org.a11y.atspi.Accessible",
            "GetRole",
            None,
            None,
            DBusCallFlags::NONE,
            DBUS_TIMEOUT_MS,
            Cancellable::NONE,
        )
        .ok()?;
    reply.child_value(0).get::<u32>()
}

fn atspi_get_interfaces(conn: &DBusConnection, bus_name: &str, path: &str) -> Vec<String> {
    let Ok(reply) = conn.call_sync(
        Some(bus_name),
        path,
        "org.a11y.atspi.Accessible",
        "GetInterfaces",
        None,
        None,
        DBusCallFlags::NONE,
        DBUS_TIMEOUT_MS,
        Cancellable::NONE,
    ) else {
        return Vec::new();
    };
    reply.child_value(0).get::<Vec<String>>().unwrap_or_default()
}

fn atspi_get_prop_i32(conn: &DBusConnection, bus_name: &str, path: &str, iface: &str, prop: &str) -> Option<i32> {
    let params = (iface, prop).to_variant();
    let reply = conn
        .call_sync(
            Some(bus_name),
            path,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&params),
            None,
            DBusCallFlags::NONE,
            DBUS_TIMEOUT_MS,
            Cancellable::NONE,
        )
        .ok()?;
    let inner = reply.child_value(0);
    let unboxed = if inner.is_container() && inner.n_children() == 1 {
        inner.child_value(0)
    } else {
        inner
    };
    unboxed.get::<i32>()
}

fn atspi_read_object(conn: &DBusConnection, bus_name: &str, path: &str, read_baseline: bool) -> Option<AtSpiObject> {
    let states = atspi_get_states(conn, bus_name, path)?;
    let role = atspi_get_role(conn, bus_name, path)?;
    let focused = state_has_bit(&states, ATSPI_STATE_FOCUSED);
    let editable = state_has_bit(&states, ATSPI_STATE_EDITABLE);
    let read_only = state_has_bit(&states, ATSPI_STATE_READ_ONLY);
    let is_password = role == ATSPI_ROLE_PASSWORD_TEXT;

    let mut caret_offset = None;
    let mut selection = SelectionReadResult::Invalid;
    let mut text_baseline = None;

    if !is_password {
        let ifaces = atspi_get_interfaces(conn, bus_name, path);
        if ifaces.iter().any(|i| i == "org.a11y.atspi.Text") {
            caret_offset = atspi_caret_valid(atspi_get_prop_i32(
                conn,
                bus_name,
                path,
                "org.a11y.atspi.Text",
                "CaretOffset",
            ));
            let n_sel = conn
                .call_sync(
                    Some(bus_name),
                    path,
                    "org.a11y.atspi.Text",
                    "GetNSelections",
                    None,
                    None,
                    DBusCallFlags::NONE,
                    DBUS_TIMEOUT_MS,
                    Cancellable::NONE,
                )
                .ok()
                .and_then(|r| r.child_value(0).get::<i32>());
            let first_sel = if n_sel == Some(1) {
                conn.call_sync(
                    Some(bus_name),
                    path,
                    "org.a11y.atspi.Text",
                    "GetSelection",
                    Some(&(0i32,).to_variant()),
                    None,
                    DBusCallFlags::NONE,
                    DBUS_TIMEOUT_MS,
                    Cancellable::NONE,
                )
                .ok()
                .and_then(|sr| {
                    if sr.n_children() < 2 {
                        return None;
                    }
                    let s = sr.child_value(0).get::<i32>()?;
                    let e = sr.child_value(1).get::<i32>()?;
                    Some((s, e))
                })
            } else {
                None
            };
            selection = classify_atspi_selection(n_sel, first_sel);
            if read_baseline && editable && !read_only && selection != SelectionReadResult::Invalid {
                let char_count = atspi_get_prop_i32(conn, bus_name, path, "org.a11y.atspi.Text", "CharacterCount")
                    .unwrap_or(-1);
                if (0..=ATSPI_MAX_TEXT_BYTES as i32).contains(&char_count) {
                    if let Ok(tr) = conn.call_sync(
                        Some(bus_name),
                        path,
                        "org.a11y.atspi.Text",
                        "GetText",
                        Some(&(0i32, char_count).to_variant()),
                        None,
                        DBusCallFlags::NONE,
                        DBUS_TIMEOUT_MS,
                        Cancellable::NONE,
                    ) {
                        if let Some(s) = tr.child_value(0).get::<String>() {
                            if s.len() <= ATSPI_MAX_TEXT_BYTES {
                                text_baseline = Some(s);
                            }
                        }
                    }
                }
            }
        }
    }

    Some(AtSpiObject {
        bus_name: bus_name.to_string(),
        path: path.to_string(),
        role,
        focused,
        editable,
        read_only,
        is_password,
        caret_offset,
        selection,
        text_baseline,
    })
}

/// Locate the currently focused AT-SPI2 object owned by `expected_pid` within a strict node and
/// wall-clock budget. Returns `None` if AT-SPI2 is unavailable or inconclusive (fail closed!).
fn atspi_find_focused(expected_pid: i32) -> Option<AtSpiObject> {
    if expected_pid <= 0 {
        return None;
    }
    let started = Instant::now();
    let conn = atspi_connect()?;
    let apps = atspi_get_children(&conn, "org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root");
    let target_app = apps.into_iter().find(|(bus, _)| {
        if started.elapsed() >= ATSPI_BUDGET {
            return false;
        }
        atspi_bus_pid(&conn, bus) == Some(expected_pid as u32)
    })?;

    let mut queue: VecDeque<(String, String)> = VecDeque::new();
    queue.push_back(target_app);
    let mut visited = 0usize;
    while let Some((bus, path)) = queue.pop_front() {
        if visited >= ATSPI_MAX_NODES || started.elapsed() >= ATSPI_BUDGET {
            break;
        }
        visited += 1;
        if let Some(states) = atspi_get_states(&conn, &bus, &path) {
            if state_has_bit(&states, ATSPI_STATE_FOCUSED) {
                return atspi_read_object(&conn, &bus, &path, true);
            }
        }
        for child in atspi_get_children(&conn, &bus, &path) {
            if queue.len() + visited < ATSPI_MAX_NODES {
                queue.push_back(child);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// X11 window/focus helpers (paired with AT-SPI2 verification)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CapturedTarget {
    pub info: TargetRef,
    pub active_window: u32,
    pub focus_window: u32,
    pub atspi: Option<AtSpiObject>,
    /// AT-SPI2 Unicode scalar (`char`) range `[start, end)` to convert to UTF-16 against live baseline.
    pub char_range: Option<(i32, i32)>,
    pub verifiable_nonsecure: bool,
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
    let text = String::from_utf8_lossy(&reply.value)
        .trim_matches('\0')
        .trim()
        .to_string();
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

    // Query AT-SPI2 for focused field identity, password role, editable state, caret & selection.
    // Never assume secure=false when AT-SPI2 is absent or inconclusive.
    let atspi = atspi_find_focused(pid);
    let secure = atspi.as_ref().is_some_and(|a| a.is_password);
    let verifiable_nonsecure = atspi.as_ref().is_some_and(|a| {
        !a.is_password
            && a.focused
            && a.editable
            && !a.read_only
            && a.caret_offset.is_some()
            && a.selection != SelectionReadResult::Invalid
    });
    let char_range = atspi.as_ref().and_then(|a| match a.selection {
        SelectionReadResult::Single(start, end) => Some((start, end)),
        SelectionReadResult::None => a.caret_offset.map(|c| (c, c)),
        SelectionReadResult::Invalid => None,
    });
    let selected_range = match (atspi.as_ref().and_then(|a| a.text_baseline.as_deref()), char_range) {
        (Some(base), Some((s, e))) => hewn_core::insertion::atspi_char_range_to_utf16(base, s, e),
        _ => None,
    };
    let element_token = if let Some(ref a) = atspi {
        format!("x11:{active_window:#x}:{focus_window:#x}:atspi:{}:{}", a.bus_name, a.path)
    } else {
        format!("x11:{active_window:#x}:{focus_window:#x}")
    };

    let info = TargetRef {
        app_id: wm_class,
        pid,
        app_name,
        element_token: Some(element_token),
        selected_range,
        secure,
    };
    Some(CapturedTarget {
        info,
        active_window,
        focus_window,
        atspi,
        char_range,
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

/// Re-verify X11 window/PID/WM_CLASS/input focus AND AT-SPI2 focused editable non-password field
/// identity + caret/selection immediately before pasting. Fails closed to clipboard copy whenever
/// AT-SPI2 cannot affirmatively verify the field.
pub fn verify_target(before: &CapturedTarget) -> FocusCheck {
    if display_session() != DisplaySession::X11 {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
        };
    }
    let Some((conn, screen_num)) = x11_connect() else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
        };
    };
    let Some(root) = conn.setup().roots.get(screen_num).map(|s| s.root) else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
        };
    };
    let Some(now_win) = x11_active_window(&conn, root) else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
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
            verifiable_field: false,
            readable_baseline: false,
        };
    }

    let Some(ref prev_a) = before.atspi else {
        // Without an AT-SPI2 snapshot we cannot verify password role, field, or caret: fail closed.
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
        };
    };
    let Some(atspi_conn) = atspi_connect() else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
        };
    };
    let Some(now_a) = atspi_read_object(&atspi_conn, &prev_a.bus_name, &prev_a.path, true) else {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
        };
    };
    if now_a.is_password {
        return FocusCheck {
            change: FocusChange::Same,
            secure_now: true,
            accessible: true,
            verifiable_field: false,
            readable_baseline: false,
        };
    }
    if !now_a.focused || !now_a.editable || now_a.read_only || now_a.role != prev_a.role {
        return FocusCheck {
            change: FocusChange::TargetChanged,
            secure_now: false,
            accessible: true,
            verifiable_field: false,
            readable_baseline: false,
        };
    }
    if now_a.selection == SelectionReadResult::Invalid || now_a.caret_offset.is_none() {
        return FocusCheck {
            change: FocusChange::Unknown,
            secure_now: false,
            accessible: false,
            verifiable_field: false,
            readable_baseline: false,
        };
    }
    if prev_a.caret_offset != now_a.caret_offset || prev_a.selection != now_a.selection {
        return FocusCheck {
            change: FocusChange::CaretMoved,
            secure_now: false,
            accessible: true,
            verifiable_field: false,
            readable_baseline: false,
        };
    }
    let verifiable_field =
        before.verifiable_nonsecure && now_a.caret_offset.is_some() && !now_a.is_password;
    let readable_baseline = verifiable_field && now_a.text_baseline.is_some();
    FocusCheck {
        change: FocusChange::Same,
        secure_now: false,
        accessible: true,
        verifiable_field,
        readable_baseline,
    }
}

/// Pre-paste AT-SPI2 baseline read (enforces strict caret/selection check).
pub fn observed_value_pre_paste(before: &CapturedTarget) -> Option<String> {
    let check = verify_target(before);
    if check.change != FocusChange::Same || check.secure_now || !check.verifiable_field {
        return None;
    }
    let prev_a = before.atspi.as_ref()?;
    let conn = atspi_connect()?;
    let now_a = atspi_read_object(&conn, &prev_a.bus_name, &prev_a.path, true)?;
    if now_a.is_password
        || !now_a.focused
        || !now_a.editable
        || now_a.read_only
        || now_a.selection == SelectionReadResult::Invalid
    {
        return None;
    }
    now_a.text_baseline
}

/// Post-paste AT-SPI2 value read (checks same object identity and non-password/editable state
/// without rejecting expected caret/selection changes caused by the paste itself).
pub fn observed_value_after_paste(before: &CapturedTarget) -> Option<String> {
    let prev_a = before.atspi.as_ref()?;
    let conn = atspi_connect()?;
    let now_a = atspi_read_object(&conn, &prev_a.bus_name, &prev_a.path, true)?;
    if now_a.is_password
        || !now_a.focused
        || !now_a.editable
        || now_a.read_only
        || now_a.role != prev_a.role
    {
        return None;
    }
    now_a.text_baseline
}

// ---------------------------------------------------------------------------------------------
// Clipboard writes & ownership checks (single attempt; never auto-restores)
// ---------------------------------------------------------------------------------------------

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

/// Write plain text to the clipboard using ONE backend chosen before writing so a timed-out
/// GTK main-thread write is never followed by a second destructive xclip/xsel write.
/// Never auto-restores previous clipboard contents.
pub fn write_clipboard_text(app: &AppHandle, text: &str) -> Result<u64, String> {
    let backend = select_clipboard_backend(
        display_session(),
        command_exists("wl-copy"),
        command_exists("xclip"),
        command_exists("xsel"),
    );
    let result = match backend {
        ClipboardBackend::WlCopy => spawn_clipboard_writer("wl-copy", &[], text),
        ClipboardBackend::Xclip => spawn_clipboard_writer("xclip", &["-selection", "clipboard"], text),
        ClipboardBackend::Xsel => spawn_clipboard_writer("xsel", &["--clipboard", "--input"], text),
        ClipboardBackend::Gtk => gtk_write_clipboard(app, text),
        ClipboardBackend::Unavailable => {
            Err("No display session is available for clipboard access.".into())
        }
    };
    result?;
    Ok(CLIPBOARD_SEQ.fetch_add(1, Ordering::SeqCst) + 1)
}

pub fn read_clipboard_text(app: &AppHandle) -> Option<String> {
    let backend = select_clipboard_backend(
        display_session(),
        command_exists("wl-paste"),
        command_exists("xclip"),
        command_exists("xsel"),
    );
    match backend {
        ClipboardBackend::WlCopy => read_clipboard_cmd("wl-paste", &["--no-newline"]),
        ClipboardBackend::Xclip => read_clipboard_cmd("xclip", &["-selection", "clipboard", "-o"]),
        ClipboardBackend::Xsel => read_clipboard_cmd("xsel", &["--clipboard", "--output"]),
        ClipboardBackend::Gtk => gtk_read_clipboard(app),
        ClipboardBackend::Unavailable => None,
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
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(min_kc).saturating_add(1);
    let Ok(mapping) = conn
        .get_keyboard_mapping(min_kc, count)
        .ok()
        .and_then(|c| c.reply().ok())
        .ok_or(())
    else {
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
    let (Some(ctrl_kc), Some(v_kc)) = (find_keycode(&[0xffe3]), find_keycode(&[0x0076, 0x0056])) else {
        return false;
    };
    const KEY_PRESS: u8 = 2;
    const KEY_RELEASE: u8 = 3;
    let fake = |kind: u8, detail: u8| -> bool {
        conn.xtest_fake_input(kind, detail, 0, root, 0, 0, 0).is_ok()
    };
    for syms in [&[0xffe1u32, 0xffe2][..], &[0x0020][..]] {
        if let Some(kc) = find_keycode(syms) {
            let _ = fake(KEY_RELEASE, kc);
        }
    }
    let ok = fake(KEY_PRESS, ctrl_kc) && fake(KEY_PRESS, v_kc) && conn.flush().is_ok();
    std::thread::sleep(Duration::from_millis(18));
    let ok2 = fake(KEY_RELEASE, v_kc) && fake(KEY_RELEASE, ctrl_kc) && conn.flush().is_ok();
    ok && ok2
}

// ---------------------------------------------------------------------------------------------
// Wayland XDG Desktop Portal `GlobalShortcuts` (press/release when supported by compositor)
// ---------------------------------------------------------------------------------------------

fn portal_response_ok(params: &glib::Variant) -> Option<(u32, glib::Variant)> {
    let code: u32 = params.child_value(0).get()?;
    let results = params.child_value(1);
    Some((code, results))
}

fn portal_lookup_string(dict: &glib::Variant, key: &str) -> Option<String> {
    let n = dict.n_children();
    for i in 0..n {
        let entry = dict.child_value(i);
        if entry.n_children() < 2 {
            continue;
        }
        let k: Option<String> = entry.child_value(0).get();
        if k.as_deref() == Some(key) {
            let v = entry.child_value(1);
            let inner = if v.is_container() && v.n_children() == 1 {
                v.child_value(0)
            } else {
                v
            };
            return inner.get::<String>();
        }
    }
    None
}

/// Attempt to register a `GlobalShortcuts` portal shortcut on Wayland in a background GLib
/// loop. Calls `on_registered(true)` only after the portal responds with success; otherwise
/// leaves `afterquill --toggle`, tray and Home controls as the documented path.
pub fn spawn_wayland_global_shortcuts<FP, FR, FReg>(on_press: FP, on_release: FR, on_registered: FReg)
where
    FP: Fn() + Send + Sync + 'static,
    FR: Fn() + Send + Sync + 'static,
    FReg: Fn(bool) + Send + Sync + 'static,
{
    if display_session() != DisplaySession::Wayland {
        on_registered(false);
        return;
    }
    let _ = std::thread::Builder::new()
        .name("afterquill-portal-shortcuts".into())
        .spawn(move || {
            let ctx = glib::MainContext::new();
            let main_loop = glib::MainLoop::new(Some(&ctx), false);
            let _ = ctx.with_thread_default(|| {
                let Ok(conn) = gio::bus_get_sync(BusType::Session, Cancellable::NONE) else {
                    on_registered(false);
                    return;
                };
            // Check that the portal advertises org.freedesktop.portal.GlobalShortcuts.
            let version_ok = conn
                .call_sync(
                    Some("org.freedesktop.portal.Desktop"),
                    "/org/freedesktop/portal/desktop",
                    "org.freedesktop.DBus.Properties",
                    "Get",
                    Some(&("org.freedesktop.portal.GlobalShortcuts", "version").to_variant()),
                    None,
                    DBusCallFlags::NONE,
                    500,
                    Cancellable::NONE,
                )
                .ok()
                .and_then(|r| {
                    let v = r.child_value(0);
                    let inner = if v.is_container() && v.n_children() == 1 {
                        v.child_value(0)
                    } else {
                        v
                    };
                    inner.get::<u32>()
                })
                .is_some_and(|v| v >= 1);
            if !version_ok {
                on_registered(false);
                return;
            }

            let tok = PORTAL_TOKEN_SEQ.fetch_add(1, Ordering::SeqCst);
            let create_token = format!("afterquill_create_{tok}");
            let session_token = format!("afterquill_session_{tok}");
            let bind_token = format!("afterquill_bind_{tok}");

            let mut create_opts = std::collections::HashMap::<&str, glib::Variant>::new();
            create_opts.insert("handle_token", create_token.to_variant());
            create_opts.insert("session_handle_token", session_token.to_variant());

            let Ok(create_reply) = conn.call_sync(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.GlobalShortcuts",
                "CreateSession",
                Some(&(create_opts,).to_variant()),
                None,
                DBusCallFlags::NONE,
                1000,
                Cancellable::NONE,
            ) else {
                on_registered(false);
                return;
            };
            let Some(req_path) = create_reply
                .child_value(0)
                .get::<glib::variant::ObjectPath>()
                .map(|p| p.to_string())
            else {
                on_registered(false);
                return;
            };

            let on_press = std::sync::Arc::new(on_press);
            let on_release = std::sync::Arc::new(on_release);
            let on_registered = std::sync::Arc::new(on_registered);

            let _act_sub = conn.signal_subscribe(
                Some("org.freedesktop.portal.Desktop"),
                Some("org.freedesktop.portal.GlobalShortcuts"),
                Some("Activated"),
                Some("/org/freedesktop/portal/desktop"),
                None,
                DBusSignalFlags::NONE,
                {
                    let on_press = on_press.clone();
                    move |_c, _s, _p, _i, _m, params| {
                        let sid: Option<String> = params.child_value(1).get();
                        if sid.as_deref() == Some("toggle-dictation") {
                            on_press();
                        }
                    }
                },
            );
            let _deact_sub = conn.signal_subscribe(
                Some("org.freedesktop.portal.Desktop"),
                Some("org.freedesktop.portal.GlobalShortcuts"),
                Some("Deactivated"),
                Some("/org/freedesktop/portal/desktop"),
                None,
                DBusSignalFlags::NONE,
                {
                    let on_release = on_release.clone();
                    move |_c, _s, _p, _i, _m, params| {
                        let sid: Option<String> = params.child_value(1).get();
                        if sid.as_deref() == Some("toggle-dictation") {
                            on_release();
                        }
                    }
                },
            );

            let loop_for_create = main_loop.clone();
            let conn_for_bind = conn.clone();
            let on_reg_create = on_registered.clone();
            let _create_sub = conn.signal_subscribe(
                Some("org.freedesktop.portal.Desktop"),
                Some("org.freedesktop.portal.Request"),
                Some("Response"),
                Some(&req_path),
                None,
                DBusSignalFlags::NONE,
                move |_c, _s, _p, _i, _m, params| {
                    let Some((code, results)) = portal_response_ok(params) else {
                        on_reg_create(false);
                        loop_for_create.quit();
                        return;
                    };
                    if code != 0 {
                        on_reg_create(false);
                        loop_for_create.quit();
                        return;
                    }
                    let Some(session_handle) = portal_lookup_string(&results, "session_handle") else {
                        on_reg_create(false);
                        loop_for_create.quit();
                        return;
                    };
                    let Ok(obj_path) = glib::variant::ObjectPath::try_from(session_handle.as_str()) else {
                        on_reg_create(false);
                        loop_for_create.quit();
                        return;
                    };
                    let mut shortcut_props = std::collections::HashMap::<&str, glib::Variant>::new();
                    shortcut_props.insert("description", "Hold to dictate or double-tap for hands-free".to_variant());
                    shortcut_props.insert("preferred_trigger", "CTRL+SHIFT+space".to_variant());
                    let shortcuts = vec![("toggle-dictation", shortcut_props)];
                    let mut bind_opts = std::collections::HashMap::<&str, glib::Variant>::new();
                    bind_opts.insert("handle_token", bind_token.to_variant());
                    let bind_res = conn_for_bind.call_sync(
                        Some("org.freedesktop.portal.Desktop"),
                        "/org/freedesktop/portal/desktop",
                        "org.freedesktop.portal.GlobalShortcuts",
                        "BindShortcuts",
                        Some(&(obj_path, shortcuts, "", bind_opts).to_variant()),
                        None,
                        DBusCallFlags::NONE,
                        1000,
                        Cancellable::NONE,
                    );
                    let Ok(bind_reply) = bind_res else {
                        on_reg_create(false);
                        loop_for_create.quit();
                        return;
                    };
                    let Some(bind_req_path) = bind_reply
                        .child_value(0)
                        .get::<glib::variant::ObjectPath>()
                        .map(|p| p.to_string())
                    else {
                        on_reg_create(false);
                        loop_for_create.quit();
                        return;
                    };
                    let loop_for_bind = loop_for_create.clone();
                    let on_reg_bind = on_reg_create.clone();
                    let _bind_sub = conn_for_bind.signal_subscribe(
                        Some("org.freedesktop.portal.Desktop"),
                        Some("org.freedesktop.portal.Request"),
                        Some("Response"),
                        Some(&bind_req_path),
                        None,
                        DBusSignalFlags::NONE,
                        move |_c2, _s2, _p2, _i2, _m2, bparams| {
                            let ok = portal_response_ok(bparams).is_some_and(|(bcode, _)| bcode == 0);
                            on_reg_bind(ok);
                            if !ok {
                                loop_for_bind.quit();
                            }
                        },
                    );
                },
            );

                main_loop.run();
            });
        });
}

// ---------------------------------------------------------------------------------------------
// Desktop launchers & private Unix socket `--toggle` IPC
// ---------------------------------------------------------------------------------------------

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

/// Private per-user Unix domain socket path for `afterquill --toggle` (used on Wayland where
/// global shortcuts can be bound in GNOME/KDE Settings to run `afterquill --toggle`).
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

    #[test]
    fn atspi_state_bits_match_system_header() {
        let focused = [1u32 << ATSPI_STATE_FOCUSED, 0u32];
        assert!(state_has_bit(&focused, ATSPI_STATE_FOCUSED));
        assert!(!state_has_bit(&focused, ATSPI_STATE_EDITABLE));
        let ro = [1u32 << ATSPI_STATE_EDITABLE, 1u32 << (ATSPI_STATE_READ_ONLY - 32)];
        assert!(state_has_bit(&ro, ATSPI_STATE_EDITABLE));
        assert!(state_has_bit(&ro, ATSPI_STATE_READ_ONLY));
    }

    #[test]
    fn clipboard_backend_selector_commits_to_single_writer_without_fallback() {
        // Wayland chooses wl-copy when available, else GTK directly — never xclip/xsel after GTK.
        assert_eq!(select_clipboard_backend(DisplaySession::Wayland, true, true, true), ClipboardBackend::WlCopy);
        assert_eq!(select_clipboard_backend(DisplaySession::Wayland, false, true, true), ClipboardBackend::Gtk);
        assert_eq!(select_clipboard_backend(DisplaySession::Wayland, false, false, false), ClipboardBackend::Gtk);
        // X11 picks one tool in priority order.
        assert_eq!(select_clipboard_backend(DisplaySession::X11, false, true, true), ClipboardBackend::Xclip);
        assert_eq!(select_clipboard_backend(DisplaySession::X11, false, false, true), ClipboardBackend::Xsel);
        assert_eq!(select_clipboard_backend(DisplaySession::X11, false, false, false), ClipboardBackend::Gtk);
        assert_eq!(select_clipboard_backend(DisplaySession::Headless, true, true, true), ClipboardBackend::Unavailable);
    }
}
