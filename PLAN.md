# Afterquill · NullKind Labs desktop dictation plan

## Implementation handoff for DeepSeek

Start with the Mac preview below, then continue in milestone order. Report changed files, reproducible test commands, measured results, untested platforms and remaining blockers at each checkpoint. Separate fixture results from real microphone and installed-build results. Do not publish releases or claim pilot outcomes from mock tests.

### First delivery on this Mac

The macOS push-to-talk default is Option alone. Hold it to record and release it to transcribe. Option combinations cancel the pending dictation and pass through to macOS. Enable Input Monitoring if macOS requires it for the global shortcut.

Provide a runnable Apple silicon `Afterquill.app` and a local DMG if the package build succeeds. With the cursor in TextEdit, hold the global shortcut, speak, and release. Afterquill transcribes using installed local speech weights and automatically inserts the text at the original cursor. Ordinary dictation requires no confirmation. The recording overlay must leave the target focused. When the original destination changes or automatic paste is unavailable, copy the transcript and tell the user how to paste it manually. On macOS, leave the transcript on the clipboard after automatic paste and disclose that this replaces the previous clipboard contents. Local rewriting is opt-in.

Verify the installed app with the real inference engine, including an offline run after model setup. Report the artifact path, shortcut, microphone and Accessibility permission flow, and which real microphone, TextEdit, clipboard fallback and focus-change checks ran. Identify any checks that need user interaction. Deliver this preview before Windows or Linux packaging. The launch requirements below apply to the later cross-platform milestones.

**Required launch scope** is offline dictation in exactly English, Spanish, French, Hindi and Kannada, with independent Romanized output for Hindi and Kannada. Auto is an input setting. Translation and other languages are outside scope. A missing required mode blocks a complete launch. Previews may expose a tested subset with clear labels. Treat models, performance budgets and UI defaults below as proposals to validate.

## Non-negotiable privacy boundary

**All inference runs on the user's device.** This applies to every build, including previews, tests and failure recovery. Use downloaded or explicitly imported local weights for speech and text. Never send audio, text, prompts, clipboard contents, glossary entries, app context, embeddings, diagnostics or any other data to an external model. No hosted providers, API keys, configurable inference URLs, localhost proxy services, remote fallback or cloud opt-in. DeepSeek is the intended implementation agent only.

- Separate the download service from capture, rendering and inference. Only that service may fetch approved static catalogs, signed manifests, weights, packs and release metadata after an explicit user action. Show source and size before a model download. The host sees normal connection metadata and the requested asset. Never attach session data or device identifiers. Keep fonts, illustrations, scripts and styles local. Disable telemetry, remote logging and crash uploads.
- Use private local IPC and deny network access to inference workers. Restrict the webview to bundled content and local app commands. Treat model output as inert text. No external tools or fetching links. Never expose transcripts to the download service.
- Onboarding offers a required speech model and a separately optional text model. Show installed size, offline readiness and Remove. Missing speech weights prompt Download or Import before recording. Missing rewrite weights leave the rendered draft available with “Download local model” and “Use dictation only”. Never start a download because someone dictated.
- Only deliver text to the user's chosen destination or clipboard under the insertion rules below. Explain that the receiving app and OS clipboard sync have their own privacy settings. Prefer direct insertion where reliable and disclose clipboard fallback.

**Release test on each OS** — monitor the app and its child processes with networking available. Require zero outbound attempts during idle startup, capture, transcription, transliteration, rewriting, insertion, cancellation and worker failure. Repeat offline with installed weights. Remove each model and verify the local recovery UI. Exercise an explicit download with synthetic canary text in the session and verify only approved asset requests occur, with no canary or session metadata. Record results for each package. Any inference egress blocks release.

## Product

Push a shortcut, speak naturally, and place the transcript at the cursor. Dictation runs offline after setup. An optional local language model prepares a polished draft with the original transcript one action away. Start with people who routinely switch between English and Hindi or Kannada in messages and work notes. This is an audience hypothesis to validate with pilot users.

