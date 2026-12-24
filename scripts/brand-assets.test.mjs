// Brand/icon/package regression checks for Afterquill. Pure local file inspection.
import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const iconsDir = join(root, "apps/desktop/src-tauri/icons");
const APPROVED_ICON_SHA = "f61a0e26d9a2c4d3ddffc13a3ae8aaf2e8559303344bb0f2bb3c7bfcf0e2dfa2";
const APPROVED_MARK_SHA = "6571789a4b0b9a36f911f6f774918f704ab08f2644ae09e2c932a18b8ff0fcf6";
const MARK_PATH =
  "M2 445 198 41C222-10 299-12 322 41L384 182Q339 193 294 214L259 128 187 288C332 183 483 186 549 166Q540 193 516 225Q494 236 452 241Q474 246 498 247Q464 292 391 310Q414 311 434 306L496 445H386Q382 445 380 441L335 332Q226 332 164 362L129 441Q127 445 122 445ZM59 407Q185 284 410 233Q224 289 59 407Z";

function sha256(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function pngSize(buffer) {
  assert.equal(buffer.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
  assert.equal(buffer.subarray(12, 16).toString("ascii"), "IHDR");
  return { width: buffer.readUInt32BE(16), height: buffer.readUInt32BE(20), colorType: buffer[25] };
}

function assertPngSize(path, width, height) {
  const size = pngSize(readFileSync(path));
  assert.equal(size.width, width, `${relative(root, path)} width`);
  assert.equal(size.height, height, `${relative(root, path)} height`);
  assert.equal(size.colorType, 6, `${relative(root, path)} should be RGBA`);
}

test("approved Afterquill SVG sources are copied byte-for-byte", () => {
  assert.equal(sha256(join(iconsDir, "afterquill-icon.svg")), APPROVED_ICON_SHA);
  assert.equal(sha256(join(iconsDir, "afterquill-mark.svg")), APPROVED_MARK_SHA);
  assert.equal(sha256(join(iconsDir, "source.svg")), APPROVED_ICON_SHA);
  assert.equal(sha256(join(root, "apps/desktop/public/favicon.svg")), APPROVED_ICON_SHA);
  const swift = readFileSync(join(root, "apps/macos/Sources/HewnApp/AfterquillMark.swift"), "utf8");
  assert.ok(swift.includes(`"${MARK_PATH}"`), "Swift mark path matches approved SVG");
  const desktop = readFileSync(join(root, "apps/desktop/src/components/Artwork.tsx"), "utf8");
  assert.ok(desktop.includes(MARK_PATH), "desktop BrandMark path matches approved SVG");
});

test("desktop and native icon assets are regenerated from approved sources at expected sizes", () => {
  const sizes = {
    "32x32.png": [32, 32],
    "64x64.png": [64, 64],
    "128x128.png": [128, 128],
    "128x128@2x.png": [256, 256],
    "icon.png": [512, 512],
    "Square30x30Logo.png": [30, 30],
    "Square44x44Logo.png": [44, 44],
    "Square71x71Logo.png": [71, 71],
    "Square89x89Logo.png": [89, 89],
    "Square107x107Logo.png": [107, 107],
    "Square142x142Logo.png": [142, 142],
    "Square150x150Logo.png": [150, 150],
    "Square284x284Logo.png": [284, 284],
    "Square310x310Logo.png": [310, 310],
    "StoreLogo.png": [50, 50],
  };
  for (const [file, [w, h]] of Object.entries(sizes)) {
    assertPngSize(join(iconsDir, file), w, h);
  }
  const pngs = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const full = join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name.endsWith(".png")) pngs.push(full);
    }
  };
  walk(iconsDir);
  assert.ok(pngs.length >= 48, `expected desktop/mobile icon PNGs, found ${pngs.length}`);
  for (const file of pngs) {
    const data = readFileSync(file);
    const { width, height, colorType } = pngSize(data);
    assert.ok(width > 0 && height > 0, `${relative(root, file)} dimensions`);
    assert.equal(colorType, 6, `${relative(root, file)} RGBA`);
  }
});

test("native macOS ICNS contains 16-1024px PNG representations", () => {
  const data = readFileSync(join(iconsDir, "icon.icns"));
  assert.equal(data.subarray(0, 4).toString("ascii"), "icns");
  assert.equal(data.readUInt32BE(4), data.length);
  const expected = new Map([
    ["icp4", 16], ["icp5", 32], ["icp6", 64], ["ic07", 128], ["ic08", 256],
    ["ic09", 512], ["ic10", 1024], ["ic11", 32], ["ic12", 64], ["ic13", 256], ["ic14", 512],
  ]);
  let offset = 8;
  const seen = new Set();
  while (offset + 8 <= data.length) {
    const type = data.subarray(offset, offset + 4).toString("ascii");
    const length = data.readUInt32BE(offset + 4);
    assert.ok(length >= 8 && offset + length <= data.length, `icns chunk ${type} length`);
    const payload = data.subarray(offset + 8, offset + length);
    const size = pngSize(payload);
    assert.equal(size.width, expected.get(type), `${type} width`);
    assert.equal(size.height, expected.get(type), `${type} height`);
    assert.equal(size.colorType, 6, `${type} RGBA`);
    seen.add(type);
    offset += length;
  }
  assert.equal(offset, data.length, "icns chunks cover exact file length");
  for (const type of expected.keys()) assert.ok(seen.has(type), `icns missing ${type}`);
});

