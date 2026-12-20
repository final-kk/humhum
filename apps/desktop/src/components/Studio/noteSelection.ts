import type { BeatRange, SemanticNote } from "../../types/schema.ts";
import { tr } from "../../i18n/index.ts";

export const noteFields = ["pitch", "timing", "velocity", "performance", "channel"] as const;
export type NoteField = typeof noteFields[number];
export type NoteTarget = {
  track_id: string;
  clip_id: string;
  clipStart: number;
  notes: Pick<SemanticNote, "id" | "pitch" | "start_beat" | "duration_beats">[];
};
export type NoteRegion = {
  track_id: string;
  clip_id: string;
  note_ids: string[];
  fields: NoteField[];
  range: BeatRange;
};
export type NoteScope = { editable: NoteRegion | null; locked: NoteRegion[] };
export type Variation = "motif" | "downbeats" | "transpose" | "invert" | "retrograde" | "stretch";

export function noteRegion(target: NoteTarget, fields: NoteField[]): NoteRegion {
  const { track_id, clip_id, clipStart, notes } = target;
  if (!notes.length || !fields.length) throw Error(tr("precision.empty"));
  let start = Infinity;
  let end = 0;
  for (const n of notes) {
    const at = clipStart + n.start_beat;
    start = Math.min(start, at);
    end = Math.max(end, at + n.duration_beats);
  }
  // Imported notes can keep more than nine decimals. Round the envelope outwards, never the notes.
  const range = { start_beat: Math.floor(start * 1e9) / 1e9, end_beat: Math.ceil(end * 1e9) / 1e9 };
  return { track_id, clip_id, note_ids: notes.map(n => n.id), fields, range };
}

function sameClip(a: Pick<NoteTarget, "track_id" | "clip_id">, b: Pick<NoteTarget, "track_id" | "clip_id">) {
  return a.track_id === b.track_id && a.clip_id === b.clip_id;
}

export function hasProtection(scope: NoteScope, region: NoteRegion, only: boolean) {
  const rules = only ? scope.editable ? [scope.editable] : [] : scope.locked;
  return rules.some(rule => {
    if (!sameClip(rule, region) || !region.fields.every(field => rule.fields.includes(field))) return false;
    if (only && (rule.fields.length !== region.fields.length || rule.note_ids.length !== region.note_ids.length)) return false;
    const ids = new Set(rule.note_ids);
    return region.note_ids.every(id => ids.has(id));
  });
}

function variations(type: Variation, notes: NoteTarget["notes"]) {
  if (type === "retrograde") return [{ name: tr("precision.retrograde"), transform: { type } }];
  if (type === "stretch") return [0.5, 0.75, 0.9].map(factor => ({
    name: tr("precision.rhythm", { factor }), transform: { type, factor },
  }));
  if (type === "transpose") return [-2, 2, 5].map(semitones => ({
    name: tr("precision.transpose", { semitones }), transform: { type, semitones },
  }));
  let low = 127, high = 0;
  for (const n of notes) {
    low = Math.max(0, Math.min(low, n.pitch - 3));
    high = Math.min(127, Math.max(high, n.pitch + 3));
  }
  if (type === "invert") return [-1, 0, 1].map(i => {
    const axis = Math.round((low + high) / 2) + i;
    return { name: tr("precision.axis", { axis }), transform: { type, axis } };
  });
  const seed = crypto.getRandomValues(new Uint32Array(1))[0] >>> 2;
  return [1, 2, 3].map(i => ({
    name: tr("precision.variation", { index: i }),
    transform: { type: "motif", seed: seed + i, radius: i + 1, low, high, preserve_downbeats: type === "downbeats" },
  }));
}

export function variationInput(target: NoteTarget, scope: NoteScope, type: Variation) {
  const field = type === "stretch" ? "timing" : "pitch";
  const allowed = scope.editable;
  const include = allowed && new Set(sameClip(allowed, target) && allowed.fields.includes(field) ? allowed.note_ids : []);
  const exclude = new Set(scope.locked.flatMap(r => sameClip(r, target) && r.fields.includes(field) ? r.note_ids : []));
  const notes = target.notes.filter(n => (!include || include.has(n.id)) && !exclude.has(n.id));
  // The host treats an empty ID list as all notes in range.
  if (!notes.length) throw Error(tr("precision.unavailable"));
  const { track_id, clip_id, note_ids, range } = noteRegion({ ...target, notes }, [field]);
  const length = range.end_beat - range.start_beat;
  if (length > 256) throw Error(tr("precision.tooLong"));
  const context = Math.min(4, Math.floor((256 - length) / 2));
  const audition_range = {
    start_beat: Math.max(0, range.start_beat - context),
    end_beat: range.end_beat + context,
  };
  return { track_id, clip_id, note_ids, range, audition_range, variants: variations(type, notes) };
}
