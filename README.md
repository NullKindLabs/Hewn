# Afterquill

Offline, local-first desktop dictation by NullKind Labs. Push the shortcut, speak naturally, and Afterquill places the transcript at your cursor. Speech recognition, script rendering, Hinglish/Kanglish transliteration and optional rewrites all run on the local machine. There are no hosted models, API keys, proxies, telemetry or cloud fallbacks.

Afterquill is the product name adopted for this preview (the repository is now `NullKindLabs/afterquill`; old `NullKindLabs/Hewn` links redirect. Crate names, bundle ID `dev.nullkind.hewn`, local data folder and stored preferences/history/models keep their original identifiers for compatibility). The approved quill-A mark is source-identical from `apps/desktop/src-tauri/icons/afterquill-icon.svg` and `afterquill-mark.svg`; generated app/DMG/desktop icons and the menu-bar template derive from those sources.

This repository supports **macOS (Apple silicon, native SwiftUI + AppKit)**, **Windows (x64 NSIS installer, Tauri 2 + React)**, and **Linux (amd64 AppImage & `.deb`, Tauri 2 + React)** sharing the same Rust core and runtime. See [`docs/CROSS_PLATFORM.md`](docs/CROSS_PLATFORM.md) for the platform-by-feature parity matrix, OS-specific limitations (including Wayland and X11/Windows focus verification), and validation status.

## Mac preview artifacts

The Apple silicon macOS app is a **native SwiftUI + AppKit** app (`apps/macos`) linked against the shared Rust core and local runtime via a C ABI bridge (`crates/hewn-ffi`). The cross-platform Tauri 2 + React shell (`apps/desktop`) ships on Windows and Linux.

```bash
./apps/macos/Tests/run-tests.sh
./apps/macos/scripts/build-dmg.sh
```

| Artifact (`<v>` is the value of `HEWN_VERSION`) | Path |
| --- | --- |
| App bundle | `apps/macos/dist/Afterquill.app` |
| Installable DMG | `apps/macos/dist/Afterquill-<v>-macos-arm64-unsigned.dmg` |
| Zipped app | `apps/macos/dist/Afterquill-<v>-macos-arm64-unsigned.zip` |
| Checksums | `apps/macos/dist/SHA256SUMS` |
| Local data folder (preserved) | `~/Library/Application Support/dev.nullkind.hewn` |

The app/DMG are ad-hoc signed (`-`) for alpha use and are not Developer ID notarized yet. Model weights are **not** inside the app or DMG; a fresh install starts with no weights and shows the explicit Download / Import flow in Setup and Local models.

### Shortcut, hands-free and indicator

- **Hold `⌥ Option`** alone in any app, speak, then release. Option combinations (like `⌥C`) and other input cancel a pending press and pass through untouched. **Esc** cancels recording, hands-free or active transcription.
- **Double-tap `⌥ Option`** (two quick clean taps) toggles into **hands-free** recording. The first short tap is discarded without transcription or paste; the microphone is stopped during the gap; the second tap starts fresh capture and its release locks recording on. One more clean Option tap finishes and transcribes once; Esc cancels. Chords/other input do not accidentally latch or stop; monitor interruption, capture loss and the 120 s limit reset safely. Click-started sessions stay controllable from Home and the tray menu (recording dot and Stop item).
- A short sound signals that the microphone is receiving audio. Hold Option past the quick-tap interval to hear it. To silence it, turn off **Recording start sound** under **Settings › Dictation**.
- A floating quill appears while you record, even when the app is minimized. Its movement responds to your voice. Reduce Motion keeps the indicator still. It ignores clicks and disappears when recording ends.
- There is **no text, spinner, check, cross or result window**, and automatic dictation does not raise toasts. Delivery receipts, honest fallback instructions and errors stay accessible inside Afterquill (Dictation receipt/notice and Review). Explicit user actions (Copy, model operations, etc.) keep their toasts.
- Home draws a voice-responsive quill while recording; the menu bar shows a red recording dot and changes the dictation item to stop while capture is active.

### Safe delivery, clipboard and history

