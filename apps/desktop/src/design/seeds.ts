import { currentLocale, tr } from "../i18n/index.ts";
import type { Polarity } from "./oklch.ts";

/**
 * Layer 1: Design Seeds & User Preferences.
 * Changing a seed or formula parameter automatically re-derives every token across DAW and Agent domains.
 */

export type ThemeId =
  | "night"
  | "tokyo"
  | "eva01"
  | "miku"
  | "day"
  | "codex"
  | "frieren"
  | "rhodes";
export type Density = "compact" | "standard" | "airy";
export type Shape = "sharp" | "balanced" | "soft";
export type GlowMode = "off" | "static" | "breathe";

export interface AppearancePrefs {
  theme: ThemeId;
  density: Density;
  shape: Shape;
  glow: GlowMode;
  glass: boolean;
  reducedMotion: boolean;
  accentHue?: number;
  neutralHue?: number;
  timeline?: string;
  piano?: string;
  agent?: string;
  playhead?: string;
  uiSize: number;
  agentSize: number;
  monoSize: number;
  monoFont: string;
}

export interface ThemeSeed {
  id: ThemeId;
  label: string;
  subtitle: string;
  polarity: Polarity;
  /** Neutral backdrop & frosted glass base */
  neutral: {
    h: number;
    c: number;
    baseL: number;
    panelL?: number;
  };
  /** Primary focal accent */
  accent: {
    h: number;
    c: number;
    l: number;
  };
  /** Secondary ambient harmony */
  secondary: {
    h: number;
    c: number;
    l: number;
  };
  playhead?: "secondary";
  signalRedL?: number;
  /** AI semantic highlight */
  ai: {
    h: number;
    c: number;
    l: number;
  };
  /** Directional top-light tint */
  light: {
    h: number;
    c: number;
  };
  /** Frosted glass optical parameters */
  glass: {
    blurPx: number;
    saturatePct: number;
    panelTopAlpha: number;
    panelBotAlpha: number;
    innerAlpha: number;
    borderAlpha: number;
    rimAlpha: number;
  };
  /** Ambient canvas & composer edge glow parameters */
  ambient: {
    orbAlphaA: number;
    orbAlphaB: number;
    cornerAlpha: number;
    dotAlpha: number;
    refractionAlpha: number;
  };
  /** Theme-reactive 8-sector DAW syntax palette for tracks, clips, waveforms, and Piano Roll MIDI notes */
  tracks: {
    hues: readonly [number, number, number, number, number, number, number, number];
    chromaScale: number;
    tintScale: number;
  };
  /** 3-stop level meter harmonic hues [low, mid, high] */
  meterHues: readonly [number, number, number];
  swatches: readonly [string, string, string, string];
}

function themeSubtitle(id: ThemeId): string {
  return currentLocale() === "zh-CN" ? tr(`themes.${id}`, undefined, "en") : "";
}

