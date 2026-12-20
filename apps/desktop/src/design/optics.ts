import {
  chooseOnColor,
  clamp,
  compositeOver,
  hexToOklch,
  normalizeHue,
  oklchToHex,
  oklchToRgb,
  oklchToRgba,
  solveTextColor,
  type OklchColor,
  type Polarity,
  type RgbColor,
} from "./oklch.ts";
import type { AppearancePrefs, ThemeSeed } from "./seeds.ts";

/**
 * Layer 2a: Bipolar Liquid Glass Optical Engine.
 * Night and Day use dedicated non-symmetric optical curves so neither polarity ever looks muddy or washed out.
 */

export interface OpticsDerived {
  cssVars: Record<string, string>;
  polarity: Polarity;
  meterColors: {
    low: string;
    mid: string;
    high: string;
    hot: string;
    clip: string;
    track: string;
    peak: string;
  };
  pianoColors: {
    whiteRow: string;
    blackRow: string;
    whiteKey: string;
    blackKey: string;
    scaleHighlight: string;
    playhead: string;
  };
  metrics: {
    shellRgb: RgbColor;
    panelEffectiveRgb: RgbColor;
    dawTextLc: [number, number, number, number];
    agentTextLc: [number, number, number, number];
    elevationLightness: number[];
    onAccentLc: number;
  };
}

function resolveHues(seed: ThemeSeed, prefs: AppearancePrefs) {
  const neutralH = normalizeHue(prefs.neutralHue ?? seed.neutral.h);
  const accentH = normalizeHue(prefs.accentHue ?? seed.accent.h);
  const hueDelta = accentH - seed.accent.h;
  const secondaryH = normalizeHue(seed.secondary.h + hueDelta);
  const aiH = normalizeHue(seed.ai.h + hueDelta * 0.5);
  const lightH = normalizeHue(seed.light.h + hueDelta * 0.25);
  return { neutralH, accentH, secondaryH, aiH, lightH };
}

function deriveSignals(seed: ThemeSeed, panelEffectiveRgb: RgbColor) {
  const isDark = seed.polarity === "dark";
  // A red primary accent needs a darker signal for recording and clipping.
  const recL = seed.signalRedL ?? (isDark ? 0.65 : 0.54);
  const specs = {
    rec: { h: 22, c: isDark ? 0.20 : 0.21, l: recL },
    solo: { h: 82, c: isDark ? 0.16 : 0.16, l: isDark ? 0.77 : 0.57 },
    // Mute uses cool slate-blue, strictly separated from Rec red (>= 150 deg away)
    mute: { h: 235, c: isDark ? 0.085 : 0.09, l: isDark ? 0.68 : 0.50 },
    arm: { h: 52, c: isDark ? 0.18 : 0.18, l: isDark ? 0.72 : 0.55 },
    run: { h: 158, c: isDark ? 0.16 : 0.17, l: isDark ? 0.72 : 0.52 },
    warn: { h: 68, c: isDark ? 0.17 : 0.17, l: isDark ? 0.76 : 0.54 },
    danger: { h: 18, c: 0.20, l: recL - (isDark ? 0.01 : 0.02) },
  };

  const out: Record<string, string> = {};
  for (const [name, col] of Object.entries(specs)) {
    const hex = oklchToHex(col);
    const tint = oklchToRgba(col, isDark ? 0.18 : 0.12);
    const border = oklchToRgba(col, isDark ? 0.42 : 0.34);
    const glow = oklchToRgba(col, isDark ? 0.36 : 0.18);
    const fg = chooseOnColor(compositeOver(oklchToRgb(col), isDark ? 0.75 : 0.85, panelEffectiveRgb)).hex;
    out[`--sig-${name}`] = hex;
    out[`--sig-${name}-tint`] = tint;
    out[`--sig-${name}-border`] = border;
    out[`--sig-${name}-glow`] = glow;
    out[`--sig-${name}-fg`] = fg;
  }

  // Meter palette: Theme-reactive Low -> Mid -> High -> Amber -> Red
  const [mLowH, mMidH, mHighH] = seed.meterHues;
  const meterLow = oklchToHex({ l: isDark ? 0.74 : 0.58, c: 0.16, h: mLowH });
  const meterMid = oklchToHex({ l: isDark ? 0.73 : 0.58, c: 0.15, h: mMidH });
  const meterHigh = oklchToHex({ l: isDark ? 0.68 : 0.54, c: 0.18, h: mHighH });
  const meterHot = oklchToHex({ l: isDark ? 0.77 : 0.62, c: 0.16, h: 78 });
  const meterClip = oklchToHex({ l: isDark ? 0.64 : recL, c: 0.21, h: 22 });

  return { out, meterLow, meterMid, meterHigh, meterHot, meterClip };
}

