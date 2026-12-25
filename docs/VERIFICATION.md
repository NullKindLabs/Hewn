# Afterquill verification record

> **Product name:** the app is now **Afterquill** with the approved quill-A mark. Stable internal identifiers, crate names, bundle ID `dev.nullkind.hewn`, local data folder, stored preferences/history/models are preserved; the repository path is now `NullKindLabs/afterquill` (old `NullKindLabs/Hewn` links redirect). Older entries below are historical pre-Afterquill records from macOS runs and do not validate newer features.

## Kannada, translation and long dictations (25 December 2026)

**Passed in CI** (CI run on commit `42cf142`, 25 December 2026; run 51782459775):

| Check | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Rust: core | 102 | 102 | 102 |
| Rust: app bridge | 16 | 11 | 12 |
| Rust: runtime, with network isolation | 63, 1 ignored | 57 | 59 |
| Tauri app library | not run | 12 | 17 |
| Native Swift tests | 387 | n/a | n/a |
| Contrast checks | not run | 62 of 62 | 62 of 62 |
| Build | Swift app | NSIS installer | AppImage and `.deb` |

The commits from `57a6cb1` on came after this run and need their own. `57a6cb1` adds the fallback to the standard speech model, the cuts in long recordings and the report of a cut-off translation.

**Checked by hand on an Apple M4 Pro:** Whisper Large and Gemma 4, with synthetic voices. Results are in [`verification/language-benchmark.md`](verification/language-benchmark.md).

**Not tested:** real speakers, a real microphone, the two optional models on Windows or Linux, an 8 GB Mac, macOS before 26, and installing the Windows and Linux packages on real computers.

## Earlier pass: Afterquill preview implementation (Linux authoring host)

This section describes an older state of the code. The test counts and gaps below are from that pass.

**Scope implemented on `feat/quiet-dictation-accents`:** persisted Graphite/Petrol/Purple accent picker independent of Light/Dark using approved prototype colors on primary buttons and the held indicator; replacement of the large overlay HUD with the 64 × 26 pt bottom-centered click-through non-activating voice-responsive indicator (Canvas, fast-attack/slower-decay RMS, current center + ~75 ms delayed shoulders, static Shape under Reduce Motion, no text/spinner/check/cross/result window, synchronous hide, no automatic dictation toasts); single-Option hold plus double-tap hands-free gesture state machine with deterministic timing tests, first-tap discard, no gap capture, clean-tap finish, Esc cancel, chord/other-input/restart/chord/interrupt/capture-loss/120 s limit handling, click-mode preservation and menu-bar recording presentation; dedicated opt-in local dictation History with search, date grouping, expand/read, copy, individual delete, confirmed clear-all, off/empty states, seven-day retention for new opt-ins and Keep-all preservation for legacy opted-in users, once-only recording across paste/clipboard/hands-free/approved Review, and no cancelled sessions; opt-in numeric-only local latency diagnostics and a paired CLI/helper benchmark harness; optional experimental warm speech helper built from the pinned whisper.cpp source, enabled by default, sandboxed/fail-closed, with fresh per-request state, invalidation and one-time CLI fallback; and the Afterquill rename with approved icon/mark assets, generated native ICNS/ICO/PNG icon set, favicon, menu-bar template and desktop visible branding.

**Review round 1 follow-up fixes**
- Shortcut events are gated off while a click/toggle recording owns capture or when transcription/render/delivery or a cancelled worker is still unwinding; click capture is no longer hijacked or discarded by Option presses, Escape now cancels click/toggle recordings and busy pipelines, and `processingActive` stays set for the entire owning pipeline (cleared only in its terminating defer) so stale async callbacks cannot overlap a new recording.
- The global Option monitor uses a pure physical-transition/chord state tracker (`HotkeyState.swift`): Cmd→Option→Cmd-release-while-Option-down never synthesizes Option down, dirty presses stay suppressed until full Option release, and duplicate chord callbacks are prevented. No-op gesture events no longer refresh presentation, and tray state notifications are deduplicated.
- History FFI operations are serialized under one lock; whole-history clear/disable/enable-reset bump an epoch that invalidates queued appends; a revisioned `history_state` snapshot and Swift `HistoryRevisionGate` prevent stale background UI updates; disabling propagates `delete_history` errors and rolls settings back; concurrent appends and ordering are covered by FFI tests. Appends and snapshots remain off the paste path.