Hex already offers local dictation, multilingual models and model import, vocabulary, per-app processing, optional OpenCode rewrites, history, meetings, and APIs. Its changelog documents a preferred-language list in 3.9.0 and correction learning on Mac. Include those capabilities in the baseline where available. [Hex repository](https://github.com/anomalyco/hex) · [Hex stable changelog](https://anoma.ly/hex/changelog)

## What gives it an edge

| Priority | Feature | What users get |
| --- | --- | --- |
| Required | Hinglish and Kanglish | Speak Hindi or Kannada with or without English, choose native or conversational Latin spelling independently, and preserve English names and technical terms. For example, the Hindi and English input “भाई कल meeting है” becomes “Bhai kal meeting hai” in Hinglish. Publish quality by language pair and device and approve each pair and script setting independently on pilot results. |
| Launch candidate | Reviewable local rewrites | Compare original and edited drafts in a keyboard-friendly preview. Show changes to names, numbers, dates, URLs and identifiers. Accept the draft, accept individual changes later, or insert the original. |
| Next | Portable workspace glossaries | Save a correction explicitly to a personal or workspace glossary, choose pronunciation hints where supported, and test or share the glossary without bundling anyone’s dictation history. |
| Next | Air-gapped setup | Export a pinned language and model bundle from an online machine, then import and verify it on an offline machine. A bundle contains data and metadata only, with the same license and compatibility checks as downloads. |
| Explore | Private model comparison | Run the same opted-in sample through two installed speech models. Show edit effort, protected term accuracy, latency, and model footprint to explain which model suits a user's machine and speech. |

Lead with two measurable hypotheses: render mixed speech in the user's chosen script while preserving English, and give users control over rewrite changes to names and values before insertion. Public docs establish feature overlap and guide the comparison. Validate both full workflows in the installed stable Hex release before making public comparisons.

## Desktop design brief

Use a compact, original desktop design with the restraint of Hex and OpenCode. Give the Mac preview a charcoal window, neutral raised surfaces, strong text contrast, and a muted blue accent for focus and primary action. Use locally bundled Source Sans 3 with Noto Sans Devanagari and Kannada fallbacks. Keep setup, permissions, and the shortcut prominent and let the transcript dominate the review view.

Default new installs to **Dark**. Keep **Light** and **System** as explicit choices, preserve existing saved settings, and apply the selected theme before first paint when available.

Use a small signal meter to communicate listening and processing. During recording, bars reflect local microphone amplitude. During processing, a short staggered animation makes the active state clear. Keep transitions brief and use static cues when reduced motion is enabled.

- **First run** presents one action per step, from choosing the local model through microphone permission to a sample dictation. Show “Speech and rewrites run on this device” near the download. Report progress, size and a clear retry path.
- **Daily use** stays in the tray. A small non-activating overlay shows Listening, Transcribing or Ready with a text cue and cancel control. Keep it clear of the caret. Show errors inline with the next action.
- **Settings** uses a narrow navigation column and one spacious detail pane. Group Dictation, Languages, Local models, Appearance and Privacy. Place each Romanized switch beside its live example. Show native and Latin text together so users can see exactly what changes.
- **Review** gives the transcript most of the window. Use a single reading column with Original, Rendered and Rewrite views, accessible inline change markers and a stable Insert, Copy and Cancel action row. Include a keyboard path to every action.

### Design checkpoints for DeepSeek

Check the welcome screen, overlay, language settings and review on Mac first. Inspect both themes on each supported OS using the fixtures below. Check 200% text scaling, mixed-script clipping, keyboard focus, reduced motion, contrast of at least 4.5:1 for body text and 3:1 for controls, and states distinguishable without color. Include missing-model and offline states in the review.

## Launch scope and architecture

- Use a Rust core for session control, audio capture and resampling, ASR, pack management, and rewrite validation. Prototype a Tauri 2 shell for tray, settings, onboarding, and a compact original UI. Keep microphone and desktop integration in platform adapters. Decide on the shell after the installed spike, based on shortcut, focus, and accessibility behavior. [Tauri distribution](https://v2.tauri.app/distribute/)
- Session flow is shortcut → bounded microphone buffer → speech recognition → script rendering → optional deterministic formatting → insert rendered text or show explicit rewrite preview. Provide press-to-talk where supported and toggle as a first-class input. Spoken commands, meeting capture, and screen recording can wait.
- Benchmark multilingual Whisper Small and Large V3 Turbo quantizations via whisper.cpp, comparing automatic detection, one explicit language hint, and supported initial prompting. The Whisper interface takes one selected language or Auto. A language pack cannot impose bilingual decoding or script preservation. Evaluate [AI4Bharat IndicConformer](https://huggingface.co/ai4bharat/indic-conformer-600m-multilingual) as a local Hindi and Kannada specialist in the spike if neither Whisper configuration meets the bilingual accuracy and CPU latency budgets. Ship one recommended default at alpha. Establish CPU support first and test Metal independently. [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
- Use one app-managed llama.cpp runner for optional rewriting. Start with a small, license-approved quantized GGUF model chosen on measured rewrite quality and memory use. Support compatible local GGUF imports after testing the same workflow with a second model. Run native inference in supervised child processes over private IPC. Keep the original transcript in the desktop process so a rewrite crash leaves the text available. Every job has a deadline and cancellation. On failure, offer raw insertion or copy explicitly if the user requested review. Treat model output as plain text only. Only load verified local files through the packaged runner. [llama.cpp model guide](https://github.com/ggml-org/llama.cpp/blob/master/docs/models.md)
- Start the spike with an 8 GB RAM CPU-only test device per OS, a provisional 3 GB combined peak resident-memory budget for the app and workers, and a rewrite context cap of 2,048 tokens including output. Measure actual peak use and latency before publishing supported specs. Evict idle models when concurrent residency exceeds the budget, prioritize new capture over queued rewrites, and make raw dictation available on machines that cannot run the rewrite model within budget.
- Capture the destination window and focused field where supported. Recheck at commit, including after preview, and use copy when focus is changed, unknown, or restricted. A preview can return focus only to a verifiable original target. Restore the clipboard only on platforms with a reliable conditional replacement mechanism. On macOS, leave the transcript on the clipboard after paste. Ignore late results after cancellation or a newer session. A commit may dispatch paste once. When completion is uncertain, leave the text available for a manual paste and avoid an automatic retry.
- Verify microphone and input permissions on installed macOS builds, Windows input in normal and elevated-app scenarios, and Linux shortcuts and insertion in X11, GNOME Wayland, and KDE Wayland. Publish capability tiers per supported desktop and report clipboard-only operation visibly.
- Keep audio and transcripts in memory during normal dictation. Make retained history opt-in, local, and deletable. Exclude transcript text and audio from diagnostics. After setup, the installed app should run with network access blocked. Only user-initiated downloads and manual update checks may contact the network, as specified below.

## Language packs

A pack is versioned locale data. It declares a BCP 47 language tag, input locales and supported pairings, output scripts and default, compatible ASR model IDs, punctuation and formatting rules, glossary support, and an evaluation set or reference. ASR model files and text LLM weights are separate dependencies. Deduplicate shared weights and gate advertised capabilities by pack, model, platform, and test results. Keep UI translation independent of the dictation pack catalog.

Expose only the five rows below, even if the installed speech model knows more languages. One shared multilingual download should serve all five. Switching scripts must never require a second speech model or a text LLM. Include any required transliteration resources in the corresponding locale pack. Verify licensing, desktop runtime support and offline use before adding a specialist. Route to it only for explicitly selected supported languages until automatic routing is validated.

| Spoken language | Stored language ID | Default output | Optional output |
| --- | --- | --- | --- |
| English | `en` | Latin | — |
| Spanish | `es` | Latin with accents and punctuation | — |
| French | `fr` | Latin with accents and punctuation | — |
| Hindi | `hi` | Devanagari (`Deva`) | Romanized Hindi (`Latn`, Hinglish) |
| Kannada | `kn` | Kannada (`Knda`) | Romanized Kannada (`Latn`, Kanglish) |

### Settings and session behavior

### Settings and session behavior

- **macOS preview exception — opt-in English-only Translate.** The default and launch contract keep translation disabled. The macOS preview exposes an explicit, off-by-default **Translate to English** output mode for dictation using the curated local multilingual Whisper Small weights. It is an English-only, one-pass Whisper translation: whisper.cpp returns one English stream with no separate source-language transcript, so Afterquill cannot verify protected spans or glossary terms against the original words the way deterministic script rendering does. This is an explicit fidelity boundary, not a silent substitution. Translation runs in the same network-denied local worker with zero egress; no audio or text leaves the Mac, and the mode is mutually exclusive with Hinglish and Plain. Other translation targets remain out of scope.

- **Spoken language** offers Auto and the five languages. Use transcription mode with translation disabled. An explicit selection guides recognition and still allows English words. If Auto reports an unsupported language or cannot identify speech reliably, offer review and a manual language selection. Never silently substitute English.
- **Writing preferences** has independent switches for “Write Hindi in English letters” and “Write Kannada in English letters”. Show a live native and Romanized example next to each. Both default off. Changing one leaves the other and the spoken language untouched. Keep both available under Auto.
- Persist a versioned global preference record with `spokenLanguage`, `hiScript` and `knScript`. Allow optional per-app overrides keyed by a stable app identifier, with each unset field inheriting its global value. Resolve once at shortcut press using the destination app, never the preview window. Use global settings if app identity is unavailable. Provide Reset to global. Changes apply to the next session.
- Preserve English and use conversational spellings by default. A preview lets the user compare original, rendered and optional rewritten text, switch script for this session without rerunning ASR, and explicitly insert or copy a chosen version.

### Offline rendering contract

1. Keep the original speech recognition (ASR) text immutable in session memory. Give the renderer the text, optional recognition metadata, resolved preferences and pinned pack versions. Return rendered text, source-to-output span mappings and review warnings. Keep the renderer independent of UI, microphone, network and LLM.
2. Protect URLs, emails, identifiers, numbers, known literal names and glossary matches before segmenting Unicode text into script runs. Keep grapheme clusters intact. Preserve existing Latin text, accents, capitalization, emoji, whitespace and punctuation. Resolve Hindi and Kannada independently by script within supported utterances, even if the engine returns one language label.
3. For enabled runs, apply a local native-to-Latin transliterator with a versioned conversational lexicon and language-specific spelling rules. Evaluate common spoken forms with native speakers. Avoid scholarly diacritics. Never transliterate English twice or translate meaning. If ASR already returned Latin text, leave it intact. Flag ambiguous script mismatches for review instead of guessing a reverse conversion.
4. Validate protected spans after rendering. On missing resources, unsupported runs requiring conversion, corruption or validation failure, retain the original and offer review, copy or retry. Never silently paste an unexpected script. Pass the rendered draft to optional rewriting and compare against that draft for changed values and script violations. When rewriting fails, keep both rendered and original versions available.

### Acceptance fixtures for the renderer

Run exact text tests with formatting and rewriting disabled, network blocked and no text model installed. These are canonical examples for deterministic rendering. Score valid spelling variants separately in speech evaluations.

| Input from ASR | Preference | Expected rendered text |
| --- | --- | --- |
| क्या कर रहे हो? | Hindi native | क्या कर रहे हो? |
| क्या कर रहे हो? | Hindi Romanized | kya kar rahe ho? |
| भाई कल meeting है, please join at 5 PM. | Hindi Romanized | bhai kal meeting hai, please join at 5 PM. |
| ನಾಳೆ meeting ಇದೆ, please join. | Kannada native | ನಾಳೆ meeting ಇದೆ, please join. |
| ನಾಳೆ meeting ಇದೆ, please join. | Kannada Romanized | naale meeting ide, please join. |
| कल send PR_42 to https://example.com | Hindi Romanized | kal send PR_42 to https://example.com |
| kya kar rahe ho?? | Hindi Romanized | kya kar rahe ho?? |
| ¿Cómo estás? | Both on | ¿Cómo estás? |
| Ça va déjà bien. | Both on | Ça va déjà bien. |
| Meet Alex at 10:30. | Both on | Meet Alex at 10:30. |

Test all four switch combinations under Auto and explicit language selection. Check repeated rendering, app override inheritance, restart and upgrade persistence, focus changes during capture, missing packs and LLM failure. Repeat representative cases through actual microphone capture and insertion on each target OS.

### Pack lifecycle

The pack manager shows download size, required storage, runtime compatibility, weight provenance and license, and offline readiness. Use a versioned signed manifest, standard signature verification, and per-file hashes for first-party packs. Install verified downloads atomically, resume interrupted transfers, retain the last working version, and deduplicate common files. List manual model imports as user-supplied, validate file format and compatibility in the worker, and keep imports separate from curated releases. Require licensing approval before mirroring or redistributing any weight files.

## Release path

Reuse Keyriven's release contract. A version tag drives OS-specific GitHub Actions jobs. Build and smoke-test packages from the tag, aggregate artifacts, verify the expected asset list and SHA-256 checksums, and publish a GitHub Release only once all required jobs pass. Use SemVer prerelease tags for previews and avoid replacing assets after publication. Keep model packs out of the app installers. [Keyriven release workflow](https://github.com/NullKindLabs/keyriven/blob/main/.github/workflows/release.yml) · [Package workflow](https://github.com/NullKindLabs/keyriven/blob/main/.github/workflows/package.yml) · [Published alpha assets](https://github.com/NullKindLabs/keyriven/releases/tag/v0.1.0-alpha.10)

| Platform | Alpha | Stable gate |
| --- | --- | --- |
| macOS | Apple silicon DMG and app ZIP initially. Keyriven ships universal. Add Intel and switch to universal after Intel inference and install gates pass. | Developer ID signing, hardened runtime and notarization, stable bundle ID, and permission persistence across upgrades. |
| Windows | Portable x64 ZIP with bundled inference runtime. If using Tauri, check for WebView2 at startup and document or package its offline install path. Test on a clean image without development tools. | Authenticode-sign distribution binaries. Add a signed per-user installer after portable install, update, and uninstall tests pass. |
| Linux | x86_64 AppImage and amd64 .deb. Choose the oldest supported distro during the spike, build against its compatible libraries, and smoke-test there and on a current distro with no development tools. | Publish the X11 and Wayland capability matrix. Verify both package formats, including clean installation, launch, and removal. |

Keep protected release credentials out of pull-request jobs. Mount the actual DMG, extract the Windows ZIP, and test the Linux packages as distributed. Run an offline smoke with a pinned fixture and verify an upgrade preserves settings and model storage. Use manual GitHub Releases downloads for alpha, then consider signed app updates separately from model pack updates.

## Delivery milestones

1. **Installed feasibility spike.** Build a minimal tray app on each OS and prove safe insertion or a clear copy fallback from packaged builds. Measure cold start, warm latency, and peak memory. Record a baseline for all five languages and prototype the offline renderer against the acceptance fixtures. Benchmark each mixed-language pair now, with a working target of 40 clips per pair across at least four speakers. Use a provisional spike bar of at least 90% correct script on annotated language spans, alongside the raw CPU latency budget below. Compare the Whisper settings and run a second engine if neither configuration clears both bars. If neither clears them, label the pair experimental in previews and record the launch blocker. Choose the shell, the ASR default, and the supported platforms using these results. Keep English–Hindi as the first pilot candidate and advance English–Kannada on its own results.
2. **Three-platform alpha.** Pass the privacy and design checkpoints above. Deliver onboarding, all five language choices, native and Romanized output switches, the tested profiles and explicit experimental labels for pending modes, a downloadable model catalog, the three package families, safe paste/copy, and the app-managed local rewrite preview. Enable a curated rewrite model first. Validate a second GGUF and local import during alpha before advertising bring-your-own-model support. Build per-platform verification into the release workflow.
3. **Multilingual pilot.** Recruit speakers who already switch languages during dictation. Evaluate each of the five languages separately. For each English–Hindi and English–Kannada pair in both output modes, start with at least eight held-out speakers and 12 clips each across accents, microphones, and recording conditions. Freeze pack/model versions, script normalization, thresholds, and the evaluation protocol before scoring. Compare the same recordings where input paths allow it. For live tasks, vary which app each participant uses first and use matched prompts. Record Hex’s stable version, model, language constraints and correction settings. Gate each language pair separately.
4. **Stable release.** Finish signed distribution and upgrade tests. Require all five languages and both independent script toggles to pass before promoting the packs. Publish a compact compatibility and quality page. Prioritize offline pack import and reusable glossary sharing based on pilot usage.

### Provisional release criteria

- Measure hotkey response, speech-end-to-insertion latency, and rewrite-preview time separately. Initial budget for a warm 5–10 second clip is p95 of 1.5 seconds for raw insertion and 4 seconds for local rewrite preview on declared reference machines. Report CPU-only and cold-start data as separate results. A deadline or crash always leaves a usable raw transcript if ASR finished.
- Require every deterministic renderer fixture to pass, with zero protected-span mutations. Separately measure end-to-end Romanized spelling acceptability against native-speaker-approved variants, English retention and correction time for each pair. Count unconverted native-script text in Romanized mode and unexpected Latin conversions in native mode. Freeze thresholds before the held-out pilot. Report ASR errors separately from rendering errors.
- On the held-out set, track word error rate, character error rate where useful across scripts, correct script and language boundaries, and exact match for names, URLs, numbers and identifiers. Set numeric per-pack gates from the spike baseline. For a winning mixed-language profile, target at least 20% less median correction time versus Hex on matched tasks without fewer successfully completed dictations.
- Verify zero wrong-target or duplicate insertions in the scripted matrix, including same-window field changes, focus stolen by the preview, secure fields, clipboard contention, delayed paste and retry, and cancellation during inference. Rewrites require an explicit commit and flag changed, added, or dropped protected values in preview. Test known protected values, repeated numbers and swapped identifiers in the validation fixtures.
- Test silence hallucinations, clipped audio, mic loss, permission denial, offline startup, engine crashes or memory exhaustion, incompatible or corrupt packs, disk-full and interrupted downloads, rollback, and upgrade from the previous release.


## Product name

Use **Afterquill** with the approved quill-A mark in app copy, installer display names, icons and release notes. The repository path is now `NullKindLabs/afterquill` (old `NullKindLabs/Hewn` links redirect); bundle ID (`dev.nullkind.hewn`), local data paths and internal crate names remain unchanged for compatibility. Domain and trademark availability for Afterquill are unverified.

## Independent review of the earlier draft

GPT‑6.3 Astra reviewed the draft at medium effort and approved the direction with revisions before implementation. Its findings moved bilingual ASR and memory tests into the first milestone, strengthened the Hex baseline and held-out evaluation, and added insertion failure cases and clean-machine packaging gates. The reviewer checked public documentation. [Astra review](t3-thread://v2/28ac9e4e-7638-4215-a975-b27bb864d3c6/thread:delegated-task:command%3Amcp%3A599be03e-338a-4c4c-8e75-b989fdd5806a%3Adelegate-task%3A93ab9eb8-e7ce-45e9-92c1-9adfa5b315bb) Running Hex and the install tests remains part of the implementation spike and pilot.
