# Release path and contract (not yet executed)

No release has been published. This document and `.github/workflows/release.yml` implement the planning contract modeled on Keyriven's release workflow: a version tag drives OS jobs; artifacts are aggregated and verified against an expected asset list and SHA-256 checksums; publication happens only after all required jobs pass.

## Alpha asset list (Apple silicon + Windows + Linux preview scope)

For version `<v>` (from tag `v<v>`, e.g. tag `v0.1.0-preview.1` → version `0.1.0-preview.1`):

| Platform | Assets | Gate |
| --- | --- | --- |
| macOS | `Hewn_<v>_aarch64.dmg`, `Hewn_<v>_aarch64.app.zip` | Apple silicon only in alpha. Universal/Intel and Developer ID + notarization are stable gates. |
| Windows | `Hewn_<v>_x64_portable.zip` (bundled inference runtime; document/check WebView2 offline install) | Attestation/Authenticode, per-user installer, elevated-app input, clean image — stable gates. |
| Linux | `Hewn_<v>_amd64.AppImage`, `Hewn_<v>_amd64.deb` | X11 + GNOME/KDE Wayland insertion capability matrix; clean install/launch/removal — stable gates. |
| Aggregate | `SHA256SUMS.txt` | Listed hashes must match every expected asset. |

`scripts/release-contract.mjs` defines this list, checksum parsing/generation and directory verification. `scripts/verify-release.mjs --dir <dir> --version <v>` runs the check locally; `--write-checksums` writes `SHA256SUMS.txt` for an artifact directory. The publish job must run the verifier before `gh release create` and must fail on any missing, extra, empty, tampered or unlisted file (covered by `scripts/verify-release.test.mjs`, 5 passing tests).

## Workflow contract (`.github/workflows/release.yml`)

- Trigger: push of tags matching `v*` only; no pull-request job ever receives release credentials.
- `prepare`: validates SemVer-ish tag and derives version + prerelease flag.
- `build-macos`: runs on `macos-14` (arm64); installs Node 20 + Rust + cmake; runs `cargo test --workspace`, desktop/native unit tests (`cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib`) and release-contract tests; builds the static self-contained workers (`scripts/bundle-workers.sh`, deployment target 11.0); builds `Hewn.app` + DMG via `npx tauri build --bundles app,dmg`; zips the `.app`; uploads macOS artifacts.
- `build-windows`, `build-linux`: scaffolded jobs with deterministic fail-fast checks because their packaging/worker-bundle scripts and platform adapters are not implemented in this macOS checkpoint. They intentionally fail rather than upload incomplete or untested artifacts.
- `publish`: `needs: [prepare, build-macos, build-windows, build-linux]`, `permissions: contents: write` only; downloads all artifacts; runs the verifier; publishes a GitHub Release with `gh release create` using the verified files + `SHA256SUMS.txt`. No credentials are available to build jobs. No assets are replaced after publication (a new tag/version is required).

Model packs and weights are **not** release assets and never go inside app installers. They are served from the signed catalog by the app's explicit download service. The catalog signing key (`catalog/keys/dev-signing-key.json`) is a development key and must be rotated into protected CI secrets before any public release; the public key constant in `crates/hewn-runtime/src/catalog.rs` must be updated in the same commit.

## Required pre-publish checks (from PLAN.md)

1. All required jobs green and the verifier passes on the exact aggregated assets.
2. Mount the actual DMG, extract the Windows ZIP, and test the Linux packages as distributed; clean-machine tests without dev tools.
3. Offline smoke with a pinned fixture on each OS; upgrade preserves settings and model storage.
4. Privacy release test per OS: monitor app + child processes with networking available; zero outbound attempts during idle startup, capture, transcription, transliteration, rewriting, insertion, cancellation and worker failure; repeat offline; remove each model and verify recovery UI; explicit download with synthetic canary text in the session produces only approved asset requests.
5. Real microphone and TextEdit/Windows/Linux insertion checks including focus theft, secure fields, clipboard contention, delayed paste, cancellation during inference and memory exhaustion.
6. Developer ID signing, hardened runtime, notarization, stable bundle id and permission persistence across upgrades (macOS); Authenticode and installer gates (Windows); X11/GNOME Wayland/KDE Wayland matrix (Linux).
7. Speech-quality pilot gates for all five languages and both script switches; mixed-script modes stay experimental until they pass.

## Locally verified for the macOS preview (not a release)

- Sol final verification pass built only the app bundle (no DMG mounting or GUI per no-GUI/no-mount constraint): `npx tauri build --bundles app` produced fresh `Hewn.app` (**36.79 MiB at 00:47:21, binary 18,856,192 bytes**, including static `whisper-cli` + `llama-completion` workers, all minos 11.0 matching Info.plist). The existing `Hewn_0.1.0_aarch64.dmg` (13,075,595 bytes, SHA-256 `37195193…f309b`, 00:06:09) is **stale** and must be rebuilt with `--bundles app,dmg` when the user is ready; earlier mount/extraction checks applied only to that stale DMG.
- `codesign --verify --deep --strict` passes for the fresh ad-hoc signed app; bundled workers link only `/System` + `/usr/lib`, with no `.dylib`, LC_RPATH, Homebrew backend paths, and minos 11.0. Workers are launched through an exec-first `/usr/bin/sandbox-exec` wrapper with `(deny network*)`, validated wrapper metadata, bounded timeout/cancel, and fail-closed behavior (no `pre_exec` hook). Model-store transactions are serialized with `models/.store.lock` and queued downloads poll it with cancellation so Cancel is prompt while waiting. Automatic paste uses a single clipboard write with no retry on failure, verified direct insertion, and **no automatic clipboard restore** (the transcript stays on the clipboard; receipts and Settings copy say so; explicit user Copy preserved). Paste receipts preserve newer clipboards and reject no-op success; Esc registration is re-derived from session state; WAV guards arm only after exclusive creation. Tests in this pass: workspace 65 core + 40 runtime (1 ignored live canary passed manually in 1.02 s), desktop 13, UI 5, contrast 44/44.
- `spctl` rejects the bundle (ad-hoc, not notarized) — expected for this local preview; `docs/VERIFICATION.md` lists everything not yet verified.
