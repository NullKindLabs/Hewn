# Hewn

Offline, local-first desktop dictation by NullKind Labs. Push a shortcut, speak naturally, and Hewn places the transcript at your cursor. Speech recognition, script rendering, Hinglish/Kanglish transliteration and optional rewrites all run on the local machine. There are no hosted models, API keys, proxies, telemetry or cloud fallbacks.

This repository currently delivers the **Apple silicon macOS preview** first. Windows and Linux packaging and the multilingual speech pilot remain later milestones.

## Mac preview artifacts

No packaged app or DMG is installed on this Mac right now: local Hewn was uninstalled and native app/DMG bundling is deferred for the Smoked Glass redesign pass. After interactive checks are allowed again, rebuild locally:

```bash
npm run build:web
cd apps/desktop && npx tauri build --bundles app,dmg
```

| Expected artifact after rebuild | Path |
| --- | --- |
| App bundle | `/Users/saishwaranand/Desktop/DESKTOP/projects/nullkind/Hewn/apps/desktop/src-tauri/target/release/bundle/macos/Hewn.app` |
| Installable DMG | `/Users/saishwaranand/Desktop/DESKTOP/projects/nullkind/Hewn/apps/desktop/src-tauri/target/release/bundle/dmg/Hewn_0.1.0_aarch64.dmg` |
| Local data folder (not touched by source builds) | `/Users/saishwaranand/Library/Application Support/dev.nullkind.hewn` |

The app/DMG are ad-hoc signed (`signingIdentity: "-"`) for local use only. They are not Developer ID signed or notarized, so Gatekeeper assessment (`spctl`) rejects the bundle until it is launched locally or notarized in the later stable milestone. Model weights are **not** inside the app or DMG; a fresh install starts with no weights and shows the explicit Download / Import flow in Setup and Local models.

### Actual shortcut and behavior

- **Hold `⌘⇧Space` (Command + Shift + Space)** in any app, speak, then release. **Esc** cancels while recording or transcribing.
- Default behavior is Hex-style: clean render, **no preview, no confirmation**; the transcript is pasted once into the field that had focus when dictation started.
- The recording overlay is a separate click-through window shown with `orderFrontRegardless`; it does not become key or activate Hewn. Its Smoked Glass HUD carries a 75-particle Pixel Swarm: particles drift using local RMS amplitude only while listening, resolve into three short text rows during transcription/rendering, and form a check mark **only after a confirmed insertion**. Copy (⌘V keycaps), unconfirmed/manual fallback, error and cancellation each have distinct static or animated states, and Reduce Motion holds every state still. The swarm polls `get_audio_level` only while recording and stops entirely under Reduce Motion.
- Before recording, Hewn captures the frontmost app, focused Accessibility element and caret/selection range. Before pasting, it re-checks all three. It never pastes if the app, field or caret changed, the field is secure, Accessibility is unavailable, or rendering failed. In those cases the transcript is copied to the clipboard and the overlay/Review makes the manual `⌘V` step explicit.
- Before an automatic paste, Hewn reads the field baseline immediately before posting, computes the exact expected post-paste text in UTF-16 caret units, rejects a no-op expectation, and requires the field to equal that expected text exactly before counting the paste as confirmed. Writing the transcript to the clipboard is attempted once; if that write fails, Hewn does not retry automatically (avoiding another `clearContents`) and reports a manual-copy fallback instead. Hewn does not automatically restore the previous clipboard: macOS offers no ownership-conditioned pasteboard replace primitive, so after a confirmed paste the transcript remains on your clipboard and the receipt says so explicitly. If another app replaces the clipboard after Hewn's write, Hewn never overwrites the newer clipboard and reports that the transcript was not copied. If completion cannot be confirmed while Hewn still owns the clipboard, the transcript stays there and the overlay says to press `⌘V` only if the text did not appear. Explicit Copy in Review writes the selected text once on your request.
- The tray menu, the Home button and the `dictate` tray item provide click-driven dictation. Starting from Hewn's own window has no external target, so the finished text is copied for a manual paste.
- Local rewrites are **opt-in** (off by default, and need an installed rewrite model plus a local `llama-completion` worker). When enabled, Review always opens and nothing inserts without an explicit Insert choice. Because Review is focused when you click Insert, a review-flow Insert falls back to copying with a `⌘V` prompt instead of pasting into an unverified window.

