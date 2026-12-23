#!/usr/bin/env node
// Exports real hewn-core outputs to static fixtures for the browser-only design preview.
// The preview is explicitly labelled and never runs inference; the desktop app calls Rust directly.
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const bin = join(root, "target/debug/hewn");
const outFile = join(root, "apps/desktop/src/preview/fixtures.json");

function run(args) {
  return JSON.parse(execFileSync(bin, args, { encoding: "utf8", cwd: root }));
}

function render(text, { lang = "auto", hi = "native", kn = "native", protect = "" } = {}) {
  const args = ["render", "--json", "--text", text, "--lang", lang, "--hi", hi, "--kn", kn];
  if (protect) args.push("--protect", protect);
  return run(args);
}

const renders = {
  hinglish: render("भाई कल meeting है, please join at 5 PM.", { hi: "romanized" }),
  kanglish: render("ನಾಳೆ meeting ಇದೆ, please join.", { kn: "romanized" }),
  mixedBoth: render("भाई कल meeting है और ನಾಳೆ meeting ಇದೆ.", { hi: "romanized", kn: "romanized" }),
  hiNative: render("क्या कर रहे हो?", { hi: "native", lang: "hi" }),
  hiRomanized: render("क्या कर रहे हो?", { hi: "romanized" }),
  knNative: render("ನಾಳೆ meeting ಇದೆ, please join.", { kn: "native", lang: "kn" }),
  ambiguous: render("kya kar rahe ho?", { lang: "hi", hi: "native" }),
  cast: render("कल send PR_42 to https://example.com", { hi: "romanized" }),
  hinglishNative: render("भाई कल meeting है, please join at 5 PM.", { hi: "native" }),
};

const renderedDraft = "Please send the release notes to Alex tomorrow at 10:30 and remind Priya about PR_42.";
const rewrittenDraft = "Please send the release notes to Alex tomorrow at 10.30 and remind Priya about PR_43.";
const review = run(["review", "--json", "--rendered", renderedDraft, "--rewrite", rewrittenDraft]);

const models = run(["models", "list", "--json", "--data-dir", "/tmp/hewn-verify-data"]);
// The preview shows the curated models as installed so evaluated UI states can be inspected in a
// browser; the banner clearly marks this as synthetic fixture data.
const installed = models.installed;

const fixtures = {
  generatedBy: "scripts/export-preview-fixtures.mjs using the real hewn-core CLI (deterministic fixtures only)",
  syntheticPreview: true,
  renders,
  rewrite: {
    sessionId: "preview-rewrite",
    rendered: renderedDraft,
    rewrite: rewrittenDraft,
    review: review.review,
  },
  extraSessions: {
    "preview-hinglish": {
      input: "भाई कल meeting है, please join at 5 PM.",
      hiScript: "romanized",
      knScript: "native",
      render: renders.hinglish,
    },
    "preview-kanglish": {
      input: "ನಾಳೆ meeting ಇದೆ, please join.",
      hiScript: "native",
      knScript: "romanized",
      render: renders.kanglish,
    },
    "preview-ambiguous": {
      input: "kya kar rahe ho?",
      hiScript: "native",
      knScript: "native",
      render: renders.ambiguous,
    },
  },
  catalog: models.catalog,
  installed,
  workers: models.workers,
  dataRoot: models.dataRoot,
  appVersion: models.appVersion,
  sampleAudioTranscript: "Please join the meeting at 5 p.m.",
};

mkdirSync(dirname(outFile), { recursive: true });
writeFileSync(outFile, JSON.stringify(fixtures, null, 2) + "\n");
console.log(`Wrote ${outFile}`);
console.log(`  render fixtures: ${Object.keys(renders).length}; rewrite hunks: ${review.review.hunks.length}; protected changes: ${review.review.protectedChanges.length}`);
