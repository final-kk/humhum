/**
 * OKLCH perceptual color space math, sRGB gamut clamping, WCAG 2.1 & APCA Lc solvers.
 * Pure functions with zero DOM dependencies so tests and runtime share identical output.
 */

export interface OklchColor {
  /** Perceptual lightness in [0, 1] */
  l: number;
  /** Chroma >= 0 */
  c: number;
  /** Hue in degrees [0, 360) */
  h: number;
}

export interface RgbColor {
  /** sRGB channels in [0, 255] */
  r: number;
  g: number;
  b: number;
}

export type Polarity = "dark" | "light";

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function normalizeHue(hue: number): number {
  const mod = hue % 360;
  return mod < 0 ? mod + 360 : mod;
}

export function hueDistance(a: number, b: number): number {
  const diff = Math.abs(normalizeHue(a) - normalizeHue(b));
  return diff > 180 ? 360 - diff : diff;
}

function linearToSrgb(x: number): number {
  if (x <= 0) return 0;
  if (x >= 1) return 1;
  return x <= 0.0031308 ? 12.92 * x : 1.055 * Math.pow(x, 1 / 2.4) - 0.055;
}

function srgbToLinear(x: number): number {
  const v = clamp(x, 0, 1);
  return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
}

/** Convert OKLCH to unbounded linear sRGB */
function oklchToLinearRgbUnclamped(color: OklchColor): [number, number, number] {
  const l = clamp(color.l, 0, 1);
  const c = Math.max(0, color.c);
  const rad = (normalizeHue(color.h) * Math.PI) / 180;
  const a = c * Math.cos(rad);
  const b = c * Math.sin(rad);

  const l_ = l + 0.3963377774 * a + 0.2158037573 * b;
  const m_ = l - 0.1055613458 * a - 0.0638541728 * b;
  const s_ = l - 0.0894841775 * a - 1.2914855480 * b;

  const l3 = l_ * l_ * l_;
  const m3 = m_ * m_ * m_;
  const s3 = s_ * s_ * s_;

  const r = +4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
  const g = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
  const bl = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
  return [r, g, bl];
}

function inLinearSrgbGamut(rgb: [number, number, number]): boolean {
  const eps = -1e-6;
  const max = 1 + 1e-6;
  return (
    rgb[0] >= eps && rgb[0] <= max &&
    rgb[1] >= eps && rgb[1] <= max &&
    rgb[2] >= eps && rgb[2] <= max
  );
}

/** 18-step binary search gamut clamping preserving L and H */
export function clampOklchToSrgb(color: OklchColor): { oklch: OklchColor; rgb: RgbColor } {
  const l = clamp(color.l, 0, 1);
  const h = normalizeHue(color.h);
  const targetC = Math.max(0, color.c);

  const direct = oklchToLinearRgbUnclamped({ l, c: targetC, h });
  if (inLinearSrgbGamut(direct)) {
    return {
      oklch: { l, c: targetC, h },
      rgb: {
        r: Math.round(clamp(linearToSrgb(direct[0]), 0, 1) * 255),
        g: Math.round(clamp(linearToSrgb(direct[1]), 0, 1) * 255),
        b: Math.round(clamp(linearToSrgb(direct[2]), 0, 1) * 255),
      },
    };
  }

  let lo = 0;
  let hi = targetC;
  for (let i = 0; i < 18; i++) {
    const mid = (lo + hi) * 0.5;
    if (inLinearSrgbGamut(oklchToLinearRgbUnclamped({ l, c: mid, h }))) {
      lo = mid;
    } else {
      hi = mid;
    }
  }
  const clampedLin = oklchToLinearRgbUnclamped({ l, c: lo, h });
  return {
    oklch: { l, c: lo, h },
    rgb: {
      r: Math.round(clamp(linearToSrgb(clampedLin[0]), 0, 1) * 255),
      g: Math.round(clamp(linearToSrgb(clampedLin[1]), 0, 1) * 255),
      b: Math.round(clamp(linearToSrgb(clampedLin[2]), 0, 1) * 255),
    },
  };
}

