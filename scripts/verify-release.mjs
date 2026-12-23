#!/usr/bin/env node
// Local release-contract check. Not a publish tool; it only verifies a directory of built assets
// against the expected alpha asset list and SHA256SUMS.txt.
import { writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { buildChecksumFile, expectedAssets, verifyReleaseDir } from "./release-contract.mjs";

function arg(name) {
  const idx = process.argv.indexOf(`--${name}`);
  return idx >= 0 ? process.argv[idx + 1] : undefined;
}

const version = arg("version");
const dir = resolve(arg("dir") ?? "dist-release");

if (process.argv.includes("--write-checksums")) {
  if (!version) {
    console.error("--write-checksums requires --version");
    process.exit(2);
  }
  const files = expectedAssets(version).map((a) => a.file);
  writeFileSync(join(dir, "SHA256SUMS.txt"), await buildChecksumFile(dir, files));
  console.log(`Wrote ${join(dir, "SHA256SUMS.txt")}`);
  process.exit(0);
}

if (!version) {
  console.error("Usage: verify-release.mjs --dir DIR --version 0.1.0 [--write-checksums]");
  process.exit(2);
}

const result = await verifyReleaseDir(dir, version);
if (!result.ok) {
  console.error("Release verification FAILED:");
  for (const e of result.errors) console.error(`  - ${e}`);
  process.exit(1);
}
console.log(`Release directory verified: ${result.assets.length} expected assets + ${"SHA256SUMS.txt"}`);
for (const a of result.assets) {
  console.log(`  ${a.file}  ${a.size} bytes  sha256=${a.sha256}`);
}