### Permissions (macOS)

Hewn shows live Microphone and Accessibility states in Setup, Home and Privacy, with buttons to request them or open the exact System Settings pane.

- **Microphone** (`NSMicrophoneUsageDescription` is in the bundled `Info.plist`): required to record. Setup › Permissions › *Allow microphone* triggers the macOS prompt; if no prompt appears, the *Open Microphone settings* button opens Privacy & Security › Microphone.
- **Accessibility**: required to capture/verify the destination element and to send `⌘V`. Without it, Hewn still transcribes locally, copies the result, and shows the manual-paste overlay — it never pastes blindly.
- After changing permissions in System Settings, return to Hewn; status refreshes automatically every ~1.6 s and via *Re-check*.

### First run

1. Welcome → **Set up Hewn**.
2. Permissions: grant Microphone and Accessibility (or continue; each missing item stays actionable on Home).
3. Local models: download the required shared speech model (190.1 MB, MIT, `ggerganov/whisper.cpp`, SHA-256 pinned) and optionally import/download the optional rewrite model (270.6 MB, Apache-2.0, `SmolLM2-360M-Instruct-Q4_K_M`, SHA-256 pinned). Nothing downloads without pressing Download.
4. Try it: hold `⌘⇧Space` in TextEdit or any text field. Or type text on Home to exercise the real offline renderer and Review without using the microphone.

The current UI implements the approved **Smoked Glass** design from `docs/hewn-glass-concepts.html`: an ambient indigo-dusk scene, a translucent smoked-glass window, a quiet sidebar (Dictation, Languages, Local models, Settings, Setup), compact shortcut/status rows, and the inline folded-wave mark. Dark is the default; persisted **System / Light / Dark** choices remain respected before first paint, with Light rendered as Frosted Focus (light frosted glass with indigo ink). Earlier Ardia-style sketches/screenshots are kept only as a historical checkpoint under `docs/design/`.

## What is implemented

### Rust core (`crates/hewn-core`, no network access)
- Versioned global preferences (`spokenLanguage`, `hiScript`, `knScript`) plus per-app overrides that inherit unset fields; resolved once per session from the destination app.
- Deterministic offline renderer for exactly five spoken languages (Auto + English, Spanish, French, Hindi, Kannada), independent Hindi/Kannada native↔Romanized switches, protected-span detection (URLs, emails, numbers, identifiers, known names, glossary terms), source→output mappings, versioned Hindi/Kannada conversational lexicons, validation/fallback on missing packs, unsupported characters, residual script or protected-span mutation, and review warnings for ambiguous/unexpected scripts.
- Rewrite prompt builder with a 2,048-token cap including reserved output tokens, ChatML/Llama 3 prompt formats, output cleanup, and rewrite validation: token diff hunks, per-hunk accept/reject assembly, changed/added/dropped names, numbers, dates/times, URLs, emails, identifiers and protected terms, plus script violations. Rewrites always require explicit commit.
- Insertion policy: direct paste only when the original target and caret are verified; otherwise clipboard copy/manual paste. Secure fields, stale sessions and changed targets are never auto-pasted.
- Signed catalog verification (Ed25519), semantic catalog validation, glossary validation/export rules (terms and notes only).

### Runtime (`crates/hewn-runtime`)
- Atomic JSON stores for preferences, overrides, app settings, glossary and opt-in history under the local data folder.
- Content-addressed model blob store with duplicate-file dedupe, atomic record installs, previous-working-version retention and rollback, hash/size verification, garbage collection and validated user imports (whisper.cpp `ggml` `.bin`; GGUF with ChatML or Llama 3 chat template checked from GGUF metadata).
- Download service (the only network-capable module): HTTPS only, allowlisted hosts (`huggingface.co`, `*.hf.co`, `*.huggingface.co`), manual redirect checking, strict `206 Content-Range` validation, resumable `.part` downloads with HTTP Range, SHA-256 verification, cancellation, serialized single-download slot, static user-agent only, no cookies or session data. Import staging uses unique exclusive 0600 files; imports never silently replace curated active models.
- Worker supervision: short-lived `whisper-cli` / `llama-completion` child processes with cleared environments, private pipes, wall-clock deadlines, cancellation and **OS-enforced network denial** through an exec-first `/usr/bin/sandbox-exec -p "(version 1)(allow default)(deny network*)"` wrapper (no `pre_exec` hook; a missing/invalid wrapper fails closed, and a hung wrapper is bounded by the same deadline/cancel loop; non-macOS fails closed). `-l auto|en|es|fr|hi|kn`, translation disabled, local rewrite context capped at 2,048; Auto-detected language labels are parsed from worker stderr and propagated so unknown/unsupported labels route to Review, and a supported Auto label also drives script-mismatch validation.
- Local model store: cross-process file lock (`models/.store.lock`) serializes `.part` downloads, blob publishing, imports, verification, rollback, removal, record installs and GC across the CLI and desktop app.