export function oklchToRgb(color: OklchColor): RgbColor {
  return clampOklchToSrgb(color).rgb;
}

export function oklchToHex(color: OklchColor): string {
  const { r, g, b } = clampOklchToSrgb(color).rgb;
  return (
    "#" +
    r.toString(16).padStart(2, "0") +
    g.toString(16).padStart(2, "0") +
    b.toString(16).padStart(2, "0")
  );
}

export function oklchToRgba(color: OklchColor, alpha: number): string {
  const { r, g, b } = clampOklchToSrgb(color).rgb;
  const a = Number(clamp(alpha, 0, 1).toFixed(4));
  return `rgba(${r}, ${g}, ${b}, ${a})`;
}

export function hexToRgb(hex: string): RgbColor | null {
  const clean = hex.trim().replace(/^#/, "");
  if (/^[0-9a-f]{3}$/i.test(clean)) {
    return {
      r: parseInt(clean[0] + clean[0], 16),
      g: parseInt(clean[1] + clean[1], 16),
      b: parseInt(clean[2] + clean[2], 16),
    };
  }
  if (/^[0-9a-f]{6}$/i.test(clean)) {
    return {
      r: parseInt(clean.slice(0, 2), 16),
      g: parseInt(clean.slice(2, 4), 16),
      b: parseInt(clean.slice(4, 6), 16),
    };
  }
  return null;
}

export function rgbToOklch(rgb: RgbColor): OklchColor {
  const r = srgbToLinear(rgb.r / 255);
  const g = srgbToLinear(rgb.g / 255);
  const b = srgbToLinear(rgb.b / 255);

  const l_ = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m_ = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s_ = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);

  const L = 0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_;
  const a = 1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_;
  const bl = 0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_;

  const C = Math.hypot(a, bl);
  const H = C < 1e-5 ? 0 : normalizeHue((Math.atan2(bl, a) * 180) / Math.PI);
  return { l: clamp(L, 0, 1), c: C, h: H };
}

export function hexToOklch(hex: string): OklchColor | null {
  const rgb = hexToRgb(hex);
  return rgb ? rgbToOklch(rgb) : null;
}

