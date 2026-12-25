import { useMemo, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { errorMessage, invoke, isTauriRuntime } from "../lib/bridge";
import { mainSpeechModel, DEFAULT_SPEECH_MODEL_ID, formatBytes, formatPercent, languageLabel, SPOKEN_LANGUAGE_COUNT, SPOKEN_OPTIONS } from "../lib/format";
import { deviceLabel, isMacOS, isWayland, pasteShortcut, settingsAppName } from "../lib/platform";
import type { Bootstrap, ModelKind } from "../lib/types";
import type { ToastMessage } from "../App";
import { BrandMark } from "./Artwork";

interface SetupProps {
  boot: Bootstrap;
  onBootChange: (patch: Partial<Bootstrap>) => void;
  onRefresh: () => Promise<Bootstrap>;
  onFinish: () => void;
  onHome: () => void;
  onToast: (toast: ToastMessage) => void;
}

const STEPS = ["Welcome", "Permissions", "Local model", "Try it"] as const;

function micStatusLabel(status: string, osLabel: string): string {
  switch (status) {
    case "authorized":
      return "Allowed";
    case "notDetermined":
      return "Not asked yet";
    case "denied":
      return `Denied in ${osLabel}`;
    case "restricted":
      return "Restricted by OS";
    default:
      return "Unavailable";
  }
}

export default function Setup({ boot, onBootChange, onRefresh, onFinish, onHome, onToast }: SetupProps) {
  const [step, setStep] = useState(0);
  const [working, setWorking] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<string | null>(null);
  const tauri = isTauriRuntime();

  const permissions = boot.permissions;
  const models = boot.models;
  const installed = models.installed;
  const catalogModels = models.catalog?.catalog.models ?? [];
  const speechEntry = catalogModels.find((m) => m.kind === "speech" && m.isDefault);
  const rewriteEntry = catalogModels.find((m) => m.kind === "rewrite");
  const speechInstalled = installed.some((m) => m.kind === "speech");
  const speechModel = mainSpeechModel(installed);
  const rewriteInstalled = installed.some((m) => m.kind === "rewrite");
  const whisperReady = models.workers.whisperAvailable;
  const download = boot.download && !["installed", "failed", "cancelled"].includes(boot.download.phase) ? boot.download : null;

  const micReady = permissions.microphoneAuthorized;
  const axReady = permissions.accessibilityTrusted;
  const mac = isMacOS(boot.app);
  const wayland = isWayland(permissions);
  const paste = pasteShortcut(boot.app);
  const dev = deviceLabel(boot.app);
  const sysSettings = settingsAppName(boot.app);
  const keyLabel = boot.shortcut.display || (mac ? "⌥ Option" : "Ctrl+Shift+Space");
  const ready = speechInstalled && whisperReady && micReady;

  const refreshPermissions = async () => {
    try {
      const next = await invoke<Bootstrap["permissions"]>("refresh_permissions");
      onBootChange({ permissions: next });
    } catch {
      // keep current value
    }
  };

  const allowMicrophone = async () => {
    setWorking("mic");
    try {
      if (!tauri) {
        onToast({ headline: "Browser preview", detail: "Microphone permission can only be requested in the installed Afterquill app. This preview reports synthetic permission states.", tone: "info" });
        return;
      }
      const next = await invoke<Bootstrap["permissions"]>("request_microphone");
      onBootChange({ permissions: next });
      if (!next.microphoneAuthorized) {
        onToast({ headline: "Approve microphone access", detail: "macOS may show a permission prompt. If it does not appear, open Microphone settings and enable Afterquill.", tone: "info" });
      }
    } catch (err) {
      onToast({ headline: "Could not request microphone", detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const openMicSettings = async () => {
    try {
      await invoke("open_privacy_pane", { pane: "microphone" });
    } catch (err) {
      onToast({ headline: "Could not open settings", detail: errorMessage(err), tone: "error" });
    }
  };

  const grantAccessibility = async () => {
    setWorking("ax");
    try {
      if (!tauri) {
        onToast({ headline: "Browser preview", detail: "Accessibility permission can only be requested in the installed Afterquill app. This preview reports synthetic permission states.", tone: "info" });
        return;
      }
      const next = await invoke<Bootstrap["permissions"]>("request_accessibility");
      onBootChange({ permissions: next });
      if (!next.accessibilityTrusted) {
        await invoke("open_privacy_pane", { pane: "accessibility" }).catch(() => undefined);
        onToast({ headline: "Enable Afterquill in Accessibility", detail: "Turn Afterquill on under Privacy & Security › Accessibility, then return here. Until then, transcripts are copied to the clipboard instead of pasted automatically.", tone: "info" });
      }
    } catch (err) {
      onToast({ headline: "Could not request Accessibility", detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const enableShortcut = async () => {
    setWorking("shortcut");
    try {
      const registered = await invoke<boolean>("enable_option_shortcut");
      onBootChange({ shortcut: { ...boot.shortcut, registered } });
      if (!registered) await invoke("open_privacy_pane", { pane: "inputMonitoring" });
    } catch (err) {
      onToast({ headline: "Could not enable the shortcut", detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const startDownload = async (modelId: string) => {
    setDownloadError(null);
    if (!tauri) {
      setDownloadError("Model downloads run only in the installed Afterquill app. The preview uses static fixtures and never downloads weights.");
      return;
    }
    try {
      await invoke("start_download", { modelId });
    } catch (err) {
      const message = errorMessage(err);
      setDownloadError(message);
      onToast({ headline: "Download did not start", detail: message, tone: "error" });
    }
  };

  const importModel = async (kind: ModelKind) => {
    if (!tauri) {
      onToast({ headline: "Browser preview", detail: "Model import runs only in the installed Afterquill app.", tone: "info" });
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
      setWorking("import");
      const nextModels = await invoke<Bootstrap["models"]>("import_model_cmd", { path: picked, kind, name: null });
      onBootChange({ models: nextModels });
      onToast({ headline: "Model imported and verified", detail: "User-supplied models stay separate from curated catalog models.", tone: "success" });
    } catch (err) {
      onToast({ headline: "Import rejected", detail: errorMessage(err), tone: "error" });
    } finally {
      setWorking(null);
    }
  };

  const downloadView = useMemo(() => {
    if (!download) return null;
    const pct = formatPercent(download.overallDone, download.overallTotal);
    return { pct, label: download.phase === "verifying" ? "Verifying SHA-256…" : "Downloading" };
  }, [download]);

  return (
    <div className="setup-page">
      <div className="setup-top" data-tauri-drag-region>
        <div className="setup-brand">
          <BrandMark size={24} />
          <span className="brand-word" data-tauri-drag-region>Afterquill</span>
        </div>
        <ol className="stepper" aria-label="Setup progress">
          {STEPS.map((label, i) => (
            <li key={label} className={i === step ? "is-current" : i < step ? "is-done" : ""}>
              <span className="stepper-index" aria-hidden="true">{i < step ? "✓" : i + 1}</span>
              <span className="stepper-label">{label}</span>
            </li>
          ))}
        </ol>
        <button className="text-button" onClick={onHome}>
          Skip setup
        </button>
      </div>

      {step === 0 && (
        <section className="welcome-grid" aria-labelledby="welcome-heading">
          <div className="welcome-copy">
            <h1 id="welcome-heading" className="display-heading">
              {mac ? "Dictate on your Mac" : "Dictate on your device"}
            </h1>
            <p className="lede">
              Hold {keyLabel} in any app, speak, and release — or double-tap for hands-free. Afterquill turns your voice into
              text locally on {dev}.
            </p>
            <div className="button-row">
              <button className="button primary" onClick={() => setStep(1)}>
                Set up Afterquill
              </button>
              <button className="button quiet" onClick={onHome}>
                I’ll set it up later
              </button>
            </div>
          </div>
          <div className="welcome-signal" aria-label={`Dictation shortcut: ${keyLabel}`}>
            <span className="welcome-mark" aria-hidden="true">
              <BrandMark size={104} />
            </span>
            <div className="welcome-key">
              <kbd aria-hidden="true">{mac ? "⌥" : "⌃⇧"}</kbd>
              <span>
                <strong>Hold to talk · double-tap hands-free</strong>
                <small>{keyLabel} · release to {wayland ? "copy" : "paste"}</small>
              </span>
            </div>
            <p className="welcome-caption">One quiet shortcut, zero cloud calls.</p>
          </div>
        </section>
      )}

      {step === 1 && (
        <section className="setup-panel" aria-labelledby="perm-heading">
          <p className="eyebrow">Step 2 · Permissions</p>
          <h1 id="perm-heading" className="step-heading">Afterquill permissions</h1>
          <p className="lede narrow">
            Afterquill only records while you hold the shortcut or lock hands-free, and only pastes after re-checking that the
            same target is still focused. You can grant these now or later.
          </p>

          <div className="permission-list">
            <div className={`permission-row ${boot.shortcut.registered ? "is-ready" : ""}`}>
              <div className="permission-main">
                <div className="permission-title-line">
                  <h2>{mac ? "Input Monitoring" : "Global shortcut"}</h2>
                  <span className={`status-tag ${boot.shortcut.registered ? "ok" : "needs"}`}>
                    {boot.shortcut.registered ? "Active" : wayland ? "Desktop shortcut recommended" : "Not registered"}
                  </span>
                </div>
                <p>
                  {mac
                    ? "Allows Afterquill to detect when you hold, release, or double-tap Option in another app. If macOS asks you to quit and reopen Afterquill, do that before trying the shortcut."
                    : wayland
                      ? "Your Wayland compositor restricts global key hooks. Afterquill tries the XDG GlobalShortcuts portal automatically when available; otherwise bind a desktop shortcut to `afterquill --toggle`, or use the tray or Dictation screen."
                      : `Registers ${keyLabel} globally for hold-to-talk and double-tap hands-free recording.`}
                </p>
              </div>
              <div className="permission-actions">
                {boot.shortcut.registered ? (
                  <span className="done-mark">Ready</span>
                ) : mac ? (
                  <button className="button" onClick={enableShortcut} disabled={working === "shortcut"}>
                    Enable Option shortcut
                  </button>
                ) : (
                  <button className="button" onClick={() => void invoke("open_privacy_pane", { pane: "shortcuts" }).catch(() => undefined)}>
                    Open keyboard settings
                  </button>
                )}
              </div>
            </div>
            <div className={`permission-row ${micReady ? "is-ready" : ""}`}>
              <div className="permission-main">
                <div className="permission-title-line">
                  <h2>Microphone</h2>
                  <span className={`status-tag ${micReady ? "ok" : "needs"}`}>{micStatusLabel(permissions.microphone, sysSettings)}</span>
                </div>
                <p>
                  Needed to capture your voice while dictating with <kbd className="kbd-wide">{keyLabel}</kbd>. Audio stays in memory
                  and the private temporary WAV for local transcription is deleted immediately afterward.
                </p>
                {permissions.microphone !== "notDetermined" && !micReady && tauri && (
                  <p className="field-hint">
                    Enable microphone access for Afterquill in {sysSettings}, and verify an input device is connected.
                  </p>
                )}
              </div>
              <div className="permission-actions">
                {micReady ? (
                  <span className="done-mark">Ready</span>
                ) : (
                  <>
                    {permissions.microphone !== "denied" && permissions.microphone !== "restricted" && (
                      <button className="button primary" onClick={allowMicrophone} disabled={working === "mic"}>
                        {working === "mic" ? "Checking…" : "Allow microphone"}
                      </button>
                    )}
                    {tauri && (
                      <button className="button" onClick={openMicSettings}>
                        Open Microphone settings
                      </button>
                    )}
                  </>
                )}
              </div>
            </div>

            <div className={`permission-row ${axReady ? "is-ready" : ""}`}>
              <div className="permission-main">
                <div className="permission-title-line">
                  <h2>{mac ? "Accessibility" : wayland ? "Clipboard delivery (Wayland)" : "Target verification & paste"}</h2>
                  <span className={`status-tag ${axReady ? "ok" : "neutral"}`}>
                    {axReady ? "Ready" : wayland ? "Clipboard fallback" : "Not granted yet"}
                  </span>
                </div>
                <p>
                  {wayland
                    ? `Wayland isolates focus and password fields across apps, so Afterquill copies finished text to the clipboard (${permissions.clipboardTool ?? "wl-copy"}) for manual ${paste} — never blind keystrokes.`
                    : mac
                      ? `Lets Afterquill verify the original text field and paste once at your cursor. Without it, Afterquill copies the finished text and asks you to press ${paste}.`
                      : `Verifies the foreground window, process, and focus before sending ${paste} once. Whenever focus cannot be verified or a password field is detected, Afterquill copies to the clipboard instead.`}
                </p>
              </div>
              <div className="permission-actions">
                {axReady ? (
                  <span className="done-mark">Ready</span>
                ) : mac ? (
                  <>
                    <button className="button primary" onClick={grantAccessibility} disabled={working === "ax"}>
                      {working === "ax" ? "Opening…" : "Grant Accessibility"}
                    </button>
                    {tauri && (
                      <button className="button" onClick={() => invoke("open_privacy_pane", { pane: "accessibility" })}>
                        Open settings
                      </button>
                    )}
                  </>
                ) : (
                  <span className="done-mark">{wayland ? "Safe fallback" : "Automatic"}</span>
                )}
              </div>
            </div>
          </div>

          <div className="step-footer">
            <button className="button quiet" onClick={() => setStep(0)}>
              Back
            </button>
            <div className="button-row">
              <button className="text-button" onClick={refreshPermissions}>
                Check again
              </button>
              <button className="button primary" onClick={() => setStep(2)}>
                Continue
              </button>
            </div>
          </div>
        </section>
      )}

      {step === 2 && (
        <section className="setup-panel" aria-labelledby="model-heading">
          <p className="eyebrow">Step 3 · Local models</p>
          <h1 id="model-heading" className="step-heading">Speech and rewrites run on this device.</h1>
          <p className="lede narrow">
            One speech model covers all {SPOKEN_LANGUAGE_COUNT} languages and both script switches. The rewrite model is optional and off until
            you enable it. A larger speech model for Kannada and Hindi, and a translation model, are in Settings → Local models. Afterquill downloads only the static files you explicitly request, from allowlisted hosts.
          </p>

          <div className="model-choice-list">
            <div className={`model-choice ${speechInstalled ? "is-installed" : ""}`}>
              <div className="model-choice-head">
                <div>
                  <h2>{speechEntry?.displayName ?? "Whisper Small (multilingual, q5_1)"}</h2>
                  <p className="model-sub">Required for dictation · {SPOKEN_LANGUAGE_COUNT} spoken languages</p>
                </div>
                <span className={`status-tag ${speechInstalled && whisperReady ? "ok" : "needs"}`}>
                  {speechInstalled ? (whisperReady ? "Installed" : "Worker missing") : "Not installed"}
                </span>
              </div>
              <p>
                {speechEntry?.description ??
                  "A shared multilingual speech model that runs locally with whisper.cpp. Script switching happens after recognition and never needs another model."}
              </p>
              <dl className="meta-grid">
                <div><dt>Download</dt><dd>{formatBytes(speechEntry?.downloadSizeBytes ?? 190_085_487)}</dd></div>
                <div><dt>Required storage</dt><dd>{formatBytes(speechEntry?.requiredStorageBytes ?? 260_000_000)}</dd></div>
                <div><dt>License</dt><dd>{speechEntry?.license.name ?? "MIT"}</dd></div>
                <div><dt>Source</dt><dd className="break">{speechEntry?.provenance.sourceUrl ?? "https://huggingface.co/ggerganov/whisper.cpp"}</dd></div>
                <div><dt>Languages</dt><dd>{SPOKEN_OPTIONS.filter((o) => o.value !== "auto").map((o) => o.label).join(", ")}</dd></div>
                <div><dt>Mixed-script status</dt><dd>Hinglish and Kanglish labelled experimental until the speech pilot</dd></div>
              </dl>
              {speechInstalled ? (
                <p className="installed-note">
                  Installed and verified locally{speechModel ? ` · ${formatBytes(speechModel.downloadSizeBytes)}` : ""}.
                  {!whisperReady && " The bundled whisper-cli worker was not found; reinstall Afterquill."}
                </p>
              ) : (
                <>
                  <div className="button-row">
                    <button
                      className="button primary"
                      onClick={() => startDownload(speechEntry?.id ?? DEFAULT_SPEECH_MODEL_ID)}
                      disabled={Boolean(download) || working === "import"}
                    >
                      {download ? "Downloading…" : "Download speech model"}
                    </button>
                    <button className="button" onClick={() => importModel("speech")} disabled={Boolean(download) || working === "import"}>
                      Import speech model…
                    </button>
                  </div>
                  {download && downloadView && (
                    <div className="progress-block" role="status" aria-live="polite">
                      <div className="progress-track" aria-hidden="true">
                        <div className="progress-fill" style={{ width: `${downloadView.pct}%` }} />
                      </div>
                      <div className="progress-meta">
                        <span>{downloadView.label} · {formatBytes(download.overallDone)} of {formatBytes(download.overallTotal)}</span>
                        <span>{downloadView.pct}%</span>
                      </div>
                      <button className="text-button" onClick={() => invoke("cancel_download")}>
                        Cancel download
                      </button>
                    </div>
                  )}
                </>
              )}
            </div>

            <div className={`model-choice ${rewriteInstalled ? "is-installed" : ""}`}>
              <div className="model-choice-head">
                <div>
                  <h2>{rewriteEntry?.displayName ?? "SmolLM2 360M Instruct (Q4_K_M)"} <span className="optional-label">Optional</span></h2>
                  <p className="model-sub">Polished drafts with a review step · off by default</p>
                </div>
                <span className={`status-tag ${rewriteInstalled ? "ok" : "neutral"}`}>
                  {rewriteInstalled ? "Installed" : "Optional"}
                </span>
              </div>
              <p>
                {rewriteEntry?.description ??
                  "Prepares a polished draft that always opens in Review. Names, numbers and identifiers that change are flagged, and nothing is inserted without your explicit choice."}
              </p>
              <dl className="meta-grid">
                <div><dt>Download</dt><dd>{formatBytes(rewriteEntry?.downloadSizeBytes ?? 270_590_880)}</dd></div>
                <div><dt>Required storage</dt><dd>{formatBytes(rewriteEntry?.requiredStorageBytes ?? 330_000_000)}</dd></div>
                <div><dt>License</dt><dd>{rewriteEntry?.license.name ?? "Apache-2.0"}</dd></div>
                <div><dt>Source</dt><dd className="break">{rewriteEntry?.provenance.sourceUrl ?? "https://huggingface.co/bartowski/SmolLM2-360M-Instruct-GGUF"}</dd></div>
              </dl>
              {rewriteInstalled ? (
                <p className="installed-note">Installed locally. Turn on rewrite previews later in Settings › Dictation.</p>
              ) : (
                <div className="button-row">
                  <button
                    className="button"
                    onClick={() => startDownload(rewriteEntry?.id ?? "smollm2-360m-instruct-q4km")}
                    disabled={Boolean(download) || working === "import"}
                  >
                    Download rewrite model
                  </button>
                  <button className="button quiet" onClick={() => setStep(3)} disabled={Boolean(download)}>
                    Skip — use dictation only
                  </button>
                </div>
              )}
            </div>
          </div>

          {downloadError && (
            <div className="inline-alert" role="alert">
              <strong>Download unavailable</strong>
              <p>{downloadError}</p>
              <p className="field-hint">You can retry in a moment, import a compatible local model, or continue with dictation only.</p>
            </div>
          )}

          <div className="step-footer">
            <button className="button quiet" onClick={() => setStep(1)}>
              Back
            </button>
            <div className="button-row">
              {!speechInstalled && (
                <button className="text-button" onClick={() => setStep(3)}>
                  Continue without speech model
                </button>
              )}
              <button className="button primary" onClick={() => setStep(3)} disabled={Boolean(download)}>
                Continue
              </button>
            </div>
          </div>
        </section>
      )}

      {step === 3 && (
        <section className="setup-panel" aria-labelledby="try-heading">
          <p className="eyebrow">Step 4 · Try it</p>
          <h1 id="try-heading" className="step-heading">Hold the shortcut, speak, release.</h1>
          <p className="lede narrow">
            Open any text field on {dev}, hold {keyLabel}, speak one sentence, and let go — or double-tap for hands-free and
            tap once more to finish. Afterquill shows a quiet 64 × 26 capsule while listening, transcribes locally, and{" "}
            {wayland ? `copies the transcript for ${paste}.` : "delivers it safely at your cursor."}
          </p>

          <div className="try-card">
            <div className="shortcut-display" aria-label={`Hold ${keyLabel}`}>
              <kbd className="kbd-wide">{keyLabel}</kbd>
            </div>
            <p className="try-caption">Hold to talk · double-tap for hands-free · <kbd>Esc</kbd> cancels</p>
          </div>

          <ul className="check-list">
            <li className={micReady ? "ok" : "needs"}>
              <span className="check-mark" aria-hidden="true">{micReady ? "✓" : "!"}</span>
              Microphone: {micReady ? "allowed" : "not ready yet — check Setup › Permissions"}
            </li>
            <li className={axReady ? "ok" : "neutral"}>
              <span className="check-mark" aria-hidden="true">{axReady ? "✓" : "i"}</span>
              Delivery: {axReady ? `verified target check before ${paste}` : `copies to clipboard for manual ${paste}`}
            </li>
            <li className={speechInstalled && whisperReady ? "ok" : "needs"}>
              <span className="check-mark" aria-hidden="true">{speechInstalled && whisperReady ? "✓" : "!"}</span>
              Speech model: {speechInstalled ? (whisperReady ? "installed and worker ready" : "installed, but whisper-cli worker missing") : "not installed yet — download it from Local models"}
            </li>
            <li className={boot.settings.rewriteEnabled ? "ok" : "neutral"}>
              <span className="check-mark" aria-hidden="true">{boot.settings.rewriteEnabled ? "✓" : "–"}</span>
              Rewrites: {boot.settings.rewriteEnabled ? "on — Plain dictations open Review" : "off — dictation only; turn on in Settings › Dictation"}
            </li>
          </ul>

          <div className="step-footer">
            <button className="button quiet" onClick={() => setStep(2)}>
              Back
            </button>
            <div className="button-row">
              <button className="button" onClick={onFinish}>
                Finish setup
              </button>
              <button className="button primary" onClick={onFinish} disabled={!ready}>
                {ready ? "Start dictating" : "Finish and fix setup items"}
              </button>
            </div>
          </div>
          {!ready && (
            <p className="field-hint center">
              You can still finish setup now. Home will show each missing item with its next action.{" "}
              {languageLabel(boot.preferences.spokenLanguage)} is the current spoken language.
            </p>
          )}
        </section>
      )}
    </div>
  );
}