function buildSharedAccentAndText(
  seed: ThemeSeed,
  prefs: AppearancePrefs,
  hues: ReturnType<typeof resolveHues>,
  panelEffectiveRgb: RgbColor,
  shadowBaseRgb: OklchColor
) {
  const isDark = seed.polarity === "dark";
  const { neutralH, accentH, secondaryH, aiH, lightH } = hues;

  const accentOklch: OklchColor = { l: seed.accent.l, c: seed.accent.c, h: accentH };
  const accentHoverOklch: OklchColor = {
    l: clamp(seed.accent.l + (isDark ? 0.05 : -0.05), 0.25, 0.85),
    c: seed.accent.c,
    h: accentH,
  };
  const accentPressedOklch: OklchColor = {
    l: clamp(seed.accent.l + (isDark ? -0.05 : -0.09), 0.22, 0.82),
    c: seed.accent.c * 0.92,
    h: accentH,
  };
  const accentDeepOklch: OklchColor = {
    l: clamp(seed.accent.l - 0.06, 0.24, 0.75),
    c: seed.accent.c * 1.04,
    h: normalizeHue(accentH + 4),
  };

  const secondaryOklch: OklchColor = { l: seed.secondary.l, c: seed.secondary.c, h: secondaryH };
  const aiOklch: OklchColor = { l: seed.ai.l, c: seed.ai.c, h: aiH };
  const playhead = (prefs.playhead ? hexToOklch(prefs.playhead) : null)
    ?? (seed.playhead === "secondary" ? secondaryOklch : null);

  const accentHex = oklchToHex(accentOklch);
  const accentRgb = oklchToRgb(accentOklch);
  const onAccent = chooseOnColor(accentRgb, accentH);

  // APCA-solved text hierarchy
  const dawTargets: [number, number, number, number] = [90, 72, 58, 40];
  const agentTargets: [number, number, number, number] = [88, 70, 56, 40];
  const textChroma = isDark ? 0.012 : 0.014;
  const maxDarkTextL = isDark ? 0.92 : 0.96;

  const dawSolved = dawTargets.map((lc, idx) =>
    solveTextColor(panelEffectiveRgb, lc, seed.polarity, neutralH, idx === 0 ? textChroma * 0.6 : textChroma, maxDarkTextL, 0.14)
  );
  const agentSolved = agentTargets.map((lc, idx) =>
    solveTextColor(panelEffectiveRgb, lc, seed.polarity, neutralH, idx === 0 ? textChroma * 0.5 : textChroma, maxDarkTextL, 0.15)
  );

  const refA = oklchToRgba({ l: isDark ? 0.74 : 0.58, c: 0.16, h: aiH }, seed.ambient.refractionAlpha * 0.64);
  const refCenter = oklchToRgba({ l: isDark ? 0.90 : 0.72, c: 0.06, h: lightH }, seed.ambient.refractionAlpha);
  const refB = oklchToRgba({ l: isDark ? 0.72 : 0.58, c: 0.15, h: secondaryH }, seed.ambient.refractionAlpha * 0.64);
  const composerRefractionBg = `linear-gradient(90deg, transparent 0%, ${refA} 28%, ${refCenter} 50%, ${refB} 72%, transparent 100%)`;

  const shadowAlphaContact = isDark ? 0.48 : 0.06;
  const shadowAlphaAmbient = isDark ? 0.34 : 0.045;

  const vars: Record<string, string> = {
    "--text-1": dawSolved[0].hex,
    "--text-2": dawSolved[1].hex,
    "--text-3": dawSolved[2].hex,
    "--text-4": dawSolved[3].hex,

    "--agent-text-1": agentSolved[0].hex,
    "--agent-text-2": agentSolved[1].hex,
    "--agent-text-3": agentSolved[2].hex,
    "--agent-text-4": agentSolved[3].hex,

    "--accent": accentHex,
    "--accent-hover": oklchToHex(accentHoverOklch),
    "--accent-pressed": oklchToHex(accentPressedOklch),
    "--accent-fg": onAccent.hex,
    "--accent-tint-1": oklchToRgba(accentOklch, isDark ? 0.08 : 0.06),
    "--accent-tint-2": oklchToRgba(accentOklch, isDark ? 0.15 : 0.10),
    "--accent-tint-3": oklchToRgba(accentOklch, isDark ? 0.24 : 0.16),
    "--accent-tint-4": oklchToRgba(accentOklch, isDark ? 0.34 : 0.24),
    "--accent-border": oklchToRgba(accentOklch, isDark ? 0.42 : 0.32),
    "--accent-glow": oklchToRgba(accentOklch, isDark ? 0.42 : 0.20),
    "--cta-gradient": `linear-gradient(135deg, ${accentHex}, ${oklchToHex(accentDeepOklch)})`,
    "--cta-shadow": `0 2px 14px ${oklchToRgba(accentOklch, isDark ? 0.40 : 0.22)}`,

    "--secondary": oklchToHex(secondaryOklch),
    "--secondary-tint": oklchToRgba(secondaryOklch, isDark ? 0.16 : 0.10),
    "--secondary-border": oklchToRgba(secondaryOklch, isDark ? 0.38 : 0.28),

    "--ai-accent": oklchToHex(aiOklch),
    "--ai-tint": oklchToRgba(aiOklch, isDark ? 0.14 : 0.09),
    "--ai-border": oklchToRgba(aiOklch, isDark ? 0.38 : 0.28),
    "--ai-glow": oklchToRgba(aiOklch, isDark ? 0.32 : 0.16),

    "--composer-refraction-bg": composerRefractionBg,
    "--shadow-popover": `0 12px 32px -6px ${oklchToRgba(shadowBaseRgb, shadowAlphaContact)}, 0 4px 12px -2px ${oklchToRgba(shadowBaseRgb, shadowAlphaAmbient)}`,
    "--shadow-window": `0 22px 52px -10px ${oklchToRgba(shadowBaseRgb, shadowAlphaContact * 1.2)}, 0 8px 20px -4px ${oklchToRgba(shadowBaseRgb, shadowAlphaAmbient)}`,
    "--shadow-window-active": `0 26px 60px -10px ${oklchToRgba(shadowBaseRgb, shadowAlphaContact * 1.35)}, 0 0 0 1px ${oklchToRgba(accentOklch, 0.34)}`,

    "--playhead-color": oklchToHex(playhead ?? { l: isDark ? 0.72 : 0.54, c: 0.18, h: accentH }),
    "--playhead-glow": oklchToRgba(playhead ?? { l: isDark ? 0.74 : 0.55, c: 0.18, h: accentH }, isDark ? 0.85 : 0.45),
    "--composer-blur": `${prefs.glass ? Math.round(seed.glass.blurPx * 0.85) : 0}px`,
  };

  return {
    vars,
    dawLc: dawSolved.map((s) => s.lc) as [number, number, number, number],
    agentLc: agentSolved.map((s) => s.lc) as [number, number, number, number],
    onAccentLc: onAccent.lc,
    accentOklch,
    aiOklch,
    secondaryOklch,
  };
}

