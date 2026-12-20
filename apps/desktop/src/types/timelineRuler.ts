import { currentLocale, tr } from "../i18n/index.ts";
import { meterAt, type buildMeterMap } from "./meter.ts";
import type { TempoPoint } from "./schema.ts";
import { tempoAt } from "./tempo.ts";

export type MeterMap = ReturnType<typeof buildMeterMap>;

export type RulerUnit = "bars" | "time" | "timecode" | "samples";
export type TimecodeFps = 23.976 | 24 | 25 | 29.97 | 30 | 60;

export type BarsDivision =
  | "auto"
  | "bar"
  | "1/2"
  | "1/4"
  | "1/8"
  | "1/16"
  | "1/32"
  | "1/8t"
  | "1/16t";

export type TimeDivision = "auto" | "10s" | "5s" | "1s" | "500ms" | "100ms" | "10ms";
export type TimecodeDivision = "auto" | "1s" | "1f" | "half_f";
export type SamplesDivision = "auto" | "10000" | "1000" | "100" | "10" | "1";

export type RulerDivision = BarsDivision | TimeDivision | TimecodeDivision | SamplesDivision;
export type SnapMode = "smart" | "grid" | "events" | "grid_events" | "playhead";
export type SnapReference = "absolute" | "relative";

export interface TimelineContext {
  meterMap: MeterMap;
  tempoMap: readonly TempoPoint[];
  sampleRate: number;
  timecodeFps: TimecodeFps;
}

export interface RulerTick {
  beat: number;
  tier: "major" | "minor" | "sub";
  label?: string;
}

export interface SnapConfig {
  enabled: boolean;
  mode: SnapMode;
  reference: SnapReference;
  unit: RulerUnit;
  division: RulerDivision;
  pxPerBeat: number;
  bypass?: boolean;
}

export interface SnapTargets {
  eventBeats?: readonly number[];
  playheadBeat?: number;
}

export interface DivisionOption<T extends RulerDivision = RulerDivision> {
  value: T;
  label: string;
}

export const RULER_UNIT_OPTIONS: readonly { value: RulerUnit; label: string }[] = [
  { value: "bars", get label() { return tr("ruler.barsBeats"); } },
  { value: "time", get label() { return tr("ruler.time"); } },
  { value: "timecode", get label() { return tr("ruler.timecode"); } },
  { value: "samples", get label() { return tr("ruler.samples"); } },
];

export const RULER_UNIT_SHORT_LABELS: Record<RulerUnit, string> = {
  get bars() { return tr("ruler.bars"); },
  get time() { return tr("ruler.time"); },
  get timecode() { return tr("ruler.timecode"); },
  get samples() { return tr("ruler.sample"); },
};

export const TIMECODE_FPS_OPTIONS: readonly { value: TimecodeFps; label: string }[] = [
  { value: 23.976, label: "23.976 fps" },
  { value: 24, label: "24 fps" },
  { value: 25, label: "25 fps" },
  { value: 29.97, label: "29.97 fps" },
  { value: 30, label: "30 fps" },
  { value: 60, label: "60 fps" },
];

export const SNAP_MODE_OPTIONS: readonly { value: SnapMode; label: string; description: string }[] = [
  { value: "smart", get label() { return tr("ruler.smart"); }, get description() { return tr("ruler.smartHint"); } },
  { value: "grid", get label() { return tr("ruler.fixed"); }, get description() { return tr("ruler.fixedHint"); } },
  { value: "events", get label() { return tr("ruler.events"); }, get description() { return tr("ruler.eventsHint"); } },
  { value: "grid_events", get label() { return tr("ruler.both"); }, get description() { return tr("ruler.bothHint"); } },
  { value: "playhead", get label() { return tr("ruler.playhead"); }, get description() { return tr("ruler.playheadHint"); } },
];

export const SNAP_REFERENCE_OPTIONS: readonly { value: SnapReference; label: string }[] = [
  { value: "absolute", get label() { return tr("ruler.absolute"); } },
  { value: "relative", get label() { return tr("ruler.relative"); } },
];

const BARS_DIVISIONS: readonly DivisionOption<BarsDivision>[] = [
  { value: "auto", get label() { return tr("common.auto"); } },
  { value: "bar", get label() { return tr("ruler.bars"); } },
  { value: "1/2", label: "1/2" },
  { value: "1/4", get label() { return tr("ruler.quarter"); } },
  { value: "1/8", label: "1/8" },
  { value: "1/16", label: "1/16" },
  { value: "1/32", label: "1/32" },
  { value: "1/8t", label: "1/8T" },
  { value: "1/16t", label: "1/16T" },
];