- Before recording, Afterquill captures the frontmost app, focused Accessibility element and caret/selection range (fresh at the second tap for hands-free). Before pasting, it re-checks all three. It never pastes if the app, field or caret changed, the field is secure, Accessibility is unavailable, or rendering failed. In those cases the transcript is copied to the clipboard and Home/Review makes the manual `⌘V` step explicit.
- Before an automatic paste, Afterquill reads the field baseline immediately before posting, computes the exact expected post-paste text in UTF-16 caret units, rejects a no-op expectation, and requires the field to equal that expected text exactly before counting the paste as confirmed. Writing the transcript to the clipboard is attempted once; if that write fails, Afterquill does not retry automatically and reports a manual-copy fallback instead. Afterquill does not automatically restore the previous clipboard: macOS offers no ownership-conditioned pasteboard replace primitive, so after a confirmed paste the transcript remains on your clipboard and the receipt says so explicitly. Explicit Copy in Review writes the selected text once on your request.
- **History** is a dedicated sidebar destination backed by the existing opt-in local store. It supports search over transcripts and source apps, newest-first date groups, expandable reading, copy, individual delete and confirmed clear-all, with helpful off/empty/no-match states. Only completed dictations are saved once: paste, clipboard fallback, hands-free and approved Review insert/copy; cancelled sessions and typed-preview tests are never saved. New opt-ins default to **7-day retention**; existing opted-in users keep all existing entries (`Keep all`) until they explicitly choose 7 days, so an upgrade never silently purges history. Turning history off deletes it. Transcript text and source app name only — audio is never saved, and nothing is written before consent or before the paste is dispatched.
- Local rewrites remain **opt-in** (off by default, and need an installed rewrite model plus a local `llama-completion` worker). When enabled, Review always opens and nothing inserts without an explicit Insert/Copy choice.

### Dictation and translation

In **Settings → Languages**, choose Auto or a spoken language. Choose **Same language** to transcribe, or **Translate to English**. For English dictation, select English and Same language.

The language picker includes English, Spanish, French, Hindi, Kannada, Bengali, Tamil, Telugu, Malayalam, Marathi, Gujarati, Punjabi, Urdu, Nepali, German, Italian, Portuguese, Japanese, Korean, Chinese, Arabic and Russian. Accuracy varies. Kannada, Bengali, Telugu, Malayalam, Marathi, Gujarati, Punjabi, Urdu and Nepali are marked **Beta**: the standard speech model fails on them or they are untested. See the [language benchmark](docs/verification/language-benchmark.md).

Two optional models in **Local models** do better:

- **Whisper Large v3** (1.08 GB) makes Kannada text usable and Hindi much more accurate. Afterquill uses it only for Kannada, Hindi, Tamil and the Beta languages. Every other language keeps the fast standard model.
- **Gemma 4 E2B** (2.84 GB, about 4.6 GB of memory while it works) translates text on your computer. With both models, Afterquill writes your Kannada down first and then translates it to English. In our test 15 of 24 spoken Kannada sentences kept their full meaning, so check the result: numbers and small words can be wrong.

We tested both models with synthetic voices only, and on an Apple M4 Pro only. They can be slow on other computers.

Review always opens first, and nothing is pasted for you, for Beta languages, text translated by Gemma, Tamil to English, Hindi to English without Whisper Large, and any transcript that looks garbled. Kannada text leaves Beta when Whisper Large is installed, so it can be pasted at your cursor. Small spelling mistakes are common, so read it. Kannada to English still always opens in Review.

What happens when something goes wrong, or a dictation is long:

- If Whisper Large fails, Afterquill tries again with the standard model. A rough text is better than no text.
- If a translation fails or is cut off, Review shows what you said and the reason. It never shows half a translation as finished.
- Long recordings in Hindi, Kannada, Bengali, Tamil, Telugu, Malayalam, Marathi, Gujarati, Punjabi and Nepali are cut at quiet points and written down piece by piece. Whisper drops words when these scripts fill one pass.
- On a computer with less than 12 GB of memory, and always on Windows, Afterquill unloads the speech model before it translates. The next dictation then starts more slowly.
- If you use your own imported speech model and no standard model, it stays in use when you add Whisper Large. Whisper Large then handles only the languages listed above.

On Mac, enable **Always review before pasting** to check every draft first. In the macOS app, choose **Translate draft** in Review to translate between any two of the 22 languages with Gemma. Without it, macOS 26 or later uses the Apple translation packs on your Mac.

### Appearance

**macOS:** **Settings › Appearance** has five color themes (**Sea Glass**, the default, plus **Graphite**, **Iris**, **Ember** and **Tide**) and four app icons (**Mint**, the default, plus **Original**, **Lagoon** and **Foam**). Mint, Lagoon and Foam take their colors from the theme. Original stays black and white. When Afterquill is in Applications, the chosen icon stays after you quit. This uses a Finder custom icon, so `codesign --verify --strict` reports extra metadata on that copy; the downloaded app passes the strict check. The **Accent** menu can follow the theme or use one of the accents below.

