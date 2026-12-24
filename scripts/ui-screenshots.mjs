#!/usr/bin/env node
// Design/state screenshot harness for the browser-only preview build. It uses the static
// fixtures, never a microphone or model, and checks for uncaught page/console errors.
import { chromium } from "playwright-core";
import { existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "docs/screenshots");
mkdirSync(outDir, { recursive: true });

const chromeCandidates = [
  process.env.HEWN_CHROME_PATH,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
  chromium.executablePath(),
];
const executablePath = chromeCandidates.find((p) => p && existsSync(p));
if (!executablePath) {
  console.error("No local Chromium-based browser found for screenshots.");
  process.exit(1);
}
const base = process.env.HEWN_PREVIEW_URL || "http://127.0.0.1:4173";
const browser = await chromium.launch({ executablePath, headless: true });
const errors = [];
const shots = [];

function seedScript(patch) {
  const baseState = {
    prefs: { schemaVersion: 1, spokenLanguage: "auto", hiScript: "native", knScript: "native" },
    settings: { schemaVersion: 1, theme: "system", onboardingComplete: true, rewriteEnabled: false, saveHistory: false, shortcut: "Option" },
    overrides: [],
    glossary: { schemaVersion: 1, entries: [{ term: "PR_42", note: "Example project identifier" }] },
    history: [],
  };
  const merged = {
    ...baseState,
    ...(patch ?? {}),
    prefs: { ...baseState.prefs, ...(patch?.prefs ?? {}) },
    settings: { ...baseState.settings, ...(patch?.settings ?? {}) },
  };
  localStorage.setItem("hewn.preview.state.v1", JSON.stringify(merged));
}

