# Hewn verification record

> **Workspace relocation (2026-12-24):** this tree was moved from `/Users/saishwaranand/Desktop/DESKTOP/projects/nullkind/vorx` to `/Users/saishwaranand/Desktop/DESKTOP/projects/nullkind/Hewn` as the final operation of the Smoked Glass redesign pass. Absolute paths in the older sections below describe the pre-move checkpoint and are kept as history; current paths and commands are in `README.md`.

## Smoked Glass redesign pass — 2026-12-24 (source + headless checks only)

**Scope:** implement the approved Smoked Glass direction from `docs/hewn-glass-concepts.html` in the real React/Tauri UI (not the prototype): dark smoked glass over an indigo-dusk ambient scene, quiet sidebar, compact shortcut/status hierarchy, inline folded-wave branding, and a 75-particle Pixel Swarm recording HUD. History, Review, Settings sections, safe paste/copy receipts, hold-Option default, and persisted System/Light/Dark theme choices are preserved. No capture, inference or paste logic was changed.

**Changes**
- `apps/desktop/src/App.tsx` — smoked app window shell with glass chrome bar, quiet sidebar (Dictation, Languages, Local models, Settings, Setup), direct sidebar links into Settings sections, focus views (Setup/Review), native macOS traffic-light awareness, preview ribbon and toast.
- `apps/desktop/src/components/Artwork.tsx` — inline folded-wave `BrandMark` (same path as `favicon.svg` and app icon source); `PixelSwarm` with 75 deterministic particles, memoized particle layer, `usePrefersReducedMotion`.
- `apps/desktop/src/components/Overlay.tsx` — Smoked Glass HUD. Real amplitude via `get_audio_level` only while `stage === "recording"` and never under Reduce Motion; check only for `insertion.pasted === true`; distinct copied (⌘V keys), unconfirmed/manual (never claims "Copied"), error, cancelled and idle states; preview fixtures clearly tagged "Preview fixture" and use a non-permission error fixture.
- `apps/desktop/src/components/Home.tsx` — compact "Dictation" hero, single shortcut panel (Hold to talk / Start dictation / Stop & transcribe), compact Output / Speech model / Rewrites / Microphone / Accessibility rows with existing actions, truthful receipt banner (paste check, ⌘V copy keys, or manual warning), typed renderer/review panel, opt-in history panel.
- `apps/desktop/src/components/Settings.tsx` — settings section nav converted from a second sidebar to a top tab strip inside the quiet app sidebar; Appearance swatches/notes describe Smoked Glass, Frosted Light and System; Reduce Motion hint updated; all section logic untouched.
- `apps/desktop/src/components/Setup.tsx` — welcome panel now uses the folded-wave mark and shortcut card (no decorative meter); Input Monitoring row shows ready state border; drag region added.
- `apps/desktop/src/components/Review.tsx` — drag regions on the focus-view top bar; layout/behaviour unchanged.
- `apps/desktop/src/styles.css` — rewritten around theme tokens with solid fallback + translucent gradient glass, `backdrop-filter` enhancement, sm/light tokens, HUD/swarm states, responsive layout, reduced-motion rules. All existing semantic tokens required by `scripts/check-contrast.mjs` retained; HUD token checks added.
- `apps/desktop/src-tauri/tauri.conf.json` — main window `titleBarStyle: "Overlay"`, `hiddenTitle: true` so the folded-wave brand sits in the chrome bar with native traffic lights (macOS). No window transparency/vibrancy APIs and no Rust changes.
- `scripts/check-contrast.mjs` — added 9 HUD contrast pairs per theme (18 total).
- `scripts/ui-screenshots.mjs` — updated to current labels; seed persisted preview state before load; viewport captures for tall Settings sections; overlay states idle/listening/transcribing/inserted/copied/unconfirmed/error/cancelled in dark and light; Reduce Motion shot; functional checks (75 particles, 10-particle check only when inserted, zero amplitude outside listening, distinct copy keys, honest unconfirmed title, theme persistence, 200% text overflow).
- `README.md`, `docs/VERIFICATION.md` — current UI, overlay, artifact and pass notes. `docs/screenshots/*.png` — 44 headless preview captures (synthetic fixtures only). `docs/verification/contrast.txt` — refreshed 62/62 contrast output (old file described the previous palette).

