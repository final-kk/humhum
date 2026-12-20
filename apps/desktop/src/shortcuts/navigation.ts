import { barBeatToBeat, buildMeterMap, meterAt } from "../types/meter.ts";
import type { BeatRange, TimeSignaturePoint } from "../types/schema.ts";

export function beforeSelection(start: number, signatures: readonly TimeSignaturePoint[]) {
  const map = buildMeterMap(signatures);
  const meter = meterAt(map, start);
  const bar = meter.bar + Math.floor((start - meter.beat) / meter.barLength + 1e-7);
  return barBeatToBeat(map, Math.max(1, bar - 1));
}

export function barTarget(
  query: string,
  signatures: readonly TimeSignaturePoint[]
): { beat: number; range?: BeatRange } | undefined {
  const match = /^:\s*([1-9]\d{0,5})(?:\s*[-–]\s*([1-9]\d{0,5}))?$/.exec(query.trim());
  if (!match) return;
  const [, from, to] = match;
  const map = buildMeterMap(signatures);
  const beat = barBeatToBeat(map, Number(from));
  if (!to) return { beat };
  if (Number(to) < Number(from)) return;
  return { beat, range: { start_beat: beat, end_beat: barBeatToBeat(map, Number(to) + 1) } };
}
