# Afterquill model catalog

`catalog/catalog.json` is the signed static catalog embedded in the app (`include_str!` in `crates/hewn-runtime/src/catalog.rs`). It is validated at runtime before any download is offered.

## Envelope and signature

```json
{
  "schemaVersion": 1,
  "keyId": "hewn-dev-2026",
  "payload": { "schemaVersion": 1, "sequence": 1, "issuedAt": "...", "languagePacks": [...], "models": [...] },
  "signature": "<base64 Ed25519 signature>"
}
```

- Signature is Ed25519 over the compact canonical JSON of `payload` (object keys sorted because `serde_json::Map` uses `BTreeMap` by default). Whitespace in the file does not matter.
- `crates/hewn-runtime/src/catalog.rs` embeds the trusted key id and hex public key. Unknown key ids, bad signatures, unsupported schema versions, duplicate ids, invalid SHA-256 values, missing https/allowlisted hosts, size mismatches, non-`whisper-cli`/`llama-cli` runtimes, rewrite context below 2,048, or language packs other than exactly en/es/fr/hi/kn are rejected.
- Development key: `catalog/keys/dev-signing-key.json` (mode 0600, `hewn-dev-2026`). **This is a development key checked into the workspace for reproducible prototype builds; it must not be used for public releases.** Generate a production key outside the repository, store it only in protected release tooling/CI secrets, update the embedded public key in the same change, and rotate the key id. The key file is never included in app bundles.

### Signing workflow

```bash
# 1. Edit the catalog. To edit a signed file, update payload fields and bump sequence.
# 2. Re-sign the payload in place:
cargo run -q -p hewn-cli -- catalog sign \
  --key catalog/keys/dev-signing-key.json \
  --catalog catalog/catalog.json
# 3. Verify what the build embeds:
cargo run -q -p hewn-cli -- catalog verify
# 4. Rebuild the app (catalog is embedded at compile time):
cd apps/desktop && npx tauri build --bundles app,dmg
```

Generate a new development key pair (outside the app bundle):

```bash
cargo run -q -p hewn-cli -- catalog keygen --key-id hewn-dev-2026 --out catalog/keys/dev-signing-key.json
# Copy the printed public key into CATALOG_PUBLIC_KEY_HEX in crates/hewn-runtime/src/catalog.rs.
```

## Curated models

| Id | Kind | File | Size | SHA-256 | License | Provenance |
| --- | --- | --- | --- | --- | --- | --- |
| `whisper-small-q5_1` | speech | `ggml-small-q5_1.bin` | 190,085,487 bytes | `ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb` | MIT | `ggerganov/whisper.cpp` (OpenAI Whisper Small converted to ggml) |
| `smollm2-360m-instruct-q4km` | rewrite | `SmolLM2-360M-Instruct-Q4_K_M.gguf` | 270,590,880 bytes | `2fa3f013dcdd7b99f9b237717fa0b12d75bbb89984cc1274be1471a465bac9c2` | Apache-2.0 | `bartowski/SmolLM2-360M-Instruct-GGUF` (HuggingFaceTB/SmolLM2-360M-Instruct) |

Download URLs (allowlisted hosts only):

- `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin`
- `https://huggingface.co/bartowski/SmolLM2-360M-Instruct-GGUF/resolve/main/SmolLM2-360M-Instruct-Q4_K_M.gguf`

Weights are not bundled in the app or DMG. `requiredStorageBytes` adds working headroom beyond the download; `recommendedRamBytes` values are provisional and have not been validated on the 8 GB reference machine. Rewrite model quality (especially Hinglish/Kanglish) is unbenchmarked and labelled experimental.

## Language packs

The catalog exposes exactly five rows: `en`, `es`, `fr` (Latin only, status `preview`) and `hi`, `kn` (native script default, Romanized Hinglish/Kanglish optional, status `experimental` until speech pilot results pass). All five reference the same shared `whisper-small-q5_1` speech model; script switching never downloads a second model. `statusReason` strings are shown in Local models so the experimental label is explained to users.

## Updating models

1. Confirm license and redistribution rights; record provenance and license URL.
2. Compute size and SHA-256 of the exact upstream file; use https URLs on approved hosts.
3. Bump `sequence` and update the payload; re-sign; verify embedded catalog with the CLI; run `cargo test --workspace` (the signed embedded-catalog test checks verification and platform compatibility).
4. Never publish a catalog whose signature does not verify or that lists hosts outside `APPROVED_ASSET_HOSTS`.
