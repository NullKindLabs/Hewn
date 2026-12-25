# Cross-platform support & feature parity matrix

Afterquill preserves its native **SwiftUI + AppKit** macOS app (`apps/macos`) and offers almost the same features on **Windows (x64 NSIS)** and **Linux (amd64 AppImage & `.deb`)** through the shared Tauri 2 + React shell (`apps/desktop`) backed by the same Rust core and runtime (`crates/hewn-core`, `crates/hewn-runtime`). The one missing feature is *Translate draft* in Review.

Stable internal identifiers remain unchanged for compatibility across upgrades: bundle ID `dev.nullkind.hewn`, crate names (`hewn-core`, `hewn-runtime`, `hewn-cli`, `hewn-ffi`, `hewn-desktop`), and existing local data directories.

## Feature parity & verification matrix

Legend:
- **Impl**: implemented in source code on this branch.
- **Local**: verified on the local Ubuntu 26.04 x86_64 Wayland authoring host (where tools exist).
- **CI PASS**: built or tested by GitHub Actions in the CI run on commit `42cf142`, 25 December 2026.
- **CI / Device**: requires GitHub Actions runners (`macos-26`, `ubuntu-22.04`, `windows-latest`) or target hardware testing.

| Feature | macOS (`apps/macos` + Tauri) | Windows x64 (`apps/desktop`) | Linux X11 (`apps/desktop`) | Linux Wayland (`apps/desktop`) |
| --- | --- | --- | --- | --- |
| **4-step Setup wizard** (OS-aware) | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device (notes `--toggle` & clipboard fallback) |
| **Tray menu** (Open, dynamic Start/Stop/Hands-Free, History, Review, Quit) | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device | Impl · CI/Device |
| **Global press/hold + double-tap hands-free + clean tap stop + Esc** | Impl (`⌥ Option`, CGEventTap) · CI/Device | Impl (`Ctrl+Shift+Space` via global shortcut + shared `DictationGesture`) · CI/Device | Impl (`Ctrl+Shift+Space` via global shortcut + shared `DictationGesture`) · CI/Device | Partial: tries XDG `org.freedesktop.portal.GlobalShortcuts` press/release automatically (requires compositor/portal support); otherwise bind desktop shortcut to `afterquill --toggle` (launches + starts dictation if cold, toggles running instance over `0600` Unix socket), tray, or Home |
| **Voice-responsive recording indicator** (no text/completion/failure popup or auto toast) | Impl (92×36 quill, optional start sound) · CI/Device | Impl (transparent click-through non-activating Tauri window, SVG wave) · CI/Device | Impl (transparent click-through non-activating Tauri window, SVG wave) · CI/Device | Impl (compositor placement/transparency depends on GNOME/KDE/wlroots) · CI/Device |
| **Actual microphone capture** (`cpal` 16 kHz mono WAV, `0600`, max 120 s) | Impl (`AVAudioEngine` / `cpal`) · CI/Device | Impl (`cpal` incl. `I32`) · CI/Device | Impl (`cpal` incl. `I32`) · CI/Device | Impl (`cpal` incl. `I32` via PipeWire/ALSA) · CI/Device |
| **Safe target/focus validation & paste** | Impl (AX element + UTF-16 caret + baseline readback verify) · CI/Device | Impl (Win32 HWND/PID/focus/caret + `SendMessageTimeoutW` 250 ms + `ES_PASSWORD`/`EM_GETPASSWORDCHAR` + **UI Automation** `IUIAutomation` `RuntimeId`, `ControlType`, `IsPassword`, `ValuePattern`/`TextPattern`; fails closed to clipboard when uncertain; classic Edit readback → `pasted`, non-Edit verified → `unconfirmed`) · Compiles and unit tests **CI PASS**; not tried on a real PC | Impl (`x11rb` window/PID/`WM_CLASS`/`XGetInputFocus` + **AT-SPI2** over GDBus for `ROLE_PASSWORD_TEXT`, `EDITABLE`, `READ_ONLY`, `FOCUSED`, caret/selection, baseline readback; fails closed to clipboard when AT-SPI2 is absent or inconclusive — never blind XTest paste!) · Build **CI PASS**; not tried on a real desktop | OS limitation: blind paste blocked; always falls back safely to clipboard copy |
| **Clipboard fallback** (write-once, never clobbers newer clipboard) | Impl (`NSPasteboard`) · CI/Device | Impl (Win32 clipboard + `GetClipboardSequenceNumber()`) · CI/Device | Impl (`xclip` / `xsel` / `gtk::Clipboard`) · CI/Device | Impl (`wl-copy` / `wl-paste` → `gtk::Clipboard` → `xclip`/`xsel`) · CI/Device |
| **OS-enforced worker network isolation (fail closed)** | Impl (`sandbox-exec` Seatbelt `(deny network*)`) · CI/Device | Impl (zero-capability AppContainer `NullKindLabs.Afterquill.Worker` + Job Object `KILL_ON_JOB_CLOSE`) · **CI PASS** | Impl (`bwrap --unshare-net --unshare-pid --unshare-ipc --unshare-uts --die-with-parent --new-session`) · **Local PASS** | Impl (`bwrap --unshare-net --unshare-pid --unshare-ipc --unshare-uts --die-with-parent --new-session`) · **Local PASS** |
| **Packaged worker discovery** (no `PATH`/env overrides) | Impl (`Contents/Resources/resources/worker`) · CI/Device | Impl (`<exe_dir>\resources\worker`) · CI/Device | Impl (`../lib/Afterquill`, `../lib/afterquill`, `../lib/hewn-desktop`, `../share/afterquill`, `<exe_dir>`) · CI/Device | Same as Linux X11 · CI/Device |
| **Static worker build scripts** (pinned whisper.cpp v1.9.6, helper, llama.cpp b12977) | Impl (`scripts/bundle-workers.sh`) · built for the published alpha.5 | Impl (`scripts/bundle-workers-windows.ps1`, `/MT` static CRT, CPU-only) · **CI PASS** | Impl (`scripts/bundle-workers-linux.sh`, CPU-only portable x86_64) · **CI PASS** | Same as Linux X11 |
| **Local speech model install / import / verify / rollback / remove** | Impl · Runtime tests **Local PASS** | Impl · Runtime tests **CI PASS** | Impl · Runtime tests **Local PASS** | Impl · Runtime tests **Local PASS** |
| **Searchable opt-in local History** (dates, Read/Collapse, Copy, Delete, confirmed Clear all, 7-day new / Keep-all legacy) | Impl (`HistoryView`) · Core/runtime **Local PASS** | Impl (`History.tsx` + revisioned events) · Core/runtime **CI PASS** | Impl (`History.tsx` + revisioned events) · Core/runtime **Local PASS** | Impl (`History.tsx` + revisioned events) · Core/runtime **Local PASS** |
| **Graphite (default) / Petrol / Purple accents + Light / Dark / System + Reduce Motion** | Impl · CI/Device | Impl (CSS tokens + in-app Reduce Motion + OS `prefers-reduced-motion`) · CI/Device | Impl · CI/Device | Impl · CI/Device |
| **Languages (`auto` + 22 spoken languages), script switches, mutually exclusive Translate to English & Hinglish, Beta/garbled speech Review hold** | Impl (`apps/macos` + `speech_quality_warnings`) · Core/Node tests **Local PASS** | Impl (`SPOKEN_OPTIONS`, `speech_quality_warnings`, `warnings_require_review`) · Core/Node **Local PASS** | Impl · Core/Node **Local PASS** | Impl · Core/Node **Local PASS** |
| **Whisper Large for Kannada, Hindi, Tamil and Beta languages; Kannada → English through Gemma 4** (`hewn-runtime::dictation`) | Impl · tried on an M4 Pro only | Impl (same shared code) · models not tested | Impl (same shared code) · models not tested | Same as Linux X11 |
| **Offline Translate draft in Review** (between any two languages) | Impl (Gemma 4, or Apple Translation on macOS 26+) · CI/Device | **Gap:** no button in the Tauri Review yet | **Gap:** no button in the Tauri Review yet | Same as Linux X11 |
| **App overrides (incl. `outputMode` + clear back to inherit), glossary import/export** | Impl · Core/runtime **Local PASS** | Impl · Core/runtime **CI PASS** | Impl · Core/runtime **Local PASS** | Impl · Core/runtime **Local PASS** |
| **Local rewrites with Review & per-change accept/reject + sensitive flags** | Impl · Core tests **Local PASS** | Impl · Core tests **CI PASS** | Impl · Core tests **Local PASS** | Impl · Core tests **Local PASS** |
| **Default-on warm speech helper with one-time `whisper-cli` fallback** | Impl · Protocol tests **Local PASS** | Impl (AppContainer helper pipes) · CI/Device | Impl (`bwrap --unshare-pid` helper pipes) · **Local PASS** | Impl (`bwrap --unshare-pid` helper pipes) · **Local PASS** |
| **Opt-in numeric-only local latency diagnostics (`logs/latency.jsonl`) + Clear** | Impl · **Local PASS** | Impl · CI | Impl · **Local PASS** | Impl · **Local PASS** |
| **Packaging & CI** | DMG + ZIP (`macos-26`) · published for alpha.5 | NSIS `Afterquill_<v>_x64-setup.exe` (`windows-latest`) · **CI PASS** | `AppImage` + `.deb` (`ubuntu-22.04`) · **CI PASS** | Same as Linux X11 |