export function deriveNightOptics(seed: ThemeSeed, prefs: AppearancePrefs): OpticsDerived {
  const hues = resolveHues(seed, prefs);
  const { neutralH, accentH, secondaryH, aiH, lightH } = hues;
  const nC = seed.neutral.c;

  // Elevation lightness ladder e in [-1..4]
  const lLevels = [-1, 0, 1, 2, 3, 4].map((e) => clamp(seed.neutral.baseL + e * 0.034, 0.075, 0.42));

  const shellOklch: OklchColor = { l: lLevels[1], c: nC * 0.85, h: neutralH };
  const wellOklch: OklchColor = { l: lLevels[0], c: nC * 0.80, h: neutralH };
  const panelBotOklch: OklchColor = { l: lLevels[2] + 0.012, c: nC * 1.0, h: neutralH };
  const panelTopOklch: OklchColor = { l: lLevels[3] + 0.020, c: nC * 1.08, h: neutralH };
  const popoverOklch: OklchColor = { l: lLevels[4] + 0.016, c: nC * 0.95, h: neutralH };
  const modalOklch: OklchColor = { l: lLevels[5], c: nC * 0.90, h: neutralH };

  const shellRgb = oklchToRgb(shellOklch);
  const panelMidRgb = oklchToRgb({
    l: (panelTopOklch.l + panelBotOklch.l) * 0.5,
    c: (panelTopOklch.c + panelBotOklch.c) * 0.5,
    h: neutralH,
  });
  const panelEffectiveRgb = compositeOver(panelMidRgb, (seed.glass.panelTopAlpha + seed.glass.panelBotAlpha) * 0.5, shellRgb);

  const shadowBase: OklchColor = { l: 0.04, c: 0.01, h: normalizeHue(lightH + 180) };

  const orbA = oklchToRgba({ l: 0.55, c: 0.14, h: accentH }, seed.ambient.orbAlphaA);
  const orbB = oklchToRgba({ l: 0.54, c: 0.13, h: secondaryH }, seed.ambient.orbAlphaB);
  const orbMid = oklchToRgba({ l: 0.27, c: 0.05, h: neutralH }, 0.38);
  const dotCol = oklchToRgba({ l: 0.98, c: 0, h: 0 }, seed.ambient.dotAlpha);
  const shellHex = oklchToHex(shellOklch);

  const backdropAmbient = [
    `radial-gradient(${dotCol} 1px, transparent 0)`,
    `radial-gradient(circle at 18% 22%, ${orbA}, transparent 42%)`,
    `radial-gradient(circle at 82% 78%, ${orbB}, transparent 46%)`,
    `radial-gradient(circle at 50% 50%, ${orbMid}, ${shellHex} 86%)`,
  ].join(", ");

  const cornerA = oklchToRgba({ l: 0.58, c: 0.15, h: aiH }, seed.ambient.cornerAlpha);
  const cornerB = oklchToRgba({ l: 0.56, c: 0.14, h: secondaryH }, seed.ambient.cornerAlpha * 0.88);
  const cornerSoftA = oklchToRgba({ l: 0.54, c: 0.12, h: accentH }, seed.ambient.cornerAlpha * 0.46);
  const cornerSoftB = oklchToRgba({ l: 0.52, c: 0.11, h: secondaryH }, seed.ambient.cornerAlpha * 0.46);
  const ambientCornerGlow = [
    `radial-gradient(520px circle at 0% 100%, ${cornerA}, transparent 68%)`,
    `radial-gradient(520px circle at 100% 100%, ${cornerB}, transparent 68%)`,
    `radial-gradient(380px circle at 0% 0%, ${cornerSoftA}, transparent 65%)`,
    `radial-gradient(380px circle at 100% 0%, ${cornerSoftB}, transparent 65%)`,
  ].join(", ");

  const composerGlowOverlay = [
    `radial-gradient(280px circle at 10% 100%, ${oklchToRgba({ l: 0.62, c: 0.13, h: aiH }, seed.ambient.cornerAlpha * 0.65)}, transparent 72%)`,
    `radial-gradient(280px circle at 90% 100%, ${oklchToRgba({ l: 0.58, c: 0.12, h: secondaryH }, seed.ambient.cornerAlpha * 0.55)}, transparent 72%)`,
  ].join(", ");

  const glassEnabled = prefs.glass;
  const topA = glassEnabled ? seed.glass.panelTopAlpha : 0.96;
  const botA = glassEnabled ? seed.glass.panelBotAlpha : 0.98;
  const panelBg = `linear-gradient(180deg, ${oklchToRgba(panelTopOklch, topA)} 0%, ${oklchToRgba(panelBotOklch, botA)} 100%)`;

  const shared = buildSharedAccentAndText(seed, prefs, hues, panelEffectiveRgb, shadowBase);
  const signals = deriveSignals(seed, panelEffectiveRgb);

  const rimColor = oklchToRgba({ l: 0.98, c: seed.light.c, h: lightH }, seed.glass.rimAlpha);
  const borderColor = oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, seed.glass.borderAlpha);
  const borderStrong = oklchToRgba({ l: 0.98, c: 0.015, h: neutralH }, seed.glass.borderAlpha * 1.65);

  const innerBg = oklchToRgba({ l: 0.98, c: 0.005, h: neutralH }, seed.glass.innerAlpha);
  const innerHoverBg = oklchToRgba({ l: 0.98, c: 0.008, h: neutralH }, seed.glass.innerAlpha * 1.75);
  const innerBorder = oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.055);
  const innerHoverBorder = oklchToRgba({ l: 0.98, c: 0.012, h: neutralH }, 0.13);

  const wellBg = oklchToRgba(wellOklch, 0.72);
  const meterTrack = oklchToRgba({ l: 0.98, c: 0, h: 0 }, 0.07);

  const cssVars: Record<string, string> = {
    ...shared.vars,
    ...signals.out,
    "--shell-bg": shellHex,
    "--backdrop-ambient": backdropAmbient,
    "--ambient-corner-glow": ambientCornerGlow,
    "--surface-well": wellBg,
    "--surface-well-solid": oklchToHex(wellOklch),
    "--surface-hover": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.075),
    "--surface-active": oklchToRgba(shared.accentOklch, 0.14),

    "--panel-bg": panelBg,
    "--panel-bg-solid": oklchToHex(panelBotOklch),
    "--panel-blur": glassEnabled ? `${seed.glass.blurPx}px` : "0px",
    "--panel-saturate": glassEnabled ? `${seed.glass.saturatePct}%` : "100%",
    "--panel-border": borderColor,
    "--panel-border-strong": borderStrong,
    "--panel-rim": `inset 0 1px 0 0 ${rimColor}`,
    "--panel-shadow": `0 8px 24px -6px ${oklchToRgba(shadowBase, 0.55)}`,

    "--inner-card-bg": innerBg,
    "--inner-card-hover-bg": innerHoverBg,
    "--inner-card-active-bg": oklchToRgba(shared.accentOklch, 0.08),
    "--inner-card-border": innerBorder,
    "--inner-card-hover-border": innerHoverBorder,
    "--inner-card-active-ring": oklchToRgba(shared.accentOklch, 0.44),

    "--popover-bg": oklchToRgba(popoverOklch, glassEnabled ? 0.97 : 0.99),
    "--modal-bg": oklchToRgba(modalOklch, glassEnabled ? 0.92 : 0.98),
    "--scrim-bg": oklchToRgba(shadowBase, 0.56),

    "--ghost-hover-bg": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.065),
    "--soft-bg": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.055),
    "--soft-hover-bg": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.11),
    "--soft-border": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.085),
    "--pill-group-bg": oklchToRgba(wellOklch, 0.65),

    "--composer-bg": `linear-gradient(180deg, ${oklchToRgba({ l: clamp(lLevels[2] + 0.02, 0.18, 0.30), c: nC * 0.90, h: neutralH }, 0.72)} 0%, ${oklchToRgba({ l: clamp(lLevels[1] + 0.02, 0.15, 0.25), c: nC * 0.85, h: neutralH }, 0.84)} 100%)`,
    "--composer-border": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.075),
    "--composer-focus-border": oklchToRgba({ l: 0.72, c: 0.13, h: aiH }, 0.30),
    "--composer-focus-border-peak": oklchToRgba({ l: 0.76, c: 0.15, h: aiH }, 0.52),
    "--composer-focus-shadow": `0 0 0 1px ${oklchToRgba({ l: 0.72, c: 0.13, h: aiH }, 0.10)}, 0 4px 18px -6px ${oklchToRgba(shared.accentOklch, 0.14)}`,
    "--composer-focus-shadow-peak": `0 0 0 1px ${oklchToRgba({ l: 0.76, c: 0.15, h: aiH }, 0.24)}, 0 6px 26px -4px ${oklchToRgba(shared.accentOklch, 0.28)}`,
    "--composer-glow-overlay": composerGlowOverlay,

    "--grid-bar": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.09),
    "--grid-beat": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.04),
    "--grid-sub": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.02),
    "--piano-white-row": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.032),
    "--piano-black-row": oklchToRgba(shadowBase, 0.34),
    "--piano-white-key": oklchToHex({ l: clamp(lLevels[3] + 0.04, 0.26, 0.35), c: nC * 0.85, h: neutralH }),
    "--piano-black-key": oklchToHex({ l: clamp(lLevels[0] + 0.03, 0.135, 0.20), c: nC * 0.85, h: neutralH }),
    "--piano-white-key-fg": oklchToHex({ l: 0.88, c: 0.01, h: neutralH }),
    "--piano-black-key-fg": oklchToHex({ l: 0.76, c: 0.012, h: neutralH }),
    "--piano-scale-highlight": oklchToRgba(shared.accentOklch, 0.095),

    "--meter-low": signals.meterLow,
    "--meter-mid": signals.meterMid,
    "--meter-high": signals.meterHigh,
    "--meter-hot": signals.meterHot,
    "--meter-clip": signals.meterClip,
    "--meter-track": meterTrack,

    "--slider-track": oklchToRgba({ l: 0.98, c: 0, h: 0 }, 0.11),
    "--slider-thumb-bg": oklchToHex({ l: 0.92, c: 0.03, h: accentH }),
    "--slider-thumb-border": oklchToHex(shared.accentOklch),
    "--slider-thumb-glow": oklchToRgba(shared.accentOklch, 0.52),

    "--scrollbar-thumb": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.13),
    "--scrollbar-thumb-hover": oklchToRgba({ l: 0.98, c: 0.01, h: neutralH }, 0.26),
  };

  return {
    cssVars,
    polarity: "dark",
    meterColors: {
      low: signals.meterLow,
      mid: signals.meterMid,
      high: signals.meterHigh,
      hot: signals.meterHot,
      clip: signals.meterClip,
      track: meterTrack,
      peak: oklchToHex({ l: 0.94, c: 0.02, h: lightH }),
    },
    pianoColors: {
      whiteRow: cssVars["--piano-white-row"],
      blackRow: cssVars["--piano-black-row"],
      whiteKey: cssVars["--piano-white-key"],
      blackKey: cssVars["--piano-black-key"],
      scaleHighlight: cssVars["--piano-scale-highlight"],
      playhead: cssVars["--playhead-color"],
    },
    metrics: {
      shellRgb,
      panelEffectiveRgb,
      dawTextLc: shared.dawLc,
      agentTextLc: shared.agentLc,
      elevationLightness: lLevels,
      onAccentLc: shared.onAccentLc,
    },
  };
}