const TIME_DIVISIONS: readonly DivisionOption<TimeDivision>[] = [
  { value: "auto", get label() { return tr("common.auto"); } },
  { value: "10s", label: "10s" },
  { value: "5s", label: "5s" },
  { value: "1s", label: "1s" },
  { value: "500ms", label: "500ms" },
  { value: "100ms", label: "100ms" },
  { value: "10ms", label: "10ms" },
];

const TIMECODE_DIVISIONS: readonly DivisionOption<TimecodeDivision>[] = [
  { value: "auto", get label() { return tr("common.auto"); } },
  { value: "1s", label: "1s" },
  { value: "1f", get label() { return tr("ruler.frame"); } },
  { value: "half_f", get label() { return tr("ruler.halfFrame"); } },
];

const SAMPLES_DIVISIONS: readonly DivisionOption<SamplesDivision>[] = [
  { value: "auto", get label() { return tr("common.auto"); } },
  { value: "10000", label: "10k" },
  { value: "1000", label: "1k" },
  { value: "100", label: "100" },
  { value: "10", label: "10" },
  { value: "1", label: "1 smp" },
];

export function divisionsForUnit(unit: RulerUnit): readonly DivisionOption[] {
  switch (unit) {
    case "bars":
      return BARS_DIVISIONS;
    case "time":
      return TIME_DIVISIONS;
    case "timecode":
      return TIMECODE_DIVISIONS;
    case "samples":
      return SAMPLES_DIVISIONS;
  }
}

export function normalizeDivisionForUnit(unit: RulerUnit, division: string): RulerDivision {
  const options = divisionsForUnit(unit);
  return (options.find((item) => item.value === division)?.value ?? "auto") as RulerDivision;
}

const EPS = 1e-7;
const MAX_TICKS = 1000;

function sanitizeTempoMap(points: readonly TempoPoint[]): TempoPoint[] {
  const valid = points
    .filter((p) => Number.isFinite(p.beat) && Number.isFinite(p.bpm) && p.bpm > 0)
    .map((p) => ({ beat: Math.max(0, p.beat), bpm: p.bpm }))
    .sort((a, b) => a.beat - b.beat);
  if (valid.length === 0) return [{ beat: 0, bpm: 120 }];
  const deduped: TempoPoint[] = [];
  for (const p of valid) {
    if (deduped.length > 0 && Math.abs(deduped[deduped.length - 1].beat - p.beat) < EPS) {
      deduped[deduped.length - 1] = p;
    } else {
      deduped.push(p);
    }
  }
  return deduped;
}

export function beatToSeconds(tempoMap: readonly TempoPoint[], beat: number): number {
  const safeBeat = Number.isFinite(beat) ? Math.max(0, beat) : 0;
  return Math.max(0, tempoAt(sanitizeTempoMap(tempoMap), safeBeat, false));
}

export function secondsToBeat(tempoMap: readonly TempoPoint[], seconds: number): number {
  const safeSec = Number.isFinite(seconds) ? Math.max(0, seconds) : 0;
  return Math.max(0, tempoAt(sanitizeTempoMap(tempoMap), safeSec, true));
}

function effectiveSampleRate(sampleRate: number): number {
  return Number.isFinite(sampleRate) && sampleRate > 0 ? sampleRate : 48000;
}

function barsSubdivisions(
  beat: number,
  ctx: TimelineContext
): { bar: number; beatInBar: number; sub: number; beatUnit: number } {
  const safeBeat = Math.max(0, Number.isFinite(beat) ? beat : 0);
  const seg = meterAt(ctx.meterMap, safeBeat);
  const beatUnit = 4 / seg.denominator;
  const relFromSeg = Math.max(0, safeBeat - seg.beat);
  const barIndex = Math.floor((relFromSeg + EPS) / seg.barLength);
  const bar = seg.bar + barIndex;
  const relInBar = Math.max(0, relFromSeg - barIndex * seg.barLength);
  const beatIndex = Math.floor((relInBar + EPS) / beatUnit);
  const beatInBar = Math.min(seg.numerator, beatIndex + 1);
  const relInBeat = Math.max(0, relInBar - beatIndex * beatUnit);
  const subUnit = beatUnit >= 0.5 ? 0.25 : beatUnit / 2;
  const sub = Math.floor((relInBeat + EPS) / subUnit) + 1;
  return { bar, beatInBar, sub, beatUnit };
}

