import type { NativeSynthPreset } from "../types/schema.ts";
import {
  apcaAbs,
  chooseOnColor,
  clamp,
  compositeOver,
  hexToOklch,
  normalizeHue,
  oklchToHex,
  oklchToRgb,
  oklchToRgba,
  type Polarity,
  type RgbColor,
} from "./oklch.ts";
import type { ThemeSeed } from "./seeds.ts";

/**
 * Layer 2e: Theme-Reactive Harmonic Studio Track & Clip Color Derivation.
 * Maps canonical project track hues onto the active theme's 8-sector syntax palette
 * so Arrangement clips, waveforms, and Piano Roll MIDI notes harmonize with every theme.
 */

export const CANONICAL_SECTORS: readonly [number, number, number, number, number, number, number, number] = [
  276, // 0: Indigo (#6366f1 -> 277°)
  232, // 1: Sky (#38bdf8 -> 233°)
  304, // 2: Purple (#a855f7 -> 304°)
  182, // 3: Teal (#2dd4bf -> 182°)
  254, // 4: Cobalt (#60a5fa -> 255°)
  14,  // 5: Rose (#f43f5e -> 16°)
  48,  // 6: Amber (#f59e0b guarded -> 48°)
  158, // 7: Emerald (#10b981 -> 162°)
];

export const HARMONIC_TRACK_HUES: readonly number[] = [
  264, // 0: Indigo
  212, // 1: Sky
  292, // 2: Purple
  178, // 3: Teal
  238, // 4: Cobalt
  196, // 5: Cyan
  276, // 6: Violet
  158, // 7: Emerald
  14,  // 8: Coral
  344, // 9: Rose
  46,  // 10: Warm Apricot
  318, // 11: Orchid
  144, // 12: Mint
  28,  // 13: Peach
  224, // 14: Azure
  250, // 15: Periwinkle
];

export const PRESET_TRACK_SLOTS: Record<NativeSynthPreset, number> = {
  warm_pad: 0,
  drum_kit: 1,
  soft_jazz_kit: 1,
  acoustic_guitar: 12,
  pluck_bass: 2,
  electric_piano: 3,
  acoustic_piano: 4,
  felt_piano: 4,
  concert_flute: 5,
  solo_cello: 6,
  hammond_organ: 7,
  jazz_brass: 8,
  solo_violin: 9,
  upright_bass: 10,
  orchestral_strings: 15,
  blues_guitar: 12,
};

export interface DerivedTrackTokens {
  hue: number;
  dot: string;
  dotGlow: string;
  glassBg: string;
  glassBorder: string;
  selectedBg: string;
  selectedBorder: string;
  selectedGlow: string;
  titleFg: string;
  badgeFg: string;
  badgeBg: string;
  notePrimary: string;
  noteSecondary: string;
  noteHighlight: string;
  noteBorder: string;
  noteLabelFg: string;
  waveformBar: string;
  waveformDim: string;
  meterFill: string;
}

function signedHueDiff(a: number, b: number): number {
  return ((a - b + 540) % 360) - 180;
}

/**
 * Guard against muddy olive/mustard-brown hues (60°..115°) by shifting toward clean teal or warm amber.
 */
export function guardHarmonicHue(rawHue: number): number {
  const h = normalizeHue(rawHue);
  if (h >= 60 && h <= 115) {
    return h < 85 ? 46 : 158;
  }
  return h;
}

function getThemeHueTable(seed?: ThemeSeed): readonly number[] {
  if (!seed) return HARMONIC_TRACK_HUES;
  const primary = seed.tracks.hues;
  const secondary = primary.map((h) => guardHarmonicHue(h + 22));
  return [...primary, ...secondary];
}

