import type { DerivedTheme } from "./engine.ts";
import type { AppearancePrefs } from "./seeds.ts";

/**
 * Layer 3a: Apply derived tokens & semantic attributes to `:root`.
 */

const OVERRIDE_KEYS = [
  "--ov-timeline-bg",
  "--ov-pianoroll-bg",
  "--ov-agent-bg",
  "--ov-playhead",
] as const;

export function applyDerivedTheme(derived: DerivedTheme, prefs: AppearancePrefs): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;

  root.dataset.theme = derived.themeId;
  root.dataset.polarity = derived.polarity;
  root.dataset.density = prefs.density;
  root.dataset.shape = prefs.shape;
  root.dataset.glow = prefs.glow;
  root.dataset.glass = String(prefs.glass);
  root.dataset.motion = prefs.reducedMotion ? "reduced" : "full";

  for (const key of OVERRIDE_KEYS) {
    if (!(key in derived.cssVars)) {
      root.style.removeProperty(key);
    }
  }

  for (const [name, value] of Object.entries(derived.cssVars)) {
    root.style.setProperty(name, value);
  }
}
