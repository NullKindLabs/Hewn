import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ToastMessage } from "../App";
import { errorMessage, invoke } from "../lib/bridge";
import {
  cx,
  describeProtectedChange,
  describeScriptViolation,
  quoted,
  SPOKEN_OPTIONS,
} from "../lib/format";
import { deviceLabel, pasteShortcut } from "../lib/platform";
import type {
  Bootstrap,
  DiffHunk,
  InsertionReceipt,
  RenderChoice,
  RewriteReview,
  SessionView,
  SpokenLanguage,
} from "../lib/types";
import { BrandMark } from "./Artwork";
import { Select } from "./Select";

interface ReviewProps {
  boot: Bootstrap;
  session: SessionView | null;
  onSession: (session: SessionView) => void;
  onClose: () => void;
  onOpenModels: () => void;
  onToast: (toast: ToastMessage) => void;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

type Tab = "original" | "rendered" | "rewrite";

function RewriteDiff({
  review,
  onToggle,
}: {
  review: RewriteReview;
  onToggle?: (id: number) => void;
}) {
  const parts: Array<{ type: "plain" | "del" | "ins"; text: string; hunk?: DiffHunk }> = [];
  const renderedBytes = encoder.encode(review.rendered);
  let cursor = 0;
  for (const hunk of review.hunks) {
    if (hunk.renderedStart > cursor) {
      parts.push({ type: "plain", text: decoder.decode(renderedBytes.subarray(cursor, hunk.renderedStart)) });
    }
    parts.push({ type: "del", text: hunk.renderedText, hunk });
    parts.push({ type: "ins", text: hunk.rewriteText, hunk });
    cursor = hunk.renderedEnd;
  }
  if (cursor < renderedBytes.length) {
    parts.push({ type: "plain", text: decoder.decode(renderedBytes.subarray(cursor)) });
  }
  return (
    <p className="draft-text rewrite-text" dir="auto">
      {parts.map((part, idx) => {
        if (part.type === "plain") return <span key={idx}>{part.text}</span>;
        if (!part.text) return null;
        const sensitive = part.hunk?.sensitive ?? false;
        const title = part.hunk?.flags.map((f) => f.detail).join(" · ");
        if (part.type === "del") {
          return (
            <del key={idx} className={cx("diff-del", sensitive && "is-sensitive")} title={title || "Removed by the rewrite"}>
              {part.text}
            </del>
          );
        }
        return (
          <ins key={idx} className={cx("diff-ins", sensitive && "is-sensitive")} title={title || "Added by the rewrite"}>
            {part.text}
          </ins>
        );
      })}
    </p>
  );
}

export default function Review({ boot, session, onSession, onClose, onOpenModels, onToast }: ReviewProps) {
  const [tab, setTab] = useState<Tab>("rendered");
  const [accepted, setAccepted] = useState<Set<number>>(new Set());
  const [busy, setBusy] = useState<"insert" | "copy" | "rerender" | "rewrite" | null>(null);
  const [localReceipt, setLocalReceipt] = useState<InsertionReceipt | null>(null);
  const [copyNote, setCopyNote] = useState<string | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const rewriteKeyRef = useRef<string | null>(null);

  const installed = boot.models.installed;
  const rewriteModel = installed.find((m) => m.kind === "rewrite");
  const rewriteWorkerReady = boot.models.workers.llamaAvailable;
  const canRunRewrite = Boolean(rewriteModel) && rewriteWorkerReady;

  const render = session?.render ?? null;
  const rewrite = session?.rewrite ?? null;
  const prefs = session?.preferences ?? render?.preferences ?? null;
  const committed = Boolean(session?.committed);
  const cancelled = session?.stage === "cancelled";
  const receipt = localReceipt ?? session?.insertion ?? null;

  // Reset local state when a different session opens; choose a sensible default tab.
  useEffect(() => {
    const id = session?.id ?? null;
    if (id !== sessionIdRef.current) {
      sessionIdRef.current = id;
      rewriteKeyRef.current = session?.rewrite ? `${session.rewrite.rendered}\u0000${session.rewrite.rewrite}` : null;
      setAccepted(new Set());
      setLocalReceipt(null);
      setCopyNote(null);
      setBusy(null);
      if (!session) {
        setTab("rendered");
      } else if (session.rewrite) {
        setTab("rewrite");
      } else if (session.render?.status === "failed") {
        setTab("original");
      } else {
        setTab("rendered");
      }
    }
  }, [session]);

  // When a rewrite completes (including a retry), show it and default to keeping the rendered draft.
  useEffect(() => {
    const key = rewrite ? `${rewrite.rendered}\u0000${rewrite.rewrite}` : null;
    if (key && key !== rewriteKeyRef.current) {
      rewriteKeyRef.current = key;
      setAccepted(new Set());
      setTab("rewrite");
    }
    if (!rewrite) {
      rewriteKeyRef.current = null;
    }
  }, [rewrite]);

  const hunks = rewrite?.hunks ?? [];
  const acceptedCount = useMemo(() => hunks.filter((h) => accepted.has(h.id)).length, [hunks, accepted]);
  const allAccepted = hunks.length > 0 && acceptedCount === hunks.length;
  const anyAccepted = acceptedCount > 0;

  const currentChoice = useCallback((): { choice: RenderChoice; ids: number[] } | null => {
    if (!session) return null;
    if (tab === "original") return { choice: "original", ids: [] };
    if (tab === "rendered") return { choice: "rendered", ids: [] };
    if (!rewrite) return null;
    return { choice: "rewrite", ids: hunks.filter((h) => accepted.has(h.id)).map((h) => h.id).sort((a, b) => a - b) };
  }, [session, tab, rewrite, hunks, accepted]);

  const selection = currentChoice();
  const canDeliver = Boolean(session) && !committed && !cancelled && selection !== null && busy === null && session?.stage !== "recording" && session?.stage !== "transcribing";

  const insertLabel = useMemo(() => {
    if (busy === "insert") return "Inserting…";
    if (tab === "original") return "Insert original transcript";
    if (tab === "rendered") return "Insert rendered text";
    if (!rewrite) return "Insert rendered text";
    if (hunks.length === 0) return "Insert rendered text";
    if (allAccepted) return "Insert rewrite draft";
    if (anyAccepted) return `Insert with ${acceptedCount} accepted change${acceptedCount === 1 ? "" : "s"}`;
    return "Insert rendered text (keep all changes off)";
  }, [busy, tab, rewrite, hunks.length, allAccepted, anyAccepted, acceptedCount]);

  const toggleHunk = (id: number) => {
    setAccepted((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const refreshSession = useCallback(async () => {
    try {
      const updated = await invoke<SessionView | null>("get_session");
      if (updated) onSession(updated);
      return updated;
    } catch {
      return null;
    }
  }, [onSession]);

  const performInsert = useCallback(
    async (choice: RenderChoice, ids: number[]) => {
      if (!session || busy) return;
      setBusy("insert");
      setCopyNote(null);
      try {
        const nextReceipt = await invoke<InsertionReceipt>("insert_session", {
          sessionId: session.id,
          choice,
          acceptedHunkIds: ids,
        });
        setLocalReceipt(nextReceipt);
        const updated = await refreshSession();
        if (!updated) onSession({ ...session, committed: true, stage: "ready", insertion: nextReceipt });
        onToast({
          headline: nextReceipt.headline,
          detail: nextReceipt.detail,
          tone: nextReceipt.copiedToClipboard ? "success" : "warn",
        });
      } catch (err) {
        onToast({ headline: "Nothing was inserted", detail: errorMessage(err), tone: "error" });
        await refreshSession();
      } finally {
        setBusy(null);
      }
    },
    [session, busy, refreshSession, onSession, onToast],
  );

  const performCopy = useCallback(async () => {
    if (!session || !selection || busy) return;
    setBusy("copy");
    try {
      const nextReceipt = await invoke<InsertionReceipt>("copy_session", {
        sessionId: session.id,
        choice: selection.choice,
        acceptedHunkIds: selection.ids,
      });
      setCopyNote(nextReceipt.detail);
      onToast({ headline: nextReceipt.headline, detail: nextReceipt.detail, tone: "success" });
    } catch (err) {
      onToast({ headline: "Copy failed", detail: errorMessage(err), tone: "error" });
    } finally {
      setBusy(null);
    }
  }, [session, selection, busy, onToast]);

  const closeOrCancel = useCallback(async () => {
    if (!session) {
      onClose();
      return;
    }
    if (!committed && session.stage !== "cancelled" && session.stage !== "ready" && session.stage !== "error") {
      try {
        const updated = await invoke<SessionView | null>("cancel_session", { sessionId: session.id });
        if (updated) onSession(updated);
      } catch {
        // closing still works
      }
    }
    onClose();
  }, [session, committed, onClose, onSession]);

  const rerender = useCallback(
    async (patch: { hiScript?: "native" | "romanized"; knScript?: "native" | "romanized"; spokenLanguage?: SpokenLanguage }) => {
      if (!session || !prefs || busy || committed) return;
      setBusy("rerender");
      try {
        const updated = await invoke<SessionView>("rerender_session", {
          sessionId: session.id,
          hiScript: patch.hiScript ?? prefs.hiScript,
          knScript: patch.knScript ?? prefs.knScript,
          spokenLanguage: patch.spokenLanguage ?? prefs.spokenLanguage,
        });
        onSession(updated);
        setLocalReceipt(null);
        setCopyNote(null);
      } catch (err) {
        onToast({ headline: "Could not re-render", detail: errorMessage(err), tone: "error" });
      } finally {
        setBusy(null);
      }
    },
    [session, prefs, busy, committed, onSession, onToast],
  );

  const startRewrite = useCallback(async () => {
    if (!session || busy) return;
    setBusy("rewrite");
    try {
      const updated = await invoke<SessionView>("start_rewrite", { sessionId: session.id });
      onSession(updated);
    } catch (err) {
      onToast({ headline: "Rewrite could not start", detail: errorMessage(err), tone: "error" });
    } finally {
      setBusy(null);
    }
  }, [session, busy, onSession, onToast]);

  const cancelRewrite = useCallback(async () => {
    if (!session) return;
    try {
      const updated = await invoke<SessionView>("cancel_rewrite", { sessionId: session.id });
      onSession(updated);
    } catch (err) {
      onToast({ headline: "Could not cancel rewrite", detail: errorMessage(err), tone: "error" });
    }
  }, [session, onSession, onToast]);

  // Keyboard path for every action: ⌘/Ctrl+Enter inserts, Esc closes or cancels.
  const keyHandlerRef = useRef<(e: KeyboardEvent) => void>(() => undefined);
  keyHandlerRef.current = (e: KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      if (canDeliver && selection && session) {
        e.preventDefault();
        void performInsert(selection.choice, selection.ids);
      }
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      void closeOrCancel();
    }
  };
  useEffect(() => {
    const handler = (e: KeyboardEvent) => keyHandlerRef.current(e);
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, []);

  if (!session) {
    return (
      <div className="review-page">
        <header className="review-top" data-tauri-drag-region>
          <div className="review-brand" data-tauri-drag-region>
            <BrandMark size={24} />
            <span className="brand-word" data-tauri-drag-region>Afterquill</span>
            <span className="review-top-label">Review</span>
          </div>
          <button className="text-button" onClick={onClose}>
            Close
          </button>
        </header>
        <div className="review-empty">
          <h1>No draft to review</h1>
          <p>Dictate with the shortcut, or type a sentence on the home screen to walk through the renderer and review flow.</p>
          <button className="button primary" onClick={onClose}>
            Back to Afterquill
          </button>
        </div>
      </div>
    );
  }

  const renderFailed = render?.status === "failed";
  const needsReview = render?.status === "needsReview";
  const isEnglishTranslation = session.task === "translateToEnglish" || prefs?.outputMode === "translateToEnglish";
  const dev = deviceLabel(boot.app);
  const paste = pasteShortcut(boot.app);
  const warnings = render?.warnings ?? [];
  const errors = render?.errors ?? [];
  const sourceLabel = session.source === "typed" ? "Typed text test · no microphone" : session.appName ? `Dictation · ${session.appName}` : "Dictation";
  const timingBits: string[] = [];
  if (session.timings.captureMs != null) timingBits.push(`capture ${(session.timings.captureMs / 1000).toFixed(1)} s`);
  if (session.timings.asrMs != null) timingBits.push(`transcription ${(session.timings.asrMs / 1000).toFixed(2)} s`);
  if (session.timings.renderMs != null) timingBits.push(`render ${session.timings.renderMs} ms`);

  const rewriteRunning = session.rewriteState === "running";
  const rewriteFailed = session.rewriteState === "failed" || session.rewriteState === "cancelled";
  const protectedChanges = rewrite?.protectedChanges ?? [];
  const scriptViolations = rewrite?.scriptViolations ?? [];
  const tabAvailable: Record<Tab, boolean> = {
    original: Boolean(session.originalAsr),
    rendered: Boolean(render),
    rewrite: Boolean(rewrite) || tab === "rewrite",
  };

  return (
    <div className="review-page">
      <header className="review-top" data-tauri-drag-region>
        <div className="review-brand" data-tauri-drag-region>
          <BrandMark size={24} />
          <span className="brand-word" data-tauri-drag-region>Afterquill</span>
          <span className="review-top-label">Review</span>
          <span className="source-chip">{sourceLabel}</span>
        </div>
        <div className="review-top-meta">
          {timingBits.length > 0 && <span className="meta-line">{timingBits.join(" · ")}</span>}
          <button className="text-button" onClick={() => void closeOrCancel()}>
            {committed ? "Done" : "Close"}
          </button>
        </div>
      </header>

      <main className="review-main">
        <div className="review-heading-row">
          <div>
            <h1 className="review-heading">Check the words before they land.</h1>
            <p className="review-sub">
              Original speech recognition text stays untouched. Rendered text follows your script switches; an optional local
              rewrite is compared against that rendered draft and never inserted without your explicit choice.
            </p>
          </div>
        </div>

        {renderFailed && (
          <div className="inline-alert" role="alert">
            <div className="alert-body">
              <strong>Rendering stopped safely — the original transcript was kept</strong>
              {errors.map((e, i) => (
                <p key={i}>{e.message}</p>
              ))}
              <p className="field-hint">You can review and copy the original, or try dictating again. Nothing unexpected will be inserted.</p>
            </div>
          </div>
        )}
        {!renderFailed && needsReview && warnings.length > 0 && (
          <div className="inline-alert warn" role="status">
            <div className="alert-body">
              <strong>Review needed before inserting</strong>
              {warnings.map((w, i) => (
                <p key={i}>{w.message}</p>
              ))}
            </div>
          </div>
        )}
        {cancelled && (
          <div className="inline-alert" role="status">
            <div className="alert-body">
              <strong>This dictation was cancelled</strong>
              <p>Nothing further will be inserted. Late transcription or rewrite results are ignored.</p>
            </div>
          </div>
        )}

        {receipt && committed && (
          <section className={cx("delivery-banner", receipt.mode === "directPaste" ? "delivery-paste" : "delivery-clipboard")} role="status" aria-live="polite">
            {receipt.mode === "directPaste" ? (
              <div className="delivery-icon" aria-hidden="true">
                <svg width="22" height="22" viewBox="0 0 22 22"><path d="M4 11.5l4.4 4.3L18 6.4" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" /></svg>
              </div>
            ) : (
              <div className="delivery-keys" aria-hidden="true"><kbd>{paste}</kbd></div>
            )}
            <div className="delivery-body">
              <strong>{receipt.headline}</strong>
              <p>{receipt.detail}</p>
            </div>
          </section>
        )}

        {prefs && session.originalAsr && !committed && !cancelled && !isEnglishTranslation && (
          <section className="script-bar" aria-label="Session script switches">
            <div className="script-group">
              <span className="script-label">Hindi output</span>
              <div className="segmented" role="group" aria-label="Hindi output for this session">
                <button
                  className={cx(prefs.hiScript === "native" && "is-active")}
                  aria-pressed={prefs.hiScript === "native"}
                  onClick={() => void rerender({ hiScript: "native" })}
                  disabled={busy !== null || prefs.hiScript === "native"}
                >
                  Devanagari <span className="seg-sub">क्या कर रहे हो?</span>
                </button>
                <button
                  className={cx(prefs.hiScript === "romanized" && "is-active")}
                  aria-pressed={prefs.hiScript === "romanized"}
                  onClick={() => void rerender({ hiScript: "romanized" })}
                  disabled={busy !== null || prefs.hiScript === "romanized"}
                >
                  Hinglish <span className="seg-sub">kya kar rahe ho?</span>
                </button>
              </div>
            </div>
            <div className="script-group">
              <span className="script-label">Kannada output</span>
              <div className="segmented" role="group" aria-label="Kannada output for this session">
                <button
                  className={cx(prefs.knScript === "native" && "is-active")}
                  aria-pressed={prefs.knScript === "native"}
                  onClick={() => void rerender({ knScript: "native" })}
                  disabled={busy !== null || prefs.knScript === "native"}
                >
                  Kannada <span className="seg-sub">ನಾಳೆ ಇದೆ</span>
                </button>
                <button
                  className={cx(prefs.knScript === "romanized" && "is-active")}
                  aria-pressed={prefs.knScript === "romanized"}
                  onClick={() => void rerender({ knScript: "romanized" })}
                  disabled={busy !== null || prefs.knScript === "romanized"}
                >
                  Kanglish <span className="seg-sub">naale ide</span>
                </button>
              </div>
            </div>
            <div className="script-group script-group-lang">
              <label className="script-label" htmlFor="review-spoken">Spoken language</label>
              <Select
                id="review-spoken"
                value={prefs.spokenLanguage}
                disabled={busy !== null}
                onChange={(e) => void rerender({ spokenLanguage: e.target.value as SpokenLanguage })}
              >
                {SPOKEN_OPTIONS.map((s) => (
                  <option key={s.value} value={s.value}>{s.label}</option>
                ))}
              </Select>
            </div>
            <p className="script-hint">Re-renders from the original transcript without re-running speech recognition. Session only.</p>
          </section>
        )}

        <div className="review-workspace">
          <div className="review-reader">
            <div className="tabs" role="tablist" aria-label="Transcript views">
              {(["original", "rendered", "rewrite"] as Tab[]).map((t) => (
                <button
                  key={t}
                  id={`tab-${t}`}
                  role="tab"
                  aria-selected={tab === t}
                  aria-controls={`panel-${t}`}
                  className={cx("tab", tab === t && "is-active")}
                  onClick={() => setTab(t)}
                  disabled={!tabAvailable[t]}
                >
                  {t === "original" ? "Original" : t === "rendered" ? "Rendered" : "Rewrite"}
                  {t === "rewrite" && rewrite && rewrite.stats.hunksTotal > 0 && (
                    <span className={cx("tab-count", rewrite.stats.sensitiveHunks > 0 && "has-sensitive")}>
                      {rewrite.stats.hunksTotal}
                    </span>
                  )}
                </button>
              ))}
            </div>

            <div className="reading-surface" id={`panel-${tab}`} role="tabpanel" aria-labelledby={`tab-${tab}`} tabIndex={0}>
              {tab === "original" && (
                <>
                  <div className="reading-kicker">
                    <span>Original recognition text</span>
                    <span className="reading-note">Immutable · kept for fallback and comparison</span>
                  </div>
                  <p className="draft-text" lang="und" dir="auto">{session.originalAsr ?? ""}</p>
                  {renderFailed && (
                    <p className="reading-foot">Rendering failed validation, so this original is the safe text to insert or copy.</p>
                  )}
                </>
              )}

              {tab === "rendered" && render && (
                <>
                  <div className="reading-kicker">
                    <span>{isEnglishTranslation ? "English translation" : "Rendered draft"}</span>
                    <span className="reading-note">
                      {renderFailed
                        ? "Fallback: original text"
                        : isEnglishTranslation
                          ? session.sourceText
                            ? "Translated on this device by Gemma from the text below"
                            : "Translated on this device by Whisper"
                          : needsReview
                            ? "Flagged for review"
                            : `Hindi: ${prefs?.hiScript === "romanized" ? "Hinglish" : "native"} · Kannada: ${prefs?.knScript === "romanized" ? "Kanglish" : "native"}`}
                    </span>
                  </div>
                  <p className="draft-text" lang="und" dir="auto">
                    {render.mappings.length > 0
                      ? render.mappings.map((m, i) => {
                          if (m.kind === "protected") {
                            return (
                              <span key={i} className="token-protected" title={`Protected ${m.sourceText === m.outputText ? "literal" : "span"}: ${m.sourceText}`}>
                                {m.outputText}
                              </span>
                            );
                          }
                          if (m.kind === "lexicon" || m.kind === "transliterated") {
                            return (
                              <span key={i} className="token-translit" title={`${m.kind === "lexicon" ? "Rendered with lexicon" : "Transliterated"}: ${m.sourceText}`}>
                                {m.outputText}
                              </span>
                            );
                          }
                          return <span key={i}>{m.outputText}</span>;
                        })
                      : render.rendered}
                  </p>
                  {session.sourceText && (
                    <>
                      <div className="reading-kicker source-text">
                        <span>What you said</span>
                        <span className="reading-note">Check the English against this</span>
                      </div>
                      <p className="draft-text source-said" lang="und" dir="auto">{session.sourceText}</p>
                    </>
                  )}
                  <div className="reading-legend" aria-label="Legend">
                    <span><span className="legend-swatch token-protected">PR_42</span> Protected: URLs, emails, numbers, identifiers, names, glossary terms</span>
                    <span><span className="legend-swatch token-translit">kya</span> Written from native script or local lexicon</span>
                  </div>
                  {errors.length > 0 && (
                    <p className="reading-foot">Rendering failed, so the rendered view shows the untouched original.</p>
                  )}
                </>
              )}

              {tab === "rewrite" && (
                <>
                  <div className="reading-kicker">
                    <span>Local rewrite</span>
                    <span className="reading-note">
                      {rewrite ? "Compared against the rendered draft · explicit commit required" : rewriteRunning ? `Running locally on ${dev}` : "Optional local model"}
                    </span>
                  </div>

                  {rewrite && (
                    <>
                      <RewriteDiff review={rewrite} />
                      <div className="diff-legend" aria-label="Diff legend">
                        <span><del className="diff-del">removed</del> rewrite omits or replaces</span>
                        <span><ins className="diff-ins">added</ins> rewrite inserts or changes</span>
                        {rewrite.stats.sensitiveHunks > 0 && <span className="legend-sensitive">Marked changes touch names, numbers, dates, URLs, identifiers or script</span>}
                      </div>
                    </>
                  )}

                  {!rewrite && rewriteRunning && (
                    <div className="rewrite-wait" role="status" aria-live="polite">
                      <span className="working-dot" aria-hidden="true" />
                      <div>
                        <strong>Preparing a local rewrite…</strong>
                        <p>The model runs on {dev} with a 2,048-token cap. The rendered draft stays available and unchanged while it works.</p>
                      </div>
                      <button className="button small" onClick={() => void cancelRewrite()}>
                        Cancel rewrite
                      </button>
                    </div>
                  )}

                  {!rewrite && !rewriteRunning && (
                    <div className="rewrite-idle">
                      {rewriteFailed && (
                        <div className="inline-alert warn" role="status">
                          <div className="alert-body">
                            <strong>{session.rewriteState === "cancelled" ? "Rewrite cancelled" : "Local rewrite did not finish"}</strong>
                            <p>{session.rewriteError ?? "The rendered draft is unchanged and available to insert or copy."}</p>
                            <p className="field-hint">When rewriting is unavailable, keep the rendered draft or insert the original transcript. Nothing is lost and nothing was sent anywhere.</p>
                          </div>
                        </div>
                      )}
                      {!rewriteFailed && (
                        <p className="rewrite-blurb">
                          {renderFailed
                            ? "Rendering failed validation, so no rewrite is attempted. Use the original transcript."
                            : canRunRewrite
                              ? "Prepare a polished draft from the rendered text. Afterquill compares it against the rendered draft and flags changes to names, numbers, dates, URLs, identifiers, protected terms and script. It never inserts without your choice."
                              : "No local rewrite model is active. Dictation only works now: insert or copy the rendered draft. You can download a local rewrite model in Local models whenever you choose."}
                        </p>
                      )}
                      <div className="button-row">
                        {!renderFailed && canRunRewrite && (
                          <button className="button primary" onClick={() => void startRewrite()} disabled={busy !== null}>
                            {busy === "rewrite" ? "Starting…" : rewriteFailed ? "Retry local rewrite" : "Prepare local rewrite"}
                          </button>
                        )}
                        {!canRunRewrite && (
                          <button className="button" onClick={onOpenModels}>
                            Download local model
                          </button>
                        )}
                        <button className="button" onClick={() => setTab("rendered")}>
                          Use dictation only
                        </button>
                      </div>
                    </div>
                  )}
                </>
              )}
            </div>

            {tab === "rewrite" && rewrite && (
              <section className="changes-panel" aria-labelledby="changes-heading">
                <div className="changes-head">
                  <div>
                    <h2 id="changes-heading">Changes to accept</h2>
                    <p className="muted">
                      {rewrite.stats.hunksTotal === 0
                        ? "The local model returned the same text as the rendered draft. There is nothing to accept or reject."
                        : "Insert applies only the changes you accept below. Unaccepted changes keep the rendered draft wording."}
                    </p>
                  </div>
                  {rewrite.stats.hunksTotal > 0 && !committed && (
                    <div className="button-row">
                      <button className="button small" onClick={() => setAccepted(new Set(hunks.map((h) => h.id)))} disabled={allAccepted || busy !== null}>
                        Accept draft
                      </button>
                      <button className="button small quiet" onClick={() => setAccepted(new Set())} disabled={!anyAccepted || busy !== null}>
                        Keep rendered
                      </button>
                    </div>
                  )}
                </div>

                {(protectedChanges.length > 0 || scriptViolations.length > 0) && (
                  <div className="sensitive-summary" role="group" aria-label="Changes that need a check">
                    <strong>Check these before accepting</strong>
                    <ul>
                      {protectedChanges.map((c, i) => (
                        <li key={`p-${i}`}>
                          <span className="flag-kind">{c.kind === "changed" ? "Changed" : c.kind === "added" ? "Added" : "Dropped"}</span>
                          {describeProtectedChange(c)}
                        </li>
                      ))}
                      {scriptViolations.map((v, i) => (
                        <li key={`s-${i}`}>
                          <span className="flag-kind">Script</span>
                          {describeScriptViolation(v)}
                        </li>
                      ))}
                    </ul>
                  </div>
                )}

                {hunks.length > 0 && (
                  <ol className="hunk-list">
                    {hunks.map((hunk) => {
                      const isAccepted = accepted.has(hunk.id);
                      return (
                        <li key={hunk.id} className={cx("hunk", hunk.sensitive && "is-sensitive", isAccepted && "is-accepted")}>
                          <label className="hunk-toggle">
                            <input
                              type="checkbox"
                              checked={isAccepted}
                              disabled={committed}
                              onChange={() => toggleHunk(hunk.id)}
                            />
                            <span className="hunk-toggle-text">
                              {isAccepted ? "Accepted" : "Keep rendered"} <span className="hunk-number">change {hunk.id + 1}</span>
                            </span>
                            {hunk.sensitive && <span className="hunk-flag">Needs check</span>}
                          </label>
                          <div className="hunk-diff">
                            <span className="hunk-side hunk-before" aria-label={`Rendered: ${quoted(hunk.renderedText)}`}>
                              <span className="hunk-side-label">Rendered</span>
                              <code>{quoted(hunk.renderedText)}</code>
                            </span>
                            <span className="hunk-arrow" aria-hidden="true">→</span>
                            <span className="hunk-side hunk-after" aria-label={`Rewrite: ${quoted(hunk.rewriteText)}`}>
                              <span className="hunk-side-label">Rewrite</span>
                              <code>{quoted(hunk.rewriteText)}</code>
                            </span>
                          </div>
                          {hunk.flags.length > 0 && (
                            <ul className="hunk-flags">
                              {hunk.flags.map((f, i) => (
                                <li key={i}>{f.detail}</li>
                              ))}
                            </ul>
                          )}
                          {hunk.flags.length === 0 && <p className="hunk-note">Wording or punctuation only — no protected value changed.</p>}
                        </li>
                      );
                    })}
                  </ol>
                )}
              </section>
            )}
          </div>
        </div>

        {copyNote && (
          <div className="copy-note" role="status" aria-live="polite">
            <strong>Copied.</strong> {copyNote}
          </div>
        )}
      </main>

      <footer className="review-actions" aria-label="Review actions">
        <div className="review-actions-inner">
          <div className="action-left">
            {committed ? (
              <button className="button quiet" onClick={onClose}>
                Back to Home
              </button>
            ) : (
              <button className="button quiet" onClick={() => void closeOrCancel()} disabled={busy === "insert"}>
                Cancel
              </button>
            )}
            <span className="commit-note">
              {committed
                ? "Delivered once. Afterquill will not insert the same dictation again."
                : tab === "rewrite" && rewrite
                  ? `Insert will use: ${acceptedCount === 0 ? "rendered draft" : acceptedCount === hunks.length ? "full rewrite draft" : `${acceptedCount} accepted change${acceptedCount === 1 ? "" : "s"}`}.`
                  : tab === "original"
                    ? "Insert will use the untouched original transcript."
                    : "Insert will use the rendered draft."}
            </span>
          </div>
          <div className="action-right">
            {!committed && !cancelled && session.originalAsr && tab !== "original" && (
              <button
                className="button quiet"
                onClick={() => void performInsert("original", [])}
                disabled={!canDeliver}
              >
                Insert original
              </button>
            )}
            <button className="button" onClick={() => void performCopy()} disabled={!canDeliver || busy === "copy"}>
              {busy === "copy" ? "Copying…" : "Copy"}
            </button>
            {!committed && !cancelled && (
              <button
                className="button primary"
                onClick={() => {
                  if (selection) void performInsert(selection.choice, selection.ids);
                }}
                disabled={!canDeliver}
              >
                {insertLabel}
              </button>
            )}
            {committed && (
              <button className="button" onClick={() => void performCopy()} disabled={busy === "copy"}>
                {busy === "copy" ? "Copying…" : "Copy again"}
              </button>
            )}
          </div>
        </div>
        <div className="review-keys">
          <span><kbd>⌘</kbd><kbd>↩</kbd> Insert</span>
          <span><kbd>Esc</kbd> {committed ? "Close" : "Cancel"}</span>
          <span><kbd>Tab</kbd> Move focus</span>
        </div>
      </footer>
    </div>
  );
}