**Files changed (grouped by separable commits)**
- `3105cc2` – accent preference in `crates/hewn-core/src/prefs.rs`, store tests, `Models.swift`, `GlassViews.swift` (`AccentPalette`, `HewnPrimaryButton`), Settings Appearance picker, primary button call sites, Swift accent tests.
- `1758724` – `DictationGesture.swift`, `IndicatorModel.swift`, `OverlayPanel.swift` rewrite, `HotkeyMonitor.swift`, `AudioRecorder.swift`, `AppState.swift` gesture/silent-delivery/capture watchdog/watchdog/tray presentation, `DictationView.swift`, `HewnApp.swift`, UI copy, deterministic Swift tests and `run-tests.sh` sources.
- `98b01ad` – `HistoryModel.swift`, `HistoryView.swift`, sidebar/menu entry, Privacy retention controls, once-only history recording, history storage/retention/deletion in `crates/hewn-runtime/src/store.rs`, `crates/hewn-core/src/prefs.rs`, `crates/hewn-ffi/src/lib.rs`, `HewnBridge.swift`, Swift history tests.
- `2f539e0` – `crates/hewn-runtime/src/speech_helper.rs`, `workers.rs` timing structs/parsing, `crates/hewn-ffi/src/lib.rs`, `LatencyDiagnostics.swift`, Swift pipeline instrumentation and Settings controls, `crates/hewn-cli/src/main.rs` helper/benchmark commands, `scripts/worker-helper/`, `scripts/bundle-workers.sh`, `scripts/benchmark-dictation-latency.py`, Swift latency tests.
- Branding commit (this pass) – approved source SVGs copied under `apps/desktop/src-tauri/icons/` and `apps/desktop/public/favicon.svg`; generated all existing desktop/mobile icon PNGs, `icon.icns` (16–1024 px PNG chunks), `icon.ico` (16–256 px), macOS `Info.plist`, `Package.swift`, `build-dmg.sh`, CI/release naming, desktop visible branding and tests, `AfterquillMark.swift` + SwiftUI/AppKit/quill-A menu-bar template, `docs/*`, `README.md`, `scripts/brand-assets.test.mjs`.
- History/retention follow-up fix in `crates/hewn-ffi/src/lib.rs` makes any fresh off→on history opt-in default to seven-day retention even when a caller omits the field.

**Checks run on this Linux host (available tools installed locally; no native macOS claims)**
- `cargo test --workspace` — **hewn-core 74 passed; hewn-runtime 52 passed; hewn-ffi 12 passed; CLI/doc 0 failed** (macOS-only Rust branches are `#[cfg(target_os = "macos")]` and were not compiled by this Linux host; note the FFI macOS test handle was updated for new fields). FFI history tests cover epoch invalidation of queued appends after clear/disable, serialized concurrent appends, retention pruning without old-entry resurrection, delete-entry revision ordering, and delete-error propagation with settings rollback when disabling.
- `./apps/macos/Tests/run-tests.sh` (pure Foundation Swift tests compiled with Swift 6.1.2 Linux) — **295 passed, 0 failed** covering delivery policy, accent/retention/helper/diagnostic settings decode, history filter/grouping/day titles, revision-gate ordering and history state decode, gesture timing boundaries (250 ms tap, 320 ms gap inclusive/exclusive, hold/second-long-press), first-tap discard/no gap, latch/stop tap/chords/other input/restart/reset/Esc/interruption/limit, indicator visibility, hotkey physical-Option/chord-state tracker, click-toggle/pipeline capture and Escape interaction boundaries, envelope attenuation and 75 ms delayed shoulder, latency record/writer/0600 and numeric-only JSON.
- `swiftc -parse apps/macos/Sources/HewnApp/*.swift` — exit 0 (syntax only; SwiftUI/AppKit type-checking requires macOS/Xcode and was not run).
- `cargo build -p hewn-cli` — succeeds; `./target/debug/hewn benchmark` argument checks behave as expected.
- `python3 -m py_compile scripts/benchmark-dictation-latency.py`; `--help` output verified; `bash -n scripts/bundle-workers.sh` passes.
- Warm helper C++: `g++ -std=c++17 -fsyntax-only` against the real pinned whisper.cpp headers from the cache passes; a local stub-whisper harness compiled the real `scripts/worker-helper/hewn-whisper-helper.cpp` and verified `load`/`transcribe`/error/`shutdown` JSON protocol, WAV parsing and auto-language behavior on Linux.
- `node --test scripts/brand-assets.test.mjs scripts/verify-release.test.mjs` — brand/assets/package/release checks pass (source SVG hashes, all PNG sizes/RGBA, ICNS chunk set 16–1024 px, ICO 16–256 px, no stale superseded/Hewn visible branding, stable IDs preserved).
- `node scripts/check-contrast.mjs` — 62/62 pass; `npm ci` and `npm run test:ui` — 11 tests pass (6 brand-asset/package checks + 5 release-contract tests).
- `npm run build:web` — exit 0 (`tsc --noEmit` + Vite production build) with the Afterquill desktop visible branding.
- `node scripts/ui-screenshots.mjs` against `vite preview` (headless Playwright Chromium on Linux after adding cross-platform browser discovery/env `HEWN_CHROME_PATH`) — **44 screenshots** regenerated in `docs/screenshots/` with no console/page errors and all existing state/motion/contrast checks passing; desktop preview keeps its own palette and overlay design.