export function formatPosition(
  beat: number,
  unit: RulerUnit,
  ctx: TimelineContext,
  opts?: { alwaysIncludeBeat?: boolean; alwaysHours?: boolean; compact?: boolean }
): string {
  const safeBeat = Number.isFinite(beat) ? Math.max(0, beat) : 0;
  if (unit === "bars") {
    const { bar, beatInBar, sub } = barsSubdivisions(safeBeat, ctx);
    if (sub > 1) return `${bar}.${beatInBar}.${sub}`;
    if (beatInBar > 1) return `${bar}.${beatInBar}`;
    return opts?.alwaysIncludeBeat ? `${bar}.1` : String(bar);
  }

  const sec = beatToSeconds(ctx.tempoMap, safeBeat);

  if (unit === "time") {
    const totalMs = Math.round(sec * 1000);
    const ms = totalMs % 1000;
    const totalSec = Math.floor(totalMs / 1000);
    const s = totalSec % 60;
    const totalMin = Math.floor(totalSec / 60);
    const m = totalMin % 60;
    const h = Math.floor(totalMin / 60);
    const base =
      h > 0 || opts?.alwaysHours
        ? `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
        : `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
    if (opts?.compact && ms === 0) return base;
    return `${base}.${String(ms).padStart(3, "0")}`;
  }

  if (unit === "timecode") {
    const nominalFps = Math.max(1, Math.round(ctx.timecodeFps));
    const totalFrames = Math.max(0, Math.round(sec * ctx.timecodeFps));
    const ff = totalFrames % nominalFps;
    const totalSec = Math.floor(totalFrames / nominalFps);
    const ss = totalSec % 60;
    const totalMin = Math.floor(totalSec / 60);
    const mm = totalMin % 60;
    const hh = Math.floor(totalMin / 60);
    return `${String(hh).padStart(2, "0")}:${String(mm).padStart(2, "0")}:${String(ss).padStart(2, "0")}:${String(ff).padStart(2, "0")}`;
  }

  const samples = Math.max(0, Math.round(sec * effectiveSampleRate(ctx.sampleRate)));
  return samples.toLocaleString(currentLocale());
}

export function formatRangeLabel(
  startBeat: number,
  endBeat: number,
  unit: RulerUnit,
  ctx: TimelineContext
): string {
  const compact = unit === "time";
  return `${formatPosition(startBeat, unit, ctx, { compact })}–${formatPosition(endBeat, unit, ctx, { compact })}`;
}

export function formatSpanDuration(
  startBeat: number,
  endBeat: number,
  unit: RulerUnit,
  ctx: TimelineContext
): string {
  const s = Math.max(0, startBeat);
  const e = Math.max(s, endBeat);
  if (unit === "bars") {
    const beats = e - s;
    const seg = meterAt(ctx.meterMap, s);
    const bars = beats / seg.barLength;
    if (Math.abs(bars - Math.round(bars)) < 1e-4 && bars >= 1) {
      return tr("common.bars", { count: Math.round(bars) });
    }
    return tr("ruler.beats", { count: Number(beats.toFixed(2)) });
  }
  const dt = Math.max(0, beatToSeconds(ctx.tempoMap, e) - beatToSeconds(ctx.tempoMap, s));
  if (unit === "time") {
    if (dt >= 60) return `${(dt / 60).toFixed(2)} min`;
    if (dt >= 1) return `${Number(dt.toFixed(3))} s`;
    return `${Math.round(dt * 1000)} ms`;
  }
  if (unit === "timecode") {
    const frames = Math.round(dt * ctx.timecodeFps);
    return tr("ruler.frames", { count: frames, seconds: Number(dt.toFixed(2)) });
  }
  const samples = Math.round(dt * effectiveSampleRate(ctx.sampleRate));
  return `${samples.toLocaleString(currentLocale())} smp`;
}

function parseBarsDivisionBeats(division: BarsDivision, barLength: number): number | null {
  switch (division) {
    case "auto":
      return null;
    case "bar":
      return barLength;
    case "1/2":
      return Math.min(barLength, 2);
    case "1/4":
      return 1;
    case "1/8":
      return 0.5;
    case "1/16":
      return 0.25;
    case "1/32":
      return 0.125;
    case "1/8t":
      return 1 / 3;
    case "1/16t":
      return 1 / 6;
  }
}

