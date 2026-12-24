// Browser-only design preview adapter. It serves STATIC fixtures exported from the real
// hewn-core CLI and never performs rendering, inference, downloads, clipboard access, or
// microphone capture. Every response is labelled synthetic in the UI. The desktop app always
// talks to Rust through Tauri `invoke` instead of this module.

import fixturesJson from "../preview/fixtures.json";
import type {
  AppOverride,
  AppSettings,
  Bootstrap,
  DownloadView,
  Glossary,
  GlobalPreferences,
  HistoryEntry,
  RenderOverrides,
  RenderResult,
  ResolvedPreferences,
  SessionView,
  SpokenLanguage,
} from "./types";

const fixtures: any = fixturesJson;

type Listener = (payload: unknown) => void;
const listeners = new Map<string, Set<Listener>>();

function emit(event: string, payload: unknown) {
  listeners.get(event)?.forEach((fn) => fn(payload));
}

export function previewListen<T>(event: string, handler: (payload: T) => void): () => void {
  const set = listeners.get(event) ?? new Set<Listener>();
  const wrapped: Listener = (payload) => handler(payload as T);
  set.add(wrapped);
  listeners.set(event, set);
  return () => set.delete(wrapped);
}

export const HI_EXAMPLE = "भाई कल meeting है, please join at 5 PM.";
export const KN_EXAMPLE = "ನಾಳೆ meeting ಇದೆ, please join.";
export const REWRITE_SAMPLE = "Please send the release notes to Alex tomorrow at 10:30 and remind Priya about PR_42.";
const LS_KEY = "hewn.preview.state.v1";

interface PreviewState {
  prefs: GlobalPreferences;
  settings: AppSettings;
  overrides: AppOverride[];
  glossary: Glossary;
  history: HistoryEntry[];
  permissions: Bootstrap["permissions"];
  session: SessionView | null;
  generation: number;
}

function defaultState(): PreviewState {
  return {
    prefs: { schemaVersion: 1, spokenLanguage: "auto", hiScript: "native", knScript: "native" },
    settings: {
      schemaVersion: 1,
      theme: "dark",
      accent: "graphite",
      onboardingComplete: false,
      rewriteEnabled: false,
      saveHistory: false,
      historyRetention: null,
      shortcut: "Option",
      warmSpeechHelper: true,
      latencyDiagnostics: false,
    },
    overrides: [],
    glossary: {
      schemaVersion: 1,
      entries: [{ term: "PR_42", note: "Example project identifier" }],
    },
    history: [],
    permissions: {
      microphone: "authorized",
      microphoneAuthorized: true,
      accessibilityTrusted: true,
      directPasteSupported: true,
      sessionType: "macos",
      clipboardTool: "nspasteboard",
      sandboxBackend: "seatbelt",
      focusVerification: "ax",
      inputMonitoringRequired: true,
    },
    session: null,
    generation: 0,
  };
}

function loadState(): PreviewState {
  try {
    const raw = localStorage.getItem(LS_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      const base = defaultState();
      return {
        ...base,
        ...parsed,
        prefs: { ...base.prefs, ...parsed.prefs },
        settings: { ...base.settings, ...parsed.settings },
        permissions: base.permissions,
        session: null,
      };
    }
  } catch {
    // ignore corrupted preview storage
  }
  return defaultState();
}

let state: PreviewState = loadState();

function persist() {
  try {
    const { session: _session, ...rest } = state;
    localStorage.setItem(LS_KEY, JSON.stringify(rest));
  } catch {
    // preview only
  }
}

function resolvePrefs(over?: RenderOverrides | null): ResolvedPreferences {
  const p = state.prefs;
  const appId = over?.appId ?? null;
  const effective = appId ? state.overrides.find((o) => o.appId === appId) : undefined;
  return {
    schemaVersion: 1,
    spokenLanguage: over?.spokenLanguage ?? effective?.spokenLanguage ?? p.spokenLanguage,
    hiScript: over?.hiScript ?? effective?.hiScript ?? p.hiScript,
    knScript: over?.knScript ?? effective?.knScript ?? p.knScript,
    resolvedFromApp: effective ? effective.appId : null,
    spokenLanguageOverridden: Boolean(effective?.spokenLanguage),
    hiScriptOverridden: Boolean(effective?.hiScript),
    knScriptOverridden: Boolean(effective?.knScript),
  };
}

