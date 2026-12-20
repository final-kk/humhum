import { newUuid, type Clip } from "../../types/schema.ts";

export function copyClipAt(source: Clip, beat: number): Clip {
  const clip = structuredClone(source);
  clip.id = newUuid();
  clip.start_beat = beat;
  const content = clip.content;
  if (content.type === "symbolic") {
    const ids = new Map(content.notes.map(note => [note.id, newUuid()]));
    for (const note of content.notes) {
      note.id = ids.get(note.id)!;
      if (note.performance?.transition_from) {
        note.performance.transition_from = ids.get(note.performance.transition_from);
      }
    }
    const vocal = content.vocal;
    for (const syllable of vocal?.syllables ?? []) {
      syllable.note_ids = syllable.note_ids.map(id => ids.get(id) ?? id);
    }
    if (vocal?.tuning) {
      vocal.tuning.breaths = Object.fromEntries(Object.entries(vocal.tuning.breaths).map(([id, ms]) => [ids.get(id) ?? id, ms]));
      vocal.tuning.takes = Object.fromEntries(Object.entries(vocal.tuning.takes).map(([id, take]) => [
        ids.get(id) ?? id, { ...take, end_note_id: ids.get(take.end_note_id) ?? take.end_note_id }
      ]));
    }
    if (vocal?.vibrato) {
      vocal.vibrato = Object.fromEntries(Object.entries(vocal.vibrato).map(([id, value]) => [ids.get(id) ?? id, value]));
    }
  }
  return clip;
}
