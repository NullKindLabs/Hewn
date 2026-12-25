import { useMemo, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { errorMessage, invoke, isTauriRuntime } from "../lib/bridge";
import { formatBytes, formatPercent, languageLabel, SPOKEN_LANGUAGE_COUNT, SPOKEN_OPTIONS } from "../lib/format";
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

function micStatusLabel(status: string): string {
  switch (status) {
    case "authorized":
      return "Allowed";
    case "notDetermined":
      return "Not asked yet";
    case "denied":
      return "Denied in System Settings";
    case "restricted":
      return "Restricted by macOS";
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
  const speechEntry = catalogModels.find((m) => m.kind === "speech");
  const rewriteEntry = catalogModels.find((m) => m.kind === "rewrite");
  const speechInstalled = installed.some((m) => m.kind === "speech");
  const speechModel = installed.find((m) => m.kind === "speech");
  const rewriteInstalled = installed.some((m) => m.kind === "rewrite");
  const whisperReady = models.workers.whisperAvailable;
  const download = boot.download && !["installed", "failed", "cancelled"].includes(boot.download.phase) ? boot.download : null;

  const micReady = permissions.microphoneAuthorized;
  const axReady = permissions.accessibilityTrusted;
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
            <h1 id="welcome-heading" className="display-heading">Dictate on your Mac</h1>
            <p className="lede">
              Hold the shortcut in any app, speak, and release. Afterquill turns your voice into text locally.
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
          <div className="welcome-signal" aria-label="Dictation shortcut: Option">
            <span className="welcome-mark" aria-hidden="true">
              <BrandMark size={104} />
            </span>
            <div className="welcome-key">
              <kbd aria-hidden="true">⌥</kbd>
              <span>
                <strong>Hold to talk</strong>
                <small>Option · release to paste</small>
              </span>
            </div>
            <p className="welcome-caption">One quiet shortcut, then your words at the cursor.</p>
          </div>
        </section>
      )}

      {step === 1 && (
        <section className="setup-panel" aria-labelledby="perm-heading">
          <p className="eyebrow">Step 2 · Permissions</p>
          <h1 id="perm-heading" className="step-heading">Afterquill permissions</h1>
          <p className="lede narrow">
            Afterquill only records while you hold the shortcut, and only pastes after re-checking that the same field is still
            focused. You can grant these now or later.
          </p>

          <div className="permission-list">
            <div className={`permission-row ${boot.shortcut.registered ? "is-ready" : ""}`}>
              <div className="permission-main">
                <div className="permission-title-line"><h2>Input Monitoring</h2></div>
                <p>Allows Afterquill to detect when you hold and release Option in another app. If macOS asks you to quit and reopen Afterquill, do that before trying the shortcut.</p>
              </div>
              <div className="permission-actions">
                {boot.shortcut.registered ? <span className="done-mark">Ready</span> : (
                  <button className="button" onClick={enableShortcut} disabled={working === "shortcut"}>
                    Enable Option shortcut
                  </button>
                )}
              </div>
            </div>
            <div className={`permission-row ${micReady ? "is-ready" : ""}`}>
              <div className="permission-main">
                <div className="permission-title-line">
                  <h2>Microphone</h2>
                  <span className={`status-tag ${micReady ? "ok" : "needs"}`}>{micStatusLabel(permissions.microphone)}</span>
                </div>
                <p>
                  Needed to capture your voice while you hold <kbd className="kbd-wide">⌥ Option</kbd>. Audio stays in memory
                  and the temporary WAV for local transcription is deleted immediately afterward.
                </p>
                {permissions.microphone !== "notDetermined" && !micReady && tauri && (
                  <p className="field-hint">
                    If macOS has stopped asking, enable Afterquill under System Settings › Privacy &amp; Security › Microphone.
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
                        {working === "mic" ? "Asking macOS…" : "Allow microphone"}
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
                  <h2>Accessibility</h2>
                  <span className={`status-tag ${axReady ? "ok" : "needs"}`}>
                    {axReady ? "Allowed" : "Not granted yet"}
                  </span>
                </div>
                <p>
                  Lets Afterquill verify the original text field and paste once at your cursor. Without it, Afterquill still transcribes
                  locally, copies the finished text to your clipboard, and asks you to press <kbd>⌘</kbd><kbd>V</kbd>.
                </p>
              </div>
              <div className="permission-actions">
                {axReady ? (
                  <span className="done-mark">Ready</span>
                ) : (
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
            One shared speech model covers all {SPOKEN_LANGUAGE_COUNT} languages and both script switches. The rewrite model is optional and
            off until you enable it. Afterquill downloads only the static files you explicitly request, from allowlisted hosts.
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
                      onClick={() => startDownload(speechEntry?.id ?? "whisper-small-q5_1")}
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
            Open any text field on your Mac — for example, a new TextEdit document — hold the shortcut, speak one sentence,
            and let go. Afterquill shows a small non-activating overlay while listening, transcribes on this Mac, then pastes the
            clean transcript at your cursor with no preview or extra click.
          </p>

          <div className="try-card">
            <div className="shortcut-display" aria-label="Hold Option">
              <kbd className="kbd-wide">⌥ Option</kbd>
            </div>
            <p className="try-caption">Hold to talk · release to transcribe and paste · <kbd>Esc</kbd> cancels while recording</p>
          </div>

          <ul className="check-list">
            <li className={micReady ? "ok" : "needs"}>
              <span className="check-mark" aria-hidden="true">{micReady ? "✓" : "!"}</span>
              Microphone: {micReady ? "allowed" : "not granted yet — open Setup › Permissions"}
            </li>
            <li className={axReady ? "ok" : "needs"}>
              <span className="check-mark" aria-hidden="true">{axReady ? "✓" : "!"}</span>
              Accessibility: {axReady ? "allowed — verified paste at the original cursor" : "not granted yet — finished text copies to the clipboard so you can press ⌘V"}
            </li>
            <li className={speechInstalled && whisperReady ? "ok" : "needs"}>
              <span className="check-mark" aria-hidden="true">{speechInstalled && whisperReady ? "✓" : "!"}</span>
              Speech model: {speechInstalled ? (whisperReady ? "installed and worker ready" : "installed, but whisper-cli worker missing") : "not installed yet — you can finish setup and download it from Home or Local models"}
            </li>
            <li className={boot.settings.rewriteEnabled ? "ok" : "neutral"}>
              <span className="check-mark" aria-hidden="true">{boot.settings.rewriteEnabled ? "✓" : "–"}</span>
              Rewrites: {boot.settings.rewriteEnabled ? "on — each dictation opens Review" : "off — dictation only; turn on in Settings › Dictation"}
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
