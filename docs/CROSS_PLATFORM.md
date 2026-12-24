# Cross-platform support & feature parity matrix

Afterquill preserves its native **SwiftUI + AppKit** macOS app (`apps/macos`) and ships full feature parity for **Windows (x64 NSIS)** and **Linux (amd64 AppImage & `.deb`)** through the shared Tauri 2 + React shell (`apps/desktop`) backed by the same Rust core and runtime (`crates/hewn-core`, `crates/hewn-runtime`).

Stable internal identifiers remain unchanged for compatibility across upgrades: bundle ID `dev.nullkind.hewn`, crate names (`hewn-core`, `hewn-runtime`, `hewn-cli`, `hewn-ffi`, `hewn-desktop`), and existing local data directories.

## Feature parity & verification matrix

Legend:
- **Impl**: implemented in source code on this branch.
- **Local**: verified on the local Ubuntu 26.04 x86_64 Wayland authoring host (where tools exist).
- **CI / Device**: requires GitHub Actions runners (`macos-26`, `ubuntu-22.04`, `windows-latest`) or target hardware testing.

| Feature | macOS (`apps/macos` + Tauri) | Windows x64 (`apps/desktop`) | Linux X11 (`apps/desktop`) | Linux Wayland (`apps/desktop`) |
| --- | --- | --- | --- | --- |
| **4-step Setup wizard** (OS-aware) | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device (notes `--toggle` & clipboard fallback) |
| **Tray menu** (Open, dynamic Start/Stop/Hands-Free, History, Review, Quit) | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device |
| **Global press/hold + double-tap hands-free + clean tap stop + Esc** | Impl (`⌥ Option`, CGEventTap) · pure Swift tests previously verified; CI/Device | Impl (`Ctrl+Shift+Space` via global shortcut + shared `DictationGesture`) · CI/Device | Impl (`Ctrl+Shift+Space` via global shortcut + shared `DictationGesture`) · CI/Device | OS limitation: Wayland blocks global key sniffing. Use compositor shortcut → `afterquill --toggle` (`$XDG_RUNTIME_DIR/afterquill-control.sock`, `0600`), tray, or Home |
| **Quiet 64×26 audio-reactive capsule** (no text/completion/failure popup or auto toast) | Impl (`OverlayPanel`) · CI/Device | Impl (transparent click-through non-activating Tauri window, SVG wave) · CI/Device | Impl (transparent click-through non-activating Tauri window, SVG wave) · CI/Device | Impl (compositor placement/transparency depends on GNOME/KDE/wlroots) · CI/Device |
| **Actual microphone capture** (`cpal` 16 kHz mono WAV, `0600`, max 120 s) | Impl (`AVAudioEngine` / `cpal`) · CI/Device | Impl (`cpal` incl. `I32`) · CI/Device | Impl (`cpal` incl. `I32`) · CI/Device | Impl (`cpal` incl. `I32` via PipeWire/ALSA) · CI/Device |
| **Safe target/focus validation & paste** | Impl (AX element + UTF-16 caret + baseline readback verify) · CI/Device | Impl (`GetForegroundWindow`, PID, `hwndFocus`, caret, `ES_PASSWORD`/`EM_GETPASSWORDCHAR`, classic Edit readback; non-Edit reports honest `unconfirmed`). **Gap:** no UI Automation `IsPassword` yet | Impl (`x11rb`: `_NET_ACTIVE_WINDOW`, `_NET_WM_PID`, `WM_CLASS`, `XGetInputFocus`, single `Ctrl+V` via XTest → honest `unconfirmed`). **Gap:** no AT-SPI2 password role or readback | OS limitation: blind paste blocked; always falls back safely to clipboard copy |
| **Clipboard fallback** (write-once, never clobbers newer clipboard) | Impl (`NSPasteboard`) · CI/Device | Impl (Win32 clipboard + `GetClipboardSequenceNumber()`) · CI/Device | Impl (`xclip` / `xsel` / `gtk::Clipboard`) · CI/Device | Impl (`wl-copy` / `wl-paste` → `gtk::Clipboard` → `xclip`/`xsel`) · CI/Device |
| **OS-enforced worker network isolation (fail closed)** | Impl (`sandbox-exec` Seatbelt `(deny network*)`) · CI/Device | Impl (zero-capability AppContainer `NullKindLabs.Afterquill.Worker` + Job Object `KILL_ON_JOB_CLOSE`). **Uncompiled locally** | Impl (`bwrap --unshare-net --unshare-pid --unshare-ipc --unshare-uts --die-with-parent --new-session`) · **Local PASS** | Impl (`bwrap --unshare-net --unshare-pid --unshare-ipc --unshare-uts --die-with-parent --new-session`) · **Local PASS** |
| **Packaged worker discovery** (no `PATH`/env overrides) | Impl (`Contents/Resources/resources/worker`) · CI/Device | Impl (`<exe_dir>\resources\worker`) · CI/Device | Impl (`../lib/Afterquill`, `../lib/afterquill`, `../lib/hewn-desktop`, `../share/afterquill`, `<exe_dir>`) · CI/Device | Same as Linux X11 · CI/Device |
| **Static worker build scripts** (pinned whisper.cpp v1.9.6, helper, llama.cpp b12977) | Impl (`scripts/bundle-workers.sh`) · CI/Device | Impl (`scripts/bundle-workers-windows.ps1`, `/MT` static CRT) · CI/Device | Impl (`scripts/bundle-workers-linux.sh`, CPU-only portable x86_64) · `bash -n` OK; build needs `cmake` | Same as Linux X11 |
| **Local speech model install / import / verify / rollback / remove** | Impl · Runtime tests **Local PASS** | Impl · Runtime tests CI | Impl · Runtime tests **Local PASS** | Impl · Runtime tests **Local PASS** |
| **Searchable opt-in local History** (dates, Read/Collapse, Copy, Delete, confirmed Clear all, 7-day new / Keep-all legacy) | Impl (`HistoryView`) · Core/runtime **Local PASS** | Impl (`History.tsx` + revisioned events) · Core/runtime CI | Impl (`History.tsx` + revisioned events) · Core/runtime **Local PASS** | Impl (`History.tsx` + revisioned events) · Core/runtime **Local PASS** |
| **Graphite (default) / Petrol / Purple accents + Light / Dark / System + Reduce Motion** | Impl · CI/Device | Impl (CSS tokens + in-app Reduce Motion + OS `prefers-reduced-motion`) · CI/Device | Impl · CI/Device | Impl · CI/Device |
| **Languages (`auto`, `en`, `es`, `fr`, `hi`, `kn`), script switches, mutually exclusive Translate to English & Hinglish** | Impl · Core tests **Local PASS** | Impl · Core tests CI | Impl · Core tests **Local PASS** | Impl · Core tests **Local PASS** |
| **App overrides (incl. `outputMode` + clear back to inherit), glossary import/export** | Impl · Core/runtime **Local PASS** | Impl · Core/runtime CI | Impl · Core/runtime **Local PASS** | Impl · Core/runtime **Local PASS** |
| **Local rewrites with Review & per-change accept/reject + sensitive flags** | Impl · Core tests **Local PASS** | Impl · Core tests CI | Impl · Core tests **Local PASS** | Impl · Core tests **Local PASS** |
| **Default-on warm speech helper with one-time `whisper-cli` fallback** | Impl · Protocol tests **Local PASS** | Impl (AppContainer helper pipes) · CI/Device | Impl (`bwrap --unshare-pid` helper pipes) · **Local PASS** | Impl (`bwrap --unshare-pid` helper pipes) · **Local PASS** |
| **Opt-in numeric-only local latency diagnostics (`logs/latency.jsonl`) + Clear** | Impl · **Local PASS** | Impl · CI | Impl · **Local PASS** | Impl · **Local PASS** |
| **Packaging & CI** | DMG + ZIP (`macos-26`) | NSIS `Afterquill_<v>_x64-setup.exe` (`windows-latest`) | `AppImage` + `.deb` (`ubuntu-22.04`) | `AppImage` + `.deb` (`ubuntu-22.04`) |

