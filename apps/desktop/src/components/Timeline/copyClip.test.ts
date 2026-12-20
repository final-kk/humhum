import test from "node:test";
import assert from "node:assert/strict";
import type { Clip, SemanticNote } from "../../types/schema.ts";
import { copyClipAt } from "./copyClip.ts";

test("clip copies remap all internal note references and isolate edits from the original", () => {
  const note: SemanticNote = { id: "a", pitch: 60, start_beat: 0, duration_beats: 1, velocity: 0.8,
    articulation: "normal", humanize_offset_ms: 0 };
  const source: Clip = { id: "clip", name: "Verse", duration_beats: 2, start_beat: 1, content: {
    type: "symbolic", notes: [note, { ...note, id: "b", pitch: 62, start_beat: 1, performance: { transition_from: "a" } }],
    expression_lanes: [],
    vocal: { syllables: [{ note_ids: ["a", "b"], text: "La" }],
      vibrato: { a: { rate_hz: 4, depth_cents: 20, delay_ms: 120 } } },
  } };
  const original = structuredClone(source);
  const first = copyClipAt(source, 4);
  const second = copyClipAt(source, 8);
  assert.equal(first.start_beat, 4);
  assert.equal(second.start_beat, 8);
  assert.equal(new Set([first.id, second.id, source.id]).size, 3);
  assert.ok(first.content.type === "symbolic" && second.content.type === "symbolic");
  const [a, b] = first.content.notes;
  assert.equal(new Set(["a", "b", a.id, b.id, ...second.content.notes.map(n => n.id)]).size, 6);
  assert.equal(b.performance?.transition_from, a.id);
  assert.deepEqual(first.content.vocal?.syllables?.[0].note_ids, [a.id, b.id]);
  assert.deepEqual(Object.keys(first.content.vocal?.vibrato ?? {}), [a.id]);
  first.content.vocal!.vibrato![a.id].rate_hz = 7;
  a.pitch = 55;
  assert.deepEqual(source, original);
});