function smartBarsStepBeats(pxPerBeat: number, barLength: number, beatUnit: number): number {
  const safePx = Math.max(4, pxPerBeat);
  if (barLength * safePx < 48) return barLength;
  if (beatUnit * safePx < 16) return barLength;
  if (0.25 * safePx >= 18) return 0.25;
  if (0.5 * safePx >= 16) return 0.5;
  return beatUnit;
}

function smartTimeStepSeconds(pxPerSec: number): number {
  const candidates = [0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300];
  for (const step of candidates) {
    if (step * pxPerSec >= 12) return step;
  }
  return 300;
}

function parseTimeDivisionSeconds(division: TimeDivision): number | null {
  switch (division) {
    case "auto":
      return null;
    case "10s":
      return 10;
    case "5s":
      return 5;
    case "1s":
      return 1;
    case "500ms":
      return 0.5;
    case "100ms":
      return 0.1;
    case "10ms":
      return 0.01;
  }
}

function smartSamplesStep(pxPerSample: number): number {
  const candidates = [1, 10, 50, 100, 500, 1000, 5000, 10000, 50000, 100000, 500000, 1000000];
  for (const step of candidates) {
    if (step * pxPerSample >= 12) return step;
  }
  return 1000000;
}

function parseSamplesDivision(division: SamplesDivision): number | null {
  switch (division) {
    case "auto":
      return null;
    case "10000":
      return 10000;
    case "1000":
      return 1000;
    case "100":
      return 100;
    case "10":
      return 10;
    case "1":
      return 1;
  }
}

function computeBarTicks(
  startBeat: number,
  endBeat: number,
  pxPerBeat: number,
  division: BarsDivision,
  ctx: TimelineContext
): { ticks: RulerTick[]; smartStepBeats: number } {
  const map = ctx.meterMap;
  const ticks: RulerTick[] = [];
  const safePx = Math.max(1e-9, pxPerBeat);
  const minLinePx = 7;
  const minBarLabelPx = 46;
  const minBeatLabelPx = 36;
  const minSubLabelPx = 44;

  const firstSeg = meterAt(map, startBeat);
  const smartStepBeats = smartBarsStepBeats(safePx, firstSeg.barLength, 4 / firstSeg.denominator);

  let lastLabelX = -Infinity;
  let lastLineX = -Infinity;

  for (let segIdx = 0; segIdx < map.length; segIdx++) {
    const seg = map[segIdx];
    const segEnd = Math.min(endBeat, map[segIdx + 1]?.beat ?? Infinity);
    if (seg.beat > endBeat + EPS || segEnd < startBeat - EPS) continue;

    const beatUnit = 4 / seg.denominator;
    const barPx = seg.barLength * safePx;

    const lineStride = 2 ** Math.max(0, Math.ceil(Math.log2(minLinePx / barPx)));
    const barStride = 2 ** Math.max(0, Math.ceil(Math.log2(minBarLabelPx / barPx)));

    const explicitStep = parseBarsDivisionBeats(division, seg.barLength);
    let subStep = explicitStep ?? smartBarsStepBeats(safePx, seg.barLength, beatUnit);
    if (subStep < beatUnit - EPS) {
      // Ensure sub lines are not closer than minLinePx; step up cleanly if too dense.
      if (subStep * safePx < minLinePx) {
        if (0.25 * safePx >= minLinePx && subStep < 0.25) subStep = 0.25;
        else if (0.5 * safePx >= minLinePx && subStep < 0.5) subStep = 0.5;
        else if (beatUnit * safePx >= minLinePx) subStep = beatUnit;
        else subStep = seg.barLength;
      }
    } else if (subStep * safePx < minLinePx) {
      subStep = beatUnit * safePx >= minLinePx ? beatUnit : seg.barLength;
    }

    const firstBarIdx = Math.max(0, Math.floor((startBeat - seg.beat) / seg.barLength - EPS));
    const maxBarIdx = Math.ceil((segEnd - seg.beat) / seg.barLength + EPS);

    for (let barIdx = Math.floor(firstBarIdx / lineStride) * lineStride; barIdx <= maxBarIdx; barIdx += lineStride) {
      const barBeat = seg.beat + barIdx * seg.barLength;
      if (barBeat > segEnd - EPS && segIdx < map.length - 1) break;
      if (barBeat > endBeat + EPS) break;

      const barNumber = seg.bar + barIdx;
      const barInScope = barBeat >= startBeat - EPS;
      const barX = barBeat * safePx;
      const showBarLabel = barIdx % barStride === 0 && barX - lastLabelX >= minBarLabelPx;

      if (barInScope && (barX - lastLineX >= minLinePx || showBarLabel)) {
        const label = showBarLabel ? String(barNumber) : undefined;
        if (label) lastLabelX = barX;
        lastLineX = barX;
        ticks.push({ beat: barBeat, tier: "major", label });
      }

      if (ticks.length >= MAX_TICKS) break;
      if (subStep >= seg.barLength - EPS) continue;

      const nextBarBeat = Math.min(segEnd, barBeat + seg.barLength);
      const count = Math.round((nextBarBeat - barBeat) / subStep);
      for (let k = 1; k < count; k++) {
        const b = barBeat + k * subStep;
        if (b < startBeat - EPS) continue;
        if (b >= nextBarBeat - EPS || b > endBeat + EPS) break;
        const x = b * safePx;
        if (x - lastLineX < minLinePx) continue;

        const relInBar = b - barBeat;
        const nearestBeatIdx = Math.round(relInBar / beatUnit);
        const isBeat = Math.abs(relInBar - nearestBeatIdx * beatUnit) < 1e-4;
        const tier: RulerTick["tier"] = isBeat ? "minor" : "sub";

        let label: string | undefined;
        if (isBeat && beatUnit * safePx >= minBeatLabelPx && x - lastLabelX >= minBeatLabelPx) {
          label = `${barNumber}.${nearestBeatIdx + 1}`;
          lastLabelX = x;
        } else if (!isBeat && subStep * safePx >= minSubLabelPx && x - lastLabelX >= minSubLabelPx) {
          label = formatPosition(b, "bars", ctx);
          lastLabelX = x;
        }

        lastLineX = x;
        ticks.push({ beat: b, tier, label });
        if (ticks.length >= MAX_TICKS) break;
      }
      if (ticks.length >= MAX_TICKS) break;
    }
  }

  return { ticks, smartStepBeats };
}