**Windows and Linux:** Dark (default), Light and System themes are persisted and applied live. **Settings › Appearance** also has a persisted three-way **Primary accent** picker — **Graphite** (default), **Petrol** and **Purple** — independent of Light/Dark. The approved prototype colors apply instantly to principal action buttons and the held indicator: Graphite `#191B20` / `#F1F3F6` (light) and `#F1F3F6` / `#111216` (dark); Petrol `#08636B` / `#90DCD9` (light) and `#90DCD9` / `#092B2D` (dark); Purple `#3A3282` / `#B9C7FF` (light) and `#B9C7FF` / `#171937` (dark). The indicator wave stays accent-colored (`#F1F3F6`, `#90DCD9`, `#B9C7FF`) in both appearances. Secondary, destructive/stop, and status controls keep native system semantics; standard controls keep the user's macOS accent. Long labels wrap and keyboard focus rings remain visible.

### Optional latency diagnostics and warm helper

- **Save local latency diagnostics** (Settings › Privacy, off by default) writes numeric-only JSON lines to `logs/latency.jsonl` under the local data folder: release-to-WAV, worker call, model load, inference, render, paste dispatch, confirmation and Rust phase timings, plus fixed outcome/worker labels. It never records audio, transcript text, target contents, app names or file paths. Clearing is explicit; local only.
- **Warm speech helper (experimental)** (Settings › Dictation, on by default) launches a separate network-denied helper built from the same pinned whisper.cpp source/weights/decode settings, after capture begins and off the audio/UI threads. It reuses the loaded model with fresh per-request decoding state, one active request over private pipes, invalidates on model change/removal, idle expiry (90 s), memory pressure and quit, and falls back once to the original `whisper-cli` within the original timeout budget on helper failure. Cancellation, sandbox-isolation refusals and paste are never retried. It uses the same beam search as `whisper-cli`. On an M4 Pro this adds about 20 ms to a short sentence with the standard model and 300 ms with Whisper Large. A full latency and memory benchmark is still to do.
- `python3 scripts/benchmark-dictation-latency.py` drives paired CLI/helper runs in one process and reports median/p95, cold start, parity and sampled RSS. It needs Apple silicon and installed weights. We have not published results from it yet. `hewn transcribe --helper` and `hewn benchmark` are development switches. The full app release-to-paste/confirmation split comes from the opt-in diagnostics log.

### Permissions (macOS)

Afterquill shows live Microphone and Accessibility states in Setup, Home and Privacy, with buttons to request them or open the exact System Settings pane.

- **Microphone** (`NSMicrophoneUsageDescription` is in the bundled `Info.plist`): required to record. Setup › Permissions › *Allow microphone* triggers the macOS prompt; if no prompt appears, the *Open Microphone settings* button opens Privacy & Security › Microphone.
- **Accessibility**: required to capture/verify the destination element and to send `⌘V`. Without it, Afterquill still transcribes locally, copies the result, and shows the manual-copy receipt — it never pastes blindly.
- **Input Monitoring**: required for the global Option shortcut/hands-free monitor. Option combinations pass through untouched.
- After changing permissions in System Settings, return to Afterquill; status refreshes automatically every ~1.8 s and via *Re-check*.

### First run

1. Welcome → **Set up Afterquill**.
2. Permissions: grant Microphone, Accessibility and Input Monitoring (or continue; each missing item stays actionable on Home).
3. Local models: download the required shared speech model (190.1 MB, MIT, `ggerganov/whisper.cpp`, SHA-256 pinned) and optionally import/download the optional rewrite model (270.6 MB, Apache-2.0, `SmolLM2-360M-Instruct-Q4_K_M`, SHA-256 pinned). Whisper Large (1.08 GB) and Gemma 4 (2.84 GB) are optional; see *Dictation and translation*. Nothing downloads without pressing Download.
4. Try it: hold `⌥ Option` in TextEdit or any text field, or double-tap for hands-free. Typed text on Dictation exercises the real offline renderer and Review without using the microphone.

The native app uses a voice-responsive quill, matte ink and paper surfaces, and a compact recording indicator. The React preview uses a separate visual system.

## What is implemented

