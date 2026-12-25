import { useEffect, useState } from "react";
import { invoke, isTauriRuntime, listen } from "../lib/bridge";
import { accentWaveColor, applyAccent, applyReduceMotion, applyTheme, getReduceMotionPref } from "../lib/theme";
import type { AccentPreference, AppearanceEvent, AudioLevel, Bootstrap, SessionView } from "../lib/types";
import { usePrefersReducedMotion } from "./Artwork";

const STATIC_CURRENT = 6 / 7;
const STATIC_DELAYED = 2 / 3;

/**
 * Approved 62 × 24 continuous two-stroke wave path matching native macOS `IndicatorWaveShape`.
 * Current sample drives the center peak; the ~75 ms delayed sample drives the shoulders.
 */
function buildWavePath(current: number, delayed: number): string {
  const c = Math.max(0, Math.min(1, Number.isFinite(current) ? current : 0));
  const d = Math.max(0, Math.min(1, Number.isFinite(delayed) ? delayed : 0));
  const a = 1 + 6 * d;
  const b = 1 + 7 * c;
  const top = 12 - a;
  const low = 12 + b;
  const rx = 31;
  const ry = low;
  return [
    "M 9 12",
    "L 14 12",
    `C 18 12 20 ${top.toFixed(2)} 24 ${top.toFixed(2)}`,
    `C 27 ${top.toFixed(2)} 25 ${low.toFixed(2)} 28 ${low.toFixed(2)}`,
    `C ${rx} ${ry.toFixed(2)} 36 ${(12 - b).toFixed(2)} 39 ${(12 - b).toFixed(2)}`,
    `C 42 ${(12 - b).toFixed(2)} 40 ${(12 + a).toFixed(2)} 43 ${(12 + a).toFixed(2)}`,
    `C 46 ${(12 + a).toFixed(2)} 47 12 51 12`,
    "L 53 12",
  ].join(" ");
}

/**
 * Quiet 64 × 26 click-through, non-activating recording capsule.
 * Shown ONLY while a shortcut-held or hands-free capture is active.
 * Contains NO text, NO spinner, NO checkmark, and NO completion/failure state.
 */
export default function Overlay() {
  const tauri = isTauriRuntime();
  const osReduced = usePrefersReducedMotion();
  const [reduceMotion, setReduceMotion] = useState(() => osReduced || getReduceMotionPref());
  const [accent, setAccent] = useState<AccentPreference>(() => {
    try {
      const saved = localStorage.getItem("hewn.accent");
      if (saved === "petrol" || saved === "purple" || saved === "graphite") return saved;
    } catch {
      // ignore
    }
    return "graphite";
  });
  const [active, setActive] = useState<boolean>(() => !tauri);
  const [current, setCurrent] = useState(0);
  const [delayed, setDelayed] = useState(0);

  useEffect(() => {
    setReduceMotion(osReduced || getReduceMotionPref());
  }, [osReduced]);

  useEffect(() => {
    document.body.classList.add("is-overlay");
    document.documentElement.classList.add("is-overlay-html");
    return () => {
      document.body.classList.remove("is-overlay");
      document.documentElement.classList.remove("is-overlay-html");
    };
  }, []);

  useEffect(() => {
    if (!tauri) {
      applyAccent(accent);
      if (osReduced || getReduceMotionPref()) {
        setCurrent(STATIC_CURRENT);
        setDelayed(STATIC_DELAYED);
      } else {
        setCurrent(0.45);
        setDelayed(0.28);
      }
      return;
    }
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    (async () => {
      try {
        const boot = await invoke<Bootstrap>("bootstrap");
        if (disposed) return;
        applyTheme(boot.settings.theme);
        applyAccent(boot.settings.accent ?? "graphite");
        applyReduceMotion(getReduceMotionPref());
        setAccent(boot.settings.accent ?? "graphite");
        const isShortcutRecording =
          boot.session?.stage === "recording" &&
          (boot.session.triggerMode === "hold" || boot.session.triggerMode === "handsFree");
        setActive(Boolean(isShortcutRecording));

        const unSession = await listen<SessionView>("hewn://session", (next) => {
          if (disposed) return;
          const visible =
            next.stage === "recording" &&
            (next.triggerMode === "hold" || next.triggerMode === "handsFree");
          setActive(visible);
          if (!visible) {
            setCurrent(0);
            setDelayed(0);
          }
        });
        if (disposed) unSession();
        else unlisteners.push(unSession);

        const unAppearance = await listen<AppearanceEvent>("hewn://appearance", (ev) => {
          if (disposed) return;
          applyTheme(ev.theme);
          applyAccent(ev.accent);
          setAccent(ev.accent);
          setReduceMotion(osReduced || getReduceMotionPref());
        });
        if (disposed) unAppearance();
        else unlisteners.push(unAppearance);
      } catch {
        // Keep capsule quiet on bootstrap failure.
      }
    })();

    const onStorage = (e: StorageEvent) => {
      if (e.key === "hewn.reduceMotion") {
        setReduceMotion(osReduced || e.newValue === "true");
      } else if (e.key === "hewn.accent" && (e.newValue === "graphite" || e.newValue === "petrol" || e.newValue === "purple")) {
        setAccent(e.newValue);
        applyAccent(e.newValue);
      }
    };
    window.addEventListener("storage", onStorage);
    return () => {
      disposed = true;
      window.removeEventListener("storage", onStorage);
      unlisteners.forEach((u) => u());
    };
  }, [tauri, osReduced]);

  // Poll smoothed local RMS only while shortcut/hands-free capture is active and motion is enabled.
  useEffect(() => {
    if (!tauri || !active || reduceMotion) {
      if (!active) {
        setCurrent(0);
        setDelayed(0);
      }
      return;
    }
    let disposed = false;
    let timer: number | null = null;
    const poll = async () => {
      if (disposed) return;
      try {
        const info = await invoke<AudioLevel>("get_audio_level");
        if (disposed) return;
        if (info.recording) {
          setCurrent(info.level);
          setDelayed(info.delayedLevel ?? info.level);
        } else {
          setCurrent(0);
          setDelayed(0);
        }
      } catch {
        // ignore transient close errors
      }
      if (!disposed) {
        timer = window.setTimeout(poll, 33);
      }
    };
    void poll();
    return () => {
      disposed = true;
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [tauri, active, reduceMotion]);

  const waveColor = accentWaveColor(accent);
  const path = reduceMotion
    ? buildWavePath(STATIC_CURRENT, STATIC_DELAYED)
    : buildWavePath(current, delayed);

  return (
    <div className="indicator-shell" aria-hidden="true" data-accent={accent} data-active={active ? "true" : "false"}>
      <div className="indicator-capsule">
        {active && (
          <svg
            className="indicator-wave"
            width="62"
            height="24"
            viewBox="0 0 62 24"
            fill="none"
            focusable="false"
          >
            <path
              d={path}
              stroke={waveColor}
              strokeWidth="2.2"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        )}
      </div>
    </div>
  );
}