export function deriveDayOptics(seed: ThemeSeed, prefs: AppearancePrefs): OpticsDerived {
  const hues = resolveHues(seed, prefs);
  const { neutralH, accentH, secondaryH, aiH } = hues;
  const nC = seed.neutral.c;

  // Light polarity uses architectural depth separation between recessed frame/wells and lifted islands
  const bL = seed.neutral.baseL;
  const panelL = seed.neutral.panelL ?? bL + (1 - bL) * 0.56;
  // Keep the relative spacing of raised surfaces even for near-white panels.
  const step = (1 - panelL) / 11;
  const lLevels = [
    clamp(bL - 0.028, 0.84, 0.945),
    bL,
    panelL,
    1 - 7 * step,
    1 - 4 * step,
    1 - 2 * step,
  ];

  const shellOklch: OklchColor = { l: lLevels[1], c: nC * 0.95, h: neutralH };
  const wellOklch: OklchColor = { l: lLevels[0], c: nC * 1.08, h: neutralH };
  const panelBotOklch: OklchColor = { l: lLevels[2], c: nC * 0.52, h: neutralH };
  const panelTopOklch: OklchColor = { l: lLevels[3], c: nC * 0.38, h: neutralH };
  const popoverOklch: OklchColor = { l: lLevels[4], c: nC * 0.28, h: neutralH };
  const modalOklch: OklchColor = { l: lLevels[5], c: nC * 0.22, h: neutralH };

  const shellRgb = oklchToRgb(shellOklch);
  const panelMidRgb = oklchToRgb({
    l: (panelTopOklch.l + panelBotOklch.l) * 0.5,
    c: (panelTopOklch.c + panelBotOklch.c) * 0.5,
    h: neutralH,
  });
  const panelEffectiveRgb = compositeOver(panelMidRgb, (seed.glass.panelTopAlpha + seed.glass.panelBotAlpha) * 0.5, shellRgb);

  const shadowBase: OklchColor = { l: 0.22, c: 0.025, h: normalizeHue(neutralH + 10) };

  const orbA = oklchToRgba({ l: 0.72, c: 0.14, h: accentH }, seed.ambient.orbAlphaA);
  const orbB = oklchToRgba({ l: 0.74, c: 0.12, h: secondaryH }, seed.ambient.orbAlphaB);
  const dotCol = oklchToRgba({ l: 0.32, c: 0.02, h: neutralH }, seed.ambient.dotAlpha);
  const shellHex = oklchToHex(shellOklch);

  const backdropAmbient = [
    `radial-gradient(${dotCol} 1px, transparent 0)`,
    `radial-gradient(circle at 18% 22%, ${orbA}, transparent 42%)`,
    `radial-gradient(circle at 82% 78%, ${orbB}, transparent 46%)`,
    `linear-gradient(180deg, ${shellHex} 0%, ${oklchToHex({
      l: clamp(bL - 0.024, 0.86, 0.95),
      c: clamp(nC * 1.15, 0.010, 0.030),
      h: neutralH,
    })} 100%)`,
  ].join(", ");

  const cornerA = oklchToRgba({ l: 0.72, c: 0.13, h: aiH }, seed.ambient.cornerAlpha);
  const cornerB = oklchToRgba({ l: 0.72, c: 0.12, h: secondaryH }, seed.ambient.cornerAlpha * 0.85);
  const ambientCornerGlow = [
    `radial-gradient(500px circle at 0% 100%, ${cornerA}, transparent 68%)`,
    `radial-gradient(500px circle at 100% 100%, ${cornerB}, transparent 68%)`,
  ].join(", ");

  const composerGlowOverlay = [
    `radial-gradient(280px circle at 10% 100%, ${oklchToRgba({ l: 0.72, c: 0.12, h: aiH }, seed.ambient.cornerAlpha * 0.55)}, transparent 72%)`,
    `radial-gradient(280px circle at 90% 100%, ${oklchToRgba({ l: 0.72, c: 0.11, h: secondaryH }, seed.ambient.cornerAlpha * 0.50)}, transparent 72%)`,
  ].join(", ");

  const glassEnabled = prefs.glass;
  const topA = glassEnabled ? seed.glass.panelTopAlpha : 0.97;
  const botA = glassEnabled ? seed.glass.panelBotAlpha : 0.99;
  const panelBg = `linear-gradient(180deg, ${oklchToRgba(panelTopOklch, topA)} 0%, ${oklchToRgba(panelBotOklch, botA)} 100%)`;

  const shared = buildSharedAccentAndText(seed, prefs, hues, panelEffectiveRgb, shadowBase);
  const signals = deriveSignals(seed, panelEffectiveRgb);

  const rimColor = oklchToRgba({ l: 1, c: 0, h: 0 }, seed.glass.rimAlpha);
  const borderColor = oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, seed.glass.borderAlpha);
  const borderStrong = oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, seed.glass.borderAlpha * 1.65);

  const innerBg = oklchToRgba({ l: clamp(lLevels[4], 0.96, 0.996), c: nC * 0.24, h: neutralH }, seed.glass.innerAlpha);
  const innerHoverBg = oklchToRgba({ l: clamp(lLevels[5], 0.97, 0.999), c: nC * 0.16, h: neutralH }, 0.94);
  const innerBorder = oklchToRgba({ l: 0.26, c: 0.02, h: neutralH }, Math.max(0.068, seed.glass.borderAlpha * 0.82));
  const innerHoverBorder = oklchToRgba({ l: 0.28, c: 0.025, h: neutralH }, 0.16);

  const wellBg = oklchToRgba(wellOklch, 0.88);
  const meterTrack = oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.08);

  const cssVars: Record<string, string> = {
    ...shared.vars,
    ...signals.out,
    "--shell-bg": shellHex,
    "--backdrop-ambient": backdropAmbient,
    "--ambient-corner-glow": ambientCornerGlow,
    "--surface-well": wellBg,
    "--surface-well-solid": oklchToHex(wellOklch),
    "--surface-hover": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.055),
    "--surface-active": oklchToRgba(shared.accentOklch, 0.10),

    "--panel-bg": panelBg,
    "--panel-bg-solid": oklchToHex(panelBotOklch),
    "--panel-blur": glassEnabled ? `${seed.glass.blurPx}px` : "0px",
    "--panel-saturate": glassEnabled ? `${seed.glass.saturatePct}%` : "100%",
    "--panel-border": borderColor,
    "--panel-border-strong": borderStrong,
    "--panel-rim": `inset 0 1px 0 0 ${rimColor}`,
    "--panel-shadow": `0 6px 20px -4px ${oklchToRgba(shadowBase, 0.075)}, 0 1px 3px ${oklchToRgba(shadowBase, 0.04)}`,

    "--inner-card-bg": innerBg,
    "--inner-card-hover-bg": innerHoverBg,
    "--inner-card-active-bg": oklchToRgba(shared.accentOklch, 0.06),
    "--inner-card-border": innerBorder,
    "--inner-card-hover-border": innerHoverBorder,
    "--inner-card-active-ring": oklchToRgba(shared.accentOklch, 0.36),

    "--popover-bg": oklchToRgba(popoverOklch, glassEnabled ? 0.98 : 0.99),
    "--modal-bg": oklchToRgba(modalOklch, glassEnabled ? 0.96 : 0.99),
    "--scrim-bg": oklchToRgba(shadowBase, 0.28),

    "--ghost-hover-bg": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.055),
    "--soft-bg": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.045),
    "--soft-hover-bg": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.085),
    "--soft-border": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.08),
    "--pill-group-bg": oklchToRgba(wellOklch, 0.85),

    // Crisp translucent composer carrying subtle theme tint in Light mode
    "--composer-bg": `linear-gradient(180deg, ${oklchToRgba({ l: clamp(lLevels[4] + 0.01, 0.96, 0.997), c: clamp(nC * 0.22, 0.002, 0.008), h: neutralH }, 0.92)} 0%, ${oklchToRgba({ l: clamp(lLevels[3] + 0.005, 0.94, 0.988), c: clamp(nC * 0.35, 0.004, 0.012), h: neutralH }, 0.96)} 100%)`,
    "--composer-border": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, Math.max(0.085, seed.glass.borderAlpha)),
    "--composer-focus-border": oklchToRgba(shared.accentOklch, 0.30),
    "--composer-focus-border-peak": oklchToRgba(shared.accentOklch, 0.50),
    "--composer-focus-shadow": `0 0 0 1px ${oklchToRgba(shared.accentOklch, 0.08)}, 0 4px 16px -6px ${oklchToRgba(shared.accentOklch, 0.10)}`,
    "--composer-focus-shadow-peak": `0 0 0 1px ${oklchToRgba(shared.accentOklch, 0.18)}, 0 6px 24px -4px ${oklchToRgba(shared.accentOklch, 0.20)}`,
    "--composer-glow-overlay": composerGlowOverlay,

    "--grid-bar": oklchToRgba({ l: 0.26, c: 0.02, h: neutralH }, 0.13),
    "--grid-beat": oklchToRgba({ l: 0.26, c: 0.02, h: neutralH }, 0.06),
    "--grid-sub": oklchToRgba({ l: 0.26, c: 0.02, h: neutralH }, 0.03),
    "--piano-white-row": oklchToRgba({ l: lLevels[4], c: nC * 0.25, h: neutralH }, 0.82),
    "--piano-black-row": oklchToRgba({ l: clamp(lLevels[0] - 0.03, 0.80, 0.91), c: nC * 0.95, h: neutralH }, 0.45),
    "--piano-white-key": oklchToHex({ l: 0.99, c: 0.003, h: neutralH }),
    "--piano-black-key": oklchToHex({ l: 0.32, c: 0.024, h: neutralH }),
    "--piano-white-key-fg": oklchToHex({ l: 0.28, c: 0.02, h: neutralH }),
    "--piano-black-key-fg": oklchToHex({ l: 0.96, c: 0.006, h: neutralH }),
    "--piano-scale-highlight": oklchToRgba(shared.accentOklch, 0.075),

    "--meter-low": signals.meterLow,
    "--meter-mid": signals.meterMid,
    "--meter-high": signals.meterHigh,
    "--meter-hot": signals.meterHot,
    "--meter-clip": signals.meterClip,
    "--meter-track": meterTrack,

    "--slider-track": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.12),
    "--slider-thumb-bg": oklchToHex({ l: 0.99, c: 0.004, h: accentH }),
    "--slider-thumb-border": oklchToHex(shared.accentOklch),
    "--slider-thumb-glow": oklchToRgba(shared.accentOklch, 0.26),

    "--scrollbar-thumb": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.16),
    "--scrollbar-thumb-hover": oklchToRgba({ l: 0.28, c: 0.02, h: neutralH }, 0.30),
  };

  return {
    cssVars,
    polarity: "light",
    meterColors: {
      low: signals.meterLow,
      mid: signals.meterMid,
      high: signals.meterHigh,
      hot: signals.meterHot,
      clip: signals.meterClip,
      track: meterTrack,
      peak: oklchToHex({ l: 0.32, c: 0.03, h: neutralH }),
    },
    pianoColors: {
      whiteRow: cssVars["--piano-white-row"],
      blackRow: cssVars["--piano-black-row"],
      whiteKey: cssVars["--piano-white-key"],
      blackKey: cssVars["--piano-black-key"],
      scaleHighlight: cssVars["--piano-scale-highlight"],
      playhead: cssVars["--playhead-color"],
    },
    metrics: {
      shellRgb,
      panelEffectiveRgb,
      dawTextLc: shared.dawLc,
      agentTextLc: shared.agentLc,
      elevationLightness: lLevels,
      onAccentLc: shared.onAccentLc,
    },
  };
}
