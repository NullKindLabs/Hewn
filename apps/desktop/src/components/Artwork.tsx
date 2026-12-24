import { memo, useSyncExternalStore } from "react";
import type { CSSProperties } from "react";

/**
 * Approved Afterquill quill-A mark: a light mark on the graphite app tile (#191B20), copied
 * from the approved 768 × 768 icon source. Kept inline so the shell, Setup, Review and the
 * loading/fatal screens never depend on a remote or generated asset.
 */
export function BrandMark({ size = 26, className }: { size?: number; className?: string }) {
  return (
    <svg
      className={className ? `brand-mark ${className}` : "brand-mark"}
      width={size}
      height={size}
      viewBox="0 0 768 768"
      aria-hidden="true"
      focusable="false"
    >
      <rect width="768" height="768" rx="172" fill="#191B20" />
      <g transform="translate(108 160)" color="#F5F6F9">
        <g fill="currentColor">
          <path
            fillRule="evenodd"
            d="M2 445 198 41C222-10 299-12 322 41L384 182Q339 193 294 214L259 128 187 288C332 183 483 186 549 166Q540 193 516 225Q494 236 452 241Q474 246 498 247Q464 292 391 310Q414 311 434 306L496 445H386Q382 445 380 441L335 332Q226 332 164 362L129 441Q127 445 122 445ZM59 407Q185 284 410 233Q224 289 59 407Z"
          />
          <circle cx="514" cy="348" r="36" />
        </g>
      </g>
    </svg>
  );
}

// ---------------------------------------------------------------------------------------------
// Recording HUD signal — 75-particle Pixel Swarm
// ---------------------------------------------------------------------------------------------

export type SwarmMode =
  | "idle"
  | "listening"
  | "rows"
  | "check"
  | "copy"
  | "unconfirmed"
  | "error"
  | "cancelled";

const REDUCED_MOTION_QUERY = "(prefers-reduced-motion: reduce)";

function subscribeToMotion(callback: () => void) {
  const media = window.matchMedia(REDUCED_MOTION_QUERY);
  media.addEventListener("change", callback);
  return () => media.removeEventListener("change", callback);
}

function prefersReducedMotionSnapshot() {
  return typeof window !== "undefined" && window.matchMedia(REDUCED_MOTION_QUERY).matches;
}

/** Shared listener for CSS-equivalent reduced-motion behavior in JS-driven overlays. */
export function usePrefersReducedMotion(): boolean {
  return useSyncExternalStore(subscribeToMotion, prefersReducedMotionSnapshot, () => false);
}

export const SWARM_PARTICLE_COUNT = 75;
const SWARM_COLUMNS = 15;
const SWARM_ROWS = 5;

// Ten points trace a check mark inside the 84 × 36 signal box. Only the first ten particles
// light up in the confirmed-insertion state; the remaining 65 fade out.
const CHECK_POINTS: ReadonlyArray<readonly [number, number]> = [
  [25, 19],
  [28.6, 22.4],
  [32.2, 25.8],
  [35.8, 29.2],
  [39.6, 25.4],
  [43.4, 21.4],
  [47.2, 17.4],
  [51, 13.4],
  [54.8, 9.4],
  [58.2, 6.2],
];

interface ParticleSeed {
  style: CSSProperties;
}

/**
 * Deterministic layout for the 75 particles. Each particle carries its listening drift,
 * resting swirl position, resolved text-row position and check-mark point as CSS variables.
 */
const PARTICLE_SEEDS: ParticleSeed[] = Array.from({ length: SWARM_PARTICLE_COUNT }, (_, i) => {
  const col = i % SWARM_COLUMNS;
  const row = Math.floor(i / SWARM_COLUMNS);
  const spread = Math.sqrt(Math.max(0, 1 - ((col - 7) / 8) ** 2));
  const x = 13 + col * 4.05 + Math.sin(i * 2.4) * 1.5;
  const y = 17.5 + (row - 2) * 5.4 * spread + Math.cos(i * 1.9) * 1.35;
  const dx = Math.cos(i * 1.9) * 3.4;
  const dy = Math.sin(i * 2.1) * 2.8;

  // Resolved "text" rows: 25 particles per row, every third particle group on the same line.
  const line = i % 3;
  const indexInLine = Math.floor(i / 3);
  const shortLine = line === 2;
  const lineX = (shortLine ? 27 : 14) + indexInLine * (shortLine ? 1.5 : 2.25);
  const lineY = 9 + line * 8 + (((i * 7) % 3) - 1) * 0.55;

  const [checkX, checkY] = CHECK_POINTS[i] ?? [42, 18];
  const alpha = 0.42 + ((i * 7) % 11) * 0.05;

  const vars: Record<string, string> = {
    "--x": `${x.toFixed(2)}px`,
    "--y": `${y.toFixed(2)}px`,
    "--dx": `${dx.toFixed(2)}px`,
    "--dy": `${dy.toFixed(2)}px`,
    "--alpha": alpha.toFixed(2),
    "--delay": `${i * -67}ms`,
    "--lx": `${lineX.toFixed(2)}px`,
    "--ly": `${lineY.toFixed(2)}px`,
    "--cx": `${checkX.toFixed(2)}px`,
    "--cy": `${checkY.toFixed(2)}px`,
    "--check-alpha": i < CHECK_POINTS.length ? "1" : "0",
  };
  return { style: vars as CSSProperties };
});

// Memoized so amplitude ticks only update the swarm wrapper style, never the 75 children.
const SwarmParticles = memo(function SwarmParticles() {
  return (
    <>
      {PARTICLE_SEEDS.map((seed, index) => (
        <i key={index} className="particle" style={seed.style} />
      ))}
    </>
  );
});

export function PixelSwarm({ mode, level = 0, active = false }: { mode: SwarmMode; level?: number; active?: boolean }) {
  const amplitude = Number.isFinite(level) ? Math.max(0, Math.min(1, level)) : 0;
  const usesParticles = mode === "idle" || mode === "listening" || mode === "rows" || mode === "check";
  return (
    <div
      className={`swarm swarm-${mode} ${active ? "is-active" : ""}`}
      data-mode={mode}
      style={{ "--level": amplitude.toFixed(3) } as CSSProperties}
      aria-hidden="true"
    >
      {usesParticles && (
        <div className="swarm-particles">
          <SwarmParticles />
        </div>
      )}
      {mode === "copy" && (
        <span className="swarm-keys">
          <kbd>⌘</kbd>
          <kbd>V</kbd>
        </span>
      )}
      {mode === "error" && (
        <svg className="swarm-glyph" width="24" height="24" viewBox="0 0 24 24" focusable="false">
          <path d="M12 3.6 22 20H2L12 3.6Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
          <path d="M12 9.4v5.2" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" />
          <circle cx="12" cy="17.4" r="1.1" fill="currentColor" />
        </svg>
      )}
      {mode === "unconfirmed" && (
        <svg className="swarm-glyph" width="24" height="24" viewBox="0 0 24 24" focusable="false">
          <rect x="4" y="4.5" width="16" height="15" rx="4" fill="none" stroke="currentColor" strokeWidth="1.7" />
          <path d="M12 8.6v4.6" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" />
          <circle cx="12" cy="16" r="1.1" fill="currentColor" />
        </svg>
      )}
      {mode === "cancelled" && (
        <svg className="swarm-glyph" width="24" height="24" viewBox="0 0 24 24" focusable="false">
          <circle cx="12" cy="12" r="8.2" fill="none" stroke="currentColor" strokeWidth="1.7" />
          <path d="M6.2 17.8 17.8 6.2" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" />
        </svg>
      )}
    </div>
  );
}
