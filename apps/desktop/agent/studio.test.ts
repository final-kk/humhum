import assert from "node:assert/strict";
import test from "node:test";
import { InterruptedListening, runBatches, type Hearing } from "./media/listen.ts";
import { actionAudit, locateHearing } from "./execution/script/audit.ts";
import { effectTitle, metrics, changesFor } from "../src/components/Agent/receipt.ts";
import type { Trace } from "../src/components/Agent/agentStore.ts";

test("only failed listening windows are resent, with no audio in diagnostics", async () => {
  const samples = [1, 2, 3].map((index) => ({
    index,
    start: index,
    end: index + 2,
    id: "master",
    wav: "a".repeat(430),
    label: "s" + index,
  }));
  const cache = new Map<string, string>(),
    events: Hearing[] = [],
    sent: number[] = [];
  let fail = true;
  const send = async (input: { samples: { index: number }[] }) => {
    const index = input.samples[0].index;
    sent.push(index);
    if (index === 2 && fail) throw Error("timeout");
    return "heard " + index;
  };
  const run = () =>
    runBatches(
      { query: "Q", samples },
      cache,
      () => {},
      send,
      (item) => events.push(item),
      41000,
    );
  await assert.rejects(run(), (err) => {
    assert(err instanceof InterruptedListening);
    assert.match(err.message, /2\/3/);
    assert.deepEqual(err.completed, ["s1\nheard 1", "s3\nheard 3"]);
    return true;
  });
  fail = false;
  assert.match(await run(), /heard 3/);
  assert.deepEqual(sent, [1, 2, 3, 2]);
  assert.deepEqual(
    events.map((e) => e.status),
    ["heard", "failed", "heard", "cached", "heard", "cached"],
  );
  assert.equal(cache.size, 0);
  assert(!JSON.stringify(events).includes("wav"));
});
test("locate hearing windows across tempo changes, never guess a missing recording", () => {
  const h: Hearing = { id: "asset", start: 1, end: 3, index: 1, batch: 1, total: 1, status: "heard" };
  const origin = {
    tempo: [
      { beat: 0, bpm: 120 },
      { beat: 4, bpm: 60 },
    ],
    start: 2,
  };
  assert.equal(
    locateHearing(h, new Map(), undefined, (x) => x),
    undefined,
  );
  const loc = locateHearing(h, new Map([["asset", origin]]), undefined, (x) => x);
  assert.equal(loc?.start, 4);
  assert.equal(loc?.end, 6);
  assert.equal(
    locateHearing({ ...h, status: "failed" }, new Map([["asset", origin]]), undefined, (x) => x),
    undefined,
  );
});
test("audit resolves transaction aliases and separates a failed plan from a commit", () => {
  const args = {
    steps: [
      { tool: "add_track", as: "part0", args: { name: "Strings" } },
      { tool: "update_mixer", args: { target: "$part0", volume_db: -4 } },
      {
        tool: "write_notes",
        args: {
          track_id: "$part0",
          clip_name: "Intro",
          clip_start_beat: 8,
          clip_duration_beats: 4,
          notes: [{ pitch: 60, velocity: 0.5, start_beat: 0, duration_beats: 2 }],
        },
      },
    ],
  };
  const result = {
    steps: [{ track_id: "track" }, {}, { clip_id: "clip" }],
    committed_version: { revision: 9 },
    diffs: [{ kind: "clip", summary: "ok", affected_clip_id: "clip" }],
  };
  const audit = actionAudit("apply_project_edits", args, result, undefined, (x) => x);
  const [track, mix, clip] = audit.entities;
  assert.equal(track.track, "track");
  assert.equal(mix.track, "track");
  assert.equal(mix.controls!.volume_db, -4);
  assert.equal(clip.clip, "clip");
  assert.equal(clip.track, "track");
  assert.equal(clip.end, 12);
  assert.equal(clip.notes?.[0].velocity, 64);
  const item = {
    name: "execute_script",
    state: "partial",
    input: { summary: "虚构修改" },
    result: { actions: [{ audit, revision: 9 }], error: "after" },
  } as Trace;
  assert.match(effectTitle(item)!, /^部分完成/);
  assert(!effectTitle(item)!.includes("虚构修改"));
  assert.equal(changesFor([item]).at(-1)?.[1], 1);
  const failure = actionAudit("apply_project_edits", args, { error: "denied" }, undefined, (x) => x);
  assert(failure.entities.every((e) => e.unconfirmed));
  assert.equal(failure.version, undefined);
  const param = actionAudit(
    "set_vst3_parameter",
    { normalized_value: 0.67 },
    { observed_parameter: { value: 0.5 } },
    undefined,
    (x) => x,
  );
  assert.equal(param.parameter?.mismatch, true);
});
test("display uses last measured context, aggregate cached tokens and no rate before usage", () => {
  const m = metrics({
    usage: [
      { input: 1000, cached: 200, output: 10 },
      { input: 3000, cached: 2800, output: 100 },
    ],
    steps: [{ step: 2, budget: 6000 }],
  });
  assert.equal(m.input, 4000);
  assert.equal(m.rate, 75);
  assert.equal(m.percent, 50);
  assert.equal(metrics({ usage: [] }).rate, undefined);
});