export function relativeLuminance(rgb: RgbColor): number {
  const r = srgbToLinear(rgb.r / 255);
  const g = srgbToLinear(rgb.g / 255);
  const b = srgbToLinear(rgb.b / 255);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function wcagContrast(fg: RgbColor, bg: RgbColor): number {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  const bright = Math.max(l1, l2);
  const dark = Math.min(l1, l2);
  return (bright + 0.05) / (dark + 0.05);
}

/**
 * APCA-W3 (0.0.98G-4g) signed lightness contrast Lc in [-108, +106].
 * Positive when dark text on light bg, negative when light text on dark bg.
 */
export function apcaContrast(textRgb: RgbColor, bgRgb: RgbColor): number {
  const rT = Math.pow(clamp(textRgb.r / 255, 0, 1), 2.4);
  const gT = Math.pow(clamp(textRgb.g / 255, 0, 1), 2.4);
  const bT = Math.pow(clamp(textRgb.b / 255, 0, 1), 2.4);

  const rB = Math.pow(clamp(bgRgb.r / 255, 0, 1), 2.4);
  const gB = Math.pow(clamp(bgRgb.g / 255, 0, 1), 2.4);
  const bB = Math.pow(clamp(bgRgb.b / 255, 0, 1), 2.4);

  let yTxt = 0.2126729 * rT + 0.7151522 * gT + 0.0721750 * bT;
  let yBg = 0.2126729 * rB + 0.7151522 * gB + 0.0721750 * bB;

  const blkThrs = 0.022;
  const blkClmp = 1.414;
  if (yTxt < blkThrs) yTxt += Math.pow(blkThrs - yTxt, blkClmp);
  if (yBg < blkThrs) yBg += Math.pow(blkThrs - yBg, blkClmp);

  if (Math.abs(yBg - yTxt) < 0.0005) return 0;

  const scaleBoW = 1.14;
  const scaleWoB = 1.14;
  const loBoWoffset = 0.027;
  const loWoBoffset = 0.027;
  const loClip = 0.1;

  if (yBg > yTxt) {
    const sapc = (Math.pow(yBg, 0.56) - Math.pow(yTxt, 0.57)) * scaleBoW;
    return sapc < loClip ? 0 : (sapc - loBoWoffset) * 100;
  } else {
    const sapc = (Math.pow(yBg, 0.65) - Math.pow(yTxt, 0.62)) * scaleWoB;
    return sapc > -loClip ? 0 : (sapc + loWoBoffset) * 100;
  }
}

export function apcaAbs(textRgb: RgbColor, bgRgb: RgbColor): number {
  return Math.abs(apcaContrast(textRgb, bgRgb));
}

/**
 * Alpha-composite fg over opaque bg to evaluate effective contrast of translucent surfaces.
 */
export function compositeOver(fg: RgbColor, alpha: number, bg: RgbColor): RgbColor {
  const a = clamp(alpha, 0, 1);
  return {
    r: Math.round(fg.r * a + bg.r * (1 - a)),
    g: Math.round(fg.g * a + bg.g * (1 - a)),
    b: Math.round(fg.b * a + bg.b * (1 - a)),
  };
}

/**
 * Binary search an OKLCH lightness L that achieves |APCA Lc| >= targetLc against bgRgb.
 */
export function solveTextColor(
  bgRgb: RgbColor,
  targetLc: number,
  polarity: Polarity,
  hue: number,
  chroma: number,
  maxLightL = 0.92,
  minDarkL = 0.14
): { oklch: OklchColor; hex: string; lc: number } {
  const bgOklch = rgbToOklch(bgRgb);
  let lo: number;
  let hi: number;
  let bestL: number;

  if (polarity === "dark") {
    lo = Math.max(bgOklch.l + 0.05, 0.25);
    hi = maxLightL;
    bestL = hi;
    for (let i = 0; i < 20; i++) {
      const mid = (lo + hi) * 0.5;
      const rgb = oklchToRgb({ l: mid, c: chroma, h: hue });
      const lc = apcaAbs(rgb, bgRgb);
      if (lc >= targetLc) {
        bestL = mid;
        hi = mid;
      } else {
        lo = mid;
      }
    }
  } else {
    lo = minDarkL;
    hi = Math.min(bgOklch.l - 0.05, 0.85);
    bestL = lo;
    for (let i = 0; i < 20; i++) {
      const mid = (lo + hi) * 0.5;
      const rgb = oklchToRgb({ l: mid, c: chroma, h: hue });
      const lc = apcaAbs(rgb, bgRgb);
      if (lc >= targetLc) {
        bestL = mid;
        lo = mid;
      } else {
        hi = mid;
      }
    }
  }

  const finalOklch = clampOklchToSrgb({ l: bestL, c: chroma, h: hue });
  return {
    oklch: finalOklch.oklch,
    hex: oklchToHex(finalOklch.oklch),
    lc: apcaAbs(finalOklch.rgb, bgRgb),
  };
}

/**
 * Pick near-white or near-black foreground maximizing APCA + WCAG contrast over a surface.
 */
export function chooseOnColor(bgRgb: RgbColor, hue = 250): { hex: string; lc: number } {
  const lightCandidate = clampOklchToSrgb({ l: 0.985, c: 0.006, h: hue });
  const darkCandidate = clampOklchToSrgb({ l: 0.135, c: 0.014, h: hue });
  const lcLight = apcaAbs(lightCandidate.rgb, bgRgb);
  const wLight = wcagContrast(lightCandidate.rgb, bgRgb);
  const lcDark = apcaAbs(darkCandidate.rgb, bgRgb);
  const wDark = wcagContrast(darkCandidate.rgb, bgRgb);
  const scoreLight = (lcLight >= 60 && wLight >= 4.0 ? 1000 : 0) + lcLight;
  const scoreDark = (lcDark >= 60 && wDark >= 4.0 ? 1000 : 0) + lcDark;
  if (scoreLight >= scoreDark) {
    return { hex: oklchToHex(lightCandidate.oklch), lc: lcLight };
  }
  return { hex: oklchToHex(darkCandidate.oklch), lc: lcDark };
}