**Checks run (headless only; no app launch, permission prompt, audio hardware, DMG or app-data access)**
- `npm run build:web` — exit 0 (TypeScript `tsc --noEmit` + Vite production build).
- `node scripts/check-contrast.mjs` — **62/62** pass.
- `node scripts/ui-screenshots.mjs` against `npm run preview:web` (local Chrome, headless) — **44 screenshots**, no console/page errors, all added state/motion checks pass.
- `npm run test:ui` — **5 passed**.
- `cargo test --workspace` — **hewn-core 65 passed; hewn-runtime 40 passed, 1 ignored; hewn-cli 0; doc-tests 0** (Rust untouched).
- `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib` — **15 passed** (Rust sources unchanged; test-only pasteboard helpers restored the clipboard).
- `tauri.conf.json` JSON parse check — passes.

**Not verified / deferred**
- **No native app or DMG was built, launched, installed or mounted** in this pass. The user uninstalled local Hewn; local packaging was deferred. The stale pre-redesign `Hewn.app`/DMG in `apps/desktop/src-tauri/target/release/bundle` are not deliverables.
- Interactive macOS checks remain for Sol: overlay title bar/traffic-light spacing and `data-tauri-drag-region` dragging, WKWebView `backdrop-filter` rendering, real microphone amplitude driving the HUD swarm (only desktop polling is wired; preview amplitude is synthetic), real paste/copy/error/cancel HUD receipts, and Reduce Motion inside the installed app.
- Glass uses in-app translucent gradients + CSS backdrop blur over the rendered ambient scene with high-opacity solid fallbacks; it does not use native `NSVisualEffectView`/window vibrancy/transparency. The 452×120 overlay window keeps its opaque ambient plate around the HUD pill, so corners remain square in the native window.

---

# Pre-redesign record — Sol final verification pass

Workspace: `/Users/saishwaranand/Desktop/DESKTOP/projects/nullkind/vorx`  
Machine: Apple silicon (`arm64`), macOS 26.6.2, 8 cores, 16 GB RAM. Synthetic data only. No release published; no production keys; no subagents.

## Follow-up after Mac testing resumed

- Rebuilt the Apple silicon app and DMG on December 24, 2026 at 00:58 local time. The new DMG supersedes the stale artifact described below. SHA-256 is `bc36f51a2346d062c7984000d254fa252661105f691bf040451d48960af36896`.
- Verified the DMG checksum, mounted it read-only, verified the mounted app's strict code signature, and compared its executable against the unpacked build and its Mac icon against the current white-on-black logo. The volume was detached afterward. The app is ad hoc signed and awaiting notarization.
- Replaced the running older build with the rebuilt local app and confirmed the new process stayed running. File-based recognition with the installed Whisper model and bundled worker produced “Please join the meeting at 5 p.m.” from a synthetic English WAV in 1.075 seconds. Live microphone capture and insertion into TextEdit still require an interactive check.

**Constraint observed for this pass:** noninteractive source edits, builds and tests only — **no** GUI, app launch/focus/close, permission prompts, audio operations, microphone capture, or DMG mounting. The user's `Artwork`, favicon, icon assets, `PLAN.md`, `Review.tsx`, logic/styling were not edited; only explanatory clipboard-copy text in `Settings.tsx` and the `Overlay.tsx` preview fixture was updated for the new no-restore behavior. The already-running app instance (PID 97799, older build) was left untouched.

## 1. Build artifact freshness

| Artifact | Path | Freshness / details |
| --- | --- | --- |
| Native app | `/Users/saishwaranand/Desktop/DESKTOP/projects/nullkind/vorx/apps/desktop/src-tauri/target/release/bundle/macos/Hewn.app` | **Fresh for current source** — rebuilt with `npx tauri build --bundles app` at **2026-12-24 00:47:21** (36.79 MiB; binary 18,856,192 bytes). `codesign --verify --deep --strict` passes (ad-hoc, identifier `dev.nullkind.hewn`); Info.plist has `LSMinimumSystemVersion=11.0` + `NSMicrophoneUsageDescription`; `Contents/Resources` contains only `icon.icns` and `resources/worker/{LICENSES.txt,whisper-cli,llama-completion}` (bundle hashes match sources); zero `.dylib`s. App binary and both workers report **minos 11.0**; workers link only `/System` and `/usr/lib`. Not launched. |
| DMG | `/Users/saishwaranand/Desktop/DESKTOP/projects/nullkind/vorx/apps/desktop/src-tauri/target/release/bundle/dmg/Hewn_0.1.0_aarch64.dmg` | **STALE — do not ship.** Unchanged since 00:06:09 (13,075,595 bytes, SHA-256 `371951936045efbed967dd67701eb562e87eafef80c729f87060ea75173f309b`). Predates this pass; intentionally not rebuilt because Tauri's DMG bundler mounts a disk image (disallowed). Rebuild `cd apps/desktop && npx tauri build --bundles app,dmg` when ready. |
| Static workers (source resources) | `apps/desktop/src-tauri/resources/worker/{whisper-cli,llama-completion,LICENSES.txt}` | Unchanged since 00:21:27; no worker rebuild needed. `whisper-cli` 8,163,120 B (whisper.cpp v1.9.6, embedded Metal, Accelerate, no OpenMP); `llama-completion` 11,506,512 B (llama.cpp b12977, CPU-only, Accelerate, no OpenMP); both **minos 11.0**, zero non-system deps, no LC_RPATH. |

