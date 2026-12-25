import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildChecksumFile, expectedAssets, parseChecksums, verifyReleaseDir } from "./release-contract.mjs";

function fixtureRelease() {
  const dir = mkdtempSync(join(tmpdir(), "hewn-release-test-"));
  const version = "0.2.0-preview.1";
  const assets = expectedAssets(version);
  for (const a of assets) writeFileSync(join(dir, a.file), `synthetic ${a.file} bytes`);
  return { dir, version, assets };
}

test("expected asset list covers the three alpha package families", () => {
  const assets = expectedAssets("0.2.0-preview.1");
  assert.deepEqual(
    assets.map((a) => a.file),
    [
      "Afterquill_0.2.0-preview.1_aarch64.dmg",
      "Afterquill_0.2.0-preview.1_aarch64.app.zip",
      "Afterquill_0.2.0-preview.1_x64-setup.exe",
      "Afterquill_0.2.0-preview.1_amd64.AppImage",
      "Afterquill_0.2.0-preview.1_amd64.deb",
    ],
  );
  // Tag prefix is stripped so `v0.2.0` and `0.2.0` produce identical names.
  assert.deepEqual(expectedAssets("v0.2.0"), expectedAssets("0.2.0"));
});

test("valid aggregate directory passes with matching SHA256SUMS.txt", async () => {
  const { dir, version } = fixtureRelease();
  try {
    const sums = await buildChecksumFile(dir, expectedAssets(version).map((a) => a.file));
    writeFileSync(join(dir, "SHA256SUMS.txt"), sums);
    const result = await verifyReleaseDir(dir, version);
    assert.equal(result.ok, true, result.errors.join("\n"));
    assert.equal(result.assets.length, 5);
    const parsed = parseChecksums(sums);
    assert.equal(parsed.errors.length, 0);
    assert.equal(parsed.entries.size, 5);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("missing asset blocks the release", async () => {
  const { dir, version } = fixtureRelease();
  try {
    writeFileSync(join(dir, "SHA256SUMS.txt"), await buildChecksumFile(dir, expectedAssets(version).map((a) => a.file)));
    rmSync(join(dir, `Afterquill_${version}_x64-setup.exe`));
    const result = await verifyReleaseDir(dir, version);
    assert.equal(result.ok, false);
    assert.ok(result.errors.some((e) => e.includes("missing expected asset") && e.includes("x64-setup.exe")));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("tampered asset, extra file, and incomplete checksum list are rejected", async () => {
  const { dir, version, assets } = fixtureRelease();
  try {
    const sums = await buildChecksumFile(dir, assets.map((a) => a.file));
    writeFileSync(join(dir, "SHA256SUMS.txt"), sums);
    // Tamper after checksums are written.
    writeFileSync(join(dir, assets[0].file), "tampered bytes");
    writeFileSync(join(dir, "stray.log"), "should not ship");
    const result = await verifyReleaseDir(dir, version);
    assert.equal(result.ok, false);
    assert.ok(result.errors.some((e) => e.includes("checksum mismatch") && e.includes(assets[0].file)));
    assert.ok(result.errors.some((e) => e.includes("unexpected asset") && e.includes("stray.log")));

    // Remove one asset from the checksum list but keep the file: still a failure.
    const lines = readFileSync(join(dir, "SHA256SUMS.txt"), "utf8").split("\n").filter((l) => !l.includes(assets[4].file));
    writeFileSync(join(dir, "SHA256SUMS.txt"), lines.join("\n"));
    rmSync(join(dir, "stray.log"));
    const second = await verifyReleaseDir(dir, version);
    assert.equal(second.ok, false);
    assert.ok(second.errors.some((e) => e.includes("not listed") && e.includes(assets[4].file)));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("malformed checksum lines and empty assets are rejected", async () => {
  const { dir, version, assets } = fixtureRelease();
  try {
    writeFileSync(join(dir, assets[1].file), "");
    const bogus = `not-a-checksum  ${assets[0].file}\n`;
    writeFileSync(join(dir, "SHA256SUMS.txt"), bogus);
    const result = await verifyReleaseDir(dir, version);
    assert.equal(result.ok, false);
    assert.ok(result.errors.some((e) => e.includes("malformed checksum line")));
    assert.ok(result.errors.some((e) => e.includes("expected asset is empty")));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("release notes only expand the version and the checksums", () => {
  const workflow = readFileSync(new URL("../.github/workflows/release.yml", import.meta.url), "utf8").replace(/\r\n/g, "\n");
  const notes = /<<EOF\n([\s\S]*?)\n\s*EOF\n/.exec(workflow)?.[1];
  assert.ok(notes?.includes("### Highlights"));
  // The heredoc is unquoted: any other backtick or dollar sign would run in the publish job.
  const rest = notes
    .replace(/\\[\\`$]/g, "")
    .replaceAll("${VERSION}", "")
    .replace("$(cat release/SHA256SUMS.txt)", "");
  assert.deepEqual(rest.split("\n").filter((line) => /[`$]/.test(line)), []);
});
