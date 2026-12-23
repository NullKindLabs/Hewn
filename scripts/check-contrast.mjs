#!/usr/bin/env node
// Verifies the semantic color tokens in apps/desktop/src/styles.css against WCAG 2.x contrast:
// body text >= 4.5:1, large/control boundaries >= 3:1. Pure local computation.
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const css = readFileSync(join(root, "apps/desktop/src/styles.css"), "utf8");

function block(selector) {
  const start = css.indexOf(selector);
  if (start < 0) throw new Error(`Missing selector ${selector}`);
  const open = css.indexOf("{", start);
  const close = css.indexOf("}", open);
  const body = css.slice(open + 1, close);
  const vars = {};
  for (const m of body.matchAll(/--([a-z0-9-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) {
    vars[m[1]] = m[2].toLowerCase();
  }
  return vars;
}

const light = block('[data-theme="light"]');
const dark = block('[data-theme="dark"]');

function channel(c) {
  const v = c / 255;
  return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
}
function luminance(hex) {
  const h = hex.replace("#", "");
  const r = parseInt(h.slice(0, 2), 16);
  const g = parseInt(h.slice(2, 4), 16);
  const b = parseInt(h.slice(4, 6), 16);
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}
function contrast(a, b) {
  const l1 = luminance(a);
  const l2 = luminance(b);
  const [hi, lo] = l1 >= l2 ? [l1, l2] : [l2, l1];
  return (hi + 0.05) / (lo + 0.05);
}

const pairs = [
  ["body text on window", "text", "window", 4.5],
  ["body text on surface", "text", "surface", 4.5],
  ["secondary text on window", "text-2", "window", 4.5],
  ["secondary text on surface", "text-2", "surface", 4.5],
  ["muted text on window", "muted", "window", 4.5],
  ["muted text on surface", "muted", "surface", 4.5],
  ["muted text on surface-2", "muted", "surface-2", 4.5],
  ["primary text / link on window", "primary", "window", 4.5],
  ["primary text / link on surface", "primary", "surface", 4.5],
  ["text on primary action", "on-primary", "primary", 4.5],
  ["text on primary-soft", "text", "primary-soft", 4.5],
  ["attention text on attention-soft", "attention-text", "attention-soft", 4.5],
  ["text on attention action", "on-attention", "attention", 4.5],
  ["attention icon on surface (non-text)", "attention", "surface", 3.0],
  ["ok text on ok-soft", "ok-text", "ok-soft", 4.5],
  ["attention text on mark-soft", "attention-text", "mark-soft", 4.5],
  ["diff deletion text", "diff-del-text", "diff-del-bg", 4.5],
  ["diff insertion text", "diff-ins-text", "diff-ins-bg", 4.5],
  ["toast text on toast background", "window", "text", 4.5],
  ["control border on surface (non-text)", "line-strong", "surface", 3.0],
  ["control border on window (non-text)", "line-strong", "window", 3.0],
  ["focus ring on window (non-text)", "focus", "window", 3.0],
  ["HUD title on HUD fallback", "hud-text", "hud-bg-solid", 4.5],
  ["HUD hint on HUD fallback", "hud-muted", "hud-bg-solid", 4.5],
  ["HUD confirmed-insertion title/check on HUD fallback", "hud-ok", "hud-bg-solid", 4.5],
  ["HUD copy title accent on HUD fallback", "hud-accent", "hud-bg-solid", 4.5],
  ["HUD warning title/glyph on HUD fallback", "hud-warn", "hud-bg-solid", 4.5],
  ["HUD error title/glyph on HUD fallback", "hud-error", "hud-bg-solid", 4.5],
  ["HUD swarm listening/rows color (non-text)", "swarm-base", "hud-bg-solid", 3.0],
  ["HUD swarm idle cluster (non-text)", "swarm-dim", "hud-bg-solid", 3.0],
  ["HUD confirmed check swarm (non-text)", "swarm-check", "hud-bg-solid", 3.0],
];

let failed = 0;
let total = 0;
for (const [theme, vars] of [
  ["light", light],
  ["dark", dark],
]) {
  console.log(`\n${theme}`);
  for (const [label, fg, bg, minimum] of pairs) {
    total += 1;
    if (!vars[fg] || !vars[bg]) {
      console.log(`  MISSING ${label} (${fg} / ${bg})`);
      failed += 1;
      continue;
    }
    const ratio = contrast(vars[fg], vars[bg]);
    const pass = ratio >= minimum;
    if (!pass) failed += 1;
    console.log(`  ${pass ? "PASS" : "FAIL"} ${ratio.toFixed(2).padStart(5)}:1  (min ${minimum})  ${label}  [${vars[fg]} on ${vars[bg]}]`);
  }
}
console.log(`\n${total - failed}/${total} contrast checks passed.`);
if (failed > 0) process.exit(1);