test("unapproved groups and alias placeholders do not become applied changes", () => {
  const groups = ["skip", "keep"].map((id) => ({
    steps: [{ tool: "write_notes", args: { track_id: id, notes: [] } }],
  }));
  const r = actionAudit(
    "apply_project_edits",
    { groups },
    { committed_version: { revision: 4 }, accepted_groups: [1], steps: [{ clip_id: "created" }] },
    undefined,
    (x) => x,
  );
  assert.equal(r.skippedGroups, 1);
  assert.equal(r.entities.length, 1);
  assert.equal(r.entities[0].track, "keep");
  assert.equal(r.entities[0].clip, "created");
});

test("disposable instrument probes cannot inflate confirmed changes", () => {
  const tool = {
    name: "execute_script",
    state: "complete",
    result: {
      actions: [
        { revision: 8, tool: "set_track_source", audit: { changes: [{ summary: "set" }] } },
        {
          tool: "apply_project_edits",
          audit: { preview: true, changes: [{ summary: "probe" }], entities: [{ kind: "write_notes" }] },
        },
      ],
    },
  } as Trace;
  assert.equal(effectTitle(tool), "已提交 · 设置音源 · 1 项变更");
});

test("studio identifies batch destinations and preserves compact MIDI velocities", () => {
  const sounds = actionAudit("load_instruments", { assignments: [{ track_id: "a" }, { track_id: "b" }] },
    { committed_version: { revision: 3 }, instruments: [{ plugin_name: "P", name: "Keys" }, { plugin_name: "Q" }] },
    undefined, x => x);
  assert.deepEqual(sounds.entities.map(e => [e.track, e.source]), [["a", "P · Keys"], ["b", "Q"]]);
  const notes = actionAudit("write_notes", { notes: [[70, 1, 0.5, 98]] }, {}, undefined, x => x);
  assert.equal(notes.entities[0].notes?.[0].velocity, 98);
});

test("never rank a 3+1 split as a four-way comparison",async()=>{
  let sent=0;
  const samples=[1,2,3,4].map(index=>({index,wav:"a".repeat(450)}));
  await assert.rejects(runBatches({comparison:true,query:"rank",samples},new Map(),()=>{},async()=>{sent++;return "ok"},undefined,43000),/比较组/);
  assert.equal(sent,0);
});

test("listening recovery across sessions binds question, audio and version",async()=>{
 const {Workspace}=await import("./runtime/memory/workspace.ts");
 const fs=await import("node:fs/promises");
 const dir=await fs.mkdtemp((await import("node:path")).join((await import("node:os")).tmpdir(),"hh-hearing-"));
 try{
   const snapshot={project_id:"p",version:{branch:"main",head_commit:"r3"}} as any;
   let calls=0;
   const run=async(query:string,wav:string)=>{
     const w=await Workspace.open(dir);
     return runBatches({query,samples:[{index:1,wav,id:"voice",start:0,end:1}]},new Map(),()=>{},async()=>String(++calls),undefined,50000,w.hearingCache(snapshot,"model"));
   };
   assert.equal(await run("Q","123"),"1");assert.equal(await run("Q","123"),"1");
   assert.equal(await run("Q2","123"),"2");assert.equal(await run("Q2","234"),"3");
   snapshot.version.head_commit="r4";assert.equal(await run("Q2","234"),"4");
   const {archiveReceipt,readToolResult}=await import("./runtime/receipts/toolResults.ts");
   const {receiptId}=await archiveReceipt(dir,"listen",{windows:[{id:"a"}],text:"a".repeat(20000)});
   assert.equal((await readToolResult(dir,{receipt_id:receiptId,view:"windows"}) as any).total,1);
   assert.ok((await readToolResult(dir,{receipt_id:receiptId,view:"text"}) as any).next_cursor);
 }finally{await fs.rm(dir,{recursive:true,force:true})}
});