export function extractHarmonicHue(
  colorOrSlot: string | number | undefined,
  fallbackSlot = 0,
  seed?: ThemeSeed
): number {
  const table = getThemeHueTable(seed);
  if (typeof colorOrSlot === "number" && Number.isFinite(colorOrSlot)) {
    const idx = Math.abs(Math.floor(colorOrSlot)) % table.length;
    return table[idx];
  }
  if (typeof colorOrSlot === "string" && colorOrSlot.trim().startsWith("#")) {
    const parsed = hexToOklch(colorOrSlot);
    if (parsed && parsed.c > 0.025) {
      const cleanH = guardHarmonicHue(parsed.h);
      if (!seed) return cleanH;

      let bestIdx = 0;
      let bestDist = Infinity;
      for (let i = 0; i < CANONICAL_SECTORS.length; i++) {
        const dist = Math.abs(signedHueDiff(cleanH, CANONICAL_SECTORS[i]));
        if (dist < bestDist) {
          bestDist = dist;
          bestIdx = i;
        }
      }
      const offset = clamp(signedHueDiff(cleanH, CANONICAL_SECTORS[bestIdx]) * 0.22, -7, 7);
      return guardHarmonicHue(seed.tracks.hues[bestIdx] + offset);
    }
  }
  const idx = Math.abs(Math.floor(fallbackSlot)) % table.length;
  return table[idx];
}

export function deriveTrackTokens(
  colorOrSlot: string | number | undefined,
  polarity: Polarity,
  panelEffectiveRgb: RgbColor,
  fallbackSlot = 0,
  seed?: ThemeSeed,
  preserveHue = false
): DerivedTrackTokens {
  // Assigned colors keep their hue. Contrast, tints and note lightness still follow the theme.
  const source = preserveHue && typeof colorOrSlot === "string" ? hexToOklch(colorOrSlot) : null;
  const hue = source?.h ?? extractHarmonicHue(colorOrSlot, fallbackSlot, seed);
  const isDark = polarity === "dark";
  const chromaScale = seed?.tracks.chromaScale ?? 1;
  const tintScale = seed?.tracks.tintScale ?? 1;

  // High-clarity chroma envelope with vibrant light-mode pigment lightness
  const isWarm = hue < 65 || hue > 325;
  const isWarmAmber = hue >= 30 && hue < 65;
  const themeC = clamp((isDark ? (isWarm ? 0.15 : 0.165) : (isWarm ? 0.16 : 0.175)) * chromaScale, 0.10, 0.215);
  const baseC = source ? Math.min(source.c * 1.2, themeC) : themeC;

  const dotOklch = { l: isDark ? 0.72 : isWarmAmber ? 0.62 : 0.56, c: baseC, h: hue };
  const clipTintOklch = { l: isDark ? 0.62 : 0.64, c: baseC * 0.95, h: hue };
  const clipAlpha = clamp((isDark ? 0.135 : 0.125) * tintScale, 0.10, 0.24);
  const selectedAlpha = clamp((isDark ? 0.215 : 0.195) * tintScale, 0.15, 0.30);

  const effectiveClipBg = compositeOver(oklchToRgb(clipTintOklch), clipAlpha, panelEffectiveRgb);

  // Pick title foreground guaranteed >= 58 APCA Lc against effective translucent clip background
  const titleCandidate = isDark
    ? { l: 0.88, c: baseC * 0.42, h: hue }
    : { l: 0.34, c: baseC * 0.85, h: hue };
  let titleHex = oklchToHex(titleCandidate);
  if (apcaAbs(oklchToRgb(titleCandidate), effectiveClipBg) < 58) {
    titleHex = oklchToHex({ l: isDark ? 0.94 : 0.24, c: baseC * 0.28, h: hue });
  }

  const badgeOklch = isDark
    ? { l: 0.80, c: baseC * 0.45, h: hue }
    : { l: 0.40, c: baseC * 0.75, h: hue };

  const lightNoteL = isWarmAmber ? 0.65 : isWarm ? 0.60 : 0.57;
  const notePrimaryOklch = isDark
    ? { l: 0.78, c: baseC * 0.84, h: hue }
    : { l: lightNoteL, c: baseC * 0.95, h: hue };
  const noteSecondaryOklch = isDark
    ? { l: 0.72, c: baseC * 0.75, h: hue }
    : { l: clamp(lightNoteL + 0.07, 0.56, 0.76), c: baseC * 0.82, h: hue };
  const noteHighlightOklch = isDark
    ? { l: 0.86, c: baseC * 0.55, h: hue }
    : { l: clamp(lightNoteL - 0.07, 0.42, 0.58), c: baseC * 1.02, h: hue };

  const selectedBorderOklch = isDark
    ? { l: 0.76, c: baseC, h: hue }
    : { l: isWarmAmber ? 0.56 : 0.50, c: baseC * 1.05, h: hue };

  const noteLabelFg = chooseOnColor(oklchToRgb(notePrimaryOklch), hue).hex;

  return {
    hue,
    dot: source ? oklchToHex(source) : oklchToHex(dotOklch),
    dotGlow: oklchToRgba(dotOklch, isDark ? 0.55 : 0.25),
    glassBg: oklchToRgba(clipTintOklch, clipAlpha),
    glassBorder: oklchToRgba(clipTintOklch, isDark ? 0.30 : 0.32),
    selectedBg: oklchToRgba(clipTintOklch, selectedAlpha),
    selectedBorder: oklchToRgba(selectedBorderOklch, isDark ? 0.72 : 0.68),
    selectedGlow: oklchToRgba(selectedBorderOklch, isDark ? 0.24 : 0.16),
    titleFg: titleHex,
    badgeFg: oklchToRgba(badgeOklch, 0.82),
    badgeBg: oklchToRgba(clipTintOklch, isDark ? 0.16 : 0.12),
    notePrimary: oklchToRgba(notePrimaryOklch, isDark ? 0.78 : 0.84),
    noteSecondary: oklchToRgba(noteSecondaryOklch, isDark ? 0.54 : 0.58),
    noteHighlight: oklchToRgba(noteHighlightOklch, isDark ? 0.92 : 0.94),
    noteBorder: oklchToRgba(selectedBorderOklch, isDark ? 0.85 : 0.82),
    noteLabelFg,
    waveformBar: oklchToRgba(notePrimaryOklch, isDark ? 0.86 : 0.84),
    waveformDim: oklchToRgba(noteSecondaryOklch, isDark ? 0.46 : 0.44),
    meterFill: oklchToRgba(dotOklch, isDark ? 0.84 : 0.88),
  };
}

