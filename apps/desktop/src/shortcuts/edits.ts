import { newUuid, type Clip, type Command, type SemanticNote, type TrackMetaView } from "../types/schema.ts";
import { decimal, neighboring } from "../types/numeric.ts";
import { copyClipAt } from "../components/Timeline/copyClip.ts";

// Use integer ticks only when both operands were already on the project grid.
// Imported timing stays at source precision until an edit actually changes it.
export function addBeats(a: number, b: number): number {
  const ticks = 1_000_000_000;
  const x = Math.round(a * ticks),
    y = Math.round(b * ticks);
  return Number.isSafeInteger(x) &&
    Number.isSafeInteger(y) &&
    Number.isSafeInteger(x + y) &&
    neighboring(a, x / ticks) &&
    neighboring(b, y / ticks)
    ? (x + y) / ticks
    : a + b;
}

type Span = { start_beat: number; duration_beats: number };
export function boundsOf(items: Span[]) {
  if (!items.length) return;
  let start = Infinity,
    end = -Infinity;
  for (const item of items) {
    start = Math.min(start, item.start_beat);
    end = Math.max(end, addBeats(item.start_beat, item.duration_beats));
  }
  return { start_beat: start, end_beat: end };
}
const clamp = (x: number, low: number, high: number) => Math.max(low, Math.min(high, x));
export interface NoteGrid {
  step: number;
  bounds: number;
  minPitch: number;
  maxPitch: number;
  quantize: (start: number) => number;
}

// Derive every repeat from the original values. Long key presses and macros
// yield one patch and never rewrite expression, articulation or source metadata.
export function transformNotes(original: SemanticNote[], commands: string[], grid: NoteGrid, count = 1) {
  const { bounds, step, minPitch, maxPitch } = grid;
  if (
    !original.length ||
    !Number.isSafeInteger(count) ||
    count < 1 ||
    !(step > 0) ||
    !Number.isFinite(step) ||
    !(bounds > 0) ||
    !Number.isFinite(bounds)
  )
    return [];
  const notes = original.map((n) => ({ ...n }));
  for (const id of commands) {
    const amount = step * count;
    let delta = 0;
    switch (id) {
      case "piano.up":
        delta = count;
        break;
      case "piano.down":
        delta = -count;
        break;
      case "piano.octaveUp":
        delta = 12 * count;
        break;
      case "piano.octaveDown":
        delta = -12 * count;
        break;
      case "piano.left":
      case "piano.right":
      case "piano.fineLeft":
      case "piano.fineRight": {
        const range = boundsOf(notes)!;
        const sign = id.toLowerCase().endsWith("left") ? -1 : 1;
        const shift = clamp(
          (sign * amount) / (id.includes("fine") ? 10 : 1),
          -range.start_beat,
          Math.max(0, addBeats(bounds, -range.end_beat))
        );
        if (shift) for (const n of notes) n.start_beat = decimal(addBeats(n.start_beat, shift), 9);
        continue;
      }
      case "piano.shorten":
      case "piano.lengthen":
        for (const n of notes) {
          const length =
            id === "piano.shorten"
              ? Math.max(Math.min(n.duration_beats, 0.001), addBeats(n.duration_beats, -amount))
              : Math.max(
                  n.duration_beats,
                  Math.min(addBeats(bounds, -n.start_beat), addBeats(n.duration_beats, amount))
                );
          if (length !== n.duration_beats) n.duration_beats = decimal(length, 9);
        }
        continue;
      case "piano.velocityUp":
      case "piano.velocityDown":
        for (const n of notes)
          n.velocity = decimal(clamp(n.velocity + (id === "piano.velocityUp" ? count : -count) / 127, 0, 1), 6);
        continue;
      case "piano.quantize":
        for (const n of notes) {
          const start = clamp(grid.quantize(n.start_beat), 0, addBeats(bounds, -n.duration_beats));
          if (!neighboring(start, n.start_beat)) n.start_beat = decimal(start, 9);
        }
        continue;
      default:
        throw new Error(`Unknown note transform ${id}`);
    }
    // Preserve intervals within a chord even at the limits of the instrument.
    const low = notes.reduce((p, n) => Math.min(p, n.pitch), maxPitch);
    const high = notes.reduce((p, n) => Math.max(p, n.pitch), minPitch);
    const unit = Math.abs(delta) / count;
    const change = clamp(
      delta,
      Math.min(0, Math.ceil((minPitch - low) / unit) * unit),
      Math.max(0, Math.floor((maxPitch - high) / unit) * unit)
    );
    for (const note of notes) note.pitch += change;
  }
  return notes;
}
export function patchNotes(
  track_id: string,
  clip_id: string,
  before: SemanticNote[],
  after: SemanticNote[]
): Command | undefined {
  const patches = after.flatMap((n, i) => {
    const old = before[i];
    if (!old || n.id !== old.id) throw new Error("Note selection changed");
    const changes: Partial<Pick<SemanticNote, "pitch" | "velocity" | "start_beat" | "duration_beats">> = {};
    for (const key of ["pitch", "velocity", "start_beat", "duration_beats"] as const) {
      if (n[key] !== old[key]) changes[key] = n[key];
    }
    return Object.keys(changes).length ? [{ note_id: n.id, ...changes }] : [];
  });
  return patches.length ? { type: "patch_notes", track_id, clip_id, patches } : undefined;
}

