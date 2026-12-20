import { clamp } from "./oklch.ts";
import type { AppearancePrefs, Density, Shape } from "./seeds.ts";

/**
 * Layer 2b: Geometry, Spacing, Control Height & Concentric Radii Rules.
 * Outer radius = Inner radius + padding.
 */

export interface GeometryDerived {
  cssVars: Record<string, string>;
  metrics: {
    spaceUnit: number;
    islandGap: number;
    radiusIsland: number;
    radiusInner: number;
    radiusCtlSm: number;
    radiusCtlMd: number;
    radiusCtlLg: number;
    ctlDawSm: number;
    ctlDawMd: number;
    ctlDawLg: number;
    ctlAgentMd: number;
    hairlinePx: number;
    faderVH: number;
    mixerStripW: number;
    mixerStripH: number;
    mixerMasterW: number;
  };
}

const SHAPE_MULTIPLIER: Record<Shape, number> = {
  sharp: 0.72,
  balanced: 1.0,
  soft: 1.25,
};

const DENSITY_GAP: Record<Density, number> = {
  compact: 4,
  standard: 6,
  airy: 8,
};

const DENSITY_CTL_SHIFT: Record<Density, number> = {
  compact: -2,
  standard: 0,
  airy: 2,
};

const DENSITY_MODULE_DIMS: Record<
  Density,
  { faderVH: number; mixerStripW: number; mixerStripH: number; mixerMasterW: number }
> = {
  compact: { faderVH: 100, mixerStripW: 100, mixerStripH: 252, mixerMasterW: 108 },
  standard: { faderVH: 112, mixerStripW: 108, mixerStripH: 268, mixerMasterW: 118 },
  airy: { faderVH: 124, mixerStripW: 116, mixerStripH: 286, mixerMasterW: 126 },
};

export function deriveGeometry(prefs: AppearancePrefs, dpr = 1): GeometryDerived {
  const spaceUnit = 4;
  const rho = SHAPE_MULTIPLIER[prefs.shape] ?? 1.0;
  const islandGap = DENSITY_GAP[prefs.density] ?? 6;
  const ctlShift = DENSITY_CTL_SHIFT[prefs.density] ?? 0;
  const moduleDims = DENSITY_MODULE_DIMS[prefs.density] ?? DENSITY_MODULE_DIMS.standard;

  const radiusIsland = Math.round(14 * rho);
  const radiusInner = Math.max(6, radiusIsland - spaceUnit);

  const ctlDawXs = clamp(20 + ctlShift, 18, 24);
  const ctlDawSm = clamp(24 + ctlShift, 22, 28);
  const ctlDawMd = clamp(28 + ctlShift, 26, 32);
  const ctlDawLg = clamp(32 + ctlShift, 30, 36);
  const barHeight = clamp(38 + ctlShift, 34, 42);
  const barCtlH = clamp(26 + ctlShift, 24, 28);

  const ctlAgentXs = 24;
  const ctlAgentSm = 28;
  const ctlAgentMd = 32;
  const ctlAgentLg = 40;

  const ctlRadius = (h: number) => clamp(Math.round(h * 0.3 * rho), 5, 12);
  const radiusCtlSm = ctlRadius(ctlDawSm);
  const radiusCtlMd = ctlRadius(ctlDawMd);
  const radiusCtlLg = ctlRadius(ctlDawLg);
  const radiusAgentCtl = ctlRadius(ctlAgentMd);
  const radiusComposer = Math.round(14 * rho);

  const safeDpr = Math.max(1, Number.isFinite(dpr) ? dpr : 1);
  const hairlinePx = Number(clamp(1 / safeDpr, 0.5, 1).toFixed(3));

  const cssVars: Record<string, string> = {
    "--space-unit": `${spaceUnit}px`,
    "--space-0_5": "2px",
    "--space-1": "4px",
    "--space-1_5": "6px",
    "--space-2": "8px",
    "--space-2_5": "10px",
    "--space-3": "12px",
    "--space-4": "16px",
    "--space-5": "20px",
    "--space-6": "24px",
    "--space-8": "32px",

    "--island-gap": `${islandGap}px`,
    "--shell-pad": `${islandGap}px`,

    "--radius-island": `${radiusIsland}px`,
    "--radius-inner": `${radiusInner}px`,
    "--radius-composer": `${radiusComposer}px`,
    "--radius-ctl-sm": `${radiusCtlSm}px`,
    "--radius-ctl-md": `${radiusCtlMd}px`,
    "--radius-ctl-lg": `${radiusCtlLg}px`,
    "--radius-agent-ctl": `${radiusAgentCtl}px`,
    "--radius-data": "4px",
    "--radius-pill": "9999px",

    "--ctl-daw-xs": `${ctlDawXs}px`,
    "--ctl-daw-sm": `${ctlDawSm}px`,
    "--ctl-daw-md": `${ctlDawMd}px`,
    "--ctl-daw-lg": `${ctlDawLg}px`,
    "--bar-height": `${barHeight}px`,
    "--bar-ctl-h": `${barCtlH}px`,
    "--bar-module-gap": "10px",
    "--bar-item-gap": "4px",

    "--ctl-agent-xs": `${ctlAgentXs}px`,
    "--ctl-agent-sm": `${ctlAgentSm}px`,
    "--ctl-agent-md": `${ctlAgentMd}px`,
    "--ctl-agent-lg": `${ctlAgentLg}px`,

    "--border-hairline": `${hairlinePx}px`,
    "--border-focus": "1.5px",

    "--fader-v-w": "18px",
    "--fader-v-h": `${moduleDims.faderVH}px`,
    "--meter-strip-w": "12px",
    "--meter-master-w": "14px",
    "--slider-h-track": "4px",
    "--slider-h-hit": "16px",
    "--slider-h-min": "44px",
    "--slider-h-sm": "64px",
    "--slider-h-md": "84px",
    "--slider-h-lg": "136px",
    "--knob-sm": "24px",
    "--knob-md": "28px",
    "--knob-lg": "36px",
    "--mixer-strip-w": `${moduleDims.mixerStripW}px`,
    "--mixer-strip-h": `${moduleDims.mixerStripH}px`,
    "--mixer-master-w": `${moduleDims.mixerMasterW}px`,
    "--mixer-rack-w": "348px",
    "--mixer-rack-min-w": "288px",
    "--dsp-curve-h": "88px",
    "--dsp-cell-min-w": "124px",
  };

  return {
    cssVars,
    metrics: {
      spaceUnit,
      islandGap,
      radiusIsland,
      radiusInner,
      radiusCtlSm,
      radiusCtlMd,
      radiusCtlLg,
      ctlDawSm,
      ctlDawMd,
      ctlDawLg,
      ctlAgentMd,
      hairlinePx,
      faderVH: moduleDims.faderVH,
      mixerStripW: moduleDims.mixerStripW,
      mixerStripH: moduleDims.mixerStripH,
      mixerMasterW: moduleDims.mixerMasterW,
    },
  };
}
