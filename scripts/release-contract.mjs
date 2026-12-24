// Release asset naming and verification contract (modeled on Keyriven's release workflow).
// Shared by the local CLI checker, tests, and the tag-driven GitHub Actions publish job.
import { createHash } from "node:crypto";
import { createReadStream, existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

export const CHECKSUM_FILE = "SHA256SUMS.txt";

/** Alpha asset families per PLAN.md. Stable gates (universal macOS, installer EXE, etc.) are separate. */
export function expectedAssets(version) {
  const v = String(version).replace(/^v/, "");
  return [
    { os: "macos", arch: "arm64", kind: "dmg", file: `Afterquill_${v}_aarch64.dmg` },
    { os: "macos", arch: "arm64", kind: "app-zip", file: `Afterquill_${v}_aarch64.app.zip` },
    { os: "windows", arch: "x64", kind: "portable-zip", file: `Afterquill_${v}_x64_portable.zip` },
    { os: "linux", arch: "amd64", kind: "appimage", file: `Afterquill_${v}_amd64.AppImage` },
    { os: "linux", arch: "amd64", kind: "deb", file: `Afterquill_${v}_amd64.deb` },
  ];
}

export function sha256File(path) {
  return new Promise((resolve, reject) => {
    const hash = createHash("sha256");
    const stream = createReadStream(path);
    stream.on("data", (chunk) => hash.update(chunk));
    stream.on("error", reject);
    stream.on("end", () => resolve(hash.digest("hex")));
  });
}

export function parseChecksums(text) {
  const entries = new Map();
  const errors = [];
  const lines = text.replace(/\r\n/g, "\n").split("\n").filter((line) => line.trim() !== "");
  for (const line of lines) {
    const match = /^([0-9a-f]{64})  (.+)$/.exec(line);
    if (!match) {
      errors.push(`malformed checksum line: ${JSON.stringify(line)}`);
      continue;
    }
    const [, digest, file] = match;
    if (entries.has(file)) {
      errors.push(`duplicate checksum entry for ${file}`);
      continue;
    }
    entries.set(file, digest);
  }
  return { entries, errors };
}

/** Render a SHA256SUMS.txt compatible with `sha256sum -c` / `shasum -a 256 -c`. */
export async function buildChecksumFile(dir, files) {
  const lines = [];
  for (const file of [...files].sort()) {
    lines.push(`${await sha256File(join(dir, file))}  ${file}`);
  }
  return `${lines.join("\n")}\n`;
}

export async function verifyReleaseDir(dir, version) {
  const errors = [];
  const assets = [];
  const expected = expectedAssets(version);
  const expectedNames = new Set(expected.map((a) => a.file));
  if (!existsSync(dir)) {
    return { ok: false, errors: [`release directory does not exist: ${dir}`], assets: [] };
  }
  const present = readdirSync(dir);
  const checksumPath = join(dir, CHECKSUM_FILE);
  if (!existsSync(checksumPath)) {
    errors.push(`missing ${CHECKSUM_FILE}`);
  }
  let checksums = new Map();
  if (existsSync(checksumPath)) {
    const parsed = parseChecksums(readFileSync(checksumPath, "utf8"));
    errors.push(...parsed.errors);
    checksums = parsed.entries;
    for (const listed of checksums.keys()) {
      if (!expectedNames.has(listed)) errors.push(`checksum file lists unexpected asset: ${listed}`);
    }
  }
  for (const asset of expected) {
    const path = join(dir, asset.file);
    if (!existsSync(path)) {
      errors.push(`missing expected asset: ${asset.file}`);
      continue;
    }
    const size = statSync(path).size;
    if (size <= 0) {
      errors.push(`expected asset is empty: ${asset.file}`);
      continue;
    }
    const digest = await sha256File(path);
    if (!checksums.has(asset.file)) {
      errors.push(`expected asset is not listed in ${CHECKSUM_FILE}: ${asset.file}`);
    } else if (checksums.get(asset.file) !== digest) {
      errors.push(`checksum mismatch for ${asset.file}: ${CHECKSUM_FILE} has ${checksums.get(asset.file)}, actual ${digest}`);
    }
    assets.push({ ...asset, size, sha256: digest });
  }
  for (const file of present) {
    if (file !== CHECKSUM_FILE && !expectedNames.has(file)) {
      errors.push(`unexpected asset in release directory: ${file}`);
    }
  }
  return { ok: errors.length === 0, errors, assets };
}
