import { readFileSync } from "node:fs";
import { test } from "node:test";
import assert from "node:assert/strict";
import { decimal, checkEditNumbers } from "../src/types/numeric.ts";
import { plan } from "./execution/script/project.ts";

test("shared Rust / JS precision fixtures", () => {
  const vectors = JSON.parse(readFileSync(new URL("../../../crates/humhum-schema/src/numeric/vectors.json", import.meta.url), "utf8"));
  for (const [x, digits, expected] of vectors) assert.equal(decimal(x, digits), expected);
  for (let i=20000; i<=300000; ++i) assert.equal(decimal(i/1000,3),i/1000);
  for (const x of [Infinity,NaN,-Infinity,2**53]) assert.throws(() => checkEditNumbers({ commands:[{pan:x}] }));
});

test("equivalent draft writes don't create commands or drop note identity", () => {
  const before = {tempoMap:[{beat:0,bpm:119.8}], sections:[], chords:[], tracks:[
    {id:"a", pan:1, clips:[{id:"b", notes:[{id:"n", start:0.3, duration:0.1, velocity:90, pitch:60}]}]}
  ]};
  const after = structuredClone(before);
  after.tempoMap[0].bpm=119.9-0.1;
  after.tracks[0].pan=1+Number.EPSILON;
  const note=after.tracks[0].clips[0].notes[0];
  note.start=0.1+0.2;
  note.duration=0.3-0.2;
  note.pitch=60.00000000000001;
  assert.deepEqual(plan(before,after),[]);
  assert.throws(() => plan({...before, revision: 1}, {...after, revision: 1+Number.EPSILON}), /revision/);
  after.tempoMap[0].beat=0.3-0.2-0.1;
  assert.deepEqual(plan(before,after),[]);
  note.pitch=60.9;
  assert.throws(()=>plan(before,after),/pitch/);
  note.pitch=61;
  const steps=plan(before,after);
  assert.equal(steps.length,1);
  assert.deepEqual(steps[0].args.patches,[{note_id:"n",pitch:61}]);
});