async function withPage({ dark = false, width = 1280, height = 900, patch = null, url = "/", reducedMotion = "no-preference" }, fn) {
  const context = await browser.newContext({
    viewport: { width, height },
    deviceScaleFactor: 1,
    colorScheme: dark ? "dark" : "light",
    reducedMotion,
  });
  const page = await context.newPage();
  if (patch) await page.addInitScript(seedScript, patch);
  page.on("pageerror", (err) => errors.push(`[pageerror ${url}] ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`[console ${url}] ${msg.text()}`);
  });
  await page.goto(`${base}${url}`, { waitUntil: "networkidle" });
  try {
    await fn(page);
  } finally {
    await context.close();
  }
}

async function shot(page, name, { fullPage = true } = {}) {
  const path = join(outDir, name);
  await page.screenshot({ path, fullPage });
  shots.push(name);
  console.log("captured", name);
}

// --- Setup flow (light) ---
await withPage({ patch: { settings: { theme: "system", onboardingComplete: false } } }, async (page) => {
  await page.getByRole("heading", { name: /Dictate on your Mac/ }).waitFor();
  await page.waitForTimeout(240);
  await shot(page, "setup-welcome-light.png");
  await page.getByRole("button", { name: "Set up Afterquill" }).click();
  await page.getByRole("heading", { name: /Afterquill permissions/ }).waitFor();
  await page.waitForTimeout(240);
  await shot(page, "setup-permissions-light.png");
  await page.getByRole("button", { name: "Continue", exact: true }).click();
  await page.getByRole("heading", { name: /Speech and rewrites run on this device/ }).waitFor();
  await page.waitForTimeout(240);
  await shot(page, "setup-models-light.png");
  await page.getByRole("button", { name: "Continue", exact: true }).click();
  await page.getByRole("heading", { name: /Hold the shortcut, speak, release/ }).waitFor();
  await page.waitForTimeout(240);
  await shot(page, "setup-try-light.png");
});

await withPage({ dark: true, patch: { settings: { theme: "dark", onboardingComplete: false } } }, async (page) => {
  await page.getByRole("heading", { name: /Dictate on your Mac/ }).waitFor();
  await page.waitForTimeout(240);
  await shot(page, "setup-welcome-dark.png");
});

// --- Home ---
for (const dark of [false, true]) {
  await withPage({ dark, patch: {} }, async (page) => {
    await page.getByRole("heading", { name: "Dictation", level: 1 }).waitFor();
    const swarmCount = await page.locator(".shortcut-panel").count();
    if (swarmCount !== 1) errors.push("Home shortcut panel missing");
    await shot(page, `home-${dark ? "dark" : "light"}.png`);
  });
}

// --- Settings sections ---
const SECTION_VIEWS = [
  { tab: /^Dictation/, heading: /One shortcut, then your words at the cursor/, file: "dictation", height: 1040 },
  { tab: /^Languages/, heading: /Five spoken languages/, file: "languages", height: 1500 },
  { tab: /^Local models/, heading: /Weights you choose/, file: "models", height: 1760 },
  { tab: /^Appearance/, heading: /Choose your theme/, file: "appearance", height: 900 },
  { tab: /^Privacy/, heading: /The network is for weights/, file: "privacy", height: 1320 },
];
for (const dark of [false, true]) {
  await withPage({ dark, patch: {} }, async (page) => {
    await page.locator(".side").getByRole("button", { name: "Settings", exact: true }).click();
    for (const view of SECTION_VIEWS) {
      await page.setViewportSize({ width: 1280, height: view.height });
      await page.locator(".settings-nav").getByRole("button", { name: view.tab }).click();
      await page.getByRole("heading", { name: view.heading }).waitFor();
      await page.waitForTimeout(120);
      await shot(page, `settings-${view.file}-${dark ? "dark" : "light"}.png`, { fullPage: false });
    }
  });
}

// --- Settings interactions: toggles persist, sidebar jumps to Languages, theme via controls ---
await withPage({ patch: {} }, async (page) => {
  await page.locator(".side").getByRole("button", { name: "Languages", exact: true }).click();
  await page.getByRole("heading", { name: /Five spoken languages/ }).waitFor();
  await page.locator('label[for="toggle-hi"]').click();
  await page.waitForTimeout(150);
  await shot(page, "settings-languages-hinglish-on-light.png");

  await page.locator(".settings-nav").getByRole("button", { name: /^Appearance/ }).click();
  await page.getByRole("heading", { name: /Choose your theme/ }).waitFor();
  await page.getByRole("radio", { name: /^Dark/ }).click();
  await page.waitForTimeout(150);
  const theme = await page.evaluate(() => document.documentElement.dataset.theme);
  const stored = await page.evaluate(() => localStorage.getItem("hewn.theme"));
  if (theme !== "dark") errors.push(`theme toggle did not apply dark theme (got ${theme})`);
  if (stored !== "dark") errors.push(`theme choice was not persisted (got ${stored})`);
  await shot(page, "settings-appearance-toggled-dark.png");
});

// --- Review: rendered Hinglish + rewrite fixture ---
await withPage(
  { height: 1040, patch: { prefs: { hiScript: "romanized", knScript: "native", spokenLanguage: "auto" } } },
  async (page) => {
    await page.getByRole("button", { name: "Hindi + English", exact: true }).click();
    await page.getByRole("button", { name: /Render & review/ }).click();
    await page.getByRole("heading", { name: /Check the words before they land/ }).waitFor();
    await page.waitForTimeout(280);
    await shot(page, "review-rendered-light.png", { fullPage: false });
  },
);

await withPage(
  {
    height: 1180,
    patch: {
      prefs: { hiScript: "romanized", knScript: "native", spokenLanguage: "auto" },
      settings: { rewriteEnabled: true },
    },
  },
  async (page) => {
    await page.getByRole("button", { name: "Open rewrite fixture" }).click();
    await page.getByRole("heading", { name: "Changes to accept" }).waitFor();
    await page.waitForTimeout(280);
    await shot(page, "review-rewrite-light.png", { fullPage: false });
    // Accept only the first change, then all.
    await page.locator(".hunk-toggle input").first().check();
    await page.waitForTimeout(100);
    const partial = await page.locator(".action-right .button.primary").innerText();
    if (!/1 accepted change/.test(partial)) errors.push(`unexpected partial insert label: ${partial}`);
    await page.getByRole("button", { name: "Accept draft" }).click();
    await page.waitForTimeout(100);
    await shot(page, "review-rewrite-all-accepted-light.png", { fullPage: false });
    await page.locator(".action-right .button.primary").click();
    await page.locator(".delivery-body strong", { hasText: "Preview only" }).waitFor();
    await shot(page, "review-delivered-preview-light.png", { fullPage: false });
  },
);

// Dark rewrite review: enable dark theme via persisted preview settings.
await withPage(
  {
    dark: true,
    height: 1180,
    patch: { settings: { theme: "dark", rewriteEnabled: true } },
  },
  async (page) => {
    await page.getByRole("button", { name: "Open rewrite fixture" }).click();
    await page.getByRole("heading", { name: "Changes to accept" }).waitFor();
    await page.waitForTimeout(280);
    await shot(page, "review-rewrite-dark.png", { fullPage: false });
  },
);

// Needs-review fixture
await withPage(
  { height: 1040, patch: { prefs: { spokenLanguage: "hi", hiScript: "native", knScript: "native" } } },
  async (page) => {
    await page.locator("#typed-input").fill("kya kar rahe ho?");
    await page.getByRole("button", { name: /Render & review/ }).click();
    await page.getByRole("heading", { name: /Check the words before they land/ }).waitFor();
    await page.locator(".inline-alert strong", { hasText: "Review needed" }).waitFor();
    await page.waitForTimeout(280);
    await shot(page, "review-needs-review-light.png");
  },
);

// Preview-only fallback render
await withPage({ patch: {} }, async (page) => {
  await page.locator("#typed-input").fill("release ka plan kal discuss karenge");
  await page.getByRole("button", { name: /Render & review/ }).click();
  await page.getByText("static fixtures").first().waitFor();
  await page.waitForTimeout(280);
  await shot(page, "review-preview-only-fallback-light.png");
});

// --- Overlay states ---
// Browser preview fixtures only. The overlay reads the persisted preview theme from localStorage.
const overlayPatch = (theme) => ({ settings: { theme } });
const overlayStates = ["idle", "listening", "transcribing", "inserted", "copied", "unconfirmed", "error", "cancelled"];
for (const state of overlayStates) {
  await withPage(
    { width: 452, height: 120, url: `/?window=overlay&state=${state}`, patch: overlayPatch("dark") },
    async (page) => {
      await page.locator(".overlay-root").waitFor();
      await page.waitForTimeout(state === "listening" ? 300 : state === "inserted" ? 520 : 140);
      const swarm = page.locator(".swarm");
      const mode = await swarm.getAttribute("data-mode");
      const expectedMode = { idle: "idle", listening: "listening", transcribing: "rows", inserted: "check", copied: "copy", unconfirmed: "unconfirmed", error: "error", cancelled: "cancelled" }[state];
      if (mode !== expectedMode) errors.push(`overlay ${state}: expected swarm mode ${expectedMode}, got ${mode}`);
      if (mode === "listening" || mode === "rows" || mode === "check" || mode === "idle") {
        const count = await page.locator(".particle").count();
        if (count !== 75) errors.push(`overlay ${state}: expected 75 particles, got ${count}`);
      } else if ((await page.locator(".particle").count()) !== 0) {
        errors.push(`overlay ${state}: particles should not render for non-swarm state ${mode}`);
      }
      const level = Number(await swarm.evaluate((el) => el.style.getPropertyValue("--level")));
      if (state === "listening" && !(level > 0)) errors.push(`overlay listening: expected live preview amplitude, got --level=${level}`);
      if (state !== "listening" && level !== 0) errors.push(`overlay ${state}: amplitude should be zero outside listening, got ${level}`);
      if (state === "copied" && (await page.locator(".swarm-keys kbd").count()) !== 2) {
        errors.push("overlay copied: expected distinct ⌘V keycaps");
      }
      if (state === "inserted" && (await page.locator(".swarm-keys").count()) !== 0) {
        errors.push("overlay inserted: check state must not show copy keys");
      }
      if (state === "unconfirmed") {
        const title = await page.locator(".hud-copy strong").innerText();
        if (!/not copied/i.test(title)) errors.push(`overlay unconfirmed: expected honest not-copied title, got "${title}"`);
      }
      if (state === "inserted") {
        const check = await page.evaluate(() => {
          const nodes = [...document.querySelectorAll(".swarm .particle")];
          return nodes.filter((n) => Number(getComputedStyle(n).opacity) > 0.5).length;
        });
        if (check !== 10) errors.push(`inserted check should show 10 visible particles, got ${check}`);
      }
      await shot(page, `overlay-${state}-dark.png`, { fullPage: false });
    },
  );
}
for (const state of ["listening", "inserted", "copied", "unconfirmed", "error", "cancelled"]) {
  await withPage(
    { width: 452, height: 120, url: `/?window=overlay&state=${state}`, patch: overlayPatch("light") },
    async (page) => {
      await page.locator(".overlay-root").waitFor();
      await page.waitForTimeout(state === "listening" ? 260 : 120);
      await shot(page, `overlay-${state}-light.png`, { fullPage: false });
    },
  );
}

// Reduce Motion: listening particles hold still, no drift animation.
await withPage(
  { width: 452, height: 120, url: "/?window=overlay&state=listening", patch: overlayPatch("dark"), reducedMotion: "reduce" },
  async (page) => {
    await page.locator(".overlay-root").waitFor();
    await page.waitForTimeout(200);
    const motion = await page.evaluate(() => {
      const particle = document.querySelector(".swarm .particle");
      const swarm = document.querySelector(".swarm");
      if (!particle || !swarm) return null;
      const style = getComputedStyle(particle);
      return {
        animationName: style.animationName,
        transitionDuration: style.transitionDuration,
        level: Number(swarm.style.getPropertyValue("--level")),
      };
    });
    if (!motion || motion.animationName !== "none") errors.push(`Reduce Motion should hold the listening swarm still (got ${JSON.stringify(motion)})`);
    if (motion && motion.level !== 0) errors.push(`Reduce Motion should not apply amplitude motion (got --level=${motion.level})`);
    await shot(page, "overlay-listening-reduced-motion-dark.png", { fullPage: false });
  },
);

// --- Narrow width (compact single-pane) ---
await withPage({ width: 720, height: 1000, patch: {} }, async (page) => {
  await page.getByRole("heading", { name: "Dictation", level: 1 }).waitFor();
  await shot(page, "home-narrow-720-light.png");
  await page.locator(".side").getByRole("button", { name: "Settings", exact: true }).click();
  await page.locator(".settings-nav").getByRole("button", { name: /^Languages/ }).click();
  await page.getByRole("heading", { name: /Five spoken languages/ }).waitFor();
  await shot(page, "settings-languages-narrow-720-light.png");
});

// --- 200% text scaling check (viewport stays 1280, root font doubled via zoom) ---
await withPage({ patch: {} }, async (page) => {
  await page.evaluate(() => {
    document.documentElement.style.fontSize = "200%";
  });
  await page.waitForTimeout(120);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  if (overflow > 2) errors.push(`200% text scaling causes horizontal overflow on Home: ${overflow}px`);
  await shot(page, "home-text-200-light.png");
});

await browser.close();

if (errors.length) {
  console.error(`\n${errors.length} UI issue(s):`);
  for (const e of errors) console.error(" -", e);
  process.exitCode = 1;
} else {
  console.log(`\nAll ${shots.length} screenshots captured with no console/page errors.`);
}
