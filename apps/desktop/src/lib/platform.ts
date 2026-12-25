import type { AppInfo, AppSettings, GlobalPreferences, HistoryRetention, OutputMode, PermissionStatus } from "./types";

export function isMacOS(app: AppInfo): boolean {
  return app.os === "macos";
}

export function isWindows(app: AppInfo): boolean {
  return app.os === "windows";
}

export function isLinux(app: AppInfo): boolean {
  return app.os === "linux";
}

export function isWayland(perms: PermissionStatus): boolean {
  return perms.sessionType === "wayland";
}

export function deviceLabel(app: AppInfo): string {
  if (isMacOS(app)) return "this Mac";
  if (isWindows(app)) return "this PC";
  return "this device";
}

export function pasteShortcut(app: AppInfo): string {
  return isMacOS(app) ? "⌘V" : "Ctrl+V";
}

export function insertShortcut(app: AppInfo): string {
  return isMacOS(app) ? "⌘↩" : "Ctrl+↩";
}

export function settingsAppName(app: AppInfo): string {
  if (isMacOS(app)) return "System Settings";
  if (isWindows(app)) return "Windows Settings";
  return "System settings";
}

export function overrideIdExample(app: AppInfo): string {
  if (isMacOS(app)) return "com.apple.Notes";
  if (isWindows(app)) return "notepad.exe";
  return "org.gnome.TextEditor";
}

export function sandboxDescription(perms: PermissionStatus): string {
  switch (perms.sandboxBackend) {
    case "seatbelt":
      return "macOS Seatbelt sandbox (sandbox-exec, network denied)";
    case "bubblewrap":
      return "Linux bubblewrap network-isolated namespace (bwrap --unshare-net)";
    case "appcontainer":
      return "Windows zero-capability AppContainer + Job Object (network denied)";
    default:
      return "OS network isolation unavailable (workers fail closed). On Linux AppImage/source builds, install bubblewrap (e.g. sudo apt install bubblewrap, sudo dnf install bubblewrap, or sudo pacman -S bubblewrap).";
  }
}

export function effectiveOutputMode(prefs: { outputMode?: OutputMode | null; hiScript: string }): OutputMode {
  if (prefs.outputMode) return prefs.outputMode;
  return prefs.hiScript === "romanized" ? "hinglish" : "plain";
}

export function effectiveHistoryRetention(settings: AppSettings): HistoryRetention {
  if (settings.historyRetention) return settings.historyRetention;
  return settings.saveHistory ? "keepAll" : "sevenDays";
}

export function applyingOutputModeToggle(
  prefs: GlobalPreferences,
  toggle: "translate" | "hinglish",
  isOn: boolean,
): GlobalPreferences {
  const current = effectiveOutputMode(prefs);
  if (toggle === "translate") {
    if (isOn) {
      return { ...prefs, outputMode: "translateToEnglish", hiScript: "native", knScript: "native" };
    }
    if (current !== "translateToEnglish") return prefs;
    return { ...prefs, outputMode: "plain", hiScript: "native", knScript: "native" };
  }
  if (isOn) {
    return { ...prefs, outputMode: "hinglish", hiScript: "romanized", knScript: "native" };
  }
  if (current !== "hinglish") return prefs;
  return { ...prefs, outputMode: "plain", hiScript: "native", knScript: "native" };
}
