import { useEffect, useMemo, useState } from "react";
import { invoke, isTauriRuntime, listen } from "../lib/bridge";
import { applyTheme } from "../lib/theme";
import type { Bootstrap, SessionView } from "../lib/types";
import { PixelSwarm, usePrefersReducedMotion } from "./Artwork";
import type { SwarmMode } from "./Artwork";

function spokenLabel(code: string | undefined): string {
  switch (code) {
    case "auto":
      return "Auto language";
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
      return "";
  }
}

function scriptHint(session: SessionView): string {
  const p = session.preferences;
  if (!p) return "";
  const parts: string[] = [];
  if (p.hiScript === "romanized") parts.push("Hinglish");
  if (p.knScript === "romanized") parts.push("Kanglish");
  const lang = spokenLabel(p.spokenLanguage);
  return parts.length ? `${lang} · ${parts.join(" + ")}` : lang;
}

/** Browser-preview fixtures only. Never used inside the Tauri runtime. */
function previewSession(kind: string): SessionView | null {
  if (kind === "idle") return null;
  const base: SessionView = {
    id: "preview-overlay",
    generation: 0,
    stage: "recording",
    source: "microphone",
    appId: "com.apple.TextEdit",
    appName: "TextEdit",
    targetCaptured: true,
    preferences: {
      schemaVersion: 1,
      spokenLanguage: "auto",
      hiScript: "romanized",
      knScript: "native",
      resolvedFromApp: null,
      spokenLanguageOverridden: false,
      hiScriptOverridden: false,
      knScriptOverridden: false,
    },
    originalAsr: null,
    render: null,
    rewrite: null,
    rewriteState: "idle",
    timings: {},
    committed: false,
    createdAtUnix: 0,
    triggerMode: "hold",
  };
  if (kind === "transcribing") return { ...base, stage: "transcribing" };
  if (kind === "rendering") return { ...base, stage: "rendering" };
  if (kind === "inserting") return { ...base, stage: "inserting" };
  if (kind === "review") return { ...base, stage: "review" };
  if (kind === "rewriting") return { ...base, stage: "review", rewriteState: "running" };
  if (kind === "cancelled") return { ...base, stage: "cancelled" };
  if (kind === "inserted") {
    return {
      ...base,
      stage: "ready",
      committed: true,
      insertion: {
        mode: "directPaste",
        pasted: true,
        copiedToClipboard: true,
        clipboardRestored: null,
        manualPasteRequired: false,
        headline: "Inserted at the cursor",
        detail:
          "Pasted once at the cursor in the original field; the expected text was confirmed. The transcript remains on your clipboard; Afterquill does not automatically restore your previous clipboard.",
      },
    };
  }
  if (kind === "copied") {
    return {
      ...base,
      stage: "ready",
      committed: true,
      insertion: {
        mode: "clipboardCopy",
        pasted: false,
        copiedToClipboard: true,
        clipboardRestored: null,
        manualPasteRequired: true,
        reason: "targetChanged",
        headline: "Copied — press ⌘V to paste",
        detail:
          "The destination changed during dictation, so Afterquill did not paste into the new field. The transcript is on your clipboard; switch back to your original field and press ⌘V to paste it.",
      },
    };
  }
  if (kind === "unconfirmed") {
    return {
      ...base,
      stage: "ready",
      committed: true,
      insertion: {
        mode: "manualOnly",
        pasted: false,
        copiedToClipboard: false,
        clipboardRestored: null,
        manualPasteRequired: true,
        reason: "clipboardOwnershipLost",
        headline: "Clipboard changed — not copied",
        detail:
          "Another app changed the clipboard before Afterquill could paste, so Afterquill did not paste and left the newer clipboard contents untouched. The transcript is still in Afterquill Review; copy it from there if you need it.",
      },
    };
  }
  if (kind === "error") {
    return {
      ...base,
      stage: "error",
      error: {
        code: "transcriptionFailed",
        message: "The local speech worker stopped before returning a transcript. Nothing was inserted.",
        nextAction: "retryDictation",
        retryable: true,
      },
    };
  }
  return base;
}