export const THEME_SEEDS: Record<ThemeId, ThemeSeed> = {
  night: {
    id: "night",
    get label() { return tr("themes.night"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "dark",
    neutral: {
      h: 265,
      c: 0.015,
      baseL: 0.135,
    },
    accent: {
      h: 268,
      c: 0.20,
      l: 0.585,
    },
    secondary: {
      h: 292,
      c: 0.18,
      l: 0.65,
    },
    ai: {
      h: 215,
      c: 0.17,
      l: 0.72,
    },
    light: {
      h: 220,
      c: 0.014,
    },
    glass: {
      blurPx: 22,
      saturatePct: 145,
      panelTopAlpha: 0.66,
      panelBotAlpha: 0.75,
      innerAlpha: 0.032,
      borderAlpha: 0.085,
      rimAlpha: 0.11,
    },
    ambient: {
      orbAlphaA: 0.12,
      orbAlphaB: 0.10,
      cornerAlpha: 0.09,
      dotAlpha: 0.028,
      refractionAlpha: 0.26,
    },
    tracks: {
      hues: [276, 232, 304, 182, 254, 14, 48, 158],
      chromaScale: 1.0,
      tintScale: 1.0,
    },
    meterHues: [162, 215, 264],
    swatches: ["#07080b", "#161a24", "#6366f1", "#38bdf8"],
  },
  tokyo: {
    id: "tokyo",
    get label() { return tr("themes.tokyo"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "dark",
    neutral: {
      h: 276,
      c: 0.032,
      baseL: 0.205,
    },
    accent: {
      h: 264,
      c: 0.142,
      l: 0.77,
    },
    secondary: {
      h: 300,
      c: 0.145,
      l: 0.75,
    },
    ai: {
      h: 235,
      c: 0.130,
      l: 0.79,
    },
    light: {
      h: 260,
      c: 0.020,
    },
    glass: {
      blurPx: 22,
      saturatePct: 145,
      panelTopAlpha: 0.78,
      panelBotAlpha: 0.86,
      innerAlpha: 0.045,
      borderAlpha: 0.105,
      rimAlpha: 0.13,
    },
    ambient: {
      orbAlphaA: 0.14,
      orbAlphaB: 0.12,
      cornerAlpha: 0.095,
      dotAlpha: 0.032,
      refractionAlpha: 0.28,
    },
    tracks: {
      hues: [264, 10, 52, 132, 300, 236, 182, 332],
      chromaScale: 0.90,
      tintScale: 1.15,
    },
    meterHues: [168, 235, 298],
    swatches: ["#141624", "#202437", "#7aa2f7", "#f7768e"],
  },
  eva01: {
    id: "eva01",
    get label() { return tr("themes.eva01"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "dark",
    neutral: {
      h: 294,
      c: 0.048,
      baseL: 0.165,
    },
    accent: {
      h: 142,
      c: 0.215,
      l: 0.795,
    },
    secondary: {
      h: 53,
      c: 0.185,
      l: 0.74,
    },
    ai: {
      h: 53,
      c: 0.185,
      l: 0.75,
    },
    light: {
      h: 294,
      c: 0.024,
    },
    glass: {
      blurPx: 20,
      saturatePct: 155,
      panelTopAlpha: 0.76,
      panelBotAlpha: 0.85,
      innerAlpha: 0.048,
      borderAlpha: 0.115,
      rimAlpha: 0.14,
    },
    ambient: {
      orbAlphaA: 0.15,
      orbAlphaB: 0.13,
      cornerAlpha: 0.10,
      dotAlpha: 0.034,
      refractionAlpha: 0.30,
    },
    tracks: {
      hues: [142, 302, 53, 18, 178, 134, 334, 268],
      chromaScale: 1.12,
      tintScale: 1.25,
    },
    meterHues: [142, 54, 20],
    swatches: ["#100a1e", "#1d1433", "#5cde51", "#ff8826"],
  },
  miku: {
    id: "miku",
    get label() { return tr("themes.miku"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "dark",
    neutral: {
      h: 216,
      c: 0.022,
      baseL: 0.175,
    },
    accent: {
      h: 188,
      c: 0.135,
      l: 0.765,
    },
    secondary: {
      h: 356,
      c: 0.205,
      l: 0.69,
    },
    ai: {
      h: 352,
      c: 0.195,
      l: 0.73,
    },
    light: {
      h: 192,
      c: 0.018,
    },
    glass: {
      blurPx: 22,
      saturatePct: 150,
      panelTopAlpha: 0.75,
      panelBotAlpha: 0.84,
      innerAlpha: 0.042,
      borderAlpha: 0.105,
      rimAlpha: 0.13,
    },
    ambient: {
      orbAlphaA: 0.14,
      orbAlphaB: 0.12,
      cornerAlpha: 0.095,
      dotAlpha: 0.030,
      refractionAlpha: 0.28,
    },
    tracks: {
      hues: [188, 242, 356, 162, 334, 52, 206, 286],
      chromaScale: 1.06,
      tintScale: 1.20,
    },
    meterHues: [162, 188, 352],
    swatches: ["#071316", "#112126", "#39c5bb", "#ff4d8d"],
  },
  day: {
    id: "day",
    get label() { return tr("themes.day"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "light",
    neutral: {
      h: 245,
      c: 0.012,
      baseL: 0.952,
    },
    accent: {
      h: 264,
      c: 0.21,
      l: 0.52,
    },
    secondary: {
      h: 290,
      c: 0.18,
      l: 0.56,
    },
    ai: {
      h: 220,
      c: 0.18,
      l: 0.54,
    },
    light: {
      h: 220,
      c: 0.005,
    },
    glass: {
      blurPx: 20,
      saturatePct: 135,
      panelTopAlpha: 0.80,
      panelBotAlpha: 0.89,
      innerAlpha: 0.78,
      borderAlpha: 0.085,
      rimAlpha: 0.60,
    },
    ambient: {
      orbAlphaA: 0.075,
      orbAlphaB: 0.06,
      cornerAlpha: 0.07,
      dotAlpha: 0.045,
      refractionAlpha: 0.35,
    },
    tracks: {
      hues: [276, 232, 304, 182, 254, 14, 48, 158],
      chromaScale: 1.0,
      tintScale: 1.08,
    },
    meterHues: [162, 215, 264],
    swatches: ["#eef2f8", "#ffffff", "#4f46e5", "#0284c7"],
  },
  codex: {
    id: "codex",
    get label() { return tr("themes.codex"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "light",
    neutral: {
      h: 85,
      c: 0.016,
      baseL: 0.916,
    },
    accent: {
      h: 36,
      c: 0.190,
      l: 0.525,
    },
    secondary: {
      h: 258,
      c: 0.165,
      l: 0.48,
    },
    ai: {
      h: 186,
      c: 0.125,
      l: 0.47,
    },
    light: {
      h: 85,
      c: 0.008,
    },
    glass: {
      blurPx: 18,
      saturatePct: 125,
      panelTopAlpha: 0.88,
      panelBotAlpha: 0.94,
      innerAlpha: 0.84,
      borderAlpha: 0.125,
      rimAlpha: 0.74,
    },
    ambient: {
      orbAlphaA: 0.055,
      orbAlphaB: 0.045,
      cornerAlpha: 0.05,
      dotAlpha: 0.065,
      refractionAlpha: 0.25,
    },
    tracks: {
      hues: [36, 258, 182, 54, 12, 148, 232, 322],
      chromaScale: 0.94,
      tintScale: 1.28,
    },
    meterHues: [158, 54, 32],
    swatches: ["#e8e3d8", "#f7f5f0", "#bb3200", "#1e56b8"],
  },
  frieren: {
    id: "frieren",
    get label() { return tr("themes.frieren"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "light",
    neutral: {
      h: 64,
      c: 0.024,
      baseL: 0.922,
    },
    accent: {
      h: 236,
      c: 0.145,
      l: 0.49,
    },
    secondary: {
      h: 352,
      c: 0.155,
      l: 0.53,
    },
    ai: {
      h: 54,
      c: 0.160,
      l: 0.50,
    },
    light: {
      h: 66,
      c: 0.010,
    },
    glass: {
      blurPx: 20,
      saturatePct: 135,
      panelTopAlpha: 0.86,
      panelBotAlpha: 0.92,
      innerAlpha: 0.80,
      borderAlpha: 0.115,
      rimAlpha: 0.68,
    },
    ambient: {
      orbAlphaA: 0.075,
      orbAlphaB: 0.065,
      cornerAlpha: 0.065,
      dotAlpha: 0.055,
      refractionAlpha: 0.28,
    },
    tracks: {
      hues: [232, 54, 352, 188, 266, 20, 158, 306],
      chromaScale: 0.92,
      tintScale: 1.24,
    },
    meterHues: [176, 232, 54],
    swatches: ["#f1e2d6", "#faf4ed", "#006894", "#bd5989"],
  },
  rhodes: {
    id: "rhodes",
    get label() { return tr("themes.rhodes"); },
    get subtitle() { return themeSubtitle(this.id); },
    polarity: "light",
    neutral: {
      h: 275,
      c: 0.0058,
      baseL: 0.9344,
      panelL: 0.9857,
    },
    accent: {
      h: 25,
      c: 0.2045,
      l: 0.569,
    },
    secondary: {
      h: 60,
      c: 0.166,
      l: 0.7325,
    },
    playhead: "secondary",
    signalRedL: 0.44,
    ai: {
      h: 44,
      c: 0.15,
      l: 0.49,
    },
    light: {
      h: 40,
      c: 0.008,
    },
    glass: {
      blurPx: 18,
      saturatePct: 115,
      panelTopAlpha: 0.88,
      panelBotAlpha: 0.94,
      innerAlpha: 0.84,
      borderAlpha: 0.13,
      rimAlpha: 0.76,
    },
    ambient: {
      orbAlphaA: 0.045,
      orbAlphaB: 0.035,
      cornerAlpha: 0.04,
      dotAlpha: 0.04,
      refractionAlpha: 0.24,
    },
    tracks: {
      hues: [25, 240, 338, 188, 265, 8, 52, 152],
      chromaScale: 0.96,
      tintScale: 1.18,
    },
    meterHues: [165, 215, 54],
    swatches: ["#e8e9ed", "#fafafc", "#d52b32", "#f28b18"],
  },
};

export const THEME_LIST: readonly ThemeSeed[] = [
  THEME_SEEDS.night,
  THEME_SEEDS.tokyo,
  THEME_SEEDS.eva01,
  THEME_SEEDS.miku,
  THEME_SEEDS.day,
  THEME_SEEDS.codex,
  THEME_SEEDS.frieren,
  THEME_SEEDS.rhodes,
];

export const DEFAULT_APPEARANCE: AppearancePrefs = {
  theme: "night",
  density: "standard",
  shape: "balanced",
  glow: "static",
  glass: true,
  reducedMotion: false,
  uiSize: 13,
  agentSize: 14,
  monoSize: 11,
  monoFont: "JetBrains Mono",
};
