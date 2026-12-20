import type { TempoPoint } from "./schema";

export function tempoAt(points: TempoPoint[], value: number, fromSeconds: boolean) {
  let time = 0,
    beat = 0,
    bpm = 120;
  for (const p of points) {
    const next = time + ((p.beat - beat) * 60) / bpm;
    if ((fromSeconds ? next : p.beat) > value) break;
    beat = p.beat;
    time = next;
    bpm = p.bpm;
  }
  return fromSeconds ? beat + ((value - time) * bpm) / 60 : time + ((value - beat) * 60) / bpm;
}
