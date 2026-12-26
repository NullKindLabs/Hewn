<div align="center">

<a href="https://github.com/NullKindLabs/afterquill/releases/latest">
  <img src="assets/github/hero.svg" alt="Afterquill — Offline, local-first desktop dictation by NullKind Labs." width="100%">
</a>

<br>

[![Version](https://img.shields.io/badge/version-v0.1.0--alpha.12-89EFDA?style=flat-square&labelColor=0E171F)](https://github.com/NullKindLabs/afterquill/releases/tag/v0.1.0-alpha.12)
[![Platforms](https://img.shields.io/badge/macOS%20·%20Windows%20·%20Linux-Native%20%2B%20Tauri-B4FBE3?style=flat-square&labelColor=0E171F)](#install)
[![Privacy](https://img.shields.io/badge/offline-zero%20telemetry-41C5B6?style=flat-square&labelColor=0E171F)](#privacy-boundary)
[![Languages](https://img.shields.io/badge/languages-22%20%2B%20Hinglish%2FKanglish-90DCD9?style=flat-square&labelColor=0E171F)](#languages--optional-models)
[![License](https://img.shields.io/badge/license-MIT-E1E5EB?style=flat-square&labelColor=0E171F)](THIRD_PARTY_NOTICES.md)

<p><strong>No accounts. No API keys. No cloud fallbacks.</strong><br>
Offline, local-first desktop dictation by NullKind Labs. Hold one shortcut, speak naturally, and place clean text directly at your cursor — with OS-enforced network denial on every local worker.</p>

<p>
  <a href="#install"><strong>Install</strong></a> ·
  <a href="#watch-afterquill-in-30-seconds"><strong>Video</strong></a> ·
  <a href="#features"><strong>Features</strong></a> ·
  <a href="#shortcuts--gestures"><strong>Shortcuts</strong></a> ·
  <a href="#languages--optional-models"><strong>Languages</strong></a> ·
  <a href="#themes--app-icons"><strong>Themes</strong></a> ·
  <a href="#architecture"><strong>Architecture</strong></a> ·
  <a href="#build--test"><strong>Build</strong></a>
</p>

</div>

<img src="assets/github/wave-divider.svg" alt="" width="100%">

## Watch Afterquill in 30 Seconds

<div align="center">
  <a href="https://github.com/NullKindLabs/afterquill/releases/download/v0.1.0-alpha.10/afterquill-demo-1080p.mp4">
    <img src="assets/github/demo-preview.gif" alt="Afterquill 30-second tour: multi-display floating quill indicator, pause transcription, 22 languages, five color themes with theme-aware icons, and OS-sandboxed privacy" width="100%">
  </a>
</div>

<sub>1080p · 30 fps · H.264 + AAC · Full-bitrate download on the <a href="https://github.com/NullKindLabs/afterquill/releases/tag/v0.1.0-alpha.10">v0.1.0-alpha.10 release</a></sub>

<br>

## Features

<table>
<tr>
<td width="50%" valign="top">

### Fast, Local Dictation
- **Hold-to-speak** or **double-tap hands-free** from any app
- **Warm speech helper** (on by default) keeps Whisper loaded off the audio/UI threads with automatic CLI fallback
- On **macOS English** with the warm helper enabled, pause segments transcribe while you speak — then paste **once** on release
- Long recordings in Indic scripts automatically split at quiet points so words are not dropped

</td>
<td width="50%" valign="top">

### Multi-Display Quill Indicator
- Voice-responsive **Sea Glass capsule** appears across **every connected Mac display**, even when Afterquill is minimized
- Pulsing recording dot, writing quill animation, and **click-through** window that never steals focus
- Subtle **cassette-recorder start cue** (toggleable in Settings › Dictation)
- Respects **Reduce Motion**; no noisy result popups or auto-toasts during dictation

</td>
</tr>
<tr>
<td width="50%" valign="top">

### Verified Paste & Privacy
- Captures frontmost app, Accessibility element, and **UTF-16 caret range** before recording — re-verifies all three before pasting
- Never auto-pastes into secure fields, changed targets, or failed renders; falls back cleanly to clipboard copy
- **OS-enforced network denial** on every worker: `sandbox-exec` (macOS), `bubblewrap` (Linux), AppContainer (Windows)
- Opt-in **History** (default 7-day retention on new opt-ins) stores transcript & app name only — **never audio**

</td>
<td width="50%" valign="top">

### Themes, Icons & 22 Languages
- **5 macOS color themes** — Sea Glass (default), Graphite, Iris, Ember, and Tide
- **4 app icons** — **Mint** (default), Lagoon, Foam (all follow your theme), and Original (monochrome)
- Chosen icon **persists on Dock & Finder** after quit when installed in `/Applications`
- 22 spoken languages + **Auto**, **Hinglish / Kanglish**, optional **Whisper Large v3**, **Gemma 4 E2B** translation, and opt-in **SmolLM2** rewrites

</td>
</tr>
</table>

<img src="assets/github/wave-divider.svg" alt="" width="100%">

## Install

> **Unsigned preview notice:** Alpha releases are ad-hoc signed (not Developer ID notarized yet). Model weights are **never** bundled in installers — download them explicitly inside **Setup › Local models** from the Ed25519-signed catalog.

| Platform | Package (`v0.1.0-alpha.12`) | Notes |
| --- | --- | --- |
| **macOS** (Apple silicon) | `Afterquill_0.1.0-alpha.12_aarch64.dmg` / `.app.zip` | Native SwiftUI + AppKit · macOS 13+ |
| **Windows** (x64) | `Afterquill_0.1.0-alpha.12_x64-setup.exe` | Unsigned NSIS per-user installer · Tauri 2 + React |
| **Linux** (amd64) | `Afterquill_0.1.0-alpha.12_amd64.deb` / `.AppImage` | Requires `bubblewrap` (`.deb` `Depends`); `wl-clipboard` or `xclip` recommended |

### First-run on macOS

1. Download **`Afterquill_0.1.0-alpha.12_aarch64.dmg`** (and `SHA256SUMS.txt`) from [Releases](https://github.com/NullKindLabs/afterquill/releases/latest).
2. Drag **Afterquill** into **Applications**.
3. If macOS Gatekeeper blocks the unsigned preview, open **System Settings → Privacy & Security → Open Anyway**, or run:
   ```sh
   xattr -cr /Applications/Afterquill.app
   ```
4. Follow Setup to grant **Microphone**, **Accessibility**, and **Input Monitoring** (status refreshes automatically every ~1.8 s), then download the required speech model (`190.1 MB`).

> **Verify checksum (optional):**
> ```sh
> shasum -a 256 -c SHA256SUMS.txt
> ```

---

## Shortcuts & Gestures

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| **Push-to-talk** | Hold `⌥ Option`, speak, release | Hold `Ctrl+Shift+Space`, speak, release |
| **Hands-free lock** | Double-tap `⌥ Option` (tap once to finish) | Double-tap `Ctrl+Shift+Space` (tap once to finish) |
| **Cancel** | `Esc` | `Esc` |
| **Chords pass through** | `⌥C` and other combos cancel a pending press untouched | Non-dictation shortcuts pass through |

- The first quick tap of a double-tap is discarded without transcribing; the 120 s capture limit, capture-loss detection, and stall guards reset safely.
- When **Always review before pasting** is on (or for Beta languages / translations / rewrites), drafts open in **Review** and wait for an explicit Insert or Copy.

---

## Languages & Optional Models

Choose **Auto** or one of **22 spoken languages** in **Settings → Languages**, with **Same language** or **Translate to English** output (**Hinglish** on macOS, **Hinglish / Kanglish** on Windows & Linux).

`English` · `Spanish` · `French` · `Hindi` · `Kannada` · `Bengali` · `Tamil` · `Telugu` · `Malayalam` · `Marathi` · `Gujarati` · `Punjabi` · `Urdu` · `Nepali` · `German` · `Italian` · `Portuguese` · `Japanese` · `Korean` · `Chinese` · `Arabic` · `Russian`

| Model ID | Size | License | Role |
| --- | --- | --- | --- |
| **`whisper-small-q5_1`** | `190.1 MB` | MIT | **Required** default speech model (fast path for English & most languages) |
| **`whisper-large-v3-q5_0`** | `1.08 GB` | MIT | Optional — used automatically for Kannada, Hindi, Tamil, and Beta languages |
| **`gemma-4-e2b-it-q4_0`** | `2.84 GB` | Apache-2.0 | Optional local translation (~4.6 GB RAM while active) |
| **`smollm2-360m-instruct-q4km`** | `270.6 MB` | Apache-2.0 | Optional experimental rewrite model (always opens in Review) |

> **Honest accuracy note:** Kannada, Bengali, Telugu, Malayalam, Marathi, Gujarati, Punjabi, Urdu, and Nepali are labelled **Beta** (see the [language benchmark](docs/verification/language-benchmark.md)). Adding **Whisper Large v3** takes Kannada text out of Beta, though small spelling mistakes remain common. **Kannada → English** with Gemma 4 preserved full meaning on **15 of 24** synthetic test sentences (numbers are the weakest point) and always opens in **Review** first. Synthetic voices on Apple M4 Pro only so far — real-speaker tests are still pending.

---

## Themes & App Icons

On **macOS**, open **Settings › Appearance** to customize both the window palette and the app icon:

| Theme | Night Canvas | Day Canvas | Primary Glow |
| --- | --- | --- | --- |
| **Sea Glass** *(default)* | `#0E171F` | `#EFF8F7` | `#90DCD9` |
| **Graphite** | `#151619` | `#F5F5F6` | `#E1E5EB` |
| **Iris** | `#191628` | `#F6F3FF` | `#C0B4FF` |
| **Ember** | `#211814` | `#FFF6EB` | `#FFB282` |
| **Tide** | `#0B1930` | `#EFF6FF` | `#8CC7FF` |

- **App icons:** **Mint** *(default)*, **Lagoon**, and **Foam** adapt automatically to whichever theme is active. **Original** stays classic monochrome (`#191B20` / `#F5F6F9`).
- When installed in `/Applications`, Afterquill preserves your chosen icon after quit using a Finder custom icon on the app bundle (so `codesign --verify --strict` flags that extra Finder metadata on the modified copy; the downloaded DMG/app passes strict verification).
- **Windows and Linux** keep their Light / Dark / System selector and three-way **Primary accent** picker (`Graphite`, `Petrol`, `Purple`).

---

## Architecture

```mermaid
flowchart LR
    subgraph UI["Desktop Shells"]
        MAC["macOS Native\nSwiftUI + AppKit"]
        DESK["Windows & Linux\nTauri 2 + React"]
    end
    MAC --> FFI["hewn-ffi\nC ABI Bridge"]
    DESK --> RT
    FFI --> RT["hewn-runtime\nStore · Dictation · Supervision"]
    RT --> CORE["hewn-core\nRenderer · Policy · Diff"]
    RT --> DL["Download Service\n(Allowlisted HTTPS Only)"]
    RT --> SBX["OS Network-Denied Sandbox\nsandbox-exec · bubblewrap · AppContainer"]
    SBX --> W["Static Local Workers\nwhisper-cli · helper · llama-completion"]
```

- **Local data folder (macOS):** `~/Library/Application Support/dev.nullkind.hewn` *(internal crate names and bundle ID `dev.nullkind.hewn` stay unchanged for compatibility; old `NullKindLabs/Hewn` links redirect).*
- **Signed catalog:** `catalog/catalog.json` (Ed25519 key `afterquill-2026`; secret key lives outside the repo, CI, and app). See [`catalog/README.md`](catalog/README.md).

---

## Build & Test

```bash
# Rust core, runtime (incl. sandbox isolation), FFI & CLI tests
source "$HOME/.cargo/env" && cargo test --workspace

# Native macOS pure policy, gesture, history & segment tests
./apps/macos/Tests/run-tests.sh

# Brand, icon, package contract & contrast checks
npm run test:ui
node --test scripts/brand-assets.test.mjs scripts/verify-release.test.mjs
node scripts/check-contrast.mjs

# Frontend type-check & build (Windows/Linux Tauri shell)
npm install && npm run build:web

# Build ad-hoc signed macOS Afterquill.app, DMG, ZIP & SHA-256 checksums
./apps/macos/scripts/build-dmg.sh
```

Rebuild static self-contained workers (`whisper.cpp v1.9.6` + `llama.cpp b12977`, SHA-256 checked, no Homebrew dylibs or OpenMP): `brew install cmake && ./scripts/bundle-workers.sh`.

### CLI (`hewn`)

```bash
cargo run -q -p hewn-cli -- fixtures
cargo run -q -p hewn-cli -- render --text "भाई कल meeting है, please join at 5 PM." --hi romanized

# Paired whisper-cli vs. warm-helper latency benchmark (Apple silicon + installed weights)
python3 scripts/benchmark-dictation-latency.py \
  --hewn-bin target/release/hewn \
  --wav /path/to/short.wav --wav /path/to/medium.wav --wav /path/to/long.wav \
  --runs 31 --helper-bin apps/desktop/src-tauri/resources/worker/hewn-whisper-helper
```

---

<details>
<summary><strong>Deep Dive: Delivery Safety, Warm Helper, Diagnostics & Limits</strong></summary>

### Delivery, clipboard & history guarantees
- Before automatic paste, Afterquill reads the field baseline immediately before posting, computes the exact expected post-paste text in UTF-16 caret units, rejects no-op expectations, and requires exact readback equality before counting the paste as confirmed.
- Clipboard writes are attempted once; failures fall back to manual copy without retrying. macOS provides no ownership-conditioned pasteboard restore primitive, so after a confirmed paste the transcript remains on your clipboard and the receipt states this explicitly.
- **History** (opt-in, off by default, max 200 newest-first entries) saves transcript text and source app name only — never audio. New opt-ins default to **7-day retention**; legacy opted-in records keep all entries until changed. Turning history off deletes it immediately.
- Optional **local rewrites** remain off by default and always open in **Review** with per-hunk diff accept/reject and protected-span checks (URLs, emails, numbers, dates/times, names, glossary terms).

### Warm speech helper & latency diagnostics
- **`hewn-whisper-helper`** (enabled by default) runs as a separate OS-network-denied child built from the same pinned `whisper.cpp` source, using private pipes (no listening port), fresh per-request `whisper_state`, 90 s idle expiry, memory-pressure/quit invalidation, and a one-time fallback to `whisper-cli` within the original timeout budget. Cancellation and isolation refusals never fall back or retry.
- **Save local latency diagnostics** (Settings › Privacy, off by default) writes numeric-only JSON lines to `logs/latency.jsonl`: release-to-WAV, worker call, model load, inference, render, dispatch, confirmation, and fixed outcome labels — never audio, transcripts, app names, or paths.

### Download & sandbox boundary
- The download service in `crates/hewn-runtime` is the only network-capable module: HTTPS only, allowlisted hosts (`huggingface.co`, `*.hf.co`, `*.huggingface.co`), manual redirect validation, strict `206 Content-Range` resume, SHA-256 verification, static user-agent `Afterquill/0.1.0 (local-dictation; static-model-download)`, and no cookies.
- Cross-process file lock (`models/.store.lock`) serializes downloads, imports, verification, rollback, removal, and GC between the CLI and desktop app.
- Packaged desktop builds resolve workers strictly inside `Contents/Resources` and ignore `HEWN_*` env vars and `PATH`.

### Fallbacks & memory behavior
- If **Whisper Large** fails, Afterquill retries once with the standard model. If a **Gemma 4** translation fails or truncates, Review displays the source transcript and reason (never a half-finished translation).
- On machines with `< 12 GB` RAM (and always on Windows), Afterquill unloads the speech model before running translation.
- On macOS, **Translate draft** in Review translates between any two of the 22 languages using Gemma 4 (or Apple translation packs on macOS 26+).

### Known limits & verification status
- See [`docs/VERIFICATION.md`](docs/VERIFICATION.md) and [`docs/CROSS_PLATFORM.md`](docs/CROSS_PLATFORM.md) for the full parity matrix and measured numbers.
- **Not yet tested:** real speakers (synthetic voices only so far), optional large/translation models on Windows/Linux, 8 GB Macs, clean-install testing of Windows/Linux packages on physical hardware, and a full warm-helper benchmark sweep.
- **Linux Wayland:** Afterquill copies the transcript to the clipboard for manual paste.
- **Light/Dark on macOS:** The Appearance mode toggle was removed from Settings › Appearance; existing users keep their saved mode and new installs default to dark.
- **macOS `v0.1.0-alpha.12` note:** Windows and Linux packages carry forward the unchanged `v0.1.0-alpha.10` binaries (only macOS code changed in `alpha.11` and `alpha.12`).

### Catalog details (SHA-256 prefixes)
- `whisper-small-q5_1` — `ggml-small-q5_1.bin` (`190,085,487` B, `ae85e4a9…0411bb`)
- `whisper-large-v3-q5_0` — `ggml-large-v3-q5_0.bin` (`1,081,140,203` B, `d75795ec…d98ad1`)
- `gemma-4-e2b-it-q4_0` — `gemma-4-E2B-it-Q4_0.gguf` (`2,841,481,184` B, `8e30dff3…7e6a52`)
- `smollm2-360m-instruct-q4km` — `SmolLM2-360M-Instruct-Q4_K_M.gguf` (`270,590,880` B, `2fa3f013…bac9c2`)
- Catalog still lists the original five language packs (`en`, `es`, `fr`, `hi`, `kn`); Hindi/Kannada mixed-script modes remain marked experimental until speech-pilot gates pass.

</details>

---

## Repository Layout

```text
crates/hewn-core/       Pure offline core (renderer, lexicons, diff/rewrite validation, prefs, policy)
crates/hewn-runtime/    Stores, HTTPS downloader, worker supervision, warm helper, latency timing
crates/hewn-ffi/        C ABI bridge for the native macOS SwiftUI app
crates/hewn-cli/        `hewn` CLI, catalog signing tool, helper mode & benchmark harness
catalog/                Ed25519-signed model catalog & provenance notes
apps/macos/             Native SwiftUI + AppKit app (Sea Glass, themes, icons, multi-display HUD)
apps/desktop/           Tauri 2 + React shell (Windows & Linux), icons & preview fixtures
scripts/                Static worker builders, brand/contrast/release tests & benchmark script
assets/github/          README hero, divider & 30 s demo preview GIF
docs/                   Privacy, verification, cross-platform parity & language benchmarks
.github/workflows/      Branch CI (`ci.yml`) and tag-driven releases (`release.yml`)
```

## Privacy Boundary

All inference and user data stay local. See [`docs/PRIVACY.md`](docs/PRIVACY.md) for the complete boundary, temporary WAV handling, opt-in diagnostics format, and OS sandbox policy.

## License & Credits

Afterquill's own source is MIT-licensed · Copyright © 2026 [NullKind Labs](https://github.com/NullKindLabs).  
See [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for bundled static workers (`whisper.cpp`, `llama.cpp`, `ggml`), fonts, and optional model licenses.  
The approved quill-A mark lives in `apps/desktop/src-tauri/icons/afterquill-mark.svg` and `afterquill-icon.svg`.