type HudKind = "idle" | "listening" | "busy" | "inserted" | "copied" | "unconfirmed" | "error" | "cancelled";
type HudTone = "neutral" | "listening" | "busy" | "ok" | "copy" | "warn" | "error" | "muted";

interface HudContent {
  kind: HudKind;
  title: string;
  hint: string;
  meta?: string;
  swarm: SwarmMode;
  active?: boolean;
  tone: HudTone;
  role?: "status" | "alert";
}

function previewMeta(tauri: boolean, hint = ""): string | undefined {
  const parts = [hint, ...(tauri ? [] : ["Preview fixture"])].filter(Boolean);
  return parts.length ? parts.join(" · ") : undefined;
}

export default function Overlay() {
  const tauri = isTauriRuntime();
  const reducedMotion = usePrefersReducedMotion();
  const params = new URLSearchParams(window.location.search);
  const forced = params.get("state");
  const [session, setSession] = useState<SessionView | null>(() => (!tauri && forced ? previewSession(forced) : null));
  const [level, setLevel] = useState(0);
  const simulated = !tauri && forced === "listening" && !reducedMotion;

  // Synthetic preview amplitude for browser-only fixture review. The real app reads get_audio_level.
  useEffect(() => {
    if (!simulated) {
      setLevel(0);
      return;
    }
    let phase = 0;
    const id = window.setInterval(() => {
      phase += 0.22;
      const wave = 0.42 + Math.sin(phase) * 0.28 + Math.sin(phase * 2.3) * 0.1;
      setLevel(Math.max(0, Math.min(1, wave)));
    }, 90);
    return () => window.clearInterval(id);
  }, [simulated]);

  useEffect(() => {
    document.body.classList.add("is-overlay");
    return () => document.body.classList.remove("is-overlay");
  }, []);

  useEffect(() => {
    if (tauri) return;
    try {
      const stored = localStorage.getItem("hewn.preview.state.v1");
      const theme = stored ? JSON.parse(stored)?.settings?.theme ?? "dark" : "dark";
      applyTheme(theme === "light" || theme === "dark" ? theme : "system");
    } catch {
      applyTheme("dark");
    }
  }, [tauri]);

  useEffect(() => {
    if (!tauri) return;
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    (async () => {
      try {
        const boot = await invoke<Bootstrap>("bootstrap");
        if (disposed) return;
        applyTheme(boot.settings.theme);
        if (boot.session) setSession(boot.session);
        const un = await listen<SessionView>("hewn://session", (next) => {
          if (disposed) return;
          setSession(next);
          if (next.stage !== "recording") setLevel(0);
        });
        if (disposed) un();
        else unlisteners.push(un);
      } catch {
        // Overlay stays in its idle state if bootstrap fails.
      }
    })();
    return () => {
      disposed = true;
      unlisteners.forEach((u) => u());
    };
  }, [tauri]);

  // Only poll local microphone amplitude while recording, and never under Reduce Motion.
  useEffect(() => {
    if (!tauri || reducedMotion || !session || session.stage !== "recording") {
      if (session?.stage !== "recording" || reducedMotion) setLevel(0);
      return;
    }
    let disposed = false;
    const id = window.setInterval(async () => {
      try {
        const info = await invoke<{ level: number; elapsedMs: number; recording: boolean }>("get_audio_level");
        if (!disposed) setLevel(info.recording ? info.level : 0);
      } catch {
        // ignore transient errors
      }
    }, 70);
    return () => {
      disposed = true;
      window.clearInterval(id);
    };
  }, [tauri, reducedMotion, session?.stage, session?.id]);

  const content = useMemo<HudContent>(() => {
    if (!session) {
      return {
        kind: "idle",
        title: "Afterquill is ready",
        hint: "Hold ⌥ Option in any text field to dictate.",
        meta: previewMeta(tauri),
        swarm: "idle",
        tone: "neutral",
      };
    }
    switch (session.stage) {
      case "recording": {
        const hint = session.triggerMode === "toggle" ? "Finish from tray or Afterquill · Esc cancels" : "Release Option to transcribe · Esc cancels";
        return {
          kind: "listening",
          title: "Listening",
          hint,
          meta: previewMeta(tauri, scriptHint(session)),
          swarm: "listening",
          active: true,
          tone: "listening",
        };
      }
      case "transcribing":
        return {
          kind: "busy",
          title: "Transcribing",
          hint: "Speech is processed on this Mac.",
          meta: previewMeta(tauri),
          swarm: "rows",
          active: true,
          tone: "busy",
        };
      case "rendering":
        return {
          kind: "busy",
          title: "Rendering",
          hint: "Applying your script preferences on this Mac.",
          meta: previewMeta(tauri),
          swarm: "rows",
          active: true,
          tone: "busy",
        };
      case "inserting":
        return {
          kind: "busy",
          title: "Inserting",
          hint: "Confirming the text at your cursor.",
          meta: previewMeta(tauri),
          swarm: "rows",
          active: true,
          tone: "busy",
        };
      case "review": {
        const running = session.rewriteState === "running";
        return {
          kind: "busy",
          title: running ? "Preparing rewrite" : "Ready to review",
          hint: running ? "Local draft · nothing inserts without your choice." : "Review opens in Afterquill · nothing inserts automatically.",
          meta: previewMeta(tauri),
          swarm: "rows",
          active: running,
          tone: "busy",
        };
      }
      case "cancelled":
        return {
          kind: "cancelled",
          title: "Dictation cancelled",
          hint: "Nothing was inserted or copied.",
          meta: previewMeta(tauri),
          swarm: "cancelled",
          tone: "muted",
        };
      case "error": {
        const code = session.error?.code ?? "";
        const title = code.startsWith("missingSpeech")
          ? "Speech model needed"
          : code.startsWith("microphone")
            ? "Microphone needs attention"
            : "Could not finish";
        const actionHint = previewMeta(
          tauri,
          code.startsWith("microphone") || code.startsWith("missing") ? "Open Afterquill to fix setup" : "Press ⌥ Option to try again",
        );
        return {
          kind: "error",
          title,
          hint: session.error?.message ?? "Something went wrong. Open Afterquill for the next step.",
          meta: actionHint,
          swarm: "error",
          tone: "error",
          role: "alert",
        };
      }
      case "ready": {
        const receipt = session.insertion;
        // A check mark is reserved for a confirmed paste; copy and unconfirmed receipts stay distinct.
        if (receipt?.pasted) {
          return {
            kind: "inserted",
            title: receipt.headline,
            hint: receipt.detail,
            meta: previewMeta(tauri),
            swarm: "check",
            tone: "ok",
          };
        }
        if (receipt?.copiedToClipboard) {
          return {
            kind: "copied",
            title: receipt.headline,
            hint: receipt.detail,
            meta: previewMeta(tauri),
            swarm: "copy",
            tone: "copy",
          };
        }
        if (receipt) {
          return {
            kind: "unconfirmed",
            title: receipt.headline,
            hint: receipt.detail,
            meta: previewMeta(tauri),
            swarm: "unconfirmed",
            tone: "warn",
            role: "alert",
          };
        }
        return {
          kind: "unconfirmed",
          title: "Finished — nothing confirmed",
          hint: "Open Afterquill to review and copy the transcript. Afterquill did not confirm an insertion.",
          meta: previewMeta(tauri),
          swarm: "unconfirmed",
          tone: "warn",
        };
      }
      default:
        return {
          kind: "idle",
          title: "Afterquill is ready",
          hint: "Hold ⌥ Option in any text field to dictate.",
          meta: previewMeta(tauri),
          swarm: "idle",
          tone: "neutral",
        };
    }
  }, [session, tauri]);

  return (
    <div
      className={`overlay-root overlay-${content.kind} ${tauri ? "is-native" : "is-preview"}`}
      data-state={content.kind}
      data-tone={content.tone}
      role={content.role ?? "status"}
      aria-live={content.role === "alert" ? undefined : "polite"}
      aria-atomic="true"
    >
      <div className="hud">
        <div className="hud-copy">
          <strong>{content.title}</strong>
          <small>{content.hint}</small>
          {content.meta && <span className="hud-meta">{content.meta}</span>}
        </div>
        <PixelSwarm
          mode={content.swarm}
          level={content.kind === "listening" && !reducedMotion ? level : 0}
          active={Boolean(content.active) && !reducedMotion}
        />
      </div>
    </div>
  );
}
