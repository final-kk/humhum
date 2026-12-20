import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Workspace } from "./runtime/memory/workspace.ts";
import { observe, registerHearing, verification, type Verification } from "./media/verification.ts";
import type { Snapshot } from "./protocol.ts";
import type { Hearing } from "./media/listen.ts";

const snapshot = (revision: number) =>
  ({
    project_id: "p",
    version: { branch: "main", session_id: "x", revision, sequence: revision, head_commit: "h" + revision },
  }) as Snapshot;

test("same-version failed retries collapse; another target or version cannot close the issue", async () => {
  const dir = await mkdtemp(join(tmpdir(), "hh-issues-"));
  try {
    const w = await Workspace.open(dir);
    const record = (id: string, revision: number, error?: string) =>
      w.record(snapshot(revision), "listen", [], error, undefined, ["listen", id]);
    const id = record("clip", 1, "timeout");
    assert.equal(record("clip", 1, "timeout"), id);
    w.sync(snapshot(1));
    w.memory({ issue: id, status: "bypassed", value: "Used meters" });
    record("other", 1);
    record("clip", 2);
    assert.equal(w.recall().failures[0].status, "bypassed");
    record("clip", 1);
    assert.equal(w.recall().failures.length, 0);
    assert.equal(w.recall().resolved[0].attempts, 2);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("whole mix coverage is bound to the exact asset and head, not the sum of overlapping windows or stems", () => {
  const s = snapshot(1),
    state: Verification = { measurements: [], vocal: {} };
  function measure(id: string, range?: object) {
    observe(
      state,
      s,
      "render_and_analyze",
      { exact: true },
      {
        version: s.version,
        telemetry: { integrated_lufs: -15 },
        analysis: { coverage: { content_complete: !range, tail_complete: !range } },
        audio_render: { id, range, seconds: 100 },
      },
      "r_" + id,
    );
  }
  const hear = (id: string, start: number, end: number, status = "heard") =>
    registerHearing(state, [{ id, start, end, status } as Hearing]);
  measure("a");
  hear("a", 0, 50);
  hear("a", 25, 70, "cached");
  hear("a", 70, 100, "failed");
  hear("stem", 70, 100);
  const first = verification(state, s);
  assert.equal(first.wholeMeasured, true);
  assert.equal(first.wholeHeard, false);
  assert.equal(first.latest!.heardSeconds, 70);
  assert.deepEqual(first.latest!.unheardSeconds, [[70, 100]]);
  assert.equal(first.latest!.failedWindows, 1);
  hear("a", 70, 100);
  assert.equal(verification(state, s).latest!.failedWindows, 0);
  assert.equal(verification(state, s).wholeHeard, true);
  measure("excerpt", { start_beat: 12, end_beat: 16 });
  assert.equal(verification(state, s).wholeHeard, true);
  measure("b");
  assert.equal(verification(state, s).wholeHeard, false);
  assert.equal(verification(state, snapshot(2)).wholeMeasured, false);
  assert.equal(
    verification(state, { ...s, version: { ...s.version, session_id: "new", sequence: 99 } }).wholeMeasured,
    true,
  );
});

test("restart after r108 keeps the acknowledged write and distinguishes the interrupted bounce", async () => {
  const dir = await mkdtemp(join(tmpdir(), "hh-recovery-"));
  try {
    const w = await Workspace.open(dir);
    const data = { name: "update_mixer", input: { target: "master", gain_delta_db: 3 }, callId: "c" };
    const context = { script: "script1", operation: "op", fingerprint: "abc" };
    await w.dispatch(
      async () => ({ committed_version: snapshot(108).version }),
      snapshot(107),
      "tool",
      data,
      context,
    );
    await assert.rejects(
      w.dispatch(
        async () => {
          throw Error("cancelled");
        },
        snapshot(108),
        "tool",
        { name: "render_and_analyze", callId: "render", input: {} },
        context,
      ),
    );
    const restored = await Workspace.open(dir);
    restored.sync(snapshot(108));
    assert.deepEqual(restored.book.operations!.op, { digest: "abc", commits: [108], partial: true });
    const { recovery, verification } = restored.recall();
    assert.equal(recovery.recent[0].revision, 108);
    assert.equal(recovery.recent[0].current, true);
    assert.equal(recovery.pending[0].tool, "render_and_analyze");
    assert.equal(verification.wholeMeasured, false);
    assert.equal(restored.book.actions![0].input, undefined);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("unknown write outcomes survive restart, queries and keyed recovery remain usable",async t=>{
 const dir=await mkdtemp(join(tmpdir(),"hh-interrupted-"));
 t.after(()=>rm(dir,{recursive:true,force:true}));
 const w=await Workspace.open(dir);
 const write={name:"apply_project_edits",callId:"1",input:{steps:[{tool:"add_track"}]}};
 await assert.rejects(w.dispatch(async()=>{throw Error("connection lost")},snapshot(1),"tool",write));
 const next=await Workspace.open(dir);
 const ok=async()=>({version:snapshot(1).version});
 await assert.rejects(next.dispatch(ok,snapshot(2),"tool",write),/核对/);
 await next.dispatch(ok,snapshot(2),"tool",{...write,name:"get_branch_history"});
 const keyed={...write,input:{operation_id:"retry",...write.input,summary:"separate batch"}};
 await next.dispatch(async()=>({error_code:"outcome_unknown"}),snapshot(2),"tool",keyed);
 await next.dispatch(async()=>({committed_version:snapshot(3).version,replayed:true}),snapshot(3),"tool",keyed);
 next.sync(snapshot(3));
 assert.equal(next.recovery().pending.length,1);
});
