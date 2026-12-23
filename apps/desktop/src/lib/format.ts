import type { ProtectedChange, ScriptViolation } from "./types";

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(2)} GB`;
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

export function formatPercent(done: number, total: number): number {
  if (!total) return 0;
  return Math.max(0, Math.min(100, Math.round((done / total) * 100)));
}

export function languageLabel(code: string): string {
  switch (code) {
    case "auto":
      return "Auto";
    case "en":
      return "English";
    case "es":
      return "Spanish";
    case "fr":
      return "French";
    case "hi":
      return "Hindi";
    case "kn":
      return "Kannada";
    default:
      return code;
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

export function shortcutParts(display: string): string[] {
  if (display === "⌥ Option") return [display];
  return display.split(/(?=[A-Z])|(?=⌘|⇧|⌥|⌃)/).filter(Boolean);
}

export function cx(...classes: Array<string | false | null | undefined>): string {
  return classes.filter(Boolean).join(" ");
}