## 2. Final Sol verification findings — resolution

| Finding | Status | Implementation / verification |
| --- | --- | --- |
| (1) Avoid unconditional clipboard-clear retry after first write fails; eliminate automatic restore ownership-check/clear race; leave transcript on clipboard and describe behavior if no conditional replace primitive; preserve explicit user Copy | **Resolved** | **Single write, no retry:** `execute_delivery`’s initial direct-paste write now returns `clipboard_write_failed_receipt()` (`ManualOnly`, `copiedToClipboard=false`, `ClipboardUnavailable`, detail says no retry) on `Err`, never invoking `clipboard_copy_receipt`/a second write. Fallback copies go through `clipboard_copy_receipt_with` which makes exactly one attempt and returns the same honest failure receipt on error. Explicit user `copy_session` is preserved and still writes the selected text once on user request (returning an error on failure). Test `clipboard_copy_receipt_attempts_write_once_and_never_retries_after_failure` uses a counting closure and asserts exactly one attempt for failure and success and manual-only receipt fields on failure. **No automatic restore:** removed snapshot/restore from `execute_delivery` entirely. After a confirmed paste, the transcript remains on the clipboard; receipt `copiedToClipboard` reflects actual `clipboard_has_text`, `clipboardRestored` is `None`, `manualPasteRequired` is false, and detail explicitly states: “The transcript remains on your clipboard; Hewn does not automatically restore your previous clipboard.” If another app changes the clipboard after the paste, Hewn leaves the newer clipboard untouched and reports truthfully whether the transcript is present. Removed the `DirectPaste` restore flag, `ClipboardSnapshotUnavailable`, `may_restore_clipboard`, and simplified `confirmed_paste_clipboard_flags`. `snapshot_clipboard`/`restore_clipboard`/`ClipboardSnapshot` in `macos.rs` are now `#[cfg(test)]` only so adapter tests can preserve the developer's clipboard; production delivery compiles without them. Updated user-facing clipboard-care copy in `Settings.tsx` and the `Overlay.tsx` preview fixture. Pre-write/post-write ownership-loss preservation, no-op rejection (`PasteNotObservable`), unconfirmed receipts, and honest auto-flow `deliveryNotCompleted` error remain. |
| (2) Queued download must cancel promptly while waiting on the cross-process model lock; targeted regression | **Resolved** | Added `lock_model_store_cancelable(paths, cancel)` in `models.rs`: opens the 0600 `models/.store.lock` file, checks `cancel` before/after acquisition, and polls `std::fs::File::try_lock` with a 10 ms sleep on `WouldBlock`, returning `ModelError::Cancelled` promptly while another process holds the lock (returns without work if cancelled after acquisition). `DownloadService::download_file` and `fetch_catalog_model` now use it; `fetch_catalog_model` still holds one lock across its files/publish/record and calls unlocked internals so no deadlock. New regression `download::tests::queued_fetch_cancels_promptly_while_waiting_for_model_store_lock` holds the store lock, starts a real `fetch_catalog_model` in a thread, waits until it is queued, sets cancel while the lock is still held, and asserts it returns `Err(ModelError::Cancelled)` before lock release with zero progress events (and under 500 ms). Passes in ~0.11 s. Other store operations keep blocking lock semantics on `spawn_blocking`/CLI paths. |

Earlier recheck fixes remain in place and passing: exec-first bounded `/usr/bin/sandbox-exec` wrapper (no `pre_exec`/`sandbox_init` in source; loopback denial + wrapper failure/hang tests), state-derived deferred Escape reconciliation, cross-process model-store lock for `.part`/publish/import/verify/rollback/remove/record/GC, Auto detected-label script validation, unique import staging, serialized download slot, WAV `TempGuard` arming only after exclusive 0600 creation with disarm on success, and worker/app minos 11.0 alignment.

