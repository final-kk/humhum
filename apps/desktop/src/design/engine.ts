import { deriveGeometry, type GeometryDerived } from "./geometry.ts";
import { deriveMotion, type MotionDerived } from "./motion.ts";
import type { Polarity } from "./oklch.ts";
import { deriveDayOptics, deriveNightOptics, type OpticsDerived } from "./optics.ts";
import { DEFAULT_APPEARANCE, THEME_SEEDS, type AppearancePrefs, type ThemeId, type ThemeSeed } from "./seeds.ts";
import { deriveTrackTokens, type DerivedTrackTokens } from "./trackPalette.ts";
import { deriveTypography, type TypographyDerived } from "./typography.ts";

/**
 * Layer 2 Entrypoint: Pure deterministic theme derivation engine.
 * deriveTheme(prefs, dpr) -> CSS variables + JS Canvas/SVG derived tokens.
 */

export interface DerivedTheme {
  themeId: ThemeId;
  polarity: Polarity;
  seed: ThemeSeed;
  prefs: AppearancePrefs;
  cssVars: Record<string, string>;
  meterColors: OpticsDerived["meterColors"];
  pianoColors: OpticsDerived["pianoColors"];
  geometry: GeometryDerived["metrics"];
  typography: TypographyDerived["metrics"];
  optics: OpticsDerived["metrics"];
  trackTokensFor: (colorOrSlot?: string | number, fallbackSlot?: number, preserveHue?: boolean) => DerivedTrackTokens;
}

export function normalizePrefs(input?: Partial<AppearancePrefs>): AppearancePrefs {
  const merged = { ...DEFAULT_APPEARANCE, ...input };
  const theme: ThemeId =
    typeof merged.theme === "string" && Object.prototype.hasOwnProperty.call(THEME_SEEDS, merged.theme)
      ? (merged.theme as ThemeId)
      : "night";
  const density = merged.density === "compact" || merged.density === "airy" ? merged.density : "standard";
  const shape = merged.shape === "sharp" || merged.shape === "soft" ? merged.shape : "balanced";
  const glow = merged.glow === "off" || merged.glow === "breathe" ? merged.glow : "static";

  return {
    ...merged,
    theme,
    density,
    shape,
    glow,
    glass: typeof merged.glass === "boolean" ? merged.glass : true,
    reducedMotion: Boolean(merged.reducedMotion),
    uiSize: Number.isFinite(merged.uiSize) ? merged.uiSize : DEFAULT_APPEARANCE.uiSize,
    agentSize: Number.isFinite(merged.agentSize) ? merged.agentSize : DEFAULT_APPEARANCE.agentSize,
    monoSize: Number.isFinite(merged.monoSize) ? merged.monoSize : DEFAULT_APPEARANCE.monoSize,
    monoFont: typeof merged.monoFont === "string" && merged.monoFont.trim() ? merged.monoFont : DEFAULT_APPEARANCE.monoFont,
  };
}

export function deriveTheme(input?: Partial<AppearancePrefs>, dpr = 1): DerivedTheme {
  const prefs = normalizePrefs(input);
  const seed = THEME_SEEDS[prefs.theme];
  const optics = seed.polarity === "dark" ? deriveNightOptics(seed, prefs) : deriveDayOptics(seed, prefs);
  const geometry = deriveGeometry(prefs, dpr);
  const typography = deriveTypography(prefs, seed.polarity);
  const motion: MotionDerived = deriveMotion(prefs.reducedMotion);

  const cssVars: Record<string, string> = {
    ...optics.cssVars,
    ...geometry.cssVars,
    ...typography.cssVars,
    ...motion.cssVars,
  };

  if (prefs.timeline) cssVars["--ov-timeline-bg"] = prefs.timeline;
  if (prefs.piano) cssVars["--ov-pianoroll-bg"] = prefs.piano;
  if (prefs.agent) cssVars["--ov-agent-bg"] = prefs.agent;
  if (prefs.playhead) cssVars["--ov-playhead"] = prefs.playhead;

  const cache = new Map<string, DerivedTrackTokens>();
  const trackTokensFor = (colorOrSlot?: string | number, fallbackSlot = 0, preserveHue = false): DerivedTrackTokens => {
    const key = `${String(colorOrSlot ?? "")}:${fallbackSlot}:${preserveHue}`;
    const hit = cache.get(key);
    if (hit) return hit;
    const derived = deriveTrackTokens(colorOrSlot, seed.polarity, optics.metrics.panelEffectiveRgb, fallbackSlot, seed, preserveHue);
    cache.set(key, derived);
    return derived;
  };

  return {
    themeId: seed.id,
    polarity: seed.polarity,
    seed,
    prefs,
    cssVars,
    meterColors: optics.meterColors,
    pianoColors: optics.pianoColors,
    geometry: geometry.metrics,
    typography: typography.metrics,
    optics: optics.metrics,
    trackTokensFor,
  };
}
