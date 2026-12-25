# Third-party notices

Afterquill's own source is MIT-licensed (NullKind Labs). The preview bundles or downloads the following third-party components; verify notices before public distribution.

## Bundled in the app / runtime

| Component | Use | License | Source |
| --- | --- | --- | --- |
| whisper.cpp v1.9.6 (`whisper-cli`, commit `96ec4d98…`) | Static speech recognition worker bundled in `Contents/Resources/worker` (embedded Metal library, Accelerate, no Homebrew dylibs/backends) | MIT | https://github.com/ggml-org/whisper.cpp |
| `hewn-whisper-helper` prototype (same pinned whisper.cpp source) | Warm speech helper, on by default; same static libs/decode settings | MIT | https://github.com/ggml-org/whisper.cpp |
| llama.cpp b12977 (`llama-completion`, commit `1579b025…`, CPU-only) | Static optional rewrite and translation worker bundled in `Contents/Resources/resources/worker` | MIT | https://github.com/ggml-org/llama.cpp |
| ggml (upstream submodule of both pinned commits) | Compiled statically into the two workers; no bundled `.dylib`, dynamic backend or OpenMP dependency | MIT | https://github.com/ggml-org/ggml |
| Fraunces (via `@fontsource/fraunces`) | Display headings | SIL Open Font License 1.1 | https://fonts.google.com/specimen/Fraunces |
| Source Sans 3 (via `@fontsource/source-sans-3`) | UI and draft body text | SIL Open Font License 1.1 | https://fonts.google.com/specimen/Source+Sans+3 |
| Noto Sans Devanagari (via `@fontsource/noto-sans-devanagari`) | Hindi script fallback / shaping | SIL Open Font License 1.1 | https://fonts.google.com/noto/specimen/Noto+Sans+Devanagari |
| Noto Sans Kannada (via `@fontsource/noto-sans-kannada`) | Kannada script fallback / shaping | SIL Open Font License 1.1 | https://fonts.google.com/noto/specimen/Noto+Sans+Kannada |
| Tauri 2, wry, tao and Rust crates | Desktop shell | MIT / Apache-2.0 (per crate) | https://tauri.app |
| React 18, Vite, TypeScript, `@tauri-apps/api`, `@tauri-apps/plugin-dialog`, `@tauri-apps/plugin-global-shortcut`, `@fontsource/*` | Frontend build/runtime | MIT / Apache-2.0 / OFL-1.1 (fonts) | package metadata in `node_modules` |
| cpal | Microphone capture | Apache-2.0 | https://github.com/RustAudio/cpal |
| objc2 / objc2-app-kit / objc2-foundation | NSPasteboard and NSWorkspace bindings | MIT / Apache-2.0 / Zlib | https://github.com/madsmtm/objc2 |

The worker bundle includes `LICENSES.txt` next to the two static binaries and links only `/System` and `/usr/lib` libraries/frameworks (Accelerate, Foundation, Metal/MetalKit for whisper; Accelerate/Foundation/CoreFoundation for llama on this build). Sources are pinned and SHA-256 checked by `scripts/bundle-workers.sh`; confirm upstream license texts before release.

## Downloaded only after explicit user action (not in installers)

| Component | Use | License | Provenance |
| --- | --- | --- | --- |
| Whisper Small multilingual weights, q5_1 ggml (`ggml-small-q5_1.bin`) | Speech recognition for 22 languages | MIT (OpenAI Whisper weights; conversion by whisper.cpp) | https://huggingface.co/ggerganov/whisper.cpp |
| Whisper Large v3 multilingual weights, q5_0 ggml (`ggml-large-v3-q5_0.bin`) | Optional speech recognition for Kannada, Hindi, Tamil and the Beta languages | MIT (OpenAI Whisper weights; conversion by whisper.cpp) | https://huggingface.co/ggerganov/whisper.cpp |
| Gemma 4 E2B Instruct Q4_0 GGUF (`gemma-4-E2B-it-Q4_0.gguf`) | Optional local translation | Apache-2.0 (model: Google DeepMind; GGUF conversion by ggml-org) | https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF |
| SmolLM2-360M-Instruct Q4_K_M GGUF | Optional local rewrite draft | Apache-2.0 (model: Hugging Face SmolLM2-360M-Instruct; quantization by bartowski) | https://huggingface.co/bartowski/SmolLM2-360M-Instruct-GGUF |

Model files are fetched only from the signed catalog's allowlisted Hugging Face URLs after the user presses Download. License texts are linked in `catalog/catalog.json` and shown in the app before download. User-supplied imports are labelled as such; Afterquill does not verify rights to use them.

## Development-only tooling (not shipped)

Playwright Core (Apache-2.0) is used only for local browser-preview verification scripts. The secret catalog signing key is not in the repository or the app; the app contains only the public key.