### Desktop shell (`apps/desktop`)
- Tauri 2 + React/TypeScript. Local fonts bundled through `@fontsource`; strict CSP; no HTTP/shell plugin; all actions through typed local commands. The main macOS window uses `titleBarStyle: Overlay` + `hiddenTitle` so the folded-wave brand sits in one smoked chrome bar with the native traffic lights; the bar is a `data-tauri-drag-region` and the browser preview shows decorative dots instead.
- Native `Hewn.app` + DMG with self-contained static workers in `Contents/Resources/resources/worker`: `whisper-cli` (static ggml, embedded Metal library, Accelerate, no Homebrew dylibs/backends) and `llama-completion` (static CPU-only, Accelerate). Info.plist microphone text, global shortcut, tray icon/menu, close-to-tray, hidden click-through overlay window, native cpal microphone capture with a preallocated 120 s buffer, NSPasteboard text writes/ownership checks (no automatic clipboard restore; after a confirmed auto-paste the transcript stays on the clipboard) and Accessibility/CGEvent paste.
- Views: Setup (welcome, permissions, models, try it), Home (compact shortcut panel, Output / Speech model / Rewrites / Microphone / Accessibility status rows, typed renderer/review test path, optional local history), Settings (tab strip for Dictation, Languages, Local models, Appearance, Privacy; the sidebar links directly to Languages/Local models), Review (Original / Rendered / Rewrite, session script switches, per-hunk accept, receipt), and the non-activating recording HUD (idle, listening, transcribing/rendering/inserting, review-ready, inserted check, copied ⌘V keys, unconfirmed, error, cancelled).
- A browser-only preview adapter serves static fixtures exported from the real Rust core and is always labelled synthetic. It never performs inference, microphone capture, downloads, or clipboard access.

### CLI (`crates/hewn-cli`, binary `hewn`)
`fixtures`, `render`, `review`, `catalog keygen|sign|verify`, `models list|install|import|verify|rollback|remove`, `transcribe`, `rewrite`. Used for the feasibility spike, offline measurements and catalog signing.

## Quick commands

```bash
# Rust tests (core 58, runtime 24, CLI 0)
source "$HOME/.cargo/env" && cargo test --workspace

# Native macOS helper tests (Accessibility helpers, NSPasteboard ownership/text; test-only snapshot helpers)
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib macos::tests

# Renderer fixtures through the CLI
cargo run -q -p hewn-cli -- fixtures
cargo run -q -p hewn-cli -- render --text "भाई कल meeting है, please join at 5 PM." --hi romanized
cargo run -q -p hewn-cli -- review --rendered "Ship PR_42 at 10:30." --rewrite "Ship PR_43 at 10.30."

# Model catalog and explicit downloads (local data folder by default; --data-dir overrides)
cargo run -q -p hewn-cli -- catalog verify
cargo run -q -p hewn-cli -- models list
cargo run -q -p hewn-cli -- models install whisper-small-q5_1
cargo run -q -p hewn-cli -- transcribe --wav /path/to/16k.wav --lang en --model whisper-small-q5_1

# Frontend + app + DMG
npm install
npm run build:web
cd apps/desktop && npx tauri build --bundles app,dmg

# Release-contract tests and local directory verifier (not a publisher)
npm run test:ui
node scripts/verify-release.mjs --dir <dir> --version 0.1.0
node scripts/check-contrast.mjs
```

Rebuild the self-contained workers with `brew install cmake` then `./scripts/bundle-workers.sh`. It downloads pinned whisper.cpp v1.9.6 and llama.cpp b12977 source tarballs (SHA-256 checked), builds both statically with `GGML_BACKEND_DL=OFF` and no OpenMP (whisper with embedded Metal; llama CPU-only), relocates only `/System` + `/usr/lib` dependencies, ad-hoc signs them, and writes them to `apps/desktop/src-tauri/resources/worker`.