## Known gaps & OS-specific limitations

1. **Windows UI Automation `IsPassword` detection:** Classic Win32 `ES_PASSWORD` and `EM_GETPASSWORDCHAR` are checked before pasting, and classic Edit/RichEdit controls get full readback verification. Chromium, Electron, and WinUI password inputs are not yet inspected through UI Automation (`UIA_IsPasswordPropertyId`), so they rely on foreground/focus/caret matching until UIA support is added.
2. **Linux X11 toolkit password detection & text readback:** Core X11 exposes window/PID/`WM_CLASS`/`XGetInputFocus` but not accessibility password roles or text readback. X11 therefore sends a single `Ctrl+V` only after re-verifying the window/PID/focus tuple and honestly marks the receipt `unconfirmed`. AT-SPI2 integration is a future hardening step.
3. **Linux Wayland global shortcut & direct paste:** Wayland compositors disallow global key listeners and blind cross-app keystroke injection. Afterquill provides `afterquill --toggle` over a private `0600` Unix socket (`$XDG_RUNTIME_DIR/afterquill-control.sock`) plus tray/Home controls, and always delivers via clipboard copy fallback. Compositor support for transparent, click-through, bottom-centered overlay positioning varies across GNOME, KDE, and wlroots desktops.
4. **Windows non-ASCII paths in C++ workers:** `whisper-cli.exe` / `hewn-whisper-helper.exe` use narrow C++ file paths (`std::ifstream` / `fopen`). Test installs and data folders under non-ASCII Windows usernames during Windows validation.
5. **Windows Defender / SmartScreen / EV signing:** NSIS installer (`Afterquill_<v>_x64-setup.exe`) and worker executables are unsigned in preview builds; Authenticode signing and SmartScreen reputation are release gates.
6. **Local Linux authoring host gaps:** This environment lacked `node`, `npm`, `cmake`, `wl-clipboard`/`xclip`/`xsel`, `appimagetool`, `makensis`, and the GTK/WebKit/ALSA/X11 `-dev` packages (and `sudo -n` required an interactive password). Rust workspace tests (including live Linux `bwrap` isolation and mock helper pipe protocol tests) were run locally; TypeScript/Vite build, `node --test`, `tauri build` (`AppImage`/`.deb`/NSIS), and worker C++ builds must be verified on CI or a machine with those packages installed.

