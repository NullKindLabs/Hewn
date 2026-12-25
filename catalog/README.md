# Afterquill model catalog

`catalog/catalog.json` is the signed static catalog embedded in the app (`include_str!` in `crates/hewn-runtime/src/catalog.rs`). It is validated at runtime before any download is offered.

## Envelope and signature

```json
{
  "schemaVersion": 1,
  "keyId": "afterquill-2026",
  "payload": { "schemaVersion": 1, "sequence": 2, "issuedAt": "...", "languagePacks": [...], "models": [...] },
  "signature": "<base64 Ed25519 signature>"
}
```

- Signature is Ed25519 over the compact canonical JSON of `payload` (object keys sorted because `serde_json::Map` uses `BTreeMap` by default). Whitespace in the file does not matter.
- `crates/hewn-runtime/src/catalog.rs` embeds the trusted key id and hex public key. Unknown key ids, bad signatures, unsupported schema versions, duplicate ids, invalid SHA-256 values, missing https/allowlisted hosts, size mismatches, non-`whisper-cli`/`llama-cli` runtimes, rewrite context below 2,048, translation context below 4,096, or language packs other than exactly en/es/fr/hi/kn are rejected.
- The signing key is `afterquill-2026`. It replaced `hewn-dev-2026` on 25 December 2026. A maintainer holds the secret key file (mode 0600) outside the repository, with a backup. It is never in CI, in the repository or in the app. If it is lost, generate a new pair, embed the new public key and change the key id in the same commit. Each app version trusts only the catalog it was built with, so a new key does not affect installed apps.

### Signing workflow

```bash
# 1. Edit the catalog. To edit a signed file, update payload fields and bump sequence.
# 2. Re-sign the payload in place:
cargo run -q -p hewn-cli -- catalog sign \
  --key /path/outside/the/repository/signing-key.json \
  --catalog catalog/catalog.json
# 3. Verify what the build embeds:
cargo run -q -p hewn-cli -- catalog verify
# 4. Rebuild the app (catalog is embedded at compile time):
./apps/macos/scripts/build-dmg.sh
```

Generate a new key pair, outside the repository:

```bash
cargo run -q -p hewn-cli -- catalog keygen --key-id afterquill-YEAR --out /path/outside/the/repository/signing-key.json
# Copy the key id and the printed public key into CATALOG_KEY_ID and CATALOG_PUBLIC_KEY_HEX in crates/hewn-runtime/src/catalog.rs.
```

## Curated models

| Id | Kind | File | Size | SHA-256 | License | Provenance |
| --- | --- | --- | --- | --- | --- | --- |
| `whisper-small-q5_1` | speech | `ggml-small-q5_1.bin` | 190,085,487 bytes | `ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb` | MIT | `ggerganov/whisper.cpp` (OpenAI Whisper Small converted to ggml) |
| `whisper-large-v3-q5_0` | speech | `ggml-large-v3-q5_0.bin` | 1,081,140,203 bytes | `d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1` | MIT | `ggerganov/whisper.cpp` (OpenAI Whisper Large v3 converted to ggml) |
| `gemma-4-e2b-it-q4_0` | translate | `gemma-4-E2B-it-Q4_0.gguf` | 2,841,481,184 bytes | `8e30dff3ac4c8434c49a7036fa15564bdbb6044e42bf04550bf1a096ad7e6a52` | Apache-2.0 | `ggml-org/gemma-4-E2B-it-GGUF` (google/gemma-4-E2B-it) |
| `smollm2-360m-instruct-q4km` | rewrite | `SmolLM2-360M-Instruct-Q4_K_M.gguf` | 270,590,880 bytes | `2fa3f013dcdd7b99f9b237717fa0b12d75bbb89984cc1274be1471a465bac9c2` | Apache-2.0 | `bartowski/SmolLM2-360M-Instruct-GGUF` (HuggingFaceTB/SmolLM2-360M-Instruct) |

Download URLs (allowlisted hosts only). The two newer models are pinned to an upstream commit:

- `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin`
- `https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-q5_0.bin`
- `https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/2a8538c2e2d4687953a86c422c7c623cfd022880/gemma-4-E2B-it-Q4_0.gguf`
- `https://huggingface.co/bartowski/SmolLM2-360M-Instruct-GGUF/resolve/main/SmolLM2-360M-Instruct-Q4_K_M.gguf`

Weights are not bundled in the app or DMG. `requiredStorageBytes` adds working headroom beyond the download; `recommendedRamBytes` values are provisional and have not been validated on the 8 GB reference machine. Gemma 4 used about 4.6 GB of memory while translating on an Apple M4 Pro, the only computer it was tested on. Rewrite model quality (especially Hinglish/Kanglish) is unbenchmarked and labelled experimental.

## Language packs

The catalog exposes exactly five rows: `en`, `es`, `fr` (Latin only, status `preview`) and `hi`, `kn` (native script default, Romanized Hinglish/Kanglish optional, status `experimental` until speech pilot results pass). All five reference the required `whisper-small-q5_1` speech model; script switching never downloads a second model. `statusReason` strings are shown in Local models so the experimental label is explained to users.

## Updating models

1. Confirm license and redistribution rights; record provenance and license URL.
2. Compute size and SHA-256 of the exact upstream file; use https URLs on approved hosts.
3. Bump `sequence` and update the payload; re-sign; verify embedded catalog with the CLI; run `cargo test --workspace` (the signed embedded-catalog test checks verification and platform compatibility).
4. Never publish a catalog whose signature does not verify or that lists hosts outside `APPROVED_ASSET_HOSTS`.
