import { test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { Executor } from "./runtime/scripting/executor.ts";
import type { Row } from "./runtime/receipts/data.ts";
import type { Snapshot } from "./protocol.ts";
import { generate } from "./composition/registry.ts";

test("pure generator reuses checked results, preserves keys and never publishes failed work", async (t) => {
  const executor = new Executor(
    fileURLToPath(new URL("../../../target/humhum-agent/agent-readers/script", import.meta.url)),
  );
  t.after(() => executor.close());
  const snapshot: Snapshot = {
    version: { session_id: "test", branch: "main", sequence: 3, revision: 3 },
    composition: { model: "procedural", intent: "context" },
    project_id: "p",
    project_name: "p",
    listenAssets: [],
    references: [],
    transport: { playing: false, loop: false, beat: 0, metronome: false, generation: 0 },
  };
  const n = { pitch: 60, start: 0, duration: 0.5, velocity: 84 };
  const project = {
    chords: [],
    tracks: [
      {
        id: "t",
        clips: [
          { id: "a", start: 0, duration: 4, notes: [n] },
          { id: "b", start: 4, duration: 4, notes: [], name: "B" },
        ],
      },
    ],
  };
  const writes: Row[] = [];
  const dispatch = async (method: string, data: Row) => {
    if (method === "reads")
      return [
        { version: snapshot.version, occurrences: [{ clip_id: "b", program: writes.at(-1)?.program }] },
      ];
    assert.equal(data.name, "apply_project_edits");
    assert.equal(data.input.steps[0].tool, "publish_program");
    if (!data.input.preview) writes.push(data.input.steps[0].args);
    return {};
  };
  const code =
    'return inputs[0].notes.map((n,i)=>({...n,key:"m"+i,pitch:n.pitch+parameters.interval,velocity:70+Math.floor(random()*10)}))';
  const run = (args: Row) => generate({ clip_id: "b", ...args }, snapshot, project, dispatch, executor);
  const a = await run({ code, input_clip_ids: ["a"], seed: 42, parameters: { interval: 3 } });
  assert.equal(a.sample[0].pitch, 63);
  const checks: Row[] = [];
  const b = await generate({ clip_id: "b", preview: true }, snapshot, project, dispatch, executor, undefined,
    evidence => checks.push(evidence));
  assert.equal(checks.length, 1);
  assert.equal(checks[0].equal, true);
  assert.equal(b.cacheHit, true);
  assert.deepEqual(a.sample, b.sample);
  assert.equal(writes.length, 1);
  n.pitch = 61;
  const c = await run({});
  assert.equal(c.cacheHit, false);
  assert.equal(c.sample[0].pitch, 64);
  assert.equal(writes[1].program.revision, 2);
  for (const bad of [
    "return Date.now() as any",
    'return fetch("url")',
    "return [1]",
    'return inputs[0].notes.map(n=>({...n,key:"x",pitch:250}))',
  ]) {
    await assert.rejects(run({ code: bad }));
  }
  assert.equal(writes.length, 2);
  const rerun = await run({});
  assert.deepEqual(c.sample, rerun.sample);
  const book = { scripts: { motif: "function motif(){return 65}" } };
  const data = {
    clip_id: "b",
    include: ["motif"],
    code: 'return [{key:"n",pitch:motif(),start:0,duration:1,velocity:77}]',
  };
  await generate(data, snapshot, project, dispatch, executor, book);
  book.scripts.motif = "function motif(){return 66}";
  assert.equal((await run({})).sample[0].pitch, 65);
  assert.equal((await generate(data, snapshot, project, dispatch, executor, book)).sample[0].pitch, 66);
  await assert.rejects(run({ include: ["missing"], code: data.code }), /Missing library/);
});
