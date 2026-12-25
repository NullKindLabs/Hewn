# Afterquill release path and contract

Alpha prereleases are published from version tags. This document and `.github/workflows/release.yml` implement the planning contract modeled on Keyriven's release workflow: a version tag drives jobs; artifacts are aggregated and verified against an expected asset list and SHA-256 checksums; publication happens only after all required jobs pass. The product name is Afterquill; the repository path is now `NullKindLabs/afterquill` (old `NullKindLabs/Hewn` links redirect), while bundle ID `dev.nullkind.hewn`, local data paths and crate names remain stable for compatibility.

## Alpha asset list (Apple silicon + Windows + Linux preview scope)

For version `<v>` (from tag `v<v>`, e.g. tag `v0.1.0-preview.1` → version `0.1.0-preview.1`):

| Platform | Assets | Gate |
| --- | --- | --- |
| macOS | `Afterquill_<v>_aarch64.dmg`, `Afterquill_<v>_aarch64.app.zip` | Apple silicon only in alpha. Universal/Intel and Developer ID + notarization are stable gates. |
| Windows | `Afterquill_<v>_x64-setup.exe` (NSIS per-user installer with bundled static CPU-only workers; downloads WebView2 bootstrapper if absent) | The AppContainer test passes in CI. Authenticode signing, UI Automation checks on a real PC or VM, elevated-app input, clean image — stable gates. |
| Linux | `Afterquill_<v>_amd64.AppImage`, `Afterquill_<v>_amd64.deb` (`.deb` requires `bubblewrap` in `Depends`; AppImage gives install guidance when host `bubblewrap` is missing) | X11 AT-SPI2 + GNOME/KDE Wayland portal/clipboard capability matrix; clean install/launch/removal — stable gates. |
| Aggregate | `SHA256SUMS.txt` | Listed hashes must match every expected asset. |

`scripts/release-contract.mjs` defines this list, checksum parsing/generation and directory verification. `scripts/verify-release.mjs --dir <dir> --version <v>` runs the check locally; `--write-checksums` writes `SHA256SUMS.txt` for an artifact directory. The publish job must run the verifier before `gh release create` and must fail on any missing, extra, empty, tampered or unlisted file (covered by `scripts/verify-release.test.mjs`).

## Workflow contract (`.github/workflows/release.yml`)

- Trigger: push of tags matching `v*`. A manual run builds everything but does not publish. No pull-request job ever receives release credentials.
- `meta`: validates SemVer-ish tag and derives version, tag and prerelease flag.
- `build-macos`: runs on `macos-26` (arm64); installs Rust + cmake; caches/builds the static self-contained workers (`scripts/bundle-workers.sh`, including the optional warm helper, deployment target 11.0); runs `cargo test --workspace` and native macOS delivery policy tests; builds `Afterquill.app`, DMG and ZIP via `apps/macos/scripts/build-dmg.sh`; uploads macOS artifacts.
- `build-linux`: runs on `ubuntu-22.04` (amd64); installs GTK/WebKit/ALSA/X11/XTest/`bubblewrap`/`cmake` deps; runs `cargo test --workspace` (incl. live `bwrap` isolation tests); caches/builds static CPU-only workers (`scripts/bundle-workers-linux.sh`); builds frontend + Tauri tests; packages `AppImage` and `.deb` via `tauri.linux.conf.json`; verifies bundled workers inside `.deb`; stages contract filenames and uploads Linux artifacts.
- `build-windows`: runs on `windows-latest` (x64); caches/builds static `/MT` CPU-only workers (`scripts/bundle-workers-windows.ps1`); runs `cargo test --workspace` (incl. `windows_appcontainer_denies_loopback_while_control_connects`); builds frontend + Tauri tests; packages NSIS `setup.exe` via `tauri.windows.conf.json`; stages contract filename and uploads Windows artifact.
- `publish`: only after `build-macos`, `build-linux`, and `build-windows` succeed; `permissions: contents: write` only; stages all five contract filenames, writes and verifies `SHA256SUMS.txt` via `scripts/verify-release.mjs`, and creates/updates the GitHub Release. No assets are replaced after a final publication (a new tag/version is required).

Model packs and weights are **not** release assets and never go inside app installers. They are served from the signed catalog by the app's explicit download service. A maintainer signs the catalog with the `afterquill-2026` key, which stays outside the repository and CI. To rotate it, update the key id and public key in `crates/hewn-runtime/src/catalog.rs` in the same commit.

## Required pre-publish checks (from PLAN.md)

1. All required jobs green and the verifier passes on the exact aggregated assets.
2. Mount the actual DMG, extract the Windows ZIP, and test the Linux packages as distributed; clean-machine tests without dev tools.
3. Offline smoke with a pinned fixture on each OS; upgrade preserves settings and model storage.
4. Privacy release test per OS: monitor app + child processes with networking available; zero outbound attempts during idle startup, capture, transcription, transliteration, rewriting, insertion, cancellation and worker failure; repeat offline; remove each model and verify recovery UI; explicit download with synthetic canary text in the session produces only approved asset requests (including when the optional warm helper is enabled explicitly).
5. Real microphone and TextEdit/Windows/Linux insertion checks including focus theft, secure fields, clipboard contention, delayed paste, cancellation during inference and memory exhaustion; hands-free double-tap boundaries/chords and History consent/retention/delete flows.
6. Developer ID signing, hardened runtime, notarization, stable bundle id and permission persistence across upgrades (macOS); Authenticode and installer gates (Windows); X11/GNOME Wayland/KDE Wayland matrix (Linux).
7. Speech-quality pilot gates for all five languages and both script switches; mixed-script modes stay experimental until they pass.
8. Apple silicon latency benchmark evidence for the default warm helper: 30% lower warm median release-to-paste on 2–5 s speech with no p95 regression, output parity and passing resource/isolation/reliability checks. This evidence is still missing, although the helper is already on by default. The numeric diagnostics stay off by default.

## Current artifact status

Status on 25 December 2026:

- The newest published release is `v0.1.0-alpha.5`, for macOS only.
- The tag `v0.1.0-alpha.6` was not published. Its Windows and Linux jobs passed, but its macOS job was cancelled before any step ran.
- `v0.1.0-alpha.7` is planned as the first release with Windows and Linux packages.
- The CI run on commit `42cf142`, 25 December 2026, passed on macOS, Windows and Linux, including the Windows installer and both Linux packages.
- `scripts/brand-assets.test.mjs` checks the icon sources, the generated icons and the package references. Before publishing, still check signatures, Gatekeeper behavior and installation from the actual files.