function cloneFixtureRender(name: string, prefs: ResolvedPreferences): RenderResult {
  const src: RenderResult = JSON.parse(JSON.stringify(fixtures.renders[name]));
  return { ...src, preferences: prefs };
}

function previewOnlyRender(text: string, prefs: ResolvedPreferences, reason?: string): RenderResult {
  const message =
    reason ??
    "Browser preview uses static fixtures and does not run the Rust renderer. Open the installed Afterquill app to render arbitrary text.";
  return {
    original: text,
    rendered: text,
    status: "needsReview",
    mappings: [
      {
        sourceStart: 0,
        sourceEnd: text.length,
        outputStart: 0,
        outputEnd: text.length,
        kind: "preserved",
        sourceText: text,
        outputText: text,
      },
    ],
    warnings: [{ code: "previewOnly", message }],
    errors: [],
    preferences: prefs,
    packVersions: { hi: "hi-renderer-1.0.0", kn: "kn-renderer-1.0.0" },
    lexiconVersions: { hi: "hi-lexicon-2026.12.1", kn: "kn-lexicon-2026.12.1" },
    automaticInsertAllowed: false,
    fallbackAvailable: true,
  };
}

function renderFor(text: string, over?: RenderOverrides | null): RenderResult {
  const prefs = resolvePrefs(over);
  const lookup = (name: string) => cloneFixtureRender(name, prefs);
  if (text === HI_EXAMPLE) {
    return lookup(prefs.hiScript === "romanized" ? "hinglish" : "hinglishNative");
  }
  if (text === KN_EXAMPLE) {
    return lookup(prefs.knScript === "romanized" ? "kanglish" : "knNative");
  }
  if (text === "क्या कर रहे हो?") {
    return lookup(prefs.hiScript === "romanized" ? "hiRomanized" : "hiNative");
  }
  if (text === "भाई कल meeting है और ನಾಳೆ meeting ಇದೆ.") {
    if (prefs.hiScript === "romanized" && prefs.knScript === "romanized") {
      return lookup("mixedBoth");
    }
    const synthetic = previewOnlyRender(text, prefs, "This switch combination is not pre-rendered in the browser preview. Open the desktop app for live rendering.");
    return synthetic;
  }
  if (text === "कल send PR_42 to https://example.com" && prefs.hiScript === "romanized") {
    return lookup("cast");
  }
  if (text === "kya kar rahe ho?" && prefs.spokenLanguage === "hi" && prefs.hiScript === "native") {
    return lookup("ambiguous");
  }
  if (text === REWRITE_SAMPLE || text === fixtures.rewrite.rewrite) {
    return {
      original: text,
      rendered: text,
      status: "rendered",
      mappings: [
        {
          sourceStart: 0,
          sourceEnd: text.length,
          outputStart: 0,
          outputEnd: text.length,
          kind: "preserved",
          sourceText: text,
          outputText: text,
        },
      ],
      warnings: [],
      errors: [],
      preferences: prefs,
      packVersions: { hi: "hi-renderer-1.0.0", kn: "kn-renderer-1.0.0" },
      lexiconVersions: { hi: "hi-lexicon-2026.12.1", kn: "kn-lexicon-2026.12.1" },
      automaticInsertAllowed: true,
      fallbackAvailable: true,
    };
  }
  return previewOnlyRender(text, prefs);
}

function newSession(prefs: ResolvedPreferences, source: SessionView["source"], original: string, render: RenderResult): SessionView {
  state.generation += 1;
  return {
    id: `preview-session-${state.generation}`,
    generation: state.generation,
    stage: "review",
    source,
    appId: null,
    appName: null,
    targetCaptured: false,
    preferences: prefs,
    originalAsr: original,
    render,
    rewrite: null,
    rewriteJobId: null,
    rewriteState: "idle",
    rewriteError: null,
    error: null,
    insertion: null,
    timings: {},
    committed: false,
    createdAtUnix: Math.floor(Date.now() / 1000),
    triggerMode: null,
  };
}

function modelsView() {
  return {
    catalog: fixtures.catalog,
    catalogError: null,
    installed: fixtures.installed,
    previousModelIds: [],
    workers: fixtures.workers,
    dataRoot: fixtures.dataRoot,
    appVersion: fixtures.appVersion,
  };
}

