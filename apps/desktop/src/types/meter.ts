import type { TimeSignaturePoint } from "./schema";

export const commonTime = { beat: 0, numerator: 4, denominator: 4 };
const epsilon = 1e-7;

interface MeterSegment extends TimeSignaturePoint {
  bar: number;
  barLength: number;
}

export function buildMeterMap(points: readonly TimeSignaturePoint[]): MeterSegment[] {
  const ordered = [...points].sort((left, right) => left.beat - right.beat);
  const anchors = new Map<number, TimeSignaturePoint>([[0, commonTime]]);
  for (const point of ordered) {
    if (!Number.isFinite(point.beat) || point.numerator <= 0 || point.denominator <= 0) continue;
    const beat = Math.max(0, point.beat);
    anchors.set(beat, { ...point, beat });
  }
  const result: MeterSegment[] = [];
  for (const point of anchors.values()) {
    const prior = result.at(-1);
    const bar = prior ? prior.bar + Math.ceil((point.beat - prior.beat) / prior.barLength - epsilon) : 1;
    result.push({ ...point, bar, barLength: point.numerator * 4 / point.denominator });
  }
  return result;
}

export function meterAt(map: MeterSegment[], beat: number) {
  let low = 0;
  let high = map.length - 1;
  while (low < high) {
    const next = Math.ceil((high + low) / 2);
    if (map[next].beat <= beat + epsilon) low = next;
    else high = next - 1;
  }
  return map[low];
}

export function musicalPosition(map: MeterSegment[], beat: number) {
  const segment = meterAt(map, beat);
  const ticks = Math.max(0, Math.round((beat - segment.beat) * segment.denominator * 25));
  const barTicks = segment.numerator * 100;
  return { bar: segment.bar + Math.floor(ticks / barTicks), beat: (ticks % barTicks) / 100 + 1 };
}

export function measureStarts(map: MeterSegment[], start: number, end: number) {
  const measures: { bar: number; beat: number }[] = [];
  for (const [index, segment] of map.entries()) {
    if (segment.beat > end) break;
    const next = map[index + 1]?.beat ?? Infinity;
    if (next <= start) continue;
    const first = Math.max(0, Math.ceil((start - segment.beat) / segment.barLength - epsilon));
    for (let bar = first; ; bar++) {
      const beat = segment.beat + bar * segment.barLength;
      if (beat > end + epsilon || beat >= next - epsilon) break;
      measures.push({ bar: segment.bar + bar, beat });
    }
  }
  return measures;
}

export function autoPlaybackEndBeat(map: MeterSegment[], contentEndBeat: number): number {
  const target = Math.max(0, Number.isFinite(contentEndBeat) ? contentEndBeat : 0);
  const seg = meterAt(map, target);
  if (target <= epsilon) {
    return seg.beat + Math.ceil(Math.max(32 - seg.beat, seg.barLength) / seg.barLength) * seg.barLength;
  }
  const barEnd =
    seg.beat + Math.max(0, Math.ceil((target - seg.beat) / seg.barLength - epsilon)) * seg.barLength;
  const tailBars = Math.max(2, Math.ceil(8 / seg.barLength));
  return barEnd + tailBars * seg.barLength;
}

export function snapBeatToBar(
  map: MeterSegment[],
  beat: number,
  mode: "round" | "ceil" | "floor" = "round"
): number {
  const target = Math.max(0, Number.isFinite(beat) ? beat : 0);
  const seg = meterAt(map, target);
  const rawBars = (target - seg.beat) / seg.barLength;
  const snapped =
    mode === "ceil"
      ? Math.ceil(rawBars - epsilon)
      : mode === "floor"
        ? Math.floor(rawBars + epsilon)
        : Math.round(rawBars);
  return seg.beat + Math.max(0, snapped) * seg.barLength;
}

export function barBeatToBeat(map: MeterSegment[], bar: number, beatInBar = 1): number {
  const safeBar = Number.isFinite(bar) ? Math.max(1, Math.floor(bar)) : 1;
  const safeBeat = Number.isFinite(beatInBar) ? Math.max(1, beatInBar) : 1;
  let seg = map[0];
  for (let i = map.length - 1; i >= 0; i--) {
    if (map[i].bar <= safeBar) {
      seg = map[i];
      break;
    }
  }
  const barOffset = Math.max(0, safeBar - seg.bar);
  const beatOffset = Math.max(0, safeBeat - 1) * (4 / seg.denominator);
  return seg.beat + barOffset * seg.barLength + beatOffset;
}

export function formatBarBeat(map: MeterSegment[], beat: number, alwaysIncludeBeat = false): string {
  const pos = musicalPosition(map, Math.max(0, beat));
  if (!alwaysIncludeBeat && Math.abs(pos.beat - 1) < 0.01) {
    return String(pos.bar);
  }
  const beatStr = Number(pos.beat.toFixed(2));
  return `${pos.bar}:${beatStr}`;
}