### Rust core (`crates/hewn-core`, no network access)
- Versioned global preferences (`spokenLanguage`, `hiScript`, `knScript`, explicit mutually exclusive `outputMode`) plus per-app overrides that inherit unset fields; resolved once per session from the destination app.
- Versioned app settings with persisted `theme`, `accent` (Graphite/Petrol/Purple), explicit `historyRetention`, default-on `warmSpeechHelper` and opt-in `latencyDiagnostics` flags, history, rewrite and shortcut settings. Older files decode with safe defaults.
- Deterministic offline renderer for 22 spoken language choices plus Auto, independent Hindi/Kannada native↔Romanized switches, protected-span detection (URLs, emails, numbers, identifiers, known names, glossary terms), source→output mappings, versioned Hindi/Kannada conversational lexicons, validation/fallback on missing packs, unsupported characters, residual script or protected-span mutation, and review warnings for ambiguous/unexpected scripts.
- Rewrite prompt builder with a 2,048-token cap including reserved output tokens, ChatML/Llama 3 prompt formats, output cleanup, and rewrite validation: token diff hunks, per-hunk accept/reject assembly, changed/added/dropped names, numbers, dates/times, URLs, emails, identifiers and protected terms, plus script violations. Rewrites always require explicit commit.
- Insertion policy: direct paste only when the original target and caret are verified; otherwise clipboard copy/manual paste. Secure fields, stale sessions and changed targets are never auto-pasted.
- Signed catalog verification (Ed25519), semantic catalog validation, glossary validation/export rules (terms and notes only).

### Runtime (`crates/hewn-runtime`)
- The steps of one dictation (`src/dictation.rs`), shared by the macOS app and the Windows/Linux app: choose the speech model, transcribe or translate, fall back to the standard model, and translate the text with Gemma 4 when Whisper's own English is weak. `src/speech_windows.rs` cuts long recordings at quiet points.
- Atomic JSON stores for preferences, overrides, app settings, glossaries and opt-in history. History caps at 200 newest-first entries; seven-day retention for explicit new opt-ins; legacy opted-in records with no retention field keep all entries. `delete_history_entry` removes one entry and deletes the file when empty; turning history off deletes it. No audio is stored.
- Content-addressed model blob store with duplicate-file dedupe, atomic record installs, previous-working-version retention and rollback, hash/size verification, garbage collection and validated user imports (whisper.cpp `ggml` `.bin`; GGUF with ChatML or Llama 3 chat template checked from GGUF metadata).
- Download service (the only network-capable module): HTTPS only, allowlisted hosts (`huggingface.co`, `*.hf.co`, `*.huggingface.co`), manual redirect checking, strict `206 Content-Range` validation, resumable `.part` downloads with HTTP Range, SHA-256 verification, cancellation, serialized single-download slot, static user-agent `Afterquill/0.1.0 (local-dictation; static-model-download)` only, no cookies or session data. Import staging uses unique exclusive 0600 files; imports never silently replace curated active models.
- Worker supervision: short-lived `whisper-cli` / `llama-completion` child processes with cleared environments, private pipes, wall-clock deadlines, cancellation and **OS-enforced network denial**: `/usr/bin/sandbox-exec -p "(version 1)(allow default)(deny network*)"` on macOS, `bubblewrap` on Linux and an AppContainer on Windows. If the isolation is missing, the worker does not start, and a hung wrapper is bounded by the same deadline/cancel loop. The spoken language is `auto` or one of the 22 languages, translation is gated to explicit mode, the context is capped at 2,048 tokens for rewrites and 4,096 for translations; Auto-detected labels parsed from worker stderr.
- Optional **warm speech helper** (`hewn-whisper-helper`) built from the same pinned whisper.cpp source in `scripts/bundle-workers.sh`: separate sandboxed child, private pipes, no listening port, one active request, fresh per-request `whisper_state`, model load reuse, idle expiry/memory-pressure/release invalidation, strict protocol IDs and one-time CLI fallback within the original timeout budget. Enabled by default. Cancellation and isolation refusals bypass fallback.
- Latency instrumentation: `TranscriptionTimings` (numeric worker/cold/queue/launch/modelLoad/inference/encode/decode/worker/fallback) on every transcription response, parsed whisper-cli timings, opt-in app JSONL diagnostics with release-to-WAV, worker, render, dispatch and confirmation separation, plus paired benchmark CLI/Python harness.
- Local model store: cross-process file lock (`models/.store.lock`) serializes `.part` downloads, blob publishing, imports, verification, rollback, removal, record installs and GC across the CLI and desktop app.