export function noteVelocityBand(velocity: number) {
  const raw = Number.isFinite(velocity) ? velocity : 0.72;
  const scaled = raw <= 1 ? raw : raw / 127;
  return scaled >= 0.76 ? 2 : scaled >= 0.45 ? 1 : 0;
}

export function deriveNoteColorForVelocity(
  tokens: DerivedTrackTokens,
  velocity: number,
  polarity: Polarity
): { fill: string; opacity: number } {
  return noteColorForBand(tokens, noteVelocityBand(velocity), polarity);
}

export function noteColorForBand(tokens: DerivedTrackTokens, band: 0 | 1 | 2, polarity: Polarity) {
  if (band === 2) {
    return { fill: tokens.noteHighlight, opacity: polarity === "dark" ? 0.95 : 0.92 };
  }
  if (band === 1) {
    return { fill: tokens.notePrimary, opacity: 0.78 };
  }
  return { fill: tokens.noteSecondary, opacity: 0.62 };
}

export function getTrackPaletteHex(slotIndex: number, polarity: Polarity = "dark"): string {
  const hue = HARMONIC_TRACK_HUES[Math.abs(Math.floor(slotIndex)) % HARMONIC_TRACK_HUES.length];
  return oklchToHex({ l: polarity === "dark" ? 0.70 : 0.55, c: 0.165, h: hue });
}