## Model catalog and development signing key

- Catalog envelope: `catalog/catalog.json` (schema 1, sequence 1). Ed25519 signature over canonical compact JSON of the payload. Runtime embeds the payload bytes, the public key and key id in `crates/hewn-runtime/src/catalog.rs`.
- The current key (`hewn-dev-2026`) is a **development key** stored at `catalog/keys/dev-signing-key.json` for reproducible prototype builds. It is not a production release key. Rotate it into protected CI secrets before any public release. See `catalog/README.md`.
- Curated models:
  - `whisper-small-q5_1` — `ggml-small-q5_1.bin`, 190,085,487 bytes, MIT, `ggerganov/whisper.cpp`, SHA-256 `ae85e4a9…0411bb`. One shared model serves all five languages and both script switches.
  - `smollm2-360m-instruct-q4km` — `SmolLM2-360M-Instruct-Q4_K_M.gguf`, 270,590,880 bytes, Apache-2.0, `bartowski/SmolLM2-360M-Instruct-GGUF`, SHA-256 `2fa3f013…bac9c2`. Optional rewrite model, labelled experimental.
- Language packs in the catalog expose exactly the five rows (en, es, fr, hi, kn). Hindi and Kannada mixed-script modes are labelled **experimental** until speech-pilot gates pass; deterministic rendering tests alone do not promote them.

## Verification summary

See [`docs/VERIFICATION.md`](docs/VERIFICATION.md) for exact commands, measured numbers, screenshots/paths, and the complete list of unverified gates. Highlights from this machine:

- Real local weights downloaded through the signed catalog and hash-verified: `whisper-small-q5_1` and (in the test data dir) `smollm2-360m-instruct-q4km`.
- Self-contained static workers (no Homebrew dylibs or dynamic ggml backends): whisper.cpp v1.9.6 with embedded Metal library, and llama.cpp b12977 built CPU-only; both link only `/System` and `/usr/lib`. Copied alone out of `Hewn.app` to an empty directory with `env -i` and network denied, they still transcribed and rewrote with real local weights.
- Real local transcription with the static bundled worker under `sandbox-exec` network-deny: English/Spanish/French samples transcribed; Hindi mixed English and Kannada returned wrong/garbled output (Kannada came back in Devanagari), so mixed modes stay experimental and Kannada remains a launch blocker; the renderer now forces review for unexpected scripts. Warm worker times 0.49–1.86 s on 2–4 s synthetic TTS clips (one fresh static binary paid ~7.5 s first-run Metal shader compilation), peak RSS ~541–548 MB for worker processes (not combined app+worker).
- Real local rewrite with static CPU-only llama-completion under network-deny (SmolLM2 360M): ~1.0–1.5 s, peak RSS ~521 MB, rewritten output changed/added names and numbers and the validator flagged them. A live canary test showed the worker argv contains only a 0600 temporary prompt file path (`-f …`), zero canary text in any process argv, and no leftover prompt file.
- **Smoked Glass redesign pass (current source, 2026-12-24):** frontend, overlay, theme, `tauri.conf.json` and preview harness were updated; `npm run build:web`, `node scripts/check-contrast.mjs` (62/62), `npm run test:ui`, `cargo test --workspace`, native adapter unit tests and 44 headless preview screenshots passed. **No** app/DMG was bundled, launched, installed or mounted; local Hewn was uninstalled and interactive native checks remain outstanding for Sol. Details are in `docs/VERIFICATION.md`.
- **Artifact freshness (Sol final verification pass, pre-redesign):** `Hewn.app` was rebuilt fresh at **00:47:21** (36.79 MiB; binary 18,856,192 bytes; app + both static workers **minos 11.0**, matching Info.plist `LSMinimumSystemVersion=11.0`), ad-hoc `codesign --verify --deep --strict` passes, contains only the two static workers + LICENSES (no `.dylib`), bundle worker hashes match sources, and has zero non-system worker dependencies. The existing DMG (13,075,595 bytes, SHA-256 `37195193…f309b`, built 00:06:09) is **STALE** — it predates this pass and was not rebuilt because DMG bundling mounts a disk image (disallowed). Rebuild `--bundles app,dmg` when the user is ready.
- **Worker network denial:** every inference worker is launched through the exec-first `/usr/bin/sandbox-exec` wrapper with `(deny network*)`; wrapper metadata is validated, failures fail closed with an honest error, and the normal deadline/cancel loop kills a hung wrapper (non-macOS also fails closed). No `pre_exec` hook remains. A loopback fixture test proves an unsandboxed control reaches the local server while the same `curl` and a shell through the worker runner are denied; wrapper failure/hang tests and a live static-worker canary pass.
- **Auto language metadata, paste receipt safety & Esc state reconciliation:** the static whisper worker's stderr language line is parsed and propagated; Auto + unknown or unsupported label forces Review, and a supported Auto label (e.g. `kn`) now drives script-mismatch validation so Devanagari output cannot auto-insert. Direct paste reads the field baseline immediately before posting, computes exact expected text in UTF-16 caret units, rejects no-op expectations, re-checks focus/caret and clipboard ownership before the single `⌘V`, and reports actual clipboard state truthfully; a newer clipboard from another app is never overwritten, unconfirmed delivery leaves an honest error instead of a false "Copied", and (per the final verification fix) the previous clipboard is **not restored automatically** — after a confirmed paste the transcript stays on the clipboard and receipts say so. Clipboard writes are attempted once with no automatic retry after failure; explicit user Copy is preserved. Esc registration is deferred and re-derived from current session state (Recording/Transcribing and not cancelled), never under the session lock.
- **Model-store serialization, cancelable queued downloads & temp-file hardening:** `models/.store.lock` serializes downloads/`.part`, blob publish, imports, verify/rollback/remove/record installs and GC across CLI and desktop; queued `download_file`/`fetch_catalog_model` calls poll the lock with cancellation checks so Cancel returns promptly while another process holds it; `remove_model_cmd` runs in `spawn_blocking`. WAV temp guards are armed only after exclusive 0600 creation, clean partial writes, and the caller arms its guard only after a successful write.
- **Not yet verified** (needs user readiness/permissions or later milestones): real microphone capture and TCC prompts inside `Hewn.app`, real Accessibility permission, actual `⌘⇧Space`/Esc hold-to-talk in TextEdit, live automatic paste/expected-text confirmation on a real field (including clipboard contention/no-restore behavior and explicit Copy), live Esc lifecycle/watchdog recovery with real key events, DMG rebuild/mount/install, Developer ID signing/notarization, real GitHub CI execution, Windows/Linux builds and insertion, speech-quality pilot, second imported GGUF end-to-end. See `docs/VERIFICATION.md`.