## Known gaps & OS-specific limitations

1. **Windows is not tried on a real PC yet:** the CI run on commit `42cf142`, 25 December 2026, passed on `windows-latest`. It compiles everything, runs the runtime and app tests (including `windows_appcontainer_denies_loopback_while_control_connects`), builds the `/MT` workers and packages the NSIS installer. Still to check on a real PC or VM: installing it, the microphone, pasting into other apps (UI Automation and classic Edit fields), and the speed and memory use of the speech and translation models.
2. **Linux X11 AT-SPI2 coverage depends on target toolkit:** Apps that do not expose AT-SPI2 `org.a11y.atspi.Text` / `EDITABLE` / `CaretOffset` (or when `org.a11y.Bus` is disabled) cannot be affirmatively verified as non-password editable fields; Afterquill **fails closed to clipboard copy** instead of sending blind XTest keystrokes.
3. **Linux Wayland global shortcut & direct paste:** Wayland compositors restrict global key listeners and cross-client synthetic paste. Afterquill attempts `org.freedesktop.portal.GlobalShortcuts` press/release automatically in a background GLib loop (works only on compositors/portals implementing v1+, e.g. KDE Plasma 6+, Hyprland, newer GNOME, and requires user approval). Where unavailable or declined, bind a desktop shortcut to `afterquill --toggle` (launches and starts dictation when cold, or toggles the running instance via `$XDG_RUNTIME_DIR/afterquill-control.sock` mode `0600`), or use the tray/Home controls. Delivery always falls back safely to clipboard copy (`wl-copy` → `gtk::Clipboard` → `xclip`/`xsel`).
4. **Linux `bubblewrap` requirement:** `.deb` declares `bubblewrap` in `Depends`. AppImage cannot bundle `bubblewrap` because unprivileged user namespace / AppArmor policy belongs to the host OS; if `bwrap` is absent, workers fail closed and the UI surfaces distro install commands (`sudo apt install bubblewrap`, `sudo dnf install bubblewrap`, `sudo pacman -S bubblewrap`).
5. **Windows non-ASCII paths & signing:** C++ worker narrow-string paths need testing under non-ASCII `%APPDATA%` usernames; preview NSIS installer and workers are unsigned (Authenticode / SmartScreen remain release gates).
6. **macOS-only PR #8 features not yet on Windows/Linux:**
   - **Translate draft in Review (`DraftTranslation.swift`)** uses the Gemma 4 model, or Apple's Translation framework on macOS 26+. The runtime function it needs (`translate_locally`) is shared, but the Tauri Review has no button for it yet. Dictation with **Translate to English**, including Kannada through Gemma 4, is implemented on every platform, but tested only on an M4 Pro.
   - **Redesigned native macOS quill/ink/paper surfaces (`DictationView.swift`, `GlassViews.swift`)** are macOS-native SwiftUI; Windows and Linux retain the cross-platform Tauri Smoked Glass UI (with Graphite/Petrol/Purple accents, Light/Dark/System, Reduce Motion, and the quiet 64×26 audio-reactive capsule).
