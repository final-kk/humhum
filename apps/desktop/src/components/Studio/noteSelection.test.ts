import assert from "node:assert/strict";
import test from "node:test";
import { hasProtection, noteRegion, variationInput, type NoteTarget } from "./noteSelection.ts";

const target: NoteTarget = {
  track_id: "lead", clip_id: "chorus", clipStart: 96,
  notes: [
    { id: "b", pitch: 60, start_beat: 3, duration_beats: 1 },
    { id: "a", pitch: 64, start_beat: 0.5, duration_beats: 1.5 },
  ],
};
const one = { ...target, notes: [target.notes[1]] };
const open = { editable: null, locked: [] };

test("note menu uses the exact selection and its project coordinates", () => {
  const region = noteRegion(target, ["pitch", "timing"]);
  assert.deepEqual(region, {
    track_id: "lead", clip_id: "chorus", note_ids: ["b", "a"], fields: ["pitch", "timing"],
    range: { start_beat: 96.5, end_beat: 100 },
  });
  const imported = { ...one, notes: [{ ...one.notes[0], start_beat: 1 / 3 }] };
  const { range } = noteRegion(imported, ["pitch"]);
  assert.equal(range.start_beat, 96.333333333);
  assert.equal(range.end_beat, 97.833333334);
  assert.throws(() => noteRegion({ ...target, notes: [] }, ["pitch"]));
  assert.throws(() => noteRegion(target, []));
});

test("subset locks are redundant but a narrower editable range is meaningful", () => {
  const both = noteRegion(target, ["pitch", "timing"]);
  const scope = { editable: both, locked: [both] };
  assert.ok(hasProtection(scope, noteRegion(one, ["pitch"]), false));
  assert.ok(!hasProtection(scope, noteRegion(one, ["pitch"]), true));
  assert.ok(!hasProtection(scope, noteRegion(one, ["performance"]), false));
  assert.ok(hasProtection(scope, noteRegion(target, ["timing", "pitch"]), true));
});

test("manual variations respect clip, allowed notes and the relevant locked field", () => {
  const pitch = noteRegion(one, ["pitch"]);
  const scope = { ...open, locked: [pitch] };
  const changed = variationInput(target, scope, "motif");
  assert.deepEqual(changed.note_ids, ["b"]);
  assert.deepEqual(changed.range, { start_beat: 99, end_beat: 100 });
  assert.equal(changed.variants.length, 3);
  assert.deepEqual(variationInput(target, scope, "stretch").note_ids, ["b", "a"]);
  assert.deepEqual(variationInput(target, { editable: pitch, locked: [] }, "transpose").note_ids, ["a"]);
  assert.throws(() => variationInput(target, { editable: pitch, locked: [] }, "stretch"));
  assert.throws(() => variationInput(target, { editable: { ...pitch, clip_id: "other" }, locked: [] }, "invert"));
  assert.throws(() => variationInput(one, scope, "retrograde"));
  assert.equal(variationInput(one, open, "retrograde").variants.length, 1);
});

test("context fits the host limit without cutting off selected notes", () => {
  const short = variationInput({ ...target, clipStart: 0 }, open, "downbeats");
  assert.deepEqual(short.audition_range, { start_beat: 0, end_beat: 8 });
  assert.ok(short.variants.every(v => "preserve_downbeats" in v.transform && v.transform.preserve_downbeats));
  const long = { ...one, notes: [{ ...one.notes[0], duration_beats: 256 }] };
  const full = variationInput(long, open, "transpose");
  assert.deepEqual(full.audition_range, full.range);
  assert.throws(() => variationInput({ ...long, notes: [{ ...long.notes[0], duration_beats: 257 }] }, open, "motif"));
});
