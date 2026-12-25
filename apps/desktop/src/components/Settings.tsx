import { useCallback, useEffect, useMemo, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type { ToastMessage } from "../App";
import { errorMessage, invoke, isTauriRuntime } from "../lib/bridge";
import { isBetaLanguage, mainSpeechModel, DEFAULT_SPEECH_MODEL_ID, LARGE_SPEECH_MODEL_ID, formatBytes, formatPercent, languageLabel, outputModeLabel, SPOKEN_LANGUAGE_COUNT, SPOKEN_OPTIONS } from "../lib/format";
import {
  applyingOutputModeToggle,
  deviceLabel,
  effectiveHistoryRetention,
  effectiveOutputMode,
  insertShortcut,
  isLinux,
  isMacOS,
  isWayland,
  isWindows,
  overrideIdExample,
  pasteShortcut,
  sandboxDescription,
  settingsAppName,
} from "../lib/platform";
import {
  ACCENT_OPTIONS,
  applyAccent,
  applyReduceMotion,
  applyTheme,
  getReduceMotionPref,
  prefersReducedMotion,
} from "../lib/theme";
import type {
  AccentPreference,
  AppOverride,
  AppSettings,
  Bootstrap,
  GlobalPreferences,
  HistoryRetention,
  ModelKind,
  OutputMode,
  PreferenceOverride,
  RenderResult,
  ScriptPreference,
  SettingsSection,
  SpokenLanguage,
  ThemePreference,
} from "../lib/types";

interface SettingsProps {
  boot: Bootstrap;
  section: SettingsSection;
  onSection: (section: SettingsSection) => void;
  onOpenHistory: () => void;
  onBootChange: (patch: Partial<Bootstrap>) => void;
  onRefreshModels: () => Promise<void>;
  onRefreshBootstrap: () => Promise<Bootstrap>;
  onToast: (toast: ToastMessage) => void;
}

const HI_EXAMPLE = "भाई कल meeting है, please join at 5 PM.";
const KN_EXAMPLE = "ನಾಳೆ meeting ಇದೆ, please join.";

const NAV: Array<{ id: SettingsSection; label: string; hint: string }> = [
  { id: "dictation", label: "Dictation", hint: "Shortcut & delivery" },
  { id: "languages", label: "Languages", hint: "Spoken & written" },
  { id: "models", label: "Local models", hint: "Weights & workers" },
  { id: "appearance", label: "Appearance", hint: "Light, dark, system" },
  { id: "privacy", label: "Privacy", hint: "Local boundary & history" },
];

function Toggle({
  checked,
  onChange,
  disabled,
  label,
  id,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  label: string;
  id: string;
}) {
  return (
    <label className={`switch ${disabled ? "is-disabled" : ""}`} htmlFor={id}>
      <input id={id} type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
      <span className="switch-text">{label}</span>
    </label>
  );
}

// ---------------------------------------------------------------------------------------------
// Dictation
// ---------------------------------------------------------------------------------------------

function DictationSection({ boot, onBootChange, onToast }: Pick<SettingsProps, "boot" | "onBootChange" | "onToast">) {
  const [saving, setSaving] = useState(false);
  const [enablingShortcut, setEnablingShortcut] = useState(false);
  const installed = boot.models.installed;
  const speechModel = mainSpeechModel(installed);
  const rewriteModel = installed.find((m) => m.kind === "rewrite");
  const rewriteWorker = boot.models.workers.llamaAvailable;
  const canRewrite = Boolean(rewriteModel) && rewriteWorker;
  const settings = boot.settings;
  const mac = isMacOS(boot.app);
  const linux = isLinux(boot.app);
  const wayland = isWayland(boot.permissions);
  const paste = pasteShortcut(boot.app);
  const insert = insertShortcut(boot.app);
  const sysSettings = settingsAppName(boot.app);
  const shortcutLabel = boot.shortcut.display || (mac ? "⌥ Option" : "Ctrl+Shift+Space");

  async function enableShortcut() {
    setEnablingShortcut(true);
    try {
      const registered = await invoke<boolean>("enable_option_shortcut");
      onBootChange({ shortcut: { ...boot.shortcut, registered } });
      if (!registered) {
        await invoke("open_privacy_pane", { pane: "inputMonitoring" });
        onToast({ headline: "Allow Input Monitoring", detail: `Enable Afterquill in ${sysSettings}, then return and click Enable Option shortcut again. If macOS asks you to quit and reopen Afterquill, do that first.`, tone: "info" });
      }
    } catch (err) {
      onToast({ headline: "Could not enable the shortcut", detail: errorMessage(err), tone: "error" });
    } finally {
      setEnablingShortcut(false);
    }
  }

  const setRewrite = async (next: boolean) => {
    setSaving(true);
    try {
      const saved = await invoke<AppSettings>("update_app_settings", { patch: { rewriteEnabled: next } });
      onBootChange({ settings: saved });
      onToast({
        headline: next ? "Local rewrites enabled" : "Dictation only",
        detail: next
          ? "Your next dictation opens Review with a local draft. Nothing inserts until you choose Insert."
          : "Your next clean dictation inserts directly at the cursor with no review step.",
        tone: "info",
      });
    } catch (err) {
      onToast({ headline: "Could not change this setting", detail: errorMessage(err), tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  const setWarmHelper = async (next: boolean) => {
    setSaving(true);
    try {
      const saved = await invoke<AppSettings>("update_app_settings", { patch: { warmSpeechHelper: next } });
      onBootChange({ settings: saved });
      onToast({
        headline: next ? "Warm speech helper on" : "Warm speech helper off",
        detail: next
          ? "Speech capture warms an isolated local helper and falls back once to whisper-cli if needed."
          : "Each dictation runs a short-lived whisper-cli process inside the OS network-denied sandbox.",
        tone: "info",
      });
    } catch (err) {
      onToast({ headline: "Could not update helper setting", detail: errorMessage(err), tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="settings-section">
      <header className="section-head">
        <p className="eyebrow">Dictation</p>
        <h1>One shortcut, then your words at the cursor.</h1>
        <p className="lede narrow">Afterquill stays out of the way by default. Review is only involved when you turn on local rewrites or when the renderer asks for a human check.</p>
      </header>

      <section className="setting-block" aria-labelledby="shortcut-heading">
        <h2 id="shortcut-heading">Global shortcut</h2>
        <div className="shortcut-setting">
          <div className="keys" aria-label={shortcutLabel}>
            <kbd className="kbd-wide">{shortcutLabel}</kbd>
          </div>
          <div className="shortcut-setting-copy">
            <strong>
              {wayland
                ? "Bind a compositor shortcut to toggle dictation"
                : boot.shortcut.registered
                  ? "Hold-to-talk and hands-free are active"
                  : "Shortcut is not registered"}
            </strong>
            <p>
              {wayland ? (
                <>
                  Wayland compositors restrict global key listeners. Afterquill attempts to bind through the XDG GlobalShortcuts
                  portal automatically when your compositor supports it; otherwise bind a shortcut in {sysSettings} to run{" "}
                  <code>afterquill --toggle</code> (launches Afterquill and starts dictation if not running, or toggles the
                  running instance), or use the tray menu and Dictation home. While listening,{" "}
                  <kbd>Esc</kbd> cancels when the window is focused.
                </>
              ) : (
                <>
                  Hold <kbd>{shortcutLabel}</kbd> to talk and release to transcribe. Double-tap to latch hands-free recording;
                  tap once cleanly to stop and transcribe. Chords and other input pass through untouched. While listening,{" "}
                  <kbd>Esc</kbd> cancels.
                </>
              )}
            </p>
            {mac && !boot.shortcut.registered && (
              <button className="button small" onClick={() => void enableShortcut()} disabled={enablingShortcut}>
                Enable Option shortcut
              </button>
            )}
            <p className="field-hint">
              The tray menu and the Home button also start and stop dictation when you prefer a click. Shortcut recordings show
              the quiet 64 × 26 indicator capsule only while capture is active — never a completion or failure popup.
            </p>
          </div>
        </div>
      </section>

      <section className="setting-block" aria-labelledby="helper-heading">
        <div className="setting-row-head">
          <div>
            <h2 id="helper-heading">Warm speech helper <span className="status-chip experimental">Experimental</span></h2>
            <p>
              On by default. Starts an OS-isolated local helper over private stdin/stdout pipes (no listening port) once capture
              begins so the model stays warm across dictations. Releases on idle (90 s), model change, removal or quit. Helper
              failures fall back once to <code>whisper-cli</code> within the original deadline; cancellation and sandbox refusals
              never fall back.
            </p>
          </div>
          <Toggle
            id="toggle-warm-helper"
            checked={Boolean(settings.warmSpeechHelper)}
            disabled={!speechModel || saving}
            onChange={(next) => void setWarmHelper(next)}
            label={settings.warmSpeechHelper ? "On — reuse loaded model" : "Off — fresh worker per run"}
          />
        </div>
        {!speechModel && (
          <p className="field-hint">Install a local speech model in Local models to use the warm helper.</p>
        )}
      </section>

      <section className="setting-block" aria-labelledby="rewrite-heading">
        <div className="setting-row-head">
          <div>
            <h2 id="rewrite-heading">Reviewable local rewrites</h2>
            <p>
              Off by default. When on, each dictation renders as usual and then a local text model prepares a polished draft
              in Review. Names, numbers, dates, URLs, identifiers, protected terms and script changes are flagged. The draft
              is inserted only when you explicitly choose Insert.
            </p>
          </div>
          <Toggle
            id="toggle-rewrite"
            checked={settings.rewriteEnabled && canRewrite}
            disabled={!canRewrite || saving}
            onChange={(next) => void setRewrite(next)}
            label={settings.rewriteEnabled && canRewrite ? "On — open Review with a local draft" : "Off — dictation only"}
          />
        </div>
        {!canRewrite && (
          <div className="inline-note">
            <strong>{!rewriteModel ? "No local rewrite model is installed." : "The local llama-completion worker is not available."}</strong>{" "}
            Dictation only works normally. {!rewriteModel ? "Download the optional rewrite model in Local models to enable this." : "Install llama.cpp (llama-completion) or use a packaged build that bundles it."}
          </div>
        )}
        {canRewrite && !settings.rewriteEnabled && (
          <p className="field-hint">
            {rewriteModel?.displayName} is installed and ready. Turn this on whenever you want a reviewable draft instead of
            direct insertion.
          </p>
        )}
      </section>

      <section className="setting-block" aria-labelledby="delivery-heading">
        <h2 id="delivery-heading">How finished text is delivered</h2>
        <ol className="policy-list">
          <li>
            <strong>Clean render, rewrites off:</strong>{" "}
            {wayland
              ? <>Wayland blocks blind cross-app paste, so Afterquill copies the transcript cleanly to your clipboard and shows a <kbd>{paste}</kbd> receipt inside Dictation.</>
              : mac
                ? <>Afterquill re-checks the frontmost app, the focused field and the cursor position captured when you started speaking. Only if all still match and the field baseline is readable does it paste once with <kbd>{paste}</kbd>.</>
                : linux
                  ? <>On X11, Afterquill re-checks the active window, PID, class and focus target before sending a single <kbd>{paste}</kbd> via XTest, and reports delivery honestly as unconfirmed where readback is unavailable.</>
                  : <>Afterquill re-checks the foreground window, PID, focus control, caret and password-field flags before sending a single <kbd>{paste}</kbd>. Classic Edit controls confirm readback; other controls report honest unconfirmed status.</>}
          </li>
          <li>
            <strong>Clipboard care:</strong> auto-paste replaces your clipboard with the transcript once. After a paste,
            the transcript stays on your clipboard — Afterquill does not automatically restore your previous clipboard. If
            another app changed the clipboard, Afterquill leaves the newer contents alone.
          </li>
          <li>
            <strong>Target changed, cursor moved, secure field, or focus unverified:</strong> Afterquill never pastes into a
            new target. It copies the transcript to the clipboard and shows a clear <kbd>{paste}</kbd> prompt inside Dictation.
          </li>
          <li>
            <strong>Renderer warning or failure:</strong> the original recognition text is retained. You decide explicitly in
            Review; nothing is auto-inserted.
          </li>
          <li>
            <strong>Rewrites on:</strong> Review always opens, and Insert is always an explicit click or <kbd>{insert}</kbd>.
            A dictation is delivered at most once.
          </li>
        </ol>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Languages
// ---------------------------------------------------------------------------------------------

const MODEL_KIND_LABEL: Record<ModelKind, string> = {
  speech: "Speech recognition",
  rewrite: "Local rewrite",
  translate: "Local translation",
};
const MODEL_KIND_NOUN: Record<ModelKind, string> = { speech: "speech", rewrite: "rewrite", translate: "translation" };

function spokenHelp(code: SpokenLanguage, dev: string, beta: boolean): string {
  switch (code) {
    case "auto":
      return `The recognizer detects the language on ${dev}. English words are always allowed. If it reports a language outside the supported ones, Afterquill keeps the text and asks for review instead of substituting English.`;
    case "en":
      return "Guides recognition toward English. Existing Latin text, accents, emoji and punctuation are preserved.";
    case "es":
      return "Guides recognition toward Spanish. Accents and inverted punctuation (¿ ¡ ñ) are preserved exactly.";
    case "fr":
      return "Guides recognition toward French. Accents and French punctuation (ç é à œ) are preserved exactly.";
    case "hi":
      return "Guides recognition toward Hindi and still allows English words. If native Devanagari is on but the recognizer returns Latin text, Afterquill flags it for review and never guesses a conversion.";
    case "kn":
      return "Guides recognition toward Kannada and still allows English words. Install Whisper Large in Local models: the standard model gets Kannada wrong, so results without it open in Review. If native Kannada is on but the recognizer returns Latin text, Afterquill flags it for review and never guesses a conversion.";
    default:
      return `Guides recognition toward ${languageLabel(code)} and still allows English words.${
        beta ? " This language is in Beta: results always open in Review. Whisper Large in Local models can do better." : ""
      }`;
  }
}

function LanguagesSection({
  boot,
  onBootChange,
  onToast,
}: Pick<SettingsProps, "boot" | "onBootChange" | "onToast">) {
  const prefs = boot.preferences;
  const dev = deviceLabel(boot.app);
  const idExample = overrideIdExample(boot.app);
  const activeMode = effectiveOutputMode(prefs);
  const translateOn = activeMode === "translateToEnglish";
  const hinglishOn = activeMode === "hinglish";
  const hasTranslationModel = boot.models.installed.some((m) => m.id === DEFAULT_SPEECH_MODEL_ID || m.id === LARGE_SPEECH_MODEL_ID);
  const [hiRomanized, setHiRomanized] = useState<string>("");
  const [knRomanized, setKnRomanized] = useState<string>("");
  const [saving, setSaving] = useState<string | null>(null);

  // Override form state
  const [ovAppId, setOvAppId] = useState("");
  const [ovAppName, setOvAppName] = useState("");
  const [ovSpoken, setOvSpoken] = useState<string>("inherit");
  const [ovOutputMode, setOvOutputMode] = useState<string>("inherit");
  const [ovHi, setOvHi] = useState<string>("inherit");
  const [ovKn, setOvKn] = useState<string>("inherit");

  // Glossary state
  const [term, setTerm] = useState("");
  const [termNote, setTermNote] = useState("");
  const [transferOpen, setTransferOpen] = useState(false);
  const [transferText, setTransferText] = useState("");

  const savePrefs = useCallback(
    async (patch: Partial<GlobalPreferences>, key: string) => {
      setSaving(key);
      try {
        const next: GlobalPreferences = { ...prefs, ...patch, schemaVersion: 1 };
        const saved = await invoke<GlobalPreferences>("set_preferences", { preferences: next });
        onBootChange({ preferences: saved });
      } catch (err) {
        onToast({ headline: "Could not save language preference", detail: errorMessage(err), tone: "error" });
      } finally {
        setSaving(null);
      }
    },
    [prefs, onBootChange, onToast],
  );

  // Live examples always show both scripts side by side, rendered by the real offline renderer.
  useEffect(() => {
    let disposed = false;
    (async () => {
      try {
        const hi = await invoke<RenderResult>("render_text", {
          text: HI_EXAMPLE,
          overrides: { hiScript: "romanized", knScript: "native" },
        });
        const kn = await invoke<RenderResult>("render_text", {
          text: KN_EXAMPLE,
          overrides: { hiScript: "native", knScript: "romanized" },
        });
        if (disposed) return;
        setHiRomanized(hi.rendered);
        setKnRomanized(kn.rendered);
      } catch {
        if (!disposed) {
          setHiRomanized("kya kar rahe ho? · open the desktop app for live examples");
          setKnRomanized("naale meeting ide · open the desktop app for live examples");
        }
      }
    })();
    return () => {
      disposed = true;
    };
  }, [boot.glossary]);

  const saveOverride = async () => {
    const appId = ovAppId.trim();
    if (!appId) {
      onToast({ headline: "App identifier needed", detail: `Enter a stable app identifier such as ${idExample}.`, tone: "warn" });
      return;
    }
    const values: PreferenceOverride = {};
    if (ovSpoken !== "inherit") values.spokenLanguage = ovSpoken as SpokenLanguage;
    if (ovOutputMode !== "inherit") values.outputMode = ovOutputMode as OutputMode;
    if (ovHi !== "inherit") values.hiScript = ovHi as ScriptPreference;
    if (ovKn !== "inherit") values.knScript = ovKn as ScriptPreference;
    if (Object.keys(values).length === 0) {
      onToast({ headline: "Choose at least one override", detail: "Unset fields inherit the global language preferences.", tone: "warn" });
      return;
    }
    try {
      const overrides = await invoke<AppOverride[]>("set_app_override_cmd", {
        appId,
        appName: ovAppName.trim() || null,
        values,
        clearOutputMode: ovOutputMode === "inherit",
      });
      onBootChange({ overrides });
      setOvAppId("");
      setOvAppName("");
      setOvSpoken("inherit");
      setOvOutputMode("inherit");
      setOvHi("inherit");
      setOvKn("inherit");
      onToast({ headline: "App override saved", detail: "It applies to the next dictation that starts in this app. Unset fields inherit global values.", tone: "success" });
    } catch (err) {
      onToast({ headline: "Could not save override", detail: errorMessage(err), tone: "error" });
    }
  };

  const resetOverride = async (appId: string) => {
    try {
      const overrides = await invoke<AppOverride[]>("reset_app_override_cmd", { appId });
      onBootChange({ overrides });
      onToast({ headline: "Override reset", detail: `${appId} now uses the global language preferences.`, tone: "info" });
    } catch (err) {
      onToast({ headline: "Could not reset override", detail: errorMessage(err), tone: "error" });
    }
  };

  const editOverride = (o: AppOverride) => {
    setOvAppId(o.appId);
    setOvAppName(o.appName ?? "");
    setOvSpoken(o.spokenLanguage ?? "inherit");
    setOvOutputMode(o.outputMode ?? "inherit");
    setOvHi(o.hiScript ?? "inherit");
    setOvKn(o.knScript ?? "inherit");
  };

  const addTerm = async () => {
    if (!term.trim()) {
      onToast({ headline: "Enter a glossary term", detail: "Terms are preserved literally by rendering and flagged during rewrites.", tone: "warn" });
      return;
    }
    try {
      const glossary = await invoke<Bootstrap["glossary"]>("add_glossary_term", { term: term.trim(), note: termNote.trim() || null });
      onBootChange({ glossary });
      setTerm("");
      setTermNote("");
      onToast({ headline: "Glossary term saved locally", detail: "It is protected from rewriting and transliteration; exports never include transcripts.", tone: "success" });
    } catch (err) {
      onToast({ headline: "Could not add term", detail: errorMessage(err), tone: "error" });
    }
  };

  const removeTerm = async (value: string) => {
    try {
      const glossary = await invoke<Bootstrap["glossary"]>("remove_glossary_term", { term: value });
      onBootChange({ glossary });
    } catch (err) {
      onToast({ headline: "Could not remove term", detail: errorMessage(err), tone: "error" });
    }
  };

  const exportGlossary = async () => {
    try {
      const json = await invoke<string>("export_glossary");
      setTransferText(json);
      setTransferOpen(true);
    } catch (err) {
      onToast({ headline: "Could not export glossary", detail: errorMessage(err), tone: "error" });
    }
  };

  const importGlossary = async () => {
    try {
      const glossary = await invoke<Bootstrap["glossary"]>("import_glossary", { json: transferText });
      onBootChange({ glossary });
      setTransferOpen(false);
      setTransferText("");
      onToast({ headline: "Glossary imported", detail: "Only schemaVersion and entries are accepted; unknown fields are rejected.", tone: "success" });
    } catch (err) {
      onToast({ headline: "Glossary import rejected", detail: errorMessage(err), tone: "error" });
    }
  };

  const overrideSummary = (o: AppOverride): string => {
    const bits: string[] = [];
    if (o.spokenLanguage) bits.push(`spoken: ${languageLabel(o.spokenLanguage)}`);
    if (o.outputMode) bits.push(`mode: ${outputModeLabel(o.outputMode)}`);
    if (o.hiScript) bits.push(`Hindi: ${o.hiScript === "romanized" ? "Hinglish" : "Devanagari"}`);
    if (o.knScript) bits.push(`Kannada: ${o.knScript === "romanized" ? "Kanglish" : "Kannada script"}`);
    return bits.join(" · ");
  };

  const busy = saving !== null;

  return (
    <div className="settings-section">
      <header className="section-head">
        <p className="eyebrow">Languages</p>
        <h1>{SPOKEN_LANGUAGE_COUNT} spoken languages. Output modes that stay clear.</h1>
        <p className="lede narrow">
          Pick one language or leave detection on Auto. Translate to English and Hinglish are mutually exclusive output modes that use
          the local speech model. Results from Beta languages, local translations and garbled speech open in Review and are never
          pasted automatically. Kannada needs two optional models: see <strong>Local models</strong>.
        </p>
      </header>

      <section className="setting-block" aria-labelledby="spoken-heading">
        <h2 id="spoken-heading">Spoken language</h2>
        <p>Guides recognition. Auto lets the local recognizer decide; an explicit choice still allows English words inside the other languages.</p>
        <div className="option-grid" role="radiogroup" aria-labelledby="spoken-heading">
          {SPOKEN_OPTIONS.map((opt) => {
            const active = prefs.spokenLanguage === opt.value;
            return (
              <button
                key={opt.value}
                role="radio"
                aria-checked={active}
                className={`option-radio ${active ? "is-active" : ""}`}
                onClick={() => !active && !busy && void savePrefs({ spokenLanguage: opt.value }, "spoken")}
                disabled={busy}
              >
                <span className="radio-dot" aria-hidden="true" />
                <span className="option-radio-text">
                  <strong>{opt.label}</strong>
                  {opt.native && (
                    <span className="option-native">
                      <bdi lang={opt.value}>{opt.native}</bdi>
                      {isBetaLanguage(opt.value, boot.models.installed) && " · Beta"}
                    </span>
                  )}
                </span>
              </button>
            );
          })}
        </div>
        <p className="field-hint">{spokenHelp(prefs.spokenLanguage, dev, isBetaLanguage(prefs.spokenLanguage, boot.models.installed))}</p>
      </section>

      <section className="setting-block" aria-labelledby="writing-heading">
        <h2 id="writing-heading">Output mode &amp; writing preferences</h2>
        <p>Translate to English and Hinglish cannot both be on at once. Turning one on turns the other off immediately.</p>

        <div className="writing-list">
          <div className="writing-row">
            <div className="writing-head">
              <div>
                <h3>Translate to English <span className="status-chip experimental">Local</span></h3>
                <p>Whisper translates your speech into plain English in one pass. For Kannada and the Beta languages, install Whisper Large and Gemma 4: Afterquill then writes your words down first and translates that text. English output skips the rewrite step and turns off the script switches.</p>
              </div>
              <Toggle
                id="toggle-translate"
                checked={translateOn}
                disabled={busy}
                onChange={(next) => void savePrefs(applyingOutputModeToggle(prefs, "translate", next), "translate")}
                label={translateOn ? "On — output plain English" : "Off — transcribe in spoken language"}
              />
            </div>
            {!hasTranslationModel && (
              <p className="field-hint">
                Requires a curated Whisper model. Imported models are not guaranteed to support English translation.
              </p>
            )}
          </div>

          <div className="writing-row">
            <div className="writing-head">
              <div>
                <h3>Hindi <span className="script-tag">Devanagari · हिन्दी</span> <span className="status-chip experimental">Mixed-script experimental</span></h3>
                <p>Write native Devanagari or conversational Latin spelling (Hinglish). English names and technical terms stay in Latin script either way.</p>
              </div>
              <Toggle
                id="toggle-hi"
                checked={hinglishOn}
                disabled={busy}
                onChange={(next) => void savePrefs(applyingOutputModeToggle(prefs, "hinglish", next), "hinglish")}
                label="Hinglish (Romanized Hindi)"
              />
            </div>
            <div className="example-pair">
              <div className={`example-box ${!translateOn && prefs.hiScript === "native" ? "is-current" : ""}`}>
                <span className="example-label">Native · Devanagari {!translateOn && prefs.hiScript === "native" && <span className="active-tag">Active</span>}</span>
                <p lang="hi">{HI_EXAMPLE}</p>
              </div>
              <div className={`example-box ${hinglishOn ? "is-current" : ""}`}>
                <span className="example-label">Romanized · Hinglish {hinglishOn && <span className="active-tag">Active</span>}</span>
                <p lang="en">{hiRomanized || "Rendering live example…"}</p>
              </div>
            </div>
            <p className="field-hint">Live offline example. Turning Hinglish on turns off Translate to English. Protected values such as <code>PR_42</code> or a URL are never converted.</p>
          </div>

          <div className="writing-row">
            <div className="writing-head">
              <div>
                <h3>Kannada <span className="script-tag">Kannada script · ಕನ್ನಡ</span> <span className="status-chip experimental">Mixed-script experimental</span></h3>
                <p>Write native Kannada or conversational Latin spelling (Kanglish). Long vowels and common spoken forms follow a versioned local lexicon.</p>
              </div>
              <Toggle
                id="toggle-kn"
                checked={!translateOn && prefs.knScript === "romanized"}
                disabled={busy || translateOn}
                onChange={(next) => void savePrefs({ knScript: next ? "romanized" : "native" }, "kn")}
                label="Write Kannada in English letters"
              />
            </div>
            <div className="example-pair">
              <div className={`example-box ${!translateOn && prefs.knScript === "native" ? "is-current" : ""}`}>
                <span className="example-label">Native · Kannada {!translateOn && prefs.knScript === "native" && <span className="active-tag">Active</span>}</span>
                <p lang="kn">{KN_EXAMPLE}</p>
              </div>
              <div className={`example-box ${!translateOn && prefs.knScript === "romanized" ? "is-current" : ""}`}>
                <span className="example-label">Romanized · Kanglish {!translateOn && prefs.knScript === "romanized" && <span className="active-tag">Active</span>}</span>
                <p lang="en">{knRomanized || "Rendering live example…"}</p>
              </div>
            </div>
            <p className="field-hint">
              {translateOn
                ? "Disabled while Translate to English is on."
                : "Live offline example. English words such as “meeting” and “please join” are preserved as written."}
            </p>
          </div>
        </div>
      </section>

      <section className="setting-block" aria-labelledby="overrides-heading">
        <h2 id="overrides-heading">Per-app overrides</h2>
        <p>
          Optional overrides keyed by a stable app identifier. Each field left on “Inherit global” follows the global setting.
          Afterquill resolves this once when dictation starts using the destination app — never the preview window.
        </p>

        {boot.overrides.length > 0 ? (
          <ul className="override-list">
            {boot.overrides.map((o) => (
              <li key={o.appId}>
                <div className="override-info">
                  <strong>{o.appName || o.appId}</strong>
                  <span className="mono subtle">{o.appId}</span>
                  <span className="override-values">{overrideSummary(o)}</span>
                </div>
                <div className="button-row">
                  <button className="button small" onClick={() => editOverride(o)}>Edit</button>
                  <button className="button small quiet" onClick={() => void resetOverride(o.appId)}>Reset to global</button>
                </div>
              </li>
            ))}
          </ul>
        ) : (
          <p className="field-hint">No per-app overrides yet. Everything uses the global preferences above.</p>
        )}

        <div className="override-form">
          <div className="field">
            <label htmlFor="ov-app-id">App identifier</label>
            <input id="ov-app-id" className="input" value={ovAppId} onChange={(e) => setOvAppId(e.target.value)} placeholder={idExample} spellCheck={false} />
          </div>
          <div className="field">
            <label htmlFor="ov-app-name">Display name <span className="optional-inline">optional</span></label>
            <input id="ov-app-name" className="input" value={ovAppName} onChange={(e) => setOvAppName(e.target.value)} placeholder="Notes" />
          </div>
          <div className="field">
            <label htmlFor="ov-spoken">Spoken language</label>
            <select id="ov-spoken" className="select" value={ovSpoken} onChange={(e) => setOvSpoken(e.target.value)}>
              <option value="inherit">Inherit global</option>
              {SPOKEN_OPTIONS.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
            </select>
          </div>
          <div className="field">
            <label htmlFor="ov-mode">Output mode</label>
            <select id="ov-mode" className="select" value={ovOutputMode} onChange={(e) => setOvOutputMode(e.target.value)}>
              <option value="inherit">Inherit global</option>
              <option value="plain">Plain transcription</option>
              <option value="hinglish">Hinglish (Romanized)</option>
              <option value="translateToEnglish">Translate to English</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="ov-hi">Hindi output</label>
            <select id="ov-hi" className="select" value={ovHi} onChange={(e) => setOvHi(e.target.value)}>
              <option value="inherit">Inherit global</option>
              <option value="native">Devanagari (native)</option>
              <option value="romanized">Hinglish (Romanized)</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="ov-kn">Kannada output</label>
            <select id="ov-kn" className="select" value={ovKn} onChange={(e) => setOvKn(e.target.value)}>
              <option value="inherit">Inherit global</option>
              <option value="native">Kannada (native)</option>
              <option value="romanized">Kanglish (Romanized)</option>
            </select>
          </div>
          <div className="field field-action">
            <button className="button" onClick={() => void saveOverride()}>Save override</button>
          </div>
        </div>
        <p className="field-hint">Changes apply to the next dictation, not one already in progress or awaiting review.</p>
      </section>

      <section className="setting-block" aria-labelledby="glossary-heading">
        <h2 id="glossary-heading">Glossary</h2>
        <p>
          Protect names, project words and technical terms so rendering and rewrites leave them intact. Entries live in a
          separate local file. Exporting shares only terms and notes — never transcripts, audio or history.
        </p>
        {boot.glossary.entries.length > 0 ? (
          <ul className="glossary-list">
            {boot.glossary.entries.map((entry) => (
              <li key={entry.term}>
                <div>
                  <strong>{entry.term}</strong>
                  {entry.note && <span className="muted"> — {entry.note}</span>}
                </div>
                <button className="text-button" onClick={() => void removeTerm(entry.term)}>Remove</button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="field-hint">No glossary terms yet.</p>
        )}
        <div className="glossary-form">
          <div className="field">
            <label htmlFor="glossary-term">Term</label>
            <input id="glossary-term" className="input" value={term} onChange={(e) => setTerm(e.target.value)} placeholder="e.g. PR_42 or Shivaji" />
          </div>
          <div className="field">
            <label htmlFor="glossary-note">Note <span className="optional-inline">optional</span></label>
            <input id="glossary-note" className="input" value={termNote} onChange={(e) => setTermNote(e.target.value)} placeholder="Project identifier" />
          </div>
          <div className="field field-action">
            <button className="button" onClick={() => void addTerm()}>Add term</button>
          </div>
        </div>
        <div className="button-row">
          <button className="button small quiet" onClick={() => void exportGlossary()}>Export glossary JSON</button>
          <button
            className="button small quiet"
            onClick={() => {
              setTransferOpen((v) => !v);
              setTransferText("");
            }}
          >
            {transferOpen ? "Close import / export" : "Import glossary JSON"}
          </button>
        </div>
        {transferOpen && (
          <div className="transfer-box">
            <label className="sr-only" htmlFor="glossary-transfer">Glossary JSON</label>
            <textarea
              id="glossary-transfer"
              className="transfer-textarea"
              rows={6}
              value={transferText}
              onChange={(e) => setTransferText(e.target.value)}
              placeholder='{"schemaVersion": 1, "entries": [{"term": "Shivaji", "note": "Name"}]}'
              spellCheck={false}
            />
            <p className="field-hint">Paste an exported glossary and choose Import. Files claiming any extra field (for example history) are rejected.</p>
            <div className="button-row">
              <button className="button small primary" onClick={() => void importGlossary()} disabled={!transferText.trim()}>Import from JSON</button>
              <button
                className="button small"
                onClick={() => {
                  void navigator.clipboard?.writeText(transferText).catch(() => undefined);
                }}
                disabled={!transferText}
              >
                Copy JSON
              </button>
            </div>
          </div>
        )}
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Local models
// ---------------------------------------------------------------------------------------------

function ModelsSection({ boot, onBootChange, onRefreshModels, onToast }: Pick<SettingsProps, "boot" | "onBootChange" | "onRefreshModels" | "onToast">) {
  const tauri = isTauriRuntime();
  const models = boot.models;
  const catalog = models.catalog?.catalog ?? null;
  const installed = models.installed;
  const download = boot.download ?? null;
  const activeDownload = download && !["installed", "failed", "cancelled"].includes(download.phase) ? download : null;
  const [working, setWorking] = useState<string | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);

  const startDownload = async (modelId: string) => {
    setLocalError(null);
    if (!tauri) {
      setLocalError("Model downloads run only in the installed Afterquill app. The browser preview never downloads weights.");
      return;
    }
    try {
      await invoke("start_download", { modelId });
    } catch (err) {
      const message = errorMessage(err);
      setLocalError(message);
      onToast({ headline: "Download did not start", detail: message, tone: "error" });
    }
  };

  const runModelAction = async (action: "remove" | "verify" | "rollback", modelId: string, label: string) => {
    setLocalError(null);
    if (!tauri) {
      setLocalError(`${label} runs only in the installed Afterquill app.`);
      return;
    }
    setWorking(`${action}:${modelId}`);
    try {
      const command = action === "remove" ? "remove_model_cmd" : action === "verify" ? "verify_model_cmd" : "rollback_model_cmd";
      const next = await invoke<Bootstrap["models"]>(command, { modelId });
      onBootChange({ models: next });
      onToast({
        headline: action === "remove" ? "Model removed" : action === "verify" ? "Model verified" : "Previous version restored",
        detail:
          action === "remove"
            ? "Unreferenced weight blobs were removed. A new download happens only if you explicitly ask for one."
            : action === "verify"
              ? "Every local weight file matched its recorded size and SHA-256."
              : "Afterquill restored the previous working version of this model.",
        tone: "success",
      });
    } catch (err) {
      onToast({ headline: `${label} failed`, detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const importModel = async (kind: ModelKind) => {
    setLocalError(null);
    if (!tauri) {
      setLocalError("Model import runs only in the installed Afterquill app.");
      return;
    }
    try {
      const picked = await openDialog({
        multiple: false,
        directory: false,
        title: kind === "speech" ? "Import a whisper.cpp ggml speech model" : "Import a GGUF rewrite model",
        filters: [{ name: kind === "speech" ? "whisper.cpp ggml model" : "GGUF model", extensions: [kind === "speech" ? "bin" : "gguf"] }],
      });
      if (!picked || Array.isArray(picked)) return;
      setWorking(`import:${kind}`);
      const next = await invoke<Bootstrap["models"]>("import_model_cmd", { path: picked, kind, name: null });
      onBootChange({ models: next });
      onToast({ headline: "Model imported and verified", detail: "User-supplied models are validated for format and chat template, copied into local storage, and kept separate from curated models.", tone: "success" });
    } catch (err) {
      onToast({ headline: "Import rejected", detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const imported = installed.filter((m) => m.source === "imported");

  return (
    <div className="settings-section">
      <header className="section-head">
        <p className="eyebrow">Local models</p>
        <h1>Weights you choose. Inference that stays here.</h1>
        <p className="lede narrow">
          Model weights are downloaded only after you press Download. Afterquill shows the source, size, required storage, license and
          worker before fetching anything, verifies the catalog signature and every SHA-256 hash, and installs atomically.
        </p>
      </header>

      {models.catalogError && (
        <div className="inline-alert" role="alert">
          <div className="alert-body">
            <strong>Model catalog failed verification</strong>
            <p>{models.catalogError}</p>
            <p className="field-hint">No downloads are offered from an unverified catalog.</p>
          </div>
        </div>
      )}

      <section className="setting-block" aria-labelledby="workers-heading">
        <div className="row-between">
          <div>
            <h2 id="workers-heading">Local workers &amp; storage</h2>
            <p>
              Workers run as short-lived local child processes with cleared environments and private pipes. They are never
              given network endpoints and receive only the temporary audio file or the rendered draft.
            </p>
          </div>
          <div className="button-row">
            <button className="button small" onClick={() => void onRefreshModels()}>Re-check workers</button>
            {tauri && (
              <button className="button small quiet" onClick={() => void invoke("open_data_folder")}>
                Open data folder
              </button>
            )}
          </div>
        </div>
        <dl className="meta-grid wide">
          <div>
            <dt>whisper-cli (speech)</dt>
            <dd>
              <span className={`status-tag ${models.workers.whisperAvailable ? "ok" : "needs"}`}>
                {models.workers.whisperAvailable ? "Available" : "Missing"}
              </span>
              <span className="break mono subtle">{models.workers.whisperCliPath ?? "Not found in app bundle"}</span>
            </dd>
          </div>
          <div>
            <dt>llama-completion (rewrite)</dt>
            <dd>
              <span className={`status-tag ${models.workers.llamaAvailable ? "ok" : "needs"}`}>
                {models.workers.llamaAvailable ? "Available" : "Missing"}
              </span>
              <span className="break mono subtle">{models.workers.llamaCliPath ?? "Not found in app bundle"}</span>
            </dd>
          </div>
          <div>
            <dt>Network isolation</dt>
            <dd>
              <span className={`status-tag ${boot.permissions.sandboxBackend && boot.permissions.sandboxBackend !== "unavailable" ? "ok" : "needs"}`}>
                {boot.permissions.sandboxBackend && boot.permissions.sandboxBackend !== "unavailable" ? "Enforced" : "Unavailable"}
              </span>
              <span className="subtle">{sandboxDescription(boot.permissions)}</span>
            </dd>
          </div>
          <div>
            <dt>Data folder</dt>
            <dd className="break mono subtle">{models.dataRoot}</dd>
          </div>
          <div>
            <dt>Catalog signature</dt>
            <dd>
              {models.catalog ? (
                <>
                  <span className="status-tag ok">Verified</span>
                  <span className="mono subtle">key {models.catalog.keyId} · sequence {models.catalog.catalog.sequence} · payload {models.catalog.payloadSha256.slice(0, 16)}…</span>
                </>
              ) : (
                <span className="status-tag needs">Not verified</span>
              )}
            </dd>
          </div>
        </dl>
      </section>

      {localError && (
        <div className="inline-alert" role="alert">
          <div className="alert-body">
            <strong>Preview only</strong>
            <p>{localError}</p>
          </div>
        </div>
      )}

      <section className="setting-block" aria-labelledby="catalog-heading">
        <h2 id="catalog-heading">Curated catalog</h2>
        <p>Only the curated models below are offered by the signed catalog. Weights stay out of app installers.</p>
        <div className="model-list">
          {(catalog?.models ?? []).map((entry) => {
            const inst = installed.find((m) => m.id === entry.id && m.source === "curated");
            const hasPrev = models.previousModelIds.includes(entry.id);
            const workerOk = entry.kind === "speech" ? models.workers.whisperAvailable : models.workers.llamaAvailable;
            const dl = activeDownload && activeDownload.modelId === entry.id ? activeDownload : null;
            const pct = dl ? formatPercent(dl.overallDone, dl.overallTotal) : 0;
            const busy = working !== null;
            return (
              <article key={entry.id} className={`model-entry ${inst ? "is-installed" : ""}`} aria-labelledby={`model-${entry.id}`}>
                <div className="model-entry-head">
                  <div>
                    <p className="model-kind">{MODEL_KIND_LABEL[entry.kind]} · {entry.isDefault && entry.kind === "speech" ? "required" : "optional"}</p>
                    <h3 id={`model-${entry.id}`}>{entry.displayName}</h3>
                  </div>
                  <div className="tag-row">
                    {entry.kind === "speech" && entry.isDefault && <span className="status-chip required">Required</span>}
                    {entry.experimental && <span className="status-chip experimental">Experimental</span>}
                    {entry.isDefault && <span className="status-chip">Curated default</span>}
                    <span className={`status-tag ${inst ? "ok" : "neutral"}`}>{inst ? "Installed" : "Not installed"}</span>
                  </div>
                </div>
                <p className="model-desc">{entry.description}</p>
                {entry.statusNote && <p className="model-note">{entry.statusNote}</p>}
                <dl className="meta-grid">
                  <div><dt>Download size</dt><dd>{formatBytes(entry.downloadSizeBytes)}</dd></div>
                  <div><dt>Required storage</dt><dd>{formatBytes(entry.requiredStorageBytes)}</dd></div>
                  <div><dt>License</dt><dd>{entry.license.name} · <span className="subtle">{entry.license.notice}</span></dd></div>
                  <div><dt>Source</dt><dd className="break">{entry.provenance.publisher} · <span className="mono subtle">{entry.provenance.sourceUrl}</span></dd></div>
                  <div><dt>Runtime</dt><dd><span className="mono">{entry.runtime}</span> <span className={`status-tag small ${workerOk ? "ok" : "needs"}`}>{workerOk ? "worker available" : "worker missing"}</span></dd></div>
                  <div><dt>Languages</dt><dd>{entry.languages.map(languageLabel).join(", ")}{entry.contextTokens ? ` · ${entry.contextTokens.toLocaleString()}-token context cap` : ""}</dd></div>
                  <div><dt>Platform support</dt><dd>{entry.platforms.join(", ")} · {entry.architectures.join(", ")}</dd></div>
                  <div><dt>SHA-256</dt><dd className="mono break subtle">{entry.files.map((f) => f.sha256).join(" ")}</dd></div>
                </dl>
                <p className="source-line"><span className="subtle">Only asset request when you press Download:</span> <code className="break">{entry.files.map((f) => f.url).join(" ")}</code></p>

                {dl && (
                  <div className="progress-block" role="status" aria-live="polite">
                    <div className="progress-track" aria-hidden="true">
                      <div className="progress-fill" style={{ width: `${pct}%` }} />
                    </div>
                    <div className="progress-meta">
                      <span>
                        {dl.phase === "verifying" ? "Verifying SHA-256" : dl.phase === "starting" ? "Preparing request" : "Downloading"} · {formatBytes(dl.overallDone)} of {formatBytes(dl.overallTotal)} · {dl.fileName}
                      </span>
                      <span>{pct}%</span>
                    </div>
                    <button className="text-button" onClick={() => void invoke("cancel_download")}>
                      Cancel download (keeps partial file for resume)
                    </button>
                  </div>
                )}

                {download && !activeDownload && download.modelId === entry.id && (
                  <div className={`inline-note ${download.phase === "installed" ? "ok" : "warn"}`} role="status">
                    <strong>
                      {download.phase === "installed" ? "Installed and verified" : download.phase === "cancelled" ? "Download cancelled" : "Download failed"}
                    </strong>{" "}
                    {download.message ?? (download.phase === "cancelled" ? "The partial file is kept so Download resumes where it stopped." : "")}
                  </div>
                )}

                <div className="model-actions">
                  {!inst && !dl && (
                    <button className="button primary" onClick={() => void startDownload(entry.id)} disabled={busy || !tauri}>
                      {`Download ${MODEL_KIND_NOUN[entry.kind]} model`}
                    </button>
                  )}
                  {!tauri && !inst && <span className="field-hint">Downloads are disabled in the browser preview.</span>}
                  {inst && (
                    <>
                      <span className="installed-line">
                        <span className="status-tag ok">Installed &amp; verified</span>
                        {formatBytes(inst.downloadSizeBytes)} · {inst.source === "curated" ? "Curated catalog" : "User-supplied"} · {inst.licenseName}
                      </span>
                      <div className="button-row">
                        <button className="button small" onClick={() => void runModelAction("verify", entry.id, "Verification")} disabled={busy || Boolean(activeDownload)}>
                          {working === `verify:${entry.id}` ? "Verifying…" : "Verify files"}
                        </button>
                        {hasPrev && (
                          <button className="button small" onClick={() => void runModelAction("rollback", entry.id, "Rollback")} disabled={busy || Boolean(activeDownload)}>
                            {working === `rollback:${entry.id}` ? "Restoring…" : "Restore previous version"}
                          </button>
                        )}
                        <button className="button small quiet" onClick={() => void runModelAction("remove", entry.id, "Remove")} disabled={busy || Boolean(activeDownload)}>
                          {working === `remove:${entry.id}` ? "Removing…" : "Remove"}
                        </button>
                      </div>
                    </>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      </section>

      <section className="setting-block" aria-labelledby="import-heading">
        <h2 id="import-heading">User-supplied imports</h2>
        <p>
          Bring a compatible local file instead of using the catalog. Speech imports must be whisper.cpp <code>ggml</code>{" "}
          <code>.bin</code> files; rewrite imports must be GGUF chat models with ChatML or Llama 3 templates. Afterquill validates
          the header and template before copying the file into local storage, and labels it user-supplied. Afterquill does not verify
          your rights to use imported weights.
        </p>
        <div className="button-row">
          <button className="button" onClick={() => void importModel("speech")} disabled={working !== null || Boolean(activeDownload)}>
            {working === "import:speech" ? "Validating import…" : "Import speech model…"}
          </button>
          <button className="button" onClick={() => void importModel("rewrite")} disabled={working !== null || Boolean(activeDownload)}>
            {working === "import:rewrite" ? "Validating import…" : "Import rewrite model…"}
          </button>
        </div>
        {imported.length > 0 ? (
          <ul className="installed-extra-list">
            {imported.map((m) => (
              <li key={m.id}>
                <div>
                  <strong>{m.displayName}</strong>
                  <span className="tag-row">
                    <span className="status-chip experimental">User-supplied</span>
                    <span className="status-tag ok">Verified local copy</span>
                  </span>
                  <span className="meta-line">{m.kind === "speech" ? "Speech" : `Rewrite · template ${m.promptTemplate ?? "unknown"}`} · {formatBytes(m.downloadSizeBytes)} · {m.licenseName}</span>
                </div>
                <button className="button small quiet" onClick={() => void runModelAction("remove", m.id, "Remove")} disabled={working !== null || Boolean(activeDownload)}>
                  Remove
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="field-hint">No user-supplied models have been imported.</p>
        )}
      </section>

      {(catalog?.languagePacks?.length ?? 0) > 0 && (
        <section className="setting-block" aria-labelledby="packs-heading">
          <h2 id="packs-heading">Language packs in this build</h2>
          <p>
            Capabilities are gated per pack exactly by the rows below, using the shared speech model. Mixed-script modes
            stay labelled experimental until speech evaluations pass — deterministic rendering tests alone do not promote them.
          </p>
          <ul className="pack-list">
            {catalog!.languagePacks.map((p) => (
              <li key={p.id}>
                <div className="pack-head">
                  <strong>{p.displayName} <span className="mono subtle">{p.bcp47}</span></strong>
                  <span className={`status-chip ${p.status === "experimental" ? "experimental" : ""}`}>{p.status === "experimental" ? "Experimental" : "Preview"}</span>
                </div>
                <p className="pack-scripts">
                  {p.nativeLabel} ({p.nativeScript}) default{p.optionalLabel ? ` · optional ${p.optionalLabel} (${p.optionalScript})` : " · no second output script"}
                  {p.rendererPack ? ` · ${p.rendererPack}` : ""}
                </p>
                <p className="field-hint">{p.statusReason}</p>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Appearance
// ---------------------------------------------------------------------------------------------

const THEMES: Array<{ id: ThemePreference; title: string; note: string; swatches: [string, string, string] }> = [
  { id: "system", title: "System", note: "Follows OS appearance and updates live when it changes.", swatches: ["#232250", "#1c1d31", "#d9e0ff"] },
  { id: "light", title: "Light", note: "Frosted daylight glass with crisp ink and controls.", swatches: ["#e6dcfa", "#fbf8ff", "#28264e"] },
  { id: "dark", title: "Dark", note: "Smoked Glass on an indigo dusk scene, the default.", swatches: ["#232250", "#171825", "#d9e0ff"] },
];

function AppearanceSection({ boot, onBootChange, onToast }: Pick<SettingsProps, "boot" | "onBootChange" | "onToast">) {
  const settings = boot.settings;
  const activeAccent: AccentPreference = settings.accent ?? "graphite";
  const [reduceMotion, setReduceMotion] = useState(() => getReduceMotionPref());
  const osReduced = typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const resolvedDark = settings.theme === "dark" || (settings.theme === "system" && typeof window !== "undefined" && window.matchMedia("(prefers-color-scheme: dark)").matches);

  const chooseTheme = async (theme: ThemePreference) => {
    try {
      const saved = await invoke<AppSettings>("update_app_settings", { patch: { theme } });
      onBootChange({ settings: saved });
      applyTheme(saved.theme);
    } catch (err) {
      onToast({ headline: "Could not save appearance", detail: errorMessage(err), tone: "error" });
    }
  };

  const chooseAccent = async (accent: AccentPreference) => {
    try {
      const saved = await invoke<AppSettings>("update_app_settings", { patch: { accent } });
      onBootChange({ settings: saved });
      applyAccent(saved.accent);
    } catch (err) {
      onToast({ headline: "Could not save accent", detail: errorMessage(err), tone: "error" });
    }
  };

  const toggleReduceMotion = (next: boolean) => {
    setReduceMotion(next);
    applyReduceMotion(next);
  };

  return (
    <div className="settings-section">
      <header className="section-head">
        <p className="eyebrow">Appearance</p>
        <h1>Choose your theme and accent</h1>
        <p className="lede narrow">
          System follows your OS live. Theme and accent persist locally across the main window, the quiet recording capsule,
          previews and dialogs.
        </p>
      </header>
      <section className="setting-block" aria-labelledby="theme-heading">
        <h2 id="theme-heading">Theme</h2>
        <div className="theme-options" role="radiogroup" aria-labelledby="theme-heading">
          {THEMES.map((t) => {
            const active = settings.theme === t.id;
            return (
              <button
                key={t.id}
                role="radio"
                aria-checked={active}
                className={`theme-option ${active ? "is-active" : ""}`}
                onClick={() => !active && void chooseTheme(t.id)}
              >
                <span className="theme-swatches" aria-hidden="true">
                  {t.swatches.map((c) => (
                    <span key={c} style={{ background: c }} />
                  ))}
                </span>
                <span className="theme-option-text">
                  <strong>{t.title}</strong>
                  <span>{t.note}</span>
                </span>
                <span className="radio-dot" aria-hidden="true" />
              </button>
            );
          })}
        </div>
      </section>

      <section className="setting-block" aria-labelledby="accent-heading">
        <h2 id="accent-heading">Primary accent</h2>
        <p>Applies to primary action buttons and the 64 × 26 recording indicator wave in both light and dark modes.</p>
        <div className="accent-options" role="radiogroup" aria-labelledby="accent-heading">
          {ACCENT_OPTIONS.map((a) => {
            const active = activeAccent === a.id;
            const fill = resolvedDark ? a.darkFill : a.lightFill;
            return (
              <button
                key={a.id}
                role="radio"
                aria-checked={active}
                className={`accent-option ${active ? "is-active" : ""}`}
                onClick={() => !active && void chooseAccent(a.id)}
              >
                <span className="accent-swatch" style={{ background: fill }} aria-hidden="true">
                  <span className="accent-wave-dot" style={{ background: a.wave }} />
                </span>
                <span className="accent-option-text">
                  <strong>{a.label}</strong>
                  {a.id === "graphite" && <span className="subtle">Default</span>}
                </span>
                <span className="radio-dot" aria-hidden="true" />
              </button>
            );
          })}
        </div>
        <div className="theme-preview" aria-label="Current theme preview">
          <div className="theme-preview-surface">
            <span className="eyebrow">Reading surface preview</span>
            <p className="preview-sentence"><span lang="hi">भाई कल meeting है, please join at 5 PM.</span></p>
            <p className="preview-roman"><strong>Hinglish</strong> · <span lang="hi-Latn">Bhai kal meeting hai, please join at 5 PM.</span></p>
            <div className="button-row">
              <span className="button primary small">Primary action</span>
              <span className="button small">Secondary</span>
              <span className="status-chip experimental">Experimental</span>
            </div>
          </div>
        </div>
      </section>

      <section className="setting-block" aria-labelledby="motion-heading">
        <div className="setting-row-head">
          <div>
            <h2 id="motion-heading">Reduce Motion</h2>
            <p>
              Holds the recording capsule wave and Home Pixel Swarm on their clean static shapes and removes UI transitions.
              {osReduced ? " Your OS Reduce Motion setting is currently active." : " Follows the OS setting automatically as well."}
            </p>
          </div>
          <Toggle
            id="toggle-reduce-motion"
            checked={reduceMotion}
            onChange={toggleReduceMotion}
            label={prefersReducedMotion() ? "Reduced motion active" : "Standard motion"}
          />
        </div>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Privacy
// ---------------------------------------------------------------------------------------------

function PrivacySection({
  boot,
  onBootChange,
  onOpenHistory,
  onRefreshBootstrap,
  onToast,
}: Pick<SettingsProps, "boot" | "onBootChange" | "onOpenHistory" | "onRefreshBootstrap" | "onToast">) {
  const tauri = isTauriRuntime();
  const settings = boot.settings;
  const dev = deviceLabel(boot.app);
  const paste = pasteShortcut(boot.app);
  const mac = isMacOS(boot.app);
  const win = isWindows(boot.app);
  const sysSettings = settingsAppName(boot.app);
  const retention = effectiveHistoryRetention(settings);
  const [saving, setSaving] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);

  const setHistory = async (next: boolean) => {
    setSaving(true);
    try {
      const patch: Record<string, unknown> = { saveHistory: next };
      if (next && !settings.historyRetention) {
        patch.historyRetention = "sevenDays";
      }
      const saved = await invoke<AppSettings>("update_app_settings", { patch });
      onBootChange({ settings: saved });
      const fresh = await onRefreshBootstrap();
      setConfirmClear(false);
      if (!next) {
        onToast({ headline: "Local history off and deleted", detail: `Retained transcripts were removed from ${dev}.`, tone: "info" });
      } else {
        onToast({ headline: "Local history on", detail: "Only final delivered text is stored locally (up to 200 entries). No audio or waveforms are saved.", tone: "info" });
      }
      return fresh;
    } catch (err) {
      onToast({ headline: "Could not change history setting", detail: errorMessage(err), tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  const setRetention = async (next: HistoryRetention) => {
    setSaving(true);
    try {
      const saved = await invoke<AppSettings>("update_app_settings", { patch: { historyRetention: next } });
      onBootChange({ settings: saved });
      await onRefreshBootstrap();
      onToast({
        headline: next === "sevenDays" ? "7-day retention selected" : "Keep-all retention selected",
        detail: next === "sevenDays" ? "Entries older than seven days are removed automatically." : "Entries remain until you delete them or turn history off.",
        tone: "info",
      });
    } catch (err) {
      onToast({ headline: "Could not update retention", detail: errorMessage(err), tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  const clearHistory = async () => {
    setSaving(true);
    try {
      await invoke("clear_history");
      setConfirmClear(false);
      await onRefreshBootstrap();
      onToast({ headline: "Local history deleted", detail: `The history file was removed from ${dev}.`, tone: "info" });
    } catch (err) {
      onToast({ headline: "Could not clear history", detail: errorMessage(err), tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  const setLatencyDiagnostics = async (next: boolean) => {
    setSaving(true);
    try {
      const saved = await invoke<AppSettings>("update_app_settings", { patch: { latencyDiagnostics: next } });
      onBootChange({ settings: saved });
      onToast({
        headline: next ? "Local latency diagnostics on" : "Local latency diagnostics off",
        detail: next
          ? "Numeric timing intervals append to logs/latency.jsonl. No audio, text, app names or file paths are recorded."
          : "No further latency records will be written.",
        tone: "info",
      });
    } catch (err) {
      onToast({ headline: "Could not change diagnostics setting", detail: errorMessage(err), tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  const clearLatencyLog = async () => {
    setSaving(true);
    try {
      await invoke("clear_latency_log_cmd");
      onToast({ headline: "Latency log cleared", detail: `Removed logs/latency.jsonl on ${dev}.`, tone: "info" });
    } catch (err) {
      onToast({ headline: "Could not clear latency log", detail: errorMessage(err), tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  const refreshPerms = async () => {
    try {
      const permissions = await invoke<Bootstrap["permissions"]>("refresh_permissions");
      onBootChange({ permissions });
    } catch {
      /* ignore */
    }
  };

  return (
    <div className="settings-section">
      <header className="section-head">
        <p className="eyebrow">Privacy</p>
        <h1>The network is for weights you ask for. Nothing else.</h1>
        <p className="lede narrow">
          All speech recognition, script rendering, transliteration and rewriting run on {dev}. Afterquill has no hosted model
          option, API keys, proxy setting, remote logging, telemetry or crash uploader.
        </p>
      </header>

      <section className="setting-block" aria-labelledby="boundary-heading">
        <h2 id="boundary-heading">Privacy boundary</h2>
        <ul className="boundary-list">
          <li>
            <strong>Inference stays local and network-denied.</strong> Speech runs through the bundled{" "}
            <code>whisper-cli</code> worker or warm helper; rewrites run through <code>llama-completion</code>. Sandbox:{" "}
            {sandboxDescription(boot.permissions)}. If OS isolation is unavailable, workers fail closed and will not start.
          </li>
          <li>
            <strong>Only explicit downloads use the network.</strong> Pressing Download in Local models or Setup sends an HTTPS
            request to an allowlisted static asset host: <code>huggingface.co</code>, <code>*.hf.co</code> or{" "}
            <code>*.huggingface.co</code>. Requests carry only a generic Afterquill user agent and the asset path — no cookies,
            transcript, audio, clipboard, glossary, account or device identifier.
          </li>
          <li>
            <strong>Audio and transcripts live in memory.</strong> A bounded microphone buffer is kept only while dictating.
            One temporary WAV is written for the local worker and deleted immediately after transcription. No waveform history
            is retained. Transcripts are never persisted unless you turn on local history below.
          </li>
          <li>
            <strong>Insertion is narrow and verified.</strong> Direct paste runs only when the original target passes
            OS-specific focus validation. Otherwise Afterquill copies the text and shows a <kbd>{paste}</kbd>{" "}
            prompt inside Dictation — it never pastes into a different target or a secure field. After a paste the transcript
            remains on your clipboard; if another app changed the clipboard, Afterquill leaves that newer content untouched.
          </li>
          <li>
            <strong>Receiving apps have their own rules.</strong> Where the destination app or the OS clipboard sync keeps or
            syncs text is controlled by that app and your system settings, not by Afterquill.
          </li>
        </ul>
      </section>

      <section className="setting-block" aria-labelledby="diagnostics-heading">
        <div className="setting-row-head">
          <div>
            <h2 id="diagnostics-heading">Diagnostics</h2>
            <p>
              Opt-in local latency diagnostics write numeric-only JSON lines (<code>logs/latency.jsonl</code>) with phase timings
              and fixed worker/outcome labels — never audio, transcripts, app names or file paths.
            </p>
          </div>
          <Toggle
            id="toggle-latency-diagnostics"
            checked={Boolean(settings.latencyDiagnostics)}
            disabled={saving}
            onChange={(next) => void setLatencyDiagnostics(next)}
            label={settings.latencyDiagnostics ? "On — numeric timings only" : "Off — no latency log written"}
          />
        </div>
        <div className="button-row">
          <button className="button small quiet" onClick={() => void clearLatencyLog()} disabled={saving || !tauri}>
            Clear latency log
          </button>
        </div>
        <dl className="kv-list">
          <div><dt>Telemetry</dt><dd><span className="status-tag ok">Off</span> No analytics client is included.</dd></div>
          <div><dt>Crash uploads</dt><dd><span className="status-tag ok">Off</span> Afterquill includes no crash reporter or uploader.</dd></div>
          <div><dt>Remote logging</dt><dd><span className="status-tag ok">Off</span> No log drain, proxy or network logging exists.</dd></div>
          <div><dt>Transcript in diagnostics</dt><dd><span className="status-tag ok">Never</span> Diagnostics never include audio, transcripts, clipboard or glossary contents.</dd></div>
        </dl>
      </section>

      <section className="setting-block" aria-labelledby="permissions-heading">
        <div className="row-between">
          <div>
            <h2 id="permissions-heading">Permission status</h2>
            <p>Live state from your OS. Changes apply immediately; use Re-check after updating {sysSettings}.</p>
          </div>
          <button className="button small" onClick={() => void refreshPerms()}>Re-check permissions</button>
        </div>
        <dl className="kv-list">
          <div>
            <dt>Microphone</dt>
            <dd>
              <span className={`status-tag ${boot.permissions.microphoneAuthorized ? "ok" : "needs"}`}>
                {boot.permissions.microphoneAuthorized ? "Allowed" : boot.permissions.microphone}
              </span>
              {!boot.permissions.microphoneAuthorized && tauri && (mac || win) && (
                <button className="text-button inline-action" onClick={() => void invoke("open_privacy_pane", { pane: "microphone" })}>
                  Open Microphone settings
                </button>
              )}
            </dd>
          </div>
          <div>
            <dt>{mac ? "Accessibility" : isWayland(boot.permissions) ? "Clipboard fallback" : "Paste verification"}</dt>
            <dd>
              <span className={`status-tag ${boot.permissions.accessibilityTrusted ? "ok" : isWayland(boot.permissions) ? "neutral" : "needs"}`}>
                {boot.permissions.accessibilityTrusted ? "Ready" : isWayland(boot.permissions) ? "Wayland safe" : "Not granted"}
              </span>
              {!boot.permissions.accessibilityTrusted && (
                <>
                  <span className="subtle">
                    {isWayland(boot.permissions)
                      ? `Finished dictations copy to the clipboard for ${paste} paste.`
                      : `Without it, finished dictations are copied to the clipboard for manual ${paste} paste.`}
                  </span>
                  {tauri && mac && (
                    <button className="text-button inline-action" onClick={() => void invoke("open_privacy_pane", { pane: "accessibility" })}>
                      Open Accessibility settings
                    </button>
                  )}
                </>
              )}
            </dd>
          </div>
        </dl>
      </section>

      <section className="setting-block" aria-labelledby="history-heading">
        <div className="setting-row-head">
          <div>
            <h2 id="history-heading">Local history</h2>
            <p>
              Off by default. When on, only final delivered text and source app name are saved locally (up to 200 entries).
              New opt-ins default to 7-day retention; existing opted-in records keep all entries until changed. Turning history
              off deletes the history file immediately.
            </p>
          </div>
          <Toggle
            id="toggle-history"
            checked={settings.saveHistory}
            disabled={saving}
            onChange={(next) => void setHistory(next)}
            label={settings.saveHistory ? `On — saved only on ${dev}` : "Off — transcripts stay in memory"}
          />
        </div>
        {settings.saveHistory && (
          <>
            <div className="retention-row">
              <span className="retention-label">Retention</span>
              <div className="segmented" role="radiogroup" aria-label="History retention">
                <button
                  type="button"
                  role="radio"
                  aria-checked={retention === "sevenDays"}
                  className={retention === "sevenDays" ? "is-active" : ""}
                  disabled={saving}
                  onClick={() => retention !== "sevenDays" && void setRetention("sevenDays")}
                >
                  7 days
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={retention === "keepAll"}
                  className={retention === "keepAll" ? "is-active" : ""}
                  disabled={saving}
                  onClick={() => retention !== "keepAll" && void setRetention("keepAll")}
                >
                  Keep all
                </button>
              </div>
              <span className="subtle">{boot.history.length} saved</span>
            </div>
            <div className="button-row">
              <button className="button small primary" onClick={onOpenHistory}>
                Open History
              </button>
              {!confirmClear ? (
                <button className="button small danger-quiet" onClick={() => setConfirmClear(true)} disabled={boot.history.length === 0 || saving}>
                  Delete all history…
                </button>
              ) : (
                <>
                  <span className="field-hint">Delete permanently?</span>
                  <button className="button small danger" onClick={() => void clearHistory()} disabled={saving}>
                    Delete All
                  </button>
                  <button className="button small quiet" onClick={() => setConfirmClear(false)} disabled={saving}>
                    Cancel
                  </button>
                </>
              )}
            </div>
          </>
        )}
      </section>

      <section className="setting-block" aria-labelledby="storage-heading">
        <h2 id="storage-heading">Local storage</h2>
        <p>
          Settings, glossaries, optional history, model records and verified weight blobs live only under the local data
          folder. Models are content-addressed and deduplicated by SHA-256; removing a model deletes its unreferenced blobs.
        </p>
        <dl className="kv-list">
          <div>
            <dt>Data folder</dt>
            <dd><code className="break">{modelsDataRoot(boot)}</code></dd>
          </div>
          <div>
            <dt>Speech models</dt>
            <dd>One multilingual speech model serves all {SPOKEN_LANGUAGE_COUNT} spoken languages and both script switches. If you add Whisper Large, Afterquill uses it only for Kannada, Hindi, Tamil and the Beta languages. Switching scripts never downloads a model.</dd>
          </div>
        </dl>
        <div className="button-row">
          {tauri && (
            <button className="button small" onClick={() => void invoke("open_data_folder")}>
              Open data folder
            </button>
          )}
        </div>
      </section>
    </div>
  );
}

function modelsDataRoot(boot: Bootstrap): string {
  return boot.models.dataRoot;
}

// ---------------------------------------------------------------------------------------------
// Shell
// ---------------------------------------------------------------------------------------------

export default function Settings(props: SettingsProps) {
  const { boot, section, onSection, onRefreshBootstrap } = props;
  const sectionTitle = useMemo(() => NAV.find((n) => n.id === section)?.label ?? "Settings", [section]);
  return (
    <div className="settings-page">
      <nav className="settings-nav" aria-label="Settings sections">
        {NAV.map((item) => (
          <button
            key={item.id}
            type="button"
            className={`settings-nav-item ${section === item.id ? "is-active" : ""}`}
            aria-current={section === item.id ? "page" : undefined}
            onClick={() => onSection(item.id)}
          >
            <span className="settings-nav-label">{item.label}</span>
            <span className="settings-nav-hint">{item.hint}</span>
          </button>
        ))}
      </nav>
      <main className="settings-detail" aria-label={`${sectionTitle} settings`}>
        {section === "dictation" && <DictationSection {...props} />}
        {section === "languages" && <LanguagesSection {...props} />}
        {section === "models" && <ModelsSection {...props} />}
        {section === "appearance" && <AppearanceSection {...props} />}
        {section === "privacy" && <PrivacySection {...props} onRefreshBootstrap={onRefreshBootstrap} />}
      </main>
      <p className="settings-foot">
        Afterquill {boot.app.version} · {boot.app.os === "browser-preview" ? "local-only preview" : "local-only"} · {boot.app.os}/{boot.app.arch}
      </p>
    </div>
  );
}
