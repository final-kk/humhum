import { clamp } from "./oklch.ts";

/**
 * Layer 2d: Studio Motion Physics.
 * Generates CSS linear() spring curves and distance-calibrated durations.
 */

export interface MotionDerived {
  cssVars: Record<string, string>;
}

/**
 * Solve normalized damped harmonic oscillator x(t) = 1 - response(t)
 * and format as CSS `linear(...)` easing function.
 */
export function generateSpringLinear(stiffness: number, dampingRatio: number, steps = 28): string {
  const omega0 = Math.sqrt(Math.max(1, stiffness));
  const zeta = clamp(dampingRatio, 0.25, 1.8);

  // Settle horizon (~0.55s normalized onto 0..1)
  const duration = 0.65;
  const samples: number[] = [];

  for (let i = 0; i <= steps; i++) {
    const t = (i / steps) * duration;
    let y: number;
    if (Math.abs(zeta - 1) < 1e-3) {
      y = 1 - (1 + omega0 * t) * Math.exp(-omega0 * t);
    } else if (zeta < 1) {
      const wd = omega0 * Math.sqrt(1 - zeta * zeta);
      y = 1 - Math.exp(-zeta * omega0 * t) * (Math.cos(wd * t) + ((zeta * omega0) / wd) * Math.sin(wd * t));
    } else {
      const s = omega0 * Math.sqrt(zeta * zeta - 1);
      const r1 = -zeta * omega0 + s;
      const r2 = -zeta * omega0 - s;
      y = 1 - (r2 * Math.exp(r1 * t) - r1 * Math.exp(r2 * t)) / (r2 - r1);
    }
    if (i === 0) y = 0;
    if (i === steps) y = 1;
    samples.push(Number(y.toFixed(4)));
  }

  return `linear(${samples.join(", ")})`;
}

export function distanceDuration(distancePx: number): number {
  const d = Math.max(0, distancePx);
  return Math.round(clamp(120 + 8 * Math.sqrt(d), 120, 360));
}

export function deriveMotion(reducedMotion: boolean): MotionDerived {
  const springDaw = reducedMotion ? "ease-out" : generateSpringLinear(380, 1.0);
  const springAgent = reducedMotion ? "ease-out" : generateSpringLinear(280, 0.82);

  const cssVars: Record<string, string> = {
    "--ease-studio": "cubic-bezier(0.22, 1, 0.36, 1)",
    "--ease-exit": "cubic-bezier(0.4, 0, 1, 1)",
    "--spring-daw": springDaw,
    "--spring-agent": springAgent,

    "--dur-direct": "0ms",
    "--dur-feedback": reducedMotion ? "60ms" : "110ms",
    "--dur-toggle": reducedMotion ? "70ms" : "150ms",
    "--dur-reveal": reducedMotion ? "80ms" : "180ms",
    "--dur-layout": reducedMotion ? "80ms" : `${distanceDuration(260)}ms`,
    "--dur-narrative": reducedMotion ? "80ms" : `${distanceDuration(320)}ms`,
    "--dur-ambient": reducedMotion ? "80ms" : "550ms",
    "--dur-breathe": "5000ms",
  };

  return { cssVars };
}
