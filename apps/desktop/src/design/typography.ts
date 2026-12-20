import { clamp, type Polarity } from "./oklch.ts";
import type { AppearancePrefs } from "./seeds.ts";

/**
 * Layer 2c: Dual-domain Typography Rules (DAW integer px + Agent reading scale).
 * Dark polarity applies optical weight compensation (-25) to offset halation on dark glass.
 */

export interface TypographyDerived {
  cssVars: Record<string, string>;
  metrics: {
    dawSizes: [number, number, number, number, number];
    monoSize: number;
    agentBase: number;
  };
}

export function deriveTypography(prefs: AppearancePrefs, polarity: Polarity): TypographyDerived {
  const uiBase = clamp(Math.round(prefs.uiSize), 11, 16);
  const daw2xs = clamp(Math.round(uiBase * 0.77), 10, 12);
  const dawXs = clamp(Math.round(uiBase * 0.85), 11, 13);
  const dawSm = clamp(Math.round(uiBase * 0.92), 12, 14);
  const dawMd = uiBase;
  const dawLg = clamp(uiBase + 1, 13, 18);

  const monoSize = clamp(Math.round(prefs.monoSize), 10, 14);

  const agentBase = clamp(Math.round(prefs.agentSize * 2) / 2, 12, 17);
  const agentH3 = Math.round(agentBase * 1.2);
  const agentH2 = Math.round(agentBase * 1.44);
  const agentH1 = Math.round(agentBase * 1.72);
  const agentCode = Number(clamp(agentBase - 1.5, 11, 15).toFixed(1));

  // Optical weight compensation on dark surfaces (-25 wght axis)
  const wComp = polarity === "dark" ? -25 : 0;
  const wRegular = 400 + wComp;
  const wMedium = 500 + wComp;
  const wSemi = 600 + wComp;
  const wBold = 700 + wComp;

  const safeMono = prefs.monoFont.replace(/["\\]/g, "").trim() || "JetBrains Mono";

  const cssVars: Record<string, string> = {
    "--font-ui": '"Inter Variable", "Inter", "Noto Sans SC", "Microsoft YaHei UI", -apple-system, BlinkMacSystemFont, sans-serif',
    "--font-mono": `"${safeMono}", "JetBrains Mono", ui-monospace, monospace`,

    "--fs-daw-2xs": `${daw2xs}px`,
    "--fs-daw-xs": `${dawXs}px`,
    "--fs-daw-sm": `${dawSm}px`,
    "--fs-daw-md": `${dawMd}px`,
    "--fs-daw-lg": `${dawLg}px`,
    "--fs-mono": `${monoSize}px`,

    "--fs-agent-xs": `${Math.max(11, Math.round(agentBase * 0.82))}px`,
    "--fs-agent-sm": `${Math.max(12, Math.round(agentBase * 0.9))}px`,
    "--fs-agent-body": `${agentBase}px`,
    "--fs-agent-h3": `${agentH3}px`,
    "--fs-agent-h2": `${agentH2}px`,
    "--fs-agent-h1": `${agentH1}px`,
    "--fs-agent-code": `${agentCode}px`,

    "--lh-daw-single": "1",
    "--lh-daw-multi": "1.35",
    "--lh-agent-body": "1.7",
    "--lh-agent-code": "1.55",
    "--measure-agent": "960px",

    "--fw-regular": String(wRegular),
    "--fw-medium": String(wMedium),
    "--fw-semi": String(wSemi),
    "--fw-bold": String(wBold),
  };

  return {
    cssVars,
    metrics: {
      dawSizes: [daw2xs, dawXs, dawSm, dawMd, dawLg],
      monoSize,
      agentBase,
    },
  };
}