export function computeRulerTicks(
  startBeat: number,
  endBeat: number,
  pxPerBeat: number,
  unit: RulerUnit,
  division: RulerDivision,
  ctx: TimelineContext
): { ticks: RulerTick[]; smartStepBeats: number } {
  const safeStart = Math.max(0, Number.isFinite(startBeat) ? startBeat : 0);
  const safeEnd = Math.max(safeStart, Number.isFinite(endBeat) ? endBeat : safeStart);
  const safePx = Math.max(1e-9, pxPerBeat);

  if (unit === "bars") {
    return computeBarTicks(safeStart, safeEnd, safePx, normalizeDivisionForUnit("bars", division) as BarsDivision, ctx);
  }

  const startSec = beatToSeconds(ctx.tempoMap, safeStart);
  const endSec = beatToSeconds(ctx.tempoMap, safeEnd);
  const spanSec = Math.max(1e-6, endSec - startSec);
  const avgPxPerSec = ((safeEnd - safeStart) * safePx) / spanSec;
  const ticks: RulerTick[] = [];

  if (unit === "time") {
    const normDiv = normalizeDivisionForUnit("time", division) as TimeDivision;
    const smartSec = smartTimeStepSeconds(avgPxPerSec);
    let stepSec = parseTimeDivisionSeconds(normDiv) ?? smartSec;
    while (stepSec * avgPxPerSec < 8 && stepSec < 1e12) {
      stepSec = stepSec < 0.1 ? stepSec * 5 : stepSec * 2;
    }
    const minLabelPx = 74;
    let labelStepSec = stepSec;
    const niceLabelSteps = [0.01, 0.05, 0.1, 0.25, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600];
    for (const candidate of niceLabelSteps) {
      if (candidate >= stepSec - EPS && candidate * avgPxPerSec >= minLabelPx) {
        labelStepSec = candidate;
        break;
      }
    }
    if (labelStepSec * avgPxPerSec < minLabelPx) labelStepSec = 16 * stepSec;

    const firstIdx = Math.max(0, Math.floor(startSec / stepSec - EPS));
    let lastLabelX = -Infinity;
    for (let i = firstIdx; ticks.length < MAX_TICKS; i++) {
      const sec = Number((i * stepSec).toFixed(6));
      if (sec > endSec + EPS) break;
      const beat = secondsToBeat(ctx.tempoMap, sec);
      if (beat < safeStart - EPS) continue;
      if (beat > safeEnd + EPS) break;

      const x = beat * safePx;
      const isMajor = Math.abs(sec / labelStepSec - Math.round(sec / labelStepSec)) < 1e-4;
      const isWholeSec = Math.abs(sec - Math.round(sec)) < 1e-4;
      const tier: RulerTick["tier"] = isMajor ? "major" : isWholeSec ? "minor" : "sub";
      let label: string | undefined;
      if (isMajor && x - lastLabelX >= minLabelPx - 6) {
        label = formatPosition(beat, "time", ctx, { compact: labelStepSec >= 1 });
        lastLabelX = x;
      }
      ticks.push({ beat, tier, label });
    }
    const midBeat = (safeStart + safeEnd) * 0.5;
    const smartStepBeats = Math.max(0.01, secondsToBeat(ctx.tempoMap, beatToSeconds(ctx.tempoMap, midBeat) + smartSec) - midBeat);
    return { ticks, smartStepBeats };
  }

  if (unit === "timecode") {
    const fps = ctx.timecodeFps;
    const normDiv = normalizeDivisionForUnit("timecode", division) as TimecodeDivision;
    const pxPerFrame = avgPxPerSec / fps;
    const smartFrames =
      pxPerFrame >= 24 ? 0.5 : pxPerFrame >= 10 ? 1 : smartTimeStepSeconds(avgPxPerSec) * fps;
    let stepFrames =
      normDiv === "half_f" ? 0.5 : normDiv === "1f" ? 1 : normDiv === "1s" ? fps : smartFrames;
    while ((stepFrames / fps) * avgPxPerSec < 8 && stepFrames < fps * 1e12) {
      stepFrames = stepFrames < 1 ? 1 : stepFrames < fps ? Math.min(fps, stepFrames * 2) : stepFrames * 2;
    }

    const minLabelPx = 84;
    let labelStepSec = 1;
    for (const candidate of [1 / fps, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300]) {
      if (candidate * avgPxPerSec >= minLabelPx) {
        labelStepSec = candidate;
        break;
      }
    }
    const stepSec = stepFrames / fps;
    const firstIdx = Math.max(0, Math.floor(startSec / stepSec - EPS));
    let lastLabelX = -Infinity;
    for (let i = firstIdx; ticks.length < MAX_TICKS; i++) {
      const sec = i * stepSec;
      if (sec > endSec + EPS) break;
      const beat = secondsToBeat(ctx.tempoMap, sec);
      if (beat < safeStart - EPS) continue;
      if (beat > safeEnd + EPS) break;

      const x = beat * safePx;
      const isMajor = Math.abs(sec / labelStepSec - Math.round(sec / labelStepSec)) < 2e-3;
      const isWholeFrame = Math.abs(i * stepFrames - Math.round(i * stepFrames)) < 1e-4;
      const tier: RulerTick["tier"] = isMajor ? "major" : isWholeFrame ? "minor" : "sub";
      let label: string | undefined;
      if (isMajor && x - lastLabelX >= minLabelPx - 6) {
        label = formatPosition(beat, "timecode", ctx);
        lastLabelX = x;
      }
      ticks.push({ beat, tier, label });
    }
    const midBeat = (safeStart + safeEnd) * 0.5;
    const smartStepBeats = Math.max(0.005, secondsToBeat(ctx.tempoMap, beatToSeconds(ctx.tempoMap, midBeat) + smartFrames / fps) - midBeat);
    return { ticks, smartStepBeats };
  }

  // Samples
  const sr = effectiveSampleRate(ctx.sampleRate);
  const normDiv = normalizeDivisionForUnit("samples", division) as SamplesDivision;
  const pxPerSample = avgPxPerSec / sr;
  const smartSmp = smartSamplesStep(pxPerSample);
  let stepSmp = parseSamplesDivision(normDiv) ?? smartSmp;
  while (stepSmp * pxPerSample < 8 && stepSmp < sr * 1e12) {
    stepSmp *= 10;
  }
  const minLabelPx = 80;
  let labelSmp = stepSmp;
  for (const candidate of [10, 50, 100, 500, 1000, 5000, 10000, 50000, 100000, 500000, 1000000, 5000000]) {
    if (candidate >= stepSmp && candidate * pxPerSample >= minLabelPx) {
      labelSmp = candidate;
      break;
    }
  }
  const firstIdx = Math.max(0, Math.floor((startSec * sr) / stepSmp - EPS));
  let lastLabelX = -Infinity;
  for (let i = firstIdx; ticks.length < MAX_TICKS; i++) {
    const smp = i * stepSmp;
    const sec = smp / sr;
    if (sec > endSec + EPS) break;
    const beat = secondsToBeat(ctx.tempoMap, sec);
    if (beat < safeStart - EPS) continue;
    if (beat > safeEnd + EPS) break;

    const x = beat * safePx;
    const isMajor = smp % labelSmp === 0;
    const tier: RulerTick["tier"] = isMajor ? "major" : "minor";
    let label: string | undefined;
    if (isMajor && x - lastLabelX >= minLabelPx - 6) {
      label = formatPosition(beat, "samples", ctx);
      lastLabelX = x;
    }
    ticks.push({ beat, tier, label });
  }
  const midBeat = (safeStart + safeEnd) * 0.5;
  const smartStepBeats = Math.max(0.002, secondsToBeat(ctx.tempoMap, beatToSeconds(ctx.tempoMap, midBeat) + smartSmp / sr) - midBeat);
  return { ticks, smartStepBeats };
}

