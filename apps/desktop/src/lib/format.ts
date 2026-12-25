import type { ProtectedChange, ScriptViolation, SpokenLanguage } from "./types";

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(2)} GB`;
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

export function formatPercent(done: number, total: number): number {
  if (!total) return 0;
  return Math.max(0, Math.min(100, Math.round((done / total) * 100)));
}

/** Every spoken language, in display order. The Record type makes a missing code a type error. */
const SPOKEN_LANGUAGES: Record<SpokenLanguage, { label: string; native?: string }> = {
  auto: { label: "Auto" },
  en: { label: "English" },
  es: { label: "Spanish", native: "Español" },
  fr: { label: "French", native: "Français" },
  hi: { label: "Hindi", native: "हिन्दी" },
  kn: { label: "Kannada", native: "ಕನ್ನಡ" },
  bn: { label: "Bengali", native: "বাংলা" },
  ta: { label: "Tamil", native: "தமிழ்" },
  te: { label: "Telugu", native: "తెలుగు" },
  ml: { label: "Malayalam", native: "മലയാളം" },
  mr: { label: "Marathi", native: "मराठी" },
  gu: { label: "Gujarati", native: "ગુજરાતી" },
  pa: { label: "Punjabi", native: "ਪੰਜਾਬੀ" },
  ur: { label: "Urdu", native: "اردو" },
  ne: { label: "Nepali", native: "नेपाली" },
  de: { label: "German", native: "Deutsch" },
  it: { label: "Italian", native: "Italiano" },
  pt: { label: "Portuguese", native: "Português" },
  ja: { label: "Japanese", native: "日本語" },
  ko: { label: "Korean", native: "한국어" },
  zh: { label: "Chinese", native: "中文" },
  ar: { label: "Arabic", native: "العربية" },
  ru: { label: "Russian", native: "Русский" },
};

export const SPOKEN_OPTIONS = (Object.keys(SPOKEN_LANGUAGES) as SpokenLanguage[]).map((value) => ({
  value,
  ...SPOKEN_LANGUAGES[value],
}));

/** Selectable languages, excluding Auto. */
export const SPOKEN_LANGUAGE_COUNT = SPOKEN_OPTIONS.length - 1;

export function languageLabel(code: string): string {
  return SPOKEN_OPTIONS.find((o) => o.value === code)?.label ?? code;
}

export function categoryLabel(category: string): string {
  switch (category) {
    case "url":
      return "URL";
    case "email":
      return "Email";
    case "identifier":
      return "Identifier";
    case "dateTime":
      return "Date or time";
    case "number":
      return "Number";
    case "term":
      return "Protected term";
    case "name":
      return "Name";
    default:
      return category;
  }
}

export function describeProtectedChange(change: ProtectedChange): string {
  const label = categoryLabel(change.category);
  switch (change.kind) {
    case "changed":
      return `${label} changed: ${change.renderedValue ?? ""} → ${change.rewriteValue ?? ""}`;
    case "added":
      return `${label} added: ${change.rewriteValue ?? ""}`;
    case "dropped":
      return `${label} dropped: ${change.renderedValue ?? ""}`;
    default:
      return label;
  }
}

export function describeScriptViolation(v: ScriptViolation): string {
  return v.message;
}

export function quoted(text: string): string {
  if (text === "") return "∅";
  return text
    .replace(/ /g, "·")
    .replace(/\n/g, "↵")
    .replace(/\t/g, "⇥");
}

export function formatTime(unixSeconds: number): string {
  try {
    return new Date(unixSeconds * 1000).toLocaleString(undefined, {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "";
  }
}

export function shortcutParts(display: string): string[] {
  if (display === "⌥ Option") return [display];
  return display.split(/(?=[A-Z])|(?=⌘|⇧|⌥|⌃)/).filter(Boolean);
}

export function cx(...classes: Array<string | false | null | undefined>): string {
  return classes.filter(Boolean).join(" ");
}