## Windows validation checklist (must run on Windows CI / real PC)

1. Confirm `crates/hewn-runtime` compiles with `windows-sys 0.59` and `windows_appcontainer_denies_loopback_while_control_connects` passes.
2. Run `scripts/bundle-workers-windows.ps1` and confirm `dumpbin /dependents` shows no `ggml*`, `whisper*`, `llama*`, `vcruntime*`, `msvcp*`, `vcomp*`, or `libgomp*` DLL dependencies.
3. Install and launch `Afterquill_<v>_x64-setup.exe` on a clean Windows 11 x64 VM without dev tools (confirm WebView2 bootstrapper works when needed).
4. Exercise microphone capture (`cpal`), model download/import/verify/rollback/remove, warm helper + `whisper-cli` fallback, `Ctrl+Shift+Space` hold/double-tap/tap-stop/Esc, tray menu, 64×26 capsule overlay (no focus theft, no completion popup), Notepad (classic Edit readback `pasted` receipt) vs browser/Electron (`unconfirmed` receipt), clipboard ownership change handling, and focus-change fallback.
5. Confirm AppContainer ACL grants allow reading the worker and model files while blocking network sockets, and verify non-ASCII `%APPDATA%` paths and elevated-app input handling.

## Recommended Linux runtime packages

```bash
# Ubuntu / Debian
sudo apt-get install bubblewrap wl-clipboard xclip
```
