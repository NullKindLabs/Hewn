// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(all(unix, not(target_os = "macos")))]
    if std::env::args().any(|a| a == "--toggle") {
        if hewn_desktop_lib::linux_send_toggle() {
            return;
        }
        // No running instance yet: launch Afterquill and begin dictation once initialized.
        hewn_desktop_lib::request_startup_toggle();
    }
    hewn_desktop_lib::run()
}