### Native macOS app (`apps/macos`)
- SwiftUI + AppKit shell with the Afterquill quill-A mark, sidebar including dedicated **History**, Settings tabs (Dictation, Languages, Local models, Appearance, Privacy), tray menu with recording dot/stop item, close-to-tray, hidden click-through indicator window, global hold/double-tap Option monitor, native AVAudioEngine capture with 120 s bound and capture-loss/stall guards, and Accessibility/CGEvent paste.
- Tiny voice-responsive Canvas indicator (`OverlayPanel.swift`, `IndicatorModel.swift`), deterministic gesture state machine (`DictationGesture.swift`) with timing-boundary tests, and silent delivery/error behavior with receipts and errors shown inside the app.
- Graphite/Petrol/Purple accent system (`AccentPalette`, `HewnPrimaryButton`) applied to primary buttons and indicator; secondary, destructive/stop and status controls remain native.
- History search/date grouping/expand/copy/delete/confirmed clear-all UI (`HistoryView.swift`, `HistoryModel.swift`) and 7-day/Keep-all retention controls; once-only history recording for all delivery paths.
- Optional local latency diagnostics log and warm-helper controls; memory-pressure invalidation.

### Desktop shell (`apps/desktop`)
- Tauri 2 + React/TypeScript with visible Afterquill branding and the approved icon/favicon. Local fonts through `@fontsource`; strict CSP; no HTTP/shell plugin; all actions through typed local commands. The browser-only preview adapter serves static fixtures from the real Rust core and is always labelled synthetic; it never performs inference, microphone capture, downloads or clipboard access. The desktop preview keeps its own palette and overlay design and is not the native macOS indicator.

### CLI (`crates/hewn-cli`, binary `hewn`)
`fixtures`, `render`, `review`, `catalog keygen|sign|verify`, `models list|install|import|verify|rollback|remove`, `transcribe [--helper] [--helper-bin] [--prepare]`, `benchmark`, `rewrite`. Used for the feasibility spike, offline measurements, catalog signing and helper benchmarking. Binary/crate names remain `hewn`/`hewn-cli` for internal compatibility.

## Quick commands

```bash
# Rust tests
source "$HOME/.cargo/env" && cargo test --workspace

# Native macOS pure policy/gesture/history/latency tests (runs on macOS; pure Swift also on Linux)
./apps/macos/Tests/run-tests.sh

# Brand/icon/package and release-contract tests
npm run test:ui
node --test scripts/brand-assets.test.mjs scripts/verify-release.test.mjs
node scripts/check-contrast.mjs

# Frontend build/type-check
npm install
npm run build:web

# Renderer fixtures through the CLI
cargo run -q -p hewn-cli -- fixtures
cargo run -q -p hewn-cli -- render --text "भाई कल meeting है, please join at 5 PM." --hi romanized

# Paired worker-path latency benchmark (Apple silicon; requires installed model + built helper)
python3 scripts/benchmark-dictation-latency.py \
  --hewn-bin target/release/hewn \
  --wav /path/to/short.wav --wav /path/to/medium.wav --wav /path/to/long.wav \
  --runs 31 --helper-bin apps/desktop/src-tauri/resources/worker/hewn-whisper-helper

# Build app + DMG locally on macOS
./apps/macos/scripts/build-dmg.sh
```

Rebuild the self-contained workers with `brew install cmake` then `./scripts/bundle-workers.sh`. It downloads pinned whisper.cpp v1.9.6 and llama.cpp b12977 source tarballs (SHA-256 checked), builds both statically with `GGML_BACKEND_DL=OFF` and no OpenMP (whisper with embedded Metal; llama CPU-only), builds the optional `hewn-whisper-helper` from the same pinned whisper.cpp build, relocates only `/System` + `/usr/lib` dependencies, ad-hoc signs them, and writes them to `apps/desktop/src-tauri/resources/worker`.

## Model catalog and signing key

