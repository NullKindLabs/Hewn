import { useState } from "react";
import type { ToastMessage } from "../App";
import { errorMessage, invoke, isTauriRuntime } from "../lib/bridge";
import { mainSpeechModel, formatBytes, languageLabel, outputModeLabel, SPOKEN_LANGUAGE_COUNT } from "../lib/format";
import { deviceLabel, effectiveOutputMode, isMacOS, isWayland, pasteShortcut, settingsAppName } from "../lib/platform";
import type { Bootstrap, SessionView, SettingsSection } from "../lib/types";

interface HomeProps {
  boot: Bootstrap;
  busy: boolean;
  onStartDictation: () => Promise<void>;
  onStopDictation: () => Promise<void>;
  onTypedReview: (text: string) => Promise<void>;
  onOpenHistory: () => void;
  onOpenSettings: (section: SettingsSection) => void;
  onOpenReview: () => void;
  onPreviewRewrite: () => Promise<void>;
  onBootChange: (patch: Partial<Bootstrap>) => void;
  onRefresh: () => Promise<Bootstrap>;
  onRefreshModels: () => Promise<void>;
  onToast: (toast: ToastMessage) => void;
}

const HI_SAMPLE = "भाई कल meeting है, please join at 5 PM.";
const KN_SAMPLE = "ನಾಳೆ meeting ಇದೆ, please join.";