function snapBeatToGrid(
  rawBeat: number,
  config: SnapConfig,
  ctx: TimelineContext,
  useSmart: boolean,
  relativeOriginBeat?: number
): number {
  const safeBeat = Math.max(0, rawBeat);
  const safePx = Math.max(2, config.pxPerBeat);
  const effectiveDiv = useSmart ? "auto" : normalizeDivisionForUnit(config.unit, config.division);
  const isRelative = config.reference === "relative" && relativeOriginBeat !== undefined;
  const origin = isRelative ? Math.max(0, relativeOriginBeat!) : 0;

  if (config.unit === "bars") {
    const seg = meterAt(ctx.meterMap, safeBeat);
    const beatUnit = 4 / seg.denominator;
    const step =
      parseBarsDivisionBeats(effectiveDiv as BarsDivision, seg.barLength) ??
      smartBarsStepBeats(safePx, seg.barLength, beatUnit);
    if (isRelative) {
      const delta = safeBeat - origin;
      return Math.max(0, origin + Math.round(delta / step) * step);
    }
    const offset = safeBeat - seg.beat;
    return Math.max(0, seg.beat + Math.round(offset / step) * step);
  }

  const rawSec = beatToSeconds(ctx.tempoMap, safeBeat);
  const originSec = isRelative ? beatToSeconds(ctx.tempoMap, origin) : 0;
  const avgPxPerSec = (() => {
    const dt = Math.max(1e-4, beatToSeconds(ctx.tempoMap, safeBeat + 1) - rawSec);
    return safePx / dt;
  })();

  if (config.unit === "time") {
    const stepSec =
      parseTimeDivisionSeconds(effectiveDiv as TimeDivision) ?? smartTimeStepSeconds(avgPxPerSec);
    const snappedSec = isRelative
      ? originSec + Math.round((rawSec - originSec) / stepSec) * stepSec
      : Math.round(rawSec / stepSec) * stepSec;
    return Math.max(0, secondsToBeat(ctx.tempoMap, snappedSec));
  }

  if (config.unit === "timecode") {
    const fps = ctx.timecodeFps;
    const norm = effectiveDiv as TimecodeDivision;
    const stepFrames =
      norm === "half_f"
        ? 0.5
        : norm === "1f"
          ? 1
          : norm === "1s"
            ? fps
            : avgPxPerSec / fps >= 16
              ? 1
              : smartTimeStepSeconds(avgPxPerSec) * fps;
    const stepSec = stepFrames / fps;
    const snappedSec = isRelative
      ? originSec + Math.round((rawSec - originSec) / stepSec) * stepSec
      : Math.round(rawSec / stepSec) * stepSec;
    return Math.max(0, secondsToBeat(ctx.tempoMap, snappedSec));
  }

  const sr = effectiveSampleRate(ctx.sampleRate);
  const stepSmp =
    parseSamplesDivision(effectiveDiv as SamplesDivision) ?? smartSamplesStep(avgPxPerSec / sr);
  const rawSmp = rawSec * sr;
  const originSmp = originSec * sr;
  const snappedSmp = isRelative
    ? originSmp + Math.round((rawSmp - originSmp) / stepSmp) * stepSmp
    : Math.round(rawSmp / stepSmp) * stepSmp;
  return Math.max(0, secondsToBeat(ctx.tempoMap, snappedSmp / sr));
}

