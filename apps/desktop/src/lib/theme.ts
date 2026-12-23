import type { ThemePreference } from "./types";

const media = () => window.matchMedia("(prefers-color-scheme: dark)");

export function resolvedTheme(pref: ThemePreference): "light" | "dark" {
  if (pref === "light" || pref === "dark") return pref;
  return media().matches ? "dark" : "light";
}

/** Apply persisted choice before first paint and follow live OS changes in System mode. */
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
  return typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}
