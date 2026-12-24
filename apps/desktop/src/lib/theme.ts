import type { AccentPreference, ThemePreference } from "./types";

const media = () => window.matchMedia("(prefers-color-scheme: dark)");

export const ACCENT_OPTIONS: Array<{
  id: AccentPreference;
  label: string;
  wave: string;
  lightFill: string;
  darkFill: string;
}> = [
  { id: "graphite", label: "Graphite", wave: "#F1F3F6", lightFill: "#191B20", darkFill: "#F1F3F6" },
  { id: "petrol", label: "Petrol", wave: "#90DCD9", lightFill: "#08636B", darkFill: "#90DCD9" },
  { id: "purple", label: "Purple", wave: "#B9C7FF", lightFill: "#3A3282", darkFill: "#B9C7FF" },
];

export function accentWaveColor(accent: AccentPreference): string {
  return ACCENT_OPTIONS.find((a) => a.id === accent)?.wave ?? "#F1F3F6";
}

export function resolvedTheme(pref: ThemePreference): "light" | "dark" {
  if (pref === "light" || pref === "dark") return pref;
  return media().matches ? "dark" : "light";
}

/** Apply persisted theme before first paint and follow live OS changes in System mode. */
export function applyTheme(pref: ThemePreference) {
  const root = document.documentElement;
  root.dataset.themePreference = pref;
  root.dataset.theme = resolvedTheme(pref);
  try {
    localStorage.setItem("hewn.theme", pref);
  } catch {
    // storage can be unavailable in hardened webviews
  }
}

export function applyAccent(accent: AccentPreference) {
  const safe: AccentPreference = accent === "petrol" || accent === "purple" ? accent : "graphite";
  document.documentElement.dataset.accent = safe;
  try {
    localStorage.setItem("hewn.accent", safe);
  } catch {
    // storage can be unavailable in hardened webviews
  }
}

export function getReduceMotionPref(): boolean {
  try {
    return localStorage.getItem("hewn.reduceMotion") === "true";
  } catch {
    return false;
  }
}

export function applyReduceMotion(enabled: boolean) {
  if (enabled) {
    document.documentElement.dataset.reduceMotion = "true";
  } else {
    delete document.documentElement.dataset.reduceMotion;
  }
  try {
    localStorage.setItem("hewn.reduceMotion", enabled ? "true" : "false");
  } catch {
    // ignore
  }
}

export function watchSystemTheme(onChange: () => void): () => void {
  const mq = media();
  const handler = () => {
    if ((document.documentElement.dataset.themePreference ?? "system") === "system") {
      onChange();
    }
  };
  mq.addEventListener("change", handler);
  return () => mq.removeEventListener("change", handler);
}

export function prefersReducedMotion(): boolean {
  const osReduced = typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  return osReduced || getReduceMotionPref();
}
