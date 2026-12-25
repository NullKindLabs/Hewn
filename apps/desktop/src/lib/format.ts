import type { HistoryEntry, InstalledModel, OutputMode, ProtectedChange, ScriptViolation, SpokenLanguage } from "./types";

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

export const DEFAULT_SPEECH_MODEL_ID = "whisper-small-q5_1";
export const LARGE_SPEECH_MODEL_ID = "whisper-large-v3-q5_0";

/** The model used for most languages. Falls back to whatever speech model is installed. */
export function mainSpeechModel(installed: InstalledModel[]): InstalledModel | undefined {
  return installed.find((m) => m.id === DEFAULT_SPEECH_MODEL_ID) ?? installed.find((m) => m.kind === "speech");
}

/** Mirrors `speech_is_reliable` and `large_speech_is_reliable` in hewn-core. */
const BETA_LANGUAGES: SpokenLanguage[] = ["kn", "bn", "te", "ml", "mr", "gu", "pa", "ur", "ne"];

export function isBetaLanguage(code: SpokenLanguage, installed: InstalledModel[]): boolean {
  const large = installed.some((m) => m.id === LARGE_SPEECH_MODEL_ID);
  return BETA_LANGUAGES.includes(code) && !(large && code === "kn");
}

export const SPOKEN_OPTIONS = (Object.keys(SPOKEN_LANGUAGES) as SpokenLanguage[]).map((value) => ({
  value,
  ...SPOKEN_LANGUAGES[value],
}));

/** Selectable languages, excluding Auto. */
export const SPOKEN_LANGUAGE_COUNT = SPOKEN_OPTIONS.length - 1;

export function languageLabel(code: string): string {
  return SPOKEN_OPTIONS.find((o) => o.value === code)?.label ?? code;
}

export function outputModeLabel(mode: OutputMode): string {
  switch (mode) {
    case "translateToEnglish":
      return "Translate to English";
    case "hinglish":
      return "Hinglish";
    default:
      return "Plain";
  }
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

export function formatClock(unixSeconds: number): string {
  try {
    return new Date(unixSeconds * 1000).toLocaleTimeString(undefined, {
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "";
  }
}

export interface HistoryDayGroup {
  key: string;
  title: string;
  entries: HistoryEntry[];
}

export function filterHistory(entries: HistoryEntry[], search: string): HistoryEntry[] {
  const q = search.trim().toLowerCase();
  if (!q) return entries;
  return entries.filter((entry) => {
    return entry.text.toLowerCase().includes(q) || (entry.appName ?? "").toLowerCase().includes(q);
  });
}

function dayKey(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export function groupHistoryByDay(entries: HistoryEntry[], now = new Date()): HistoryDayGroup[] {
  const sorted = [...entries].sort((a, b) => {
    if (a.createdAtUnix !== b.createdAtUnix) return b.createdAtUnix - a.createdAtUnix;
    return b.id.localeCompare(a.id);
  });
  const todayKey = dayKey(now);
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  const yesterdayKey = dayKey(yesterday);
  const groups = new Map<string, HistoryDayGroup>();
  for (const entry of sorted) {
    const d = new Date(entry.createdAtUnix * 1000);
    const key = dayKey(d);
    let group = groups.get(key);
    if (!group) {
      const title =
        key === todayKey
          ? "Today"
          : key === yesterdayKey
            ? "Yesterday"
            : d.toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" });
      group = { key, title, entries: [] };
      groups.set(key, group);
    }
    group.entries.push(entry);
  }
  return Array.from(groups.values());
}

export function shortcutParts(display: string): string[] {
  if (display === "⌥ Option") return [display];
  if (display.includes("+")) return display.split("+").filter(Boolean);
  return display.split(/(?=[A-Z])|(?=⌘|⇧|⌥|⌃)/).filter(Boolean);
}

export function cx(...classes: Array<string | false | null | undefined>): string {
  return classes.filter(Boolean).join(" ");
}