## 3. Tests run in this pass (noninteractive)

| Command | Result |
| --- | --- |
| `cargo test --workspace` | **exit 0** — hewn-core **65 passed**; hewn-runtime **40 passed, 1 ignored** (live canary run manually below); CLI/doc targets 0 failed |
| Live ignored canary `HEWN_TEST_LLAMA=…/resources/worker/llama-completion HEWN_TEST_MODEL=…/smollm2… cargo test -p hewn-runtime live_rewrite_uses_private_prompt_file_with_static_worker -- --ignored` | **1 passed in 1.02 s** — real SmolLM2 + static CPU-only worker through the `/usr/bin/sandbox-exec` wrapper; no prompt temp leftovers |
| `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib` | **13 passed** — includes new single-write/no-retry test, 5 capture tests, 3 macOS tests (test-only pasteboard snapshot helpers), 5 app tests |
| `npm run test:ui` | **exit 0** — **5 passed** release-contract tests |
| `node scripts/check-contrast.mjs` | **exit 0** — **44/44** contrast checks |
| `cd apps/desktop && npx tauri build --bundles app` | **exit 0** — fresh `Hewn.app` at 00:47:21; TypeScript/Vite build included; Tauri ad-hoc signing completed |
| Artifact checks (`codesign --verify --deep --strict`, `PlistBuddy`, `otool -L`/`-l`, `find`, `shasum`) | Signature valid; plist `dev.nullkind.hewn` / 11.0 / mic text; app binary + bundled workers minos 11.0; workers only `/System` + `/usr/lib`; zero `.dylib`s; worker hashes match sources; DMG SHA-256 unchanged (stale) |

No tests launched the GUI, requested permissions, opened audio devices, mounted the DMG, or published anything. (macOS pasteboard adapter tests use the system pasteboard and restore via test-only helpers.)

## 4. Real local inference checks (synthetic, file-based; no microphone/audio hardware)

- **CLI Auto detection (current source, static bundled worker through wrapper):** `HEWN_DATA_DIR=/tmp/hewn-verify-data HEWN_WHISPER_CLI=…/resources/worker/whisper-cli cargo run --quiet -p hewn-cli -- transcribe --wav /tmp/hewn-say/en.wav --lang auto --json` → exit 0, `detectedLanguage: "en"`, `text: "Please join the meeting at 5 p.m."`, `totalElapsedMs: 1094`, `workerElapsedMs: 1094`; `/tmp/hewn-verify-data/tmp` had zero leftovers afterwards.
- **Live rewrite canary:** passed in 1.02 s (see §3).

## 5. Still unverified / remaining limitations

1. **Clipboard behavior change / limitation:** automatic direct paste overwrites the previous clipboard with the transcript and leaves the transcript there after a confirmed paste; Hewn no longer restores the previous clipboard automatically because NSPasteboard has no ownership-conditioned replacement primitive and the check-then-clear restore had a race. Explicit user Copy remains on demand. A failed single clipboard write can still leave the pasteboard cleared after `clearContents`; Hewn deliberately does not retry automatically to avoid clearing newer contents again — the user can copy explicitly from Review.
2. **Live paste/clipboard checks in TextEdit** still require real Accessibility/mic permissions: baseline/expected text confirmation, ownership contention, no-op guard, real `⌘V`, and live pasteboard behavior. Only pure helper tests, adapter tests, and code review cover these branches.
3. **Queued-download cancellation** is prompt while waiting on the model-store lock (10 ms polling); once network transfer starts, existing cooperative cancel checks apply. Other cross-process store operations (verify/rollback/import/remove/CLI commands) still wait on the blocking lock; desktop verify/rollback/import/remove run in `spawn_blocking`.
4. **Real Esc lifecycle / lost-key watchdog**, installed app launch, TCC prompts, microphone capture, packet-capture privacy test, and first-run Metal compile inside the signed app were not run this pass (fresh app not launched; PID 97799 is older code).
5. **DMG** is stale (see §1); rebuild/mount/extract/install checks remain required when allowed.
6. **Signing/notarization, real GitHub CI execution, Windows/Linux adapters and release jobs, speech-quality pilot/Hex comparison, combined app+worker RSS, p95 5–10 s clip latency** remain open. `/usr/bin/sandbox-exec` is deprecated; fields without readable AX text fall back to clipboard copy; Auto detected-label script validation may force review for ambiguous mixed-script output (intended); capture's same-second import tie-break uses `(installed_at_unix, id)`.