function nearestCandidate(
  rawBeat: number,
  candidates: readonly number[],
  thresholdBeats: number
): { beat: number; dist: number } | null {
  let bestBeat: number | null = null;
  let bestDist = thresholdBeats;
  for (const candidate of candidates) {
    if (!Number.isFinite(candidate)) continue;
    const dist = Math.abs(candidate - rawBeat);
    if (dist <= bestDist) {
      bestDist = dist;
      bestBeat = candidate;
    }
  }
  return bestBeat !== null ? { beat: Math.max(0, bestBeat), dist: bestDist } : null;
}

export function snapBeatValue(
  rawBeat: number,
  config: SnapConfig,
  ctx: TimelineContext,
  targets?: SnapTargets,
  relativeOriginBeat?: number
): number {
  const safeRaw = Math.max(0, Number.isFinite(rawBeat) ? rawBeat : 0);
  if (!config.enabled || config.bypass) return safeRaw;

  const thresholdBeats = 11 / Math.max(4, config.pxPerBeat);
  const candidates: number[] = [];
  if (config.mode === "events" || config.mode === "grid_events") {
    if (targets?.eventBeats) candidates.push(...targets.eventBeats);
  }
  if (config.mode === "playhead" || config.mode === "grid_events") {
    if (targets?.playheadBeat !== undefined && Number.isFinite(targets.playheadBeat)) {
      candidates.push(targets.playheadBeat);
    }
  }

  const mag = candidates.length > 0 ? nearestCandidate(safeRaw, candidates, thresholdBeats) : null;

  if (config.mode === "events" || config.mode === "playhead") {
    return mag ? mag.beat : safeRaw;
  }

  const useSmart = config.mode === "smart" || config.division === "auto";
  const gridBeat = snapBeatToGrid(safeRaw, config, ctx, useSmart, relativeOriginBeat);
  if (config.mode === "grid_events" && mag) {
    return mag.dist <= Math.abs(gridBeat - safeRaw) ? mag.beat : gridBeat;
  }
  return gridBeat;
}