**Not verified / limitations (do not claim otherwise)**
- **No native macOS build, app launch, permission prompt, real microphone capture, Accessibility/TextEdit paste, or DMG mount/install ran** on this Linux host. `swift build`, Xcode type-checking of SwiftUI/AppKit code, `codesign`, `iconutil`/`Info.plist` runtime validation, and native UI screenshots remain for an Apple silicon macOS run.
- **No Apple silicon latency measurements**: the warm-helper gain target (30% lower warm median release-to-paste on 2–5 s speech with no p95 regression), cold latency, peak/idle memory and real-model parity are unmeasured here. The helper is enabled by default. Native performance remains unverified.
- The warm helper binary is built by `scripts/bundle-workers.sh` on macOS (not built in this Linux pass); the generated `icon.icns` was validated structurally but not opened with `iconutil`/Xcode on macOS.
- Native SwiftUI/AppKit type-checking is the main residual risk from Linux-only edits (custom `HewnPrimaryButton` ButtonStyle/focus ring, Canvas indicator path/TimelineView, DispatchSource memory pressure, FileHandle/JSON log writer on macOS SDK).
- Real-device checks still required: rapid presses/double-taps, latch after chords/other input, cancellation during inference, worker/helper crash, model switch/removal, memory pressure, idle helper expiry, denied permissions, secure fields, moved caret, clipboard contention, Review exactly once, history five outcomes/cancel exclusion, enabled/disabled helper parity, and network-denial monitoring including the helper child.
- Apple silicon app/DMG signs are ad-hoc only (not notarized); full release gates in PLAN.md remain open.

## Historical macOS verification records (pre-Afterquill; superseded features)

The entries below describe earlier macOS runs under the former working name Hewn and older UI (large overlay / Tauri desktop HUD). They are kept only as historical evidence of the then-current implementation and must not be read as verification of the Afterquill native indicator, hands-free gesture, History destination, accent picker, latency diagnostics, warm helper or renamed bundle. Earlier absolute workspace paths are preserved as history.

### Earlier Smoked Glass desktop redesign pass (2026-12-24, headless React/Tauri preview)

- Implemented the Approved Smoked Glass React/Tauri preview with persisted System/Light/Dark theme, 75-particle Pixel Swarm HUD in the web preview, review/settings sections, safe paste/copy receipts and preview fixtures.
- Reported checks: `npm run build:web`, `node scripts/check-contrast.mjs` (62/62), headless preview screenshots (44 synthetic captures), `npm run test:ui` (5 passed), `cargo test --workspace` (at that time core 65, runtime 40, 1 ignored), Tauri desktop tests (15). No native app or DMG was built/launched/mounted in that pass.

### Earlier macOS verification pass (2026-12-24)

- Native Apple silicon build/DMG checks on `macos-26` / arm64 previously verified the ad-hoc signed app bundle of that era (bundle id `dev.nullkind.hewn`), bundled static `whisper-cli` (whisper.cpp v1.9.6, embedded Metal, Accelerate, no OpenMP) and `llama-completion` (llama.cpp b12977, CPU-only), minos 11.0, only `/System` and `/usr/lib` dependencies, no `.dylib`, and worker sandbox network denial via `/usr/bin/sandbox-exec -p "(version 1)(allow default)(deny network*)"` including loopback denial and bounded wrapper failures. Real local transcription/rewrite runs used synthetic TTS WAVs and installed local weights; mixed-script Hindi/Kannada output quality and a second imported GGUF remained open. Tests then included workspace tests, desktop adapter tests, release-contract tests, contrast checks and artifact signature/linkage checks; no live microphone/TextEdit insertion or TCC prompt run was completed in that pass. These historical numbers and artifacts are superseded by the current source and do not cover new work.