function bootstrap(): Bootstrap {
  return {
    app: {
      name: "Afterquill",
      version: fixtures.appVersion,
      os: "browser-preview",
      arch: "synthetic",
      bundleId: "dev.nullkind.hewn.preview",
      dataRoot: "Browser preview (no files are written)",
    },
    preferences: state.prefs,
    overrides: state.overrides,
    settings: state.settings,
    glossary: state.glossary,
    permissions: state.permissions,
    models: modelsView(),
    shortcut: {
      accelerator: "Option",
      display: "⌥ Option",
      holdToTalk: true,
      cancelKey: "Esc",
      registered: true,
    },
    history: state.settings.saveHistory ? state.history : [],
    download: null,
    session: state.session,
    events: {
      session: "hewn://session",
      download: "hewn://download",
      appearance: "hewn://appearance",
      history: "hewn://history",
    },
  };
}

function reportPreviewAction(name: string): never {
  throw new Error(`Browser preview: ${name} is not available here. Use the installed Afterquill app.`);
}

function updateSession(session: SessionView): SessionView {
  state.session = session;
  emit("hewn://session", session);
  return session;
}

export async function previewInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const a = (args ?? {}) as any;
  let result: unknown;
  switch (cmd) {
    case "bootstrap":
      result = bootstrap();
      break;
    case "refresh_permissions":
    case "request_accessibility":
    case "request_microphone":
      result = state.permissions;
      break;
    case "open_privacy_pane":
    case "open_privacy_for_app":
    case "open_data_folder":
      result = null;
      break;
    case "set_preferences": {
      state.prefs = { ...(a.preferences as GlobalPreferences), schemaVersion: 1 };
      persist();
      result = state.prefs;
      break;
    }
    case "set_app_override_cmd": {
      const values = a.values ?? {};
      const cleaned = Object.fromEntries(Object.entries(values).filter(([, v]) => v !== null && v !== undefined && v !== ""));
      const existingIndex = state.overrides.findIndex((o) => o.appId === a.appId);
      if (Object.keys(cleaned).length === 0) {
        state.overrides = state.overrides.filter((o) => o.appId !== a.appId);
      } else {
        const entry: AppOverride = { appId: a.appId, appName: a.appName ?? null, ...cleaned };
        if (a.clearOutputMode) delete entry.outputMode;
        if (existingIndex >= 0) state.overrides[existingIndex] = entry;
        else state.overrides = [...state.overrides, entry];
      }
      persist();
      result = state.overrides;
      break;
    }
    case "reset_app_override_cmd":
      state.overrides = state.overrides.filter((o) => o.appId !== a.appId);
      persist();
      result = state.overrides;
      break;
    case "update_app_settings": {
      const patch = a.patch ?? {};
      state.settings = { ...state.settings, ...patch, schemaVersion: 1 };
      if (patch.saveHistory === false) state.history = [];
      persist();
      emit("hewn://appearance", { theme: state.settings.theme, accent: state.settings.accent });
      result = state.settings;
      break;
    }
    case "get_history_state":
      result = { revision: 1, entries: state.settings.saveHistory ? state.history : [] };
      break;
    case "list_history":
      result = state.settings.saveHistory ? state.history : [];
      break;
    case "delete_history_entry_cmd":
      state.history = state.history.filter((e) => e.id !== a.id);
      persist();
      result = { revision: 1, entries: state.settings.saveHistory ? state.history : [] };
      break;
    case "clear_history":
      state.history = [];
      persist();
      result = null;
      break;
    case "clear_latency_log_cmd":
      result = null;
      break;
    case "copy_text":
      result = null;
      break;
    case "add_glossary_term": {
      const term = String(a.term ?? "").trim();
      if (!term) throw new Error("Enter a term to protect.");
      if (!state.glossary.entries.some((e) => e.term === term)) {
        state.glossary = {
          schemaVersion: 1,
          entries: [...state.glossary.entries, { term, note: a.note ? String(a.note).trim() : null }],
        };
      }
      persist();
      result = state.glossary;
      break;
    }
    case "remove_glossary_term":
      state.glossary = { schemaVersion: 1, entries: state.glossary.entries.filter((e) => e.term !== a.term) };
      persist();
      result = state.glossary;
      break;
    case "import_glossary": {
      const parsed = JSON.parse(String(a.json ?? "{}"));
      if (!Array.isArray(parsed.entries)) throw new Error("Preview glossary import expects schemaVersion and entries.");
      state.glossary = {
        schemaVersion: 1,
        entries: parsed.entries
          .filter((e: any) => e && typeof e.term === "string" && e.term.trim())
          .map((e: any) => ({ term: e.term.trim(), note: e.note ?? null })),
      };
      persist();
      result = state.glossary;
      break;
    }
    case "export_glossary":
      result = JSON.stringify(state.glossary, null, 2);
      break;
    case "list_models":
      result = modelsView();
      break;
    case "start_download":
      reportPreviewAction("downloading models");
      break;
    case "import_model_cmd":
      reportPreviewAction("importing model files");
      break;
    case "remove_model_cmd":
    case "verify_model_cmd":
    case "rollback_model_cmd":
      reportPreviewAction("changing installed models");
      break;
    case "get_download":
      result = null;
      break;
    case "cancel_download":
      result = false;
      break;
    case "render_text":
      result = renderFor(String(a.text ?? ""), a.overrides as RenderOverrides | null);
      break;
    case "start_typed_review": {
      const text = String(a.text ?? "");
      const prefs = resolvePrefs(null);
      const render = renderFor(text, null);
      result = updateSession(newSession(prefs, "typed", text, render));
      break;
    }
    case "get_session":
      result = state.session;
      break;
    case "get_audio_level":
      result = { level: 0, delayedLevel: 0, elapsedMs: 0, recording: false };
      break;
    case "start_dictation":
      reportPreviewAction("microphone dictation");
      break;
    case "stop_dictation":
      result = null;
      break;
    case "rerender_session": {
      const cur = state.session;
      if (!cur || cur.id !== a.sessionId) throw new Error("This session is no longer active.");
      const old = cur.preferences ?? resolvePrefs(null);
      const nextPrefs: ResolvedPreferences = {
        ...old,
        hiScript: a.hiScript ?? old.hiScript,
        knScript: a.knScript ?? old.knScript,
        spokenLanguage: a.spokenLanguage ?? old.spokenLanguage,
      };
      const render = renderFor(cur.originalAsr ?? "", nextPrefs);
      result = updateSession({
        ...cur,
        preferences: nextPrefs,
        render,
        rewrite: null,
        rewriteState: "idle",
        rewriteError: null,
        rewriteJobId: null,
      });
      break;
    }
    case "start_rewrite": {
      const cur = state.session;
      if (!cur || cur.id !== a.sessionId) throw new Error("This session is no longer active.");
      if (cur.render?.rendered === fixtures.rewrite.rendered) {
        result = updateSession({
          ...cur,
          rewriteState: "done",
          rewriteError: null,
          rewrite: JSON.parse(JSON.stringify(fixtures.rewrite.review)),
        });
      } else {
        result = updateSession({
          ...cur,
          rewriteState: "failed",
          rewriteError:
            "Browser preview does not run model inference. Open the installed Afterquill app to run the local rewrite model, or use the rendered draft.",
        });
      }
      break;
    }
    case "cancel_rewrite": {
      const cur = state.session;
      if (!cur) throw new Error("This session is no longer active.");
      result = updateSession({
        ...cur,
        rewriteState: "cancelled",
        rewriteError: "Rewrite cancelled. The rendered draft is still available.",
      });
      break;
    }
    case "cancel_session": {
      const cur = state.session;
      if (!cur) {
        result = null;
        break;
      }
      if (a.sessionId && a.sessionId !== cur.id) {
        result = cur;
        break;
      }
      result = updateSession({ ...cur, stage: "cancelled" });
      break;
    }
    case "insert_session":
    case "copy_session": {
      const cur = state.session;
      if (!cur || cur.id !== a.sessionId) throw new Error("This session is no longer active.");
      const receipt = {
        mode: "manualOnly" as const,
        outcome: "manualOnly",
        pasted: false,
        copiedToClipboard: false,
        clipboardRestored: null,
        manualPasteRequired: true,
        reason: "previewOnly",
        headline: "Preview only — nothing was inserted",
        detail:
          "The browser preview cannot access the system clipboard or paste into other apps. The installed Afterquill app performs the verified insert or clipboard fallback.",
      };
      if (cmd === "insert_session") {
        updateSession({ ...cur, committed: true, stage: "ready", insertion: receipt });
      }
      result = receipt;
      break;
    }
    default:
      throw new Error(`Browser preview does not implement "${cmd}". Use the installed Afterquill app.`);
  }
  if (cmd === "bootstrap") {
    state.session = (result as Bootstrap).session ?? state.session;
  }
  return result as T;
}