export function minimumSpanBeats(config: SnapConfig, ctx: TimelineContext, atBeat = 0): number {
  if (!config.enabled || config.bypass || config.mode === "events" || config.mode === "playhead") {
    return 0.0625;
  }
  const safeAt = Math.max(0, atBeat);
  const safePx = Math.max(4, config.pxPerBeat);
  if (config.unit === "bars") {
    const seg = meterAt(ctx.meterMap, safeAt);
    const beatUnit = 4 / seg.denominator;
    const step =
      config.mode === "smart"
        ? smartBarsStepBeats(safePx, seg.barLength, beatUnit)
        : parseBarsDivisionBeats(normalizeDivisionForUnit("bars", config.division) as BarsDivision, seg.barLength) ??
          smartBarsStepBeats(safePx, seg.barLength, beatUnit);
    return Math.max(0.0625, step);
  }
  const originSec = beatToSeconds(ctx.tempoMap, safeAt);
  const avgPxPerSec = safePx / Math.max(1e-4, beatToSeconds(ctx.tempoMap, safeAt + 1) - originSec);
  const stepSec =
    config.unit === "time"
      ? (config.mode === "smart"
          ? smartTimeStepSeconds(avgPxPerSec)
          : parseTimeDivisionSeconds(normalizeDivisionForUnit("time", config.division) as TimeDivision) ??
            smartTimeStepSeconds(avgPxPerSec))
      : config.unit === "timecode"
        ? 1 / ctx.timecodeFps
        : (parseSamplesDivision(normalizeDivisionForUnit("samples", config.division) as SamplesDivision) ??
            smartSamplesStep(avgPxPerSec / effectiveSampleRate(ctx.sampleRate))) /
          effectiveSampleRate(ctx.sampleRate);
  return Math.max(0.02, secondsToBeat(ctx.tempoMap, originSec + stepSec) - safeAt);
}