test("ICO contains 16-256px RGBA PNG frames", () => {
  const data = readFileSync(join(iconsDir, "icon.ico"));
  assert.equal(data.readUInt16LE(0), 0);
  assert.equal(data.readUInt16LE(2), 1);
  const count = data.readUInt16LE(4);
  assert.ok(count >= 6, `ico frame count ${count}`);
  const widths = new Set();
  for (let i = 0; i < count; i++) {
    const entry = 6 + i * 16;
    const width = data[entry] === 0 ? 256 : data[entry];
    const height = data[entry + 1] === 0 ? 256 : data[entry + 1];
    const bytes = data.readUInt32LE(entry + 8);
    const offset = data.readUInt32LE(entry + 12);
    assert.equal(width, height, "ico frame square");
    const png = data.subarray(offset, offset + bytes);
    const size = pngSize(png);
    assert.equal(size.width, width);
    assert.equal(size.height, height);
    assert.equal(size.colorType, 6);
    widths.add(width);
  }
  for (const expected of [16, 24, 32, 48, 64, 128, 256]) {
    assert.ok(widths.has(expected), `ico missing ${expected}px`);
  }
});

test("macOS package, plist, DMG builder and desktop config reference Afterquill while stable IDs stay intact", () => {
  const info = readFileSync(join(root, "apps/macos/Info.plist"), "utf8");
  for (const token of [
    "<string>Afterquill</string>",
    "<key>CFBundleIdentifier</key>\n  <string>dev.nullkind.hewn</string>",
    "<key>CFBundleIconFile</key>\n  <string>icon.icns</string>",
    "Afterquill captures your voice locally",
    "double-tap for hands-free",
  ]) {
    assert.ok(info.includes(token), `Info.plist missing ${JSON.stringify(token)}`);
  }
  assert.ok(!info.includes("<string>Hewn</string>"), "no stale Hewn bundle name");
  const pkg = readFileSync(join(root, "apps/macos/Package.swift"), "utf8");
  assert.ok(pkg.includes('.executable(name: "Afterquill", targets: ["Afterquill"])'));
  assert.ok(pkg.includes('name: "Afterquill"'));
  const build = readFileSync(join(root, "apps/macos/scripts/build-dmg.sh"), "utf8");
  for (const token of ["Afterquill.app", "Afterquill-${VERSION}-macos-arm64-unsigned.dmg", "Contents/MacOS/Afterquill", "icon.icns"]) {
    assert.ok(build.includes(token), `build-dmg missing ${token}`);
  }
  assert.ok(!/\bHewn\b/.test(build), "build-dmg has no stale Hewn branding");
  const tauri = JSON.parse(readFileSync(join(root, "apps/desktop/src-tauri/tauri.conf.json"), "utf8"));
  assert.equal(tauri.productName, "Afterquill");
  assert.equal(tauri.identifier, "dev.nullkind.hewn");
  assert.ok(tauri.app.windows[0].title === "Afterquill");
  assert.ok(tauri.bundle.icon.includes("icons/icon.icns"));
  assert.ok(tauri.bundle.icon.includes("icons/icon.ico"));
  const index = readFileSync(join(root, "apps/desktop/index.html"), "utf8");
  assert.ok(index.includes("<title>Afterquill</title>"));
  const desktopInfo = readFileSync(join(root, "apps/desktop/src-tauri/Info.plist"), "utf8");
  assert.ok(desktopInfo.includes("Afterquill records your voice"));
});

test("no stale Afterword branding and no user-visible Hewn branding remain", () => {
  const files = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if ([".git", "node_modules", "target", "dist", ".build", "gen"].includes(entry.name)) continue;
      const full = join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (/\.(md|swift|rs|tsx|ts|html|css|json|plist|sh|mjs|py|cpp|txt)$/.test(entry.name)) files.push(full);
    }
  };
  walk(root);
  for (const file of files) {
    if (relative(root, file) === "scripts/brand-assets.test.mjs") continue;
    const text = readFileSync(file, "utf8");
    assert.ok(!text.includes("Afterword"), `stale Afterword branding in ${relative(root, file)}`);
  }
  const visibleFiles = [
    "apps/macos/Info.plist",
    "apps/macos/Package.swift",
    "apps/macos/scripts/build-dmg.sh",
    "apps/desktop/index.html",
    "apps/desktop/src-tauri/tauri.conf.json",
    "apps/desktop/src-tauri/Info.plist",
    "apps/desktop/src-tauri/resources/worker/LICENSES.txt",
    "scripts/bundle-workers.sh",
  ];
  for (const file of visibleFiles) {
    const text = readFileSync(join(root, file), "utf8");
    assert.ok(!/\bHewn\b/.test(text), `stale Hewn branding in ${file}`);
  }
  for (const dir of ["apps/macos/Sources/HewnApp", "apps/desktop/src/components", "apps/desktop/src/lib"]) {
    for (const entry of readdirSync(join(root, dir))) {
      if (!/\.(swift|tsx|ts)$/.test(entry)) continue;
      const file = join(root, dir, entry);
      const text = readFileSync(file, "utf8");
      assert.ok(!/\bHewn\b/.test(text), `stale Hewn branding in ${relative(root, file)}`);
    }
  }
});