export function canPlaceNotes(notes: SemanticNote[], beat: number, bounds: number) {
  const span = boundsOf(notes);
  return (
    !!span &&
    Number.isFinite(beat) &&
    beat >= 0 &&
    decimal(addBeats(beat, addBeats(span.end_beat, -span.start_beat)), 9) <= bounds
  );
}
export function cloneNotes(source: SemanticNote[], beat: number): SemanticNote[] {
  const range = boundsOf(source);
  if (!range) return [];
  const ids = new Map(source.map((n) => [n.id, newUuid()]));
  const notes = structuredClone(source);
  for (const note of notes) {
    note.id = ids.get(note.id)!;
    note.start_beat = decimal(addBeats(beat, addBeats(note.start_beat, -range.start_beat)), 9);
    if (note.performance?.transition_from)
      note.performance.transition_from = ids.get(note.performance.transition_from);
  }
  return notes;
}

export type ClipItem = { trackId: string; clip: Clip };
// Private clipboard, scoped to one project instance, session and branch. Never
// put paths or musical content in the OS clipboard or in persisted preferences.
let noteClipboard: { scope: string; notes: SemanticNote[] } | undefined;
let clipClipboard: { scope: string; clips: ClipItem[] } | undefined;
export function copyNotes(scope: string, notes: SemanticNote[]) {
  noteClipboard = { scope, notes: structuredClone(notes) };
}
export function copiedNotes(scope: string) {
  return noteClipboard?.scope === scope ? noteClipboard.notes : [];
}
export function copyClips(scope: string, clips: ClipItem[]) {
  clipClipboard = { scope, clips: structuredClone(clips) };
}
export function copiedClips(
  scope: string,
  track: TrackMetaView | undefined,
  tracks: Record<string, TrackMetaView>
) {
  const items = clipClipboard?.scope === scope ? clipClipboard.clips : [];
  if (!items.length) return [];
  const singleTrack = items.every((c) => c.trackId === items[0].trackId);
  const targets = items.map((c) => ({ ...c, trackId: singleTrack && track ? track.id : c.trackId }));
  if (
    !targets.every(({ clip, trackId }) => {
      const dest = tracks[trackId];
      return (
        dest &&
        dest.kind !== "bus" &&
        (dest.kind === "audio"
          ? clip.content.type === "audio"
          : clip.content.type === "symbolic" && !!clip.content.vocal === (dest.source.type === "vocal"))
      );
    })
  )
    return [];
  return targets;
}
export function cloneClips(items: ClipItem[], beat: number) {
  const range = boundsOf(items.map((item) => item.clip));
  if (!range || !Number.isFinite(beat) || beat < 0) return [];
  return items.map(({ trackId, clip }) => ({
    trackId,
    clip: copyClipAt(clip, decimal(addBeats(beat, addBeats(clip.start_beat, -range.start_beat)), 9)),
  }));
}
export function atomic(commands: Command[]): Command {
  if (!commands.length) throw new Error("Empty edit");
  return commands.length === 1 ? commands[0] : { type: "batch", commands };
}