export default function Home(props: HomeProps) {
  const { boot, busy, onOpenHistory, onOpenSettings, onOpenReview, onTypedReview, onBootChange, onRefresh, onRefreshModels, onToast } = props;
  const tauri = isTauriRuntime();
  const [typed, setTyped] = useState("");
  const [working, setWorking] = useState<string | null>(null);

  const { permissions, settings } = boot;
  const mac = isMacOS(boot.app);
  const wayland = isWayland(permissions);
  const dev = deviceLabel(boot.app);
  const paste = pasteShortcut(boot.app);
  const sysSettings = settingsAppName(boot.app);
  const keyLabel = boot.shortcut.display || (mac ? "⌥ Option" : "Ctrl+Shift+Space");
  const session: SessionView | null = boot.session ?? null;
  const installed = boot.models.installed;
  const speech = mainSpeechModel(installed);
  const rewrite = installed.find((m) => m.kind === "rewrite");
  const whisperReady = boot.models.workers.whisperAvailable;
  const llamaReady = boot.models.workers.llamaAvailable;
  const speechReady = Boolean(speech) && whisperReady;
  const rewriteOn = settings.rewriteEnabled && Boolean(rewrite) && llamaReady;
  const recording = session?.stage === "recording" && session.source === "microphone";
  const handsFree = recording && session?.triggerMode === "handsFree";
  const busyTranscribing = session?.stage === "transcribing" && session.source === "microphone";
  const prefs = boot.preferences;
  const activeMode = effectiveOutputMode(prefs);

  const refreshPermissions = async () => {
    try {
      const next = await invoke<Bootstrap["permissions"]>("refresh_permissions");
      onBootChange({ permissions: next });
    } catch {
      /* ignore */
    }
  };

  const allowMicrophone = async () => {
    setWorking("mic");
    try {
      if (!tauri) {
        onToast({ headline: "Browser preview", detail: "Microphone access is only available in the installed Mac app. This preview reports synthetic permissions.", tone: "info" });
        return;
      }
      const next = await invoke<Bootstrap["permissions"]>("request_microphone");
      onBootChange({ permissions: next });
      if (!next.microphoneAuthorized) {
        onToast({ headline: "Approve microphone access", detail: "Allow Afterquill in the macOS prompt, or open Microphone settings if no prompt appears.", tone: "info" });
      }
    } catch (err) {
      onToast({ headline: "Could not request microphone", detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const grantAccessibility = async () => {
    setWorking("ax");
    try {
      if (!tauri) {
        onToast({ headline: "Browser preview", detail: "Accessibility permission is only available in the installed Mac app.", tone: "info" });
        return;
      }
      const next = await invoke<Bootstrap["permissions"]>("request_accessibility");
      onBootChange({ permissions: next });
      if (!next.accessibilityTrusted) {
        await invoke("open_privacy_pane", { pane: "accessibility" }).catch(() => undefined);
        onToast({
          headline: "Enable Afterquill in Accessibility",
          detail: "System Settings › Privacy & Security › Accessibility. Until it is on, finished dictation is copied to the clipboard for you to paste with ⌘V.",
          tone: "info",
        });
      }
    } catch (err) {
      onToast({ headline: "Could not request Accessibility", detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const refreshAll = async () => {
    try {
      await onRefresh();
      await onRefreshModels();
      onToast({ headline: "Status refreshed", detail: `Permissions, models and workers re-checked on ${dev}.`, tone: "info" });
    } catch (err) {
      onToast({ headline: "Refresh failed", detail: errorMessage(err), tone: "error" });
    }
  };

  const handleErrorAction = async (sessionView: SessionView) => {
    const action = sessionView.error?.nextAction;
    if (action === "openModels") onOpenSettings("models");
    else if (action === "openSetup") onOpenSettings("dictation");
    else if (action === "openMicSettings") {
      try {
        await invoke("open_privacy_pane", { pane: "microphone" });
      } catch (err) {
        onToast({ headline: "Could not open System Settings", detail: errorMessage(err), tone: "error" });
      }
    } else if (action === "openAccessibility") {
      try {
        await invoke("open_privacy_pane", { pane: "accessibility" });
      } catch (err) {
        onToast({ headline: "Could not open System Settings", detail: errorMessage(err), tone: "error" });
      }
    }
  };

  const errorActionLabel = (action: string | undefined): string | null => {
    switch (action) {
      case "openModels":
        return "Open Local models";
      case "openSetup":
        return "Open setup details";
      case "openMicSettings":
        return "Open Microphone settings";
      case "openAccessibility":
        return "Open Accessibility settings";
      case "retryDictation":
        return null;
      default:
        return null;
    }
  };

  const receipt = session?.insertion ?? null;
  const showReceipt = session?.source === "microphone" && session?.stage === "ready" && receipt;
  const showError = session?.source === "microphone" && session?.stage === "error" && session?.error;
  const draftPending = session && session.stage === "review" && session.source === "microphone";
  const lastParts: string[] = [];
  if (session?.timings?.asrMs != null) lastParts.push(`local transcription ${(session.timings.asrMs / 1000).toFixed(2)} s`);
  if (session?.timings?.captureMs != null) lastParts.push(`captured ${(session.timings.captureMs / 1000).toFixed(1)} s`);

  const micLabel = permissions.microphoneAuthorized
    ? "Allowed"
    : permissions.microphone === "notDetermined"
      ? "Not asked yet"
      : permissions.microphone === "denied"
        ? "Denied"
        : permissions.microphone === "restricted"
          ? "Restricted"
          : "Unavailable";

  const speechValue = speech && whisperReady ? speech.displayName : speech ? "Worker missing" : "Not installed";
  const speechDetail = speech && whisperReady
    ? `Installed on ${dev} · ${formatBytes(speech.downloadSizeBytes)} · one model serves all ${SPOKEN_LANGUAGE_COUNT} languages.`
    : speech
      ? "Installed, but the bundled whisper-cli worker was not found. Re-check or reinstall Afterquill."
      : "Required before recording can start. Nothing downloads until you press Download.";

  const rewriteValue = rewriteOn ? "On · review first" : "Off · dictation only";
  const rewriteDetail = rewriteOn
    ? "Plain dictations open Review with a local draft. Nothing inserts until you choose Insert."
    : rewrite
      ? llamaReady
        ? "The local rewrite model is installed and off by default. Turn it on in Settings › Dictation."
        : `The rewrite model is installed, but the llama-completion worker is not available on ${dev}.`
      : "Optional local polished drafts with a review step. Off until you download a model and enable it.";

  return (
    <main className="page home-page">
      <section className="home-hero" aria-labelledby="home-heading">
        <div className="home-hero-row">
          <div>
            <h1 id="home-heading" className="display-heading home-display">Dictation</h1>
            <p className="lede">Hold {keyLabel}, speak, and release. Double-tap for hands-free.</p>
          </div>
          <div className="button-row">
            <button className="button small quiet" onClick={onOpenHistory}>History</button>
            {session && (
              <button className="button small" onClick={onOpenReview}>Open Review</button>
            )}
          </div>
        </div>
      </section>

      <div className="shortcut-panel" aria-label="Global dictation shortcut">
        <kbd className="kbd-key" aria-hidden="true">{mac ? "⌥" : "⌃⇧"}</kbd>
        <div className="shortcut-text">
          <strong>
            {handsFree
              ? "Hands-free listening…"
              : recording
                ? "Listening…"
                : busyTranscribing
                  ? `Transcribing on ${dev}…`
                  : "Hold to talk"}
          </strong>
          <span>
            {handsFree
              ? `Tap ${keyLabel} cleanly or click Stop to finish · Esc cancels`
              : recording
                ? "Release or stop to transcribe · Esc cancels"
                : busyTranscribing
                  ? "Speech is processed locally with no network access."
                  : `Hold ${keyLabel} to speak and release; double-tap for hands-free.`}
          </span>
        </div>
        {recording ? (
          <button className="button danger" onClick={() => void props.onStopDictation()} disabled={busy}>
            <span className="listening-dot" aria-hidden="true" />
            Stop &amp; transcribe
          </button>
        ) : (
          <button className="button primary" onClick={() => void props.onStartDictation()} disabled={busy || busyTranscribing}>
            {busyTranscribing ? "Transcribing…" : busy ? "Starting…" : "Start dictation"}
          </button>
        )}
      </div>
      <p className="field-hint hero-hint">
        Click-started sessions stay inside Afterquill and the tray menu (never showing the floating capsule). Use {keyLabel} in
        another app for the quiet 64 × 26 indicator{wayland ? " and clipboard delivery." : " and verified delivery."}
      </p>

      {showError && session?.error && (
        <section className="inline-alert home-alert" role="alert">
          <div className="alert-body">
            <strong>{session.error.code.startsWith("microphone") ? "Microphone needs attention" : session.error.code === "missingSpeechModel" || session.error.code === "missingSpeechWorker" ? "Speech model needs attention" : "Dictation did not finish"}</strong>
            <p>{session.error.message}</p>
          </div>
          <div className="alert-actions">
            {errorActionLabel(session.error.nextAction) && (
              <button className="button small" onClick={() => void handleErrorAction(session)}>
                {errorActionLabel(session.error.nextAction)}
              </button>
            )}
            {session.error.code.startsWith("microphone") && !permissions.microphoneAuthorized && (
              <button className="button small" onClick={() => void allowMicrophone()}>
                Allow microphone
              </button>
            )}
            {session.render && (
              <button className="button small" onClick={onOpenReview}>
                Open transcript
              </button>
            )}
          </div>
        </section>
      )}

      {showReceipt && receipt && (
        <section
          className={`delivery-banner ${receipt.pasted ? "delivery-paste" : receipt.outcome === "unconfirmed" ? "delivery-unconfirmed" : receipt.copiedToClipboard ? "delivery-clipboard" : "delivery-manual"}`}
          role="status"
          aria-live="polite"
        >
          {receipt.pasted ? (
            <div className="delivery-icon" aria-hidden="true">
              <svg width="20" height="20" viewBox="0 0 22 22"><path d="M4 11.5l4.4 4.3L18 6.4" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" /></svg>
            </div>
          ) : receipt.copiedToClipboard ? (
            <div className="delivery-keys" aria-hidden="true"><kbd>{paste}</kbd></div>
          ) : (
            <div className="delivery-icon delivery-icon-warn" aria-hidden="true">!</div>
          )}
          <div className="delivery-body">
            <strong>{receipt.headline}</strong>
            <p>{receipt.detail}</p>
            {lastParts.length > 0 && <span className="meta-line">{lastParts.join(" · ")}</span>}
          </div>
          <div className="alert-actions">
            {session?.render && session?.source === "microphone" && (
              <button className="button small quiet" onClick={onOpenReview}>
                View transcript
              </button>
            )}
          </div>
        </section>
      )}

      {draftPending && session && (
        <section className="inline-alert home-alert" role="status">
          <div className="alert-body">
            <strong>{session.rewriteState === "running" ? "Preparing your local rewrite…" : "Your draft is ready for review"}</strong>
            <p>Nothing has been inserted yet. Compare the original, rendered and rewritten text in Review, then choose what to insert.</p>
          </div>
          <div className="alert-actions">
            <button className="button small primary" onClick={onOpenReview}>
              Open Review
            </button>
          </div>
        </section>
      )}

      <section className="home-status" aria-label="Setup status">
        <div className="home-row tone-neutral">
          <div className="row-label">
            <strong><span className="row-dot" aria-hidden="true" />Output</strong>
            <small>
              {wayland
                ? `Wayland session: copies to clipboard (${permissions.clipboardTool ?? "wl-copy"}) for manual ${paste}.`
                : `Verified target check before ${paste}, or clipboard fallback when focus cannot be verified.`}
            </small>
          </div>
          <div className="row-side">
            <span className="row-value">{languageLabel(prefs.spokenLanguage)} · {outputModeLabel(activeMode)}</span>
            <div className="row-actions">
              <button className="row-action" onClick={() => onOpenSettings("languages")}>Languages</button>
            </div>
          </div>
        </div>

        <div className={`home-row tone-${speechReady ? "ok" : "needs"}`}>
          <div className="row-label">
            <strong><span className="row-dot" aria-hidden="true" />Speech model</strong>
            <small>{speechDetail}</small>
          </div>
          <div className="row-side">
            <span className="row-value">{speechValue}</span>
            <div className="row-actions">
              {!speech && (
                <button className="row-action" onClick={() => onOpenSettings("models")}>
                  Download local model
                </button>
              )}
              {speech && !whisperReady && (
                <button className="row-action" onClick={() => void refreshAll()}>
                  Re-check worker
                </button>
              )}
              {speech && whisperReady && (
                <button className="row-action" onClick={() => onOpenSettings("models")}>
                  Manage models
                </button>
              )}
            </div>
          </div>
        </div>

        <div className={`home-row tone-${rewriteOn ? "ok" : "neutral"}`}>
          <div className="row-label">
            <strong><span className="row-dot" aria-hidden="true" />Rewrites</strong>
            <small>{rewriteDetail}</small>
          </div>
          <div className="row-side">
            <span className="row-value">{rewriteValue}</span>
            <div className="row-actions">
              <button className="row-action" onClick={() => onOpenSettings(rewrite ? "dictation" : "models")}>
                {rewrite ? "Rewrite settings" : "Local models"}
              </button>
            </div>
          </div>
        </div>

        <div className={`home-row tone-${permissions.microphoneAuthorized ? "ok" : "needs"}`}>
          <div className="row-label">
            <strong><span className="row-dot" aria-hidden="true" />Microphone</strong>
            <small>
              {permissions.microphoneAuthorized
                ? `Afterquill records only while dictation is active. Audio stays in memory on ${dev}.`
                : permissions.microphone === "denied" || permissions.microphone === "restricted"
                  ? `Enable Afterquill in ${sysSettings}, then re-check.`
                  : "Allow microphone access to record your dictation locally."}
            </small>
          </div>
          <div className="row-side">
            <span className="row-value">{micLabel}</span>
            <div className="row-actions">
              {!permissions.microphoneAuthorized && permissions.microphone !== "denied" && permissions.microphone !== "restricted" && (
                <button className="row-action" onClick={() => void allowMicrophone()} disabled={working === "mic"}>
                  {working === "mic" ? "Checking…" : "Allow microphone"}
                </button>
              )}
              {!permissions.microphoneAuthorized && tauri && (permissions.microphone === "denied" || permissions.microphone === "restricted") && (
                <button className="row-action" onClick={() => void invoke("open_privacy_pane", { pane: "microphone" })}>
                  Open Microphone settings
                </button>
              )}
            </div>
          </div>
        </div>

        <div className={`home-row tone-${permissions.accessibilityTrusted ? "ok" : "neutral"}`}>
          <div className="row-label">
            <strong><span className="row-dot" aria-hidden="true" />{mac ? "Accessibility" : wayland ? "Clipboard fallback" : "Paste verification"}</strong>
            <small>
              {permissions.accessibilityTrusted
                ? `Checks the original app and focus before posting ${paste} once. If focus moved, it copies instead.`
                : `Transcribes locally and copies to clipboard for manual ${paste} — never blind keystrokes.`}
            </small>
          </div>
          <div className="row-side">
            <span className="row-value">{permissions.accessibilityTrusted ? "Ready" : wayland ? "Wayland safe" : "Fallback"}</span>
            <div className="row-actions">
              {!permissions.accessibilityTrusted && mac && (
                <button className="row-action" onClick={() => void grantAccessibility()} disabled={working === "ax"}>
                  {working === "ax" ? "Opening…" : "Grant Accessibility"}
                </button>
              )}
              {!permissions.accessibilityTrusted && tauri && mac && (
                <button className="row-action" onClick={() => void invoke("open_privacy_pane", { pane: "accessibility" })}>
                  Open settings
                </button>
              )}
            </div>
          </div>
        </div>
      </section>

      <div className="home-status-foot">
        <button className="text-button small-text" onClick={() => void refreshAll()}>
          Re-check setup
        </button>
        {!boot.shortcut.registered && (
          <button className="text-button small-text" onClick={() => onOpenSettings("dictation")}>
            Enable Option shortcut
          </button>
        )}
        <span className="field-hint inline-hint">
          {!tauri
            ? "Preview fixtures: permissions and model states are synthetic and read-only here."
            : "Status refreshes automatically, or after changing System Settings."}
        </span>
      </div>

      <div className="home-workspace">
        <section className="typed-panel" aria-labelledby="typed-heading">
          <div className="typed-head">
            <div>
              <h2 id="typed-heading">Try the renderer and review flow</h2>
              <p className="muted">
                Type or paste text to send it through the real offline renderer and open the review window. This path never
                uses the microphone or a language model, and it never inserts automatically.
              </p>
            </div>
            <div className="lang-summary" aria-label="Current preferences">
              <span className="pill">{languageLabel(prefs.spokenLanguage)}</span>
              <span className="pill">Hindi: {prefs.hiScript === "romanized" ? "Hinglish" : "Devanagari"}</span>
              <span className="pill">Kannada: {prefs.knScript === "romanized" ? "Kanglish" : "Kannada script"}</span>
            </div>
          </div>
          <label className="sr-only" htmlFor="typed-input">Text to render</label>
          <textarea
            id="typed-input"
            dir="auto"
            className="typed-input"
            rows={3}
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            placeholder="Enter text to try your writing preferences"
            spellCheck={false}
          />
          <div className="typed-actions">
            <div className="sample-row">
              <span className="sample-label">Examples</span>
              <button className="chip-button" onClick={() => setTyped(HI_SAMPLE)}>Hindi + English</button>
              <button className="chip-button" onClick={() => setTyped(KN_SAMPLE)}>Kannada + English</button>
              <button className="chip-button" onClick={() => setTyped("क्या कर रहे हो?")}>Hindi native</button>
              <button className="chip-button" onClick={() => setTyped("कल send PR_42 to https://example.com")}>Protected terms</button>
            </div>
            <div className="button-row">
              {!tauri && (
                <button className="button small" onClick={() => void props.onPreviewRewrite()}>
                  Open rewrite fixture
                </button>
              )}
              <button className="button primary" onClick={() => void onTypedReview(typed)} disabled={!typed.trim()}>
                Render &amp; review
              </button>
            </div>
          </div>
          <p className="field-hint">
            {tauri
              ? "Uses the same offline renderer as dictation. Review lets you switch Hindi or Kannada independently without re-running speech recognition."
              : "Browser preview: known example sentences use real hewn-core outputs exported as static fixtures; other text is not rendered here."}
          </p>
        </section>
      </div>
    </main>
  );
}