## Privacy boundary

See [`docs/PRIVACY.md`](docs/PRIVACY.md). In short: all inference and user data stay local; the download service is the only network-capable component and runs only on an explicit Download; there is no telemetry, crash upload, remote logging, proxy or configurable inference URL; audio and transcripts stay in memory except for a temporary ASR WAV that is deleted and opt-in local history.

## Repository layout

```
crates/hewn-core/       pure offline core (renderer, lexicons, diff/rewrite validation, prefs, packs, glossary, insertion policy)
crates/hewn-runtime/    settings/model store, download service, GGUF/whisper import checks, worker supervision
crates/hewn-cli/        `hewn` spike/verification CLI and catalog signing tool
catalog/                signed catalog + development signing key + provenance/license notes
apps/desktop/           Tauri 2 + React shell (Smoked Glass UI), native macOS adapter, bundled worker resources
scripts/                worker bundling, preview fixtures, screenshots, contrast, release contract verification
docs/                   verification, privacy, release, design checkpoint, archived screenshots
.github/workflows/      tag-driven release scaffold (not executed/published here)
```

## Contracts and limits

- Only English, Spanish, French, Hindi and Kannada are exposed. Translation is never requested. No meetings/API/cloud features.
- Curated weights are not bundled in installers. The bundled workers are MIT-licensed whisper.cpp and llama.cpp built statically from pinned upstream commits (no Homebrew dylibs, no dynamic ggml backend lookup). The packaged desktop app resolves workers only inside its own `Contents/Resources` tree and ignores `HEWN_*` environment variables and `PATH`; the CLI retains dev-only override discovery for verification.
- Ad-hoc signing is for local preview only. No release was published. Windows/Linux packaging, installed-build gates, clean-machine checks, upgrade tests and speech-quality pilots remain unverified.
