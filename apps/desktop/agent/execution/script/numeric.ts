import { decimal, neighboring, repairInteger } from "../../../src/types/numeric.ts";
import type { Row } from "../../runtime/receipts/data.ts";

// Suppress numerically empty edits before diffing, but send real changes at
// their requested precision so the host can validate and report truncation.
const positions = new Set(["start", "beat", "startBeat", "endBeat"]);
const times = new Set([...positions, "duration", "durationBeats"]);
const discrete = new Set(["pitch", "velocity", "channel", "numerator", "denominator", "rootPitchClass", "bassPitchClass", "cc"]);

function canonical(key: string, value: number, old: unknown) {
  if (discrete.has(key)) return repairInteger(value);
  if (!times.has(key) && !["pan", "bpm", "volumeDb"].includes(key)) return value;
  if (positions.has(key) && value < 0 && value >= -2 * Number.EPSILON) return 0;
  if (key === "pan" && neighboring(Math.abs(value), 1)) return Math.sign(value);
  if (typeof old !== "number" || value === old) return value;
  if (neighboring(value, old)) return old;
  if ((key === "bpm" && (value < 20 || value > 300)) || (key === "pan" && Math.abs(value) > 1)) return value;
  if (key === "bpm" && decimal(value, 3) === old) return old;
  if ((key === "volumeDb" || key === "pan") && Math.fround(value) === Math.fround(old)) return old;
  if (times.has(key) &&
      value >= 0 && decimal(value, 9) === old) return old;
  return value;
}

export function numericDraft(before: Row, after: Row): Row {
  // Preserve references to unchanged subtrees. In particular, avoid copying
  // clip data, plugin metadata and source timestamps while editing the mixer.
  function visit(old: any, next: any): any {
    if (old === next || !next || typeof next !== "object") return next;
    if (Array.isArray(next)) {
      let copy: any[] | undefined;
      let byId: Map<string, Row> | undefined;
      for (let i=0; i<next.length; i++) {
        const item = next[i];
        let prev = old?.[i];
        if (item?.id && prev?.id !== item.id && Array.isArray(old)) {
          byId ??= new Map(old.filter(v => v?.id).map(v => [v.id, v]));
          prev = byId.get(item.id);
        }
        const cleaned = visit(prev, item);
        if (cleaned !== item) (copy ??= next.slice())[i] = cleaned;
      }
      return copy ?? next;
    }
    let copy: Row | undefined;
    for (const key of Object.keys(next)) {
      const value = next[key];
      if (value === old?.[key] || ["parameters", "program", "source", "content", "input"].includes(key)) continue;
      const cleaned = typeof value === "number" ? canonical(key, value, old?.[key]) : visit(old?.[key], value);
      if (cleaned !== value) (copy ??= { ...next })[key] = cleaned;
    }
    return copy ?? next;
  }
  return visit(before, after);
}
