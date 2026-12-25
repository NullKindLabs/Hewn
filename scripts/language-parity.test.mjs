import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const read = (path) => readFileSync(join(root, path), "utf8");

// Afterquill's subset of whisper.cpp's g_lang, in picker order. The worker
// sources are outside version control, so keep the snapshot tied to the pin.
const whisperCommit = "96ec4d9823e9d0211944172da35f9f29134af990";
const languages = {
  en: "English", es: "Spanish", fr: "French", hi: "Hindi", kn: "Kannada",
  bn: "Bengali", ta: "Tamil", te: "Telugu", ml: "Malayalam", mr: "Marathi",
  gu: "Gujarati", pa: "Punjabi", ur: "Urdu", ne: "Nepali", de: "German",
  it: "Italian", pt: "Portuguese", ja: "Japanese", ko: "Korean",
  zh: "Chinese", ar: "Arabic", ru: "Russian",
};
const labels = Object.entries({ auto: "Auto", ...languages });
const codes = labels.map(([code]) => code);

function extract(source, pattern) {
  const match = source.match(pattern);
  assert.ok(match, "Missing declaration matching " + pattern);
  return match[1];
}

test("Swift SpokenLanguage cases and labels match the picker", () => {
  const swift = read("apps/macos/Sources/HewnApp/Models.swift");
  const body = extract(swift, /enum SpokenLanguage\b[^{]*\{([\s\S]*?)\n\}/);
  const cases = [...body.matchAll(/^\s*case\s+(\w+)(?:\s*=\s*"([^"]+)")?/gm)];
  assert.deepEqual(cases.map(([, name, raw]) => raw ?? name), codes);
  const names = [...body.matchAll(/case\s+\.(\w+):\s*return\s+"([^"]+)"/g)];
  assert.deepEqual(names.map(([, code, label]) => [code, label]), labels);
});

test("Swift, TypeScript and Rust agree on which languages must open in Review", () => {
  const swift = extract(read("apps/macos/Sources/HewnApp/Models.swift"),
    /var isExperimental: Bool\s*\{[\s\S]*?case ([^:]+): return true/);
  const rust = extract(read("crates/hewn-core/src/lang.rs"),
    /fn speech_is_reliable[\s\S]*?match self \{\s*([^=]+)=> false/);
  const swiftCodes = [...swift.matchAll(/\.(\w+)/g)].map(([, code]) => code);
  const rustCodes = [...rust.matchAll(/\w+/g)].map(([code]) => code.toLowerCase());
  assert.ok(rustCodes.length > 0);
  assert.deepEqual(swiftCodes, rustCodes);
  const desktop = extract(read("apps/desktop/src/lib/format.ts"), /const BETA_LANGUAGES[^=]+= \[([^\]]+)\]/);
  assert.deepEqual([...desktop.matchAll(/"(\w+)"/g)].map(([, code]) => code), rustCodes);
});

test("Swift and Rust agree on the special models and what the large one fixes", () => {
  const swift = read("apps/macos/Sources/HewnApp/Models.swift");
  const rust = read("crates/hewn-runtime/src/models.rs");
  assert.equal(extract(swift, /let largeSpeechModelId = "([^"]+)"/), extract(rust, /const LARGE_SPEECH_MODEL_ID: &str = "([^"]+)"/));
  assert.equal(extract(swift, /let defaultSpeechModelId = "([^"]+)"/), extract(rust, /const ENGLISH_TRANSLATION_MODEL_ID: &str = "([^"]+)"/));
  const catalog = JSON.parse(read("catalog/catalog.json")).payload.models.map((m) => m.id);
  for (const name of ["LARGE_SPEECH_MODEL_ID", "TRANSLATION_MODEL_ID", "ENGLISH_TRANSLATION_MODEL_ID"]) {
    assert.ok(catalog.includes(extract(rust, new RegExp(`const ${name}: &str = "([^"]+)"`))), name);
  }
  const fixedRust = extract(read("crates/hewn-core/src/lang.rs"), /fn large_speech_is_reliable[^{]+\{\s*self == SpokenLanguage::(\w+)/);
  assert.equal(extract(swift, /func isExperimental\(withLargeModel[^{]+\{[^}]*self == \.(\w+)/), fixedRust.toLowerCase());
});

test("Rust SpokenLanguage, ALL, SUPPORTED and Whisper hints agree", () => {
  const rust = read("crates/hewn-core/src/lang.rs");
  const variants = extract(rust, /pub enum SpokenLanguage\s*\{([^}]+)\}/);
  assert.deepEqual([...variants.matchAll(/\b(\w+)\s*,/g)].map(([, v]) => v.toLowerCase()), codes);
  const all = extract(rust, /pub const ALL:[^=]+=\s*\[([^\]]+)\]/);
  const supported = extract(rust, /pub const SUPPORTED:[^=]+=\s*\[([^\]]+)\]/);
  const entries = (body) => [...body.matchAll(/SpokenLanguage::(\w+)/g)].map(([, v]) => v.toLowerCase());
  assert.deepEqual(entries(all), codes, "ALL includes Auto");
  assert.deepEqual(entries(supported), Object.keys(languages), "SUPPORTED excludes Auto");

  const arms = (body) => [...body.matchAll(/SpokenLanguage::(\w+)\s*=>\s*"([^"]+)"/g)]
    .map(([, variant, value]) => [variant.toLowerCase(), value]);
  assert.deepEqual(arms(extract(rust, /pub fn code\([^{}]+\{([^}]+)/)), codes.map((code) => [code, code]));
  assert.deepEqual(arms(extract(rust, /pub fn display_name\([^{}]+\{([^}]+)/)), labels);
  assert.match(rust, /pub fn to_whisper_code\([^{}]+\{\s*self\.code\(\)\s*\}/);
});

test("TypeScript SpokenLanguage and picker labels match the same ordered choices", () => {
  const types = read("apps/desktop/src/lib/types.ts");
  const union = extract(types, /export type SpokenLanguage\s*=\s*([^;]+);/);
  assert.deepEqual([...union.matchAll(/"([^"]+)"/g)].map(([, code]) => code), codes);
  const format = read("apps/desktop/src/lib/format.ts");
  const options = extract(format, /const SPOKEN_LANGUAGES:[^=]+=\s*\{([\s\S]*?)\n\};/);
  const rows = [...options.matchAll(/(\w+):\s*\{\s*label:\s*"([^"]+)"/g)];
  assert.deepEqual(rows.map(([, code, label]) => [code, label]), labels);
});

test("22 explicit languages are backed by the pinned whisper.cpp revision", () => {
  assert.equal(Object.keys(languages).length, 22);
  const bundle = read("scripts/bundle-workers.sh");
  assert.equal(extract(bundle, /^WHISPER_COMMIT="([^"]+)"/m), whisperCommit,
    "Recheck the language snapshot against the new whisper.cpp revision");
});

test("cached whisper.cpp recognizes each explicit code and handles Auto separately", (t) => {
  const build = process.env.HEWN_WORKER_BUILD_DIR || join(root, "target/worker-build");
  const path = join(build, "src/whisper/src/whisper.cpp");
  if (!existsSync(path)) return t.skip("Worker sources absent, using pinned snapshot only");

  const source = readFileSync(path, "utf8");
  const table = extract(source, /\bg_lang\s*=\s*\{([\s\S]*?)\n\};/);
  const names = new Map([...table.matchAll(/\{\s*"(\w+)",\s*\{\s*\d+,\s*"([^"]+)"/g)]
    .map(([, code, name]) => [code, name]));
  for (const [code, label] of Object.entries(languages)) {
    assert.equal(names.get(code), label.toLowerCase(), "whisper.cpp language " + code);
  }
  assert.equal(names.has("auto"), false);
  assert.match(source, /strcmp\(params\.language,\s*"auto"\)\s*==\s*0/);
});