7. **Device checks still to do:** the CI run on commit `42cf142`, 25 December 2026, built the Swift app, the NSIS installer, the AppImage and the `.deb`. No one has recorded a test of the Windows or Linux packages on a real computer. That includes the microphone, the overlay position, the shortcut and pasting.
8. **Memory:** Gemma 4 uses about 4.6 GB while it translates. With less than 12 GB of memory, and always on Windows, the speech model is unloaded first. This is not tested on a small computer.

## Windows validation checklist (must run on Windows CI / real PC)

1. (Passes in CI.) Confirm `crates/hewn-runtime` compiles with `windows-sys 0.59` and `windows_appcontainer_denies_loopback_while_control_connects` passes.
2. Run `scripts/bundle-workers-windows.ps1` and confirm `dumpbin /dependents` shows no `ggml*`, `whisper*`, `llama*`, `vcruntime*`, `msvcp*`, `vcomp*`, or `libgomp*` DLL dependencies.
3. Install and launch `Afterquill_<v>_x64-setup.exe` on a clean Windows 11 x64 VM without dev tools (confirm WebView2 bootstrapper works when needed).
4. Exercise microphone capture (`cpal`), model download/import/verify/rollback/remove, warm helper + `whisper-cli` fallback, `Ctrl+Shift+Space` hold/double-tap/tap-stop/Esc, tray menu, 64×26 capsule overlay (no focus theft, no completion popup), Notepad (classic Edit readback `pasted` receipt) vs browser/Electron (`unconfirmed` receipt), clipboard ownership change handling, and focus-change fallback.
5. Confirm AppContainer ACL grants allow reading the worker and model files while blocking network sockets, and verify non-ASCII `%APPDATA%` paths and elevated-app input handling.

## Linux runtime packages

`.deb` installs `bubblewrap` automatically via `Depends`. For AppImage (or clipboard tools on Wayland/X11):

```bash
# Ubuntu / Debian
sudo apt-get install bubblewrap wl-clipboard xclip
```
