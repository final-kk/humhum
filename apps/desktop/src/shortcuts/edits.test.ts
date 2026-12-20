import assert from "node:assert/strict";
import test from "node:test";
import type { Clip, SemanticNote, TrackMetaView } from "../types/schema.ts";
import {
  atomic,
  canPlaceNotes,
  cloneClips,
  cloneNotes,
  copiedClips,
  copiedNotes,
  copyClips,
  copyNotes,
  patchNotes,
  transformNotes,
} from "./edits.ts";
import { barTarget, beforeSelection } from "./navigation.ts";

const note = (id: string, pitch: number, start_beat: number): SemanticNote => ({
  id,
  pitch,
  start_beat,
  duration_beats: 0.5,
  channel: 5,
  velocity: 0.54,
  articulation: "normal",
  humanize_offset_ms: -3,
  performance: { fret: 4, string: 2 },
});
const grid = {
  bounds: 4,
  step: 0.25,
  minPitch: 21,
  maxPitch: 108,
  quantize: (x: number) => Math.round(x * 4) / 4,
};

test("repeat and note macro commit only changed fields in one patch", () => {
  const notes = [note("a", 69, 0.62), note("b", 73, 1.1)];
  const result = transformNotes(notes, ["piano.quantize", "piano.up", "piano.lengthen"], grid, 3);
  assert.deepEqual(patchNotes("t", "c", notes, result), {
    type: "patch_notes",
    track_id: "t",
    clip_id: "c",
    patches: [
      { note_id: "a", pitch: 72, start_beat: 0.5, duration_beats: 1.25 },
      { note_id: "b", pitch: 76, start_beat: 1, duration_beats: 1.25 },
    ],
  });
  assert.equal(result[0].humanize_offset_ms, -3);
  assert.deepEqual(result[1].performance, notes[1].performance);
  assert.equal(notes[0].pitch, 69);
  assert.equal(patchNotes("t", "c", notes, transformNotes(notes, ["piano.up", "piano.down"], grid)), undefined);
  const imported = [note("i", 60, 0.1234567890123)];
  assert.equal(
    patchNotes("t", "c", imported, transformNotes(imported, ["piano.quantize"], { ...grid, quantize: (x) => x })),
    undefined
  );
  assert.throws(() => transformNotes(notes, ["editor.undo"], grid));
  assert.throws(() => patchNotes("t", "c", notes, [...result].reverse()));
});

test("keyboard nudges retain intervals and relative timing at clip and instrument limits", () => {
  const notes = [note("a", 91, 0.1), note("b", 95, 3.2)];
  const move = (id: string, count = 20) => transformNotes(notes, [id], grid, count);
  assert.deepEqual(
    move("piano.octaveUp").map((n) => n.pitch),
    [103, 107]
  );
  assert.deepEqual(
    move("piano.up").map((n) => n.pitch),
    [104, 108]
  );
  assert.deepEqual(
    move("piano.down", 200).map((n) => n.pitch),
    [21, 25]
  );
  assert.deepEqual(
    move("piano.left").map((n) => n.start_beat),
    [0, 3.1]
  );
  assert.deepEqual(
    move("piano.right").map((n) => n.start_beat),
    [0.4, 3.5]
  );
  assert.deepEqual(
    move("piano.fineRight", 3).map((n) => n.start_beat),
    [0.175, 3.275]
  );
  assert.deepEqual(
    move("piano.lengthen").map((n) => n.duration_beats),
    [3.9, 0.8]
  );
  assert.ok(move("piano.shorten").every((n) => n.duration_beats > 0));
  assert.equal(move("piano.velocityUp", 100).at(0)?.velocity, 1);
  assert.equal(move("piano.velocityDown", 100).at(0)?.velocity, 0);
  assert.deepEqual(move("piano.up", 0), []);
  assert.deepEqual(move("piano.left", Infinity), []);
  assert.deepEqual(transformNotes(notes, ["piano.up"], { ...grid, step: NaN }), []);
});

test("clipboard operations stay in their originating project and remap performance references", () => {
  const notes = [note("a", 60, 1), note("b", 64, 1.5)];
  notes[1].performance!.transition_from = "a";
  copyNotes("one", notes);
  assert.deepEqual(copiedNotes("two"), []);
  const clones = cloneNotes(copiedNotes("one"), 2.5);
  assert.notEqual(clones[0].id, "a");
  assert.equal(clones[1].performance?.transition_from, clones[0].id);
  assert.equal(notes[1].performance?.transition_from, "a");
  assert.deepEqual(
    clones.map((n) => n.start_beat),
    [2.5, 3]
  );
  assert.equal(canPlaceNotes(notes, 3, 4), true);
  assert.equal(canPlaceNotes(notes, 3.01, 4), false);
  assert.equal(canPlaceNotes([], 0, 4), false);
  const clip: Clip = {
    id: "a",
    name: "Part",
    muted: false,
    start_beat: 2,
    duration_beats: 4,
    content: { type: "symbolic", notes, expression_lanes: [] },
  };
  const tracks = {
    t: { id: "t", kind: "instrument", source: { type: "native_synth" } },
    a: { id: "a", kind: "audio" },
    u: { id: "u", kind: "instrument", source: { type: "native_synth" } },
  } as unknown as Record<string, TrackMetaView>;
  const first = { clip, trackId: "t" };
  copyClips("one", [first]);
  assert.equal(copiedClips("two", tracks.t, tracks).length, 0);
  assert.equal(copiedClips("one", tracks.a, tracks).length, 0);
  assert.equal(copiedClips("one", tracks.u, tracks)[0].trackId, "u");
  copyClips("one", [first, { clip: { ...clip, start_beat: 4 }, trackId: "u" }]);
  const copies = cloneClips(copiedClips("one", tracks.t, tracks), 7);
  assert.deepEqual(
    copies.map((c) => [c.trackId, c.clip.start_beat]),
    [
      ["t", 7],
      ["u", 9],
    ]
  );
  assert.equal(atomic(copies.map((c) => ({ type: "add_clip", track_id: c.trackId, clip: c.clip }))).type, "batch");
  assert.throws(() => atomic([]));
});

test("inclusive chorus search and pre-roll respect meter changes", () => {
  const bars = [
    { beat: 32, numerator: 3, denominator: 4 },
    { beat: 56, numerator: 6, denominator: 8 },
  ];
  assert.deepEqual(barTarget(":9-16", bars), { beat: 32, range: { start_beat: 32, end_beat: 56 } });
  assert.equal(beforeSelection(32, bars), 28);
  assert.equal(beforeSelection(35.25, bars), 32);
  assert.equal(beforeSelection(0, bars), 0);
  assert.equal(beforeSelection(31.999, bars), 24);
  assert.deepEqual(barTarget(":32", []), { beat: 124 });
  assert.deepEqual(barTarget(":32-48", []), { beat: 124, range: { start_beat: 124, end_beat: 192 } });
  for (const query of [":", ":0", ":4-1", ":3x", ":3-", ":NaN"]) assert.equal(barTarget(query, []), undefined);
});