- Catalog envelope: `catalog/catalog.json` (schema 1, sequence 2). Ed25519 signature over canonical compact JSON of the payload. Runtime embeds the payload bytes, the public key and key id in `crates/hewn-runtime/src/catalog.rs`.
- The key is `afterquill-2026`. The secret half is held by the maintainers and is never in the repository, in CI or in the app. See `catalog/README.md`.
- Curated models:
  - `whisper-small-q5_1` — `ggml-small-q5_1.bin`, 190,085,487 bytes, MIT, `ggerganov/whisper.cpp`, SHA-256 `ae85e4a9…0411bb`. The required speech model.
  - `whisper-large-v3-q5_0`: `ggml-large-v3-q5_0.bin`, 1,081,140,203 bytes, MIT, `ggerganov/whisper.cpp`, SHA-256 `d75795ec…d98ad1`. Optional, for languages the standard model struggles with.
  - `gemma-4-e2b-it-q4_0`: `gemma-4-E2B-it-Q4_0.gguf`, 2,841,481,184 bytes, Apache-2.0, `ggml-org/gemma-4-E2B-it-GGUF`, SHA-256 `8e30dff3…7e6a52`. Optional translation model.
  - `smollm2-360m-instruct-q4km` — `SmolLM2-360M-Instruct-Q4_K_M.gguf`, 270,590,880 bytes, Apache-2.0, `bartowski/SmolLM2-360M-Instruct-GGUF`, SHA-256 `2fa3f013…bac9c2`. Optional rewrite model, labelled experimental.
- Language packs in the catalog expose exactly the five rows (en, es, fr, hi, kn). Hindi and Kannada mixed-script modes are labelled **experimental** until speech-pilot gates pass; deterministic rendering tests alone do not promote them.

## Verification summary

See [`docs/VERIFICATION.md`](docs/VERIFICATION.md) for exact commands, measured numbers, artifacts and the complete list of unverified gates. Short version:

- **Automatic checks:** the last full CI run on commit `42cf142`, 25 December 2026, passed on macOS, Windows and Linux. It runs the Rust tests (including the network isolation tests on each system), the native Swift tests, the interface and contrast checks, and builds the Swift app, the Windows installer and the Linux AppImage and `.deb`. Later commits need their own run.
- **Speech and translation models:** tested with synthetic voices on an Apple M4 Pro only. See the [language benchmark](docs/verification/language-benchmark.md).
- **Not tested yet:** real speakers, the two optional models on Windows or Linux, a Mac with 8 GB of memory, and installing and using the Windows and Linux packages on real computers.

## Privacy boundary

See [`docs/PRIVACY.md`](docs/PRIVACY.md). All inference and user data stay local; the download service is the only network-capable component and runs only on an explicit Download; there is no telemetry, crash upload, remote logging, proxy or configurable inference URL; audio and transcripts stay in memory except for a temporary ASR WAV that is deleted and opt-in local history/glossary/settings. Optional latency diagnostics contain numeric intervals only; the optional warm helper runs in the same OS network-denied sandbox.

## Repository layout

```
crates/hewn-core/       pure offline core (renderer, lexicons, diff/rewrite validation, prefs, packs, glossary, insertion policy)
crates/hewn-runtime/    settings/model store, download service, GGUF/whisper import checks, worker supervision, optional warm helper, timing
crates/hewn-cli/        `hewn` spike/verification CLI, catalog signing tool, helper mode and paired benchmark
catalog/                signed catalog + provenance/license notes
apps/desktop/           Tauri 2 + React shell (visible Afterquill branding), native macOS adapter, bundled worker resources + approved icon sources
apps/macos/             Native SwiftUI + AppKit Afterquill app (source folder/module internal path `HewnApp` preserved)
scripts/                worker bundling + optional helper source, preview fixtures, screenshots, contrast, brand assets, release contract, benchmark harness
docs/                   verification, privacy, release, design/history, screenshots
.github/workflows/      branch checks (`ci.yml`) and tag-driven releases (`release.yml`)
```

## Contracts and limits

- The signed model catalog still lists the original five language packs. The other languages use the same multilingual models without separate packs.
- Curated weights are not bundled in installers. The bundled workers are MIT-licensed whisper.cpp and llama.cpp built statically from pinned upstream commits (no Homebrew dylibs, no dynamic ggml backend lookup). The packaged desktop app resolves workers only inside its own `Contents/Resources` tree and ignores `HEWN_*` environment variables and `PATH`; the CLI retains dev-only override discovery for verification.
- The warm helper is enabled by default. A full benchmark of its latency and memory use on Apple silicon is still to do.
- Alpha releases are ad-hoc signed and not notarized. CI builds the Windows and Linux packages and checks their contents. Installing them on a clean computer, upgrades, and speech quality with real speakers are not tested yet.
