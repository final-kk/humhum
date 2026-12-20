import assert from "node:assert/strict";
import { test } from "node:test";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mkdtemp, rm } from "node:fs/promises";
import { randomUUID } from "node:crypto";
import { fileURLToPath } from "node:url";
import { ShortIds } from "./runtime/receipts/shortIds.ts";
import { compact, summarize, type Row } from "./runtime/receipts/data.ts";
import { describe, methods } from "./execution/script/types.ts";
import { dispatcher } from "./execution/script/batch.ts";
import {includeSource} from "./runtime/scripting/include.ts";
import { library } from "./execution/script/library.ts";
import { argumentTypes } from "./runtime/scripting/schemaTypes.ts";
import { Executor } from "./runtime/scripting/executor.ts";
import { hydrate, plan } from "./execution/script/project.ts";
import { compare, SourceChecks } from "./media/review.ts";
import { Session as ScriptSession } from "./execution/script/session.ts";
import { NativeListening } from "./media/nativeListening.ts";
import { Workspace } from "./runtime/memory/workspace.ts";
import { listenFixture } from "./listenFixture.ts";
import { testWav } from "./manage.ts";
import type { Snapshot, StartRequest } from "./protocol.ts";

const base = fileURLToPath(new URL("../../../target/humhum-agent/agent-readers/script", import.meta.url));
test("isolated libraries can patch and restore functions without re-declaring shared names",async()=>{
  const dir=await mkdtemp(join(tmpdir(),"hh-library-"));
  const book={scripts:{}};
  const exec=new Executor(base);
  const call=(args:Row)=>library(book,dir,args,async()=>({}));
  try {
    for(const key of ["drums","core"]) await call({key,value:"function kit(){return 36}"});
    await call({key:"drums",expectedVersion:1,patch:{find:"36",replace:"38"}});
    await assert.rejects(call({key:"drums",expectedVersion:1,value:"bad"}),/Stale/);
    const source=includeSource(book,["core",{key:"drums",as:"percussion",expose:["kit"]}]);
    const script=[...source,"print(kit(),percussion.kit());inspect([{pitch:60}]);table([{id:1,name:'P'}],['id'])"].join("\n");
    const r=await exec.run(script,[],{tracks:[]},async()=>({}));
    assert.deepEqual(r.printed,[[36,38],{type:"array[1]",fields:{pitch:"number"}},{columns:["id"],rows:[[1]]}]);
    await call({key:"drums",restore:1});
    assert.equal((await call({key:"drums"})).value,"function kit(){return 36}");
    assert.equal((await call({key:"drums",history:true})).versions?.length,3);
  } finally {exec.close();await rm(dir,{recursive:true,force:true});}
});
test("wrong render path and bad query selection fail before dispatch, units and positions survive writes",async()=>{
  const exec=new Executor(base);
  const view={tracks:[{clips:[{start:8,notes:[{start:1,duration:2}]}]}]};
  const declarations=argumentTypes([{name:"query_notes",description:"",inputSchema:{type:"object",properties:{
    track_ids:{type:"array",items:{type:"string"}},
  }}}]);
  let calls=0;
  const run=(source:string)=>exec.run(source,["renderAndAnalyze","queryNotes"],view,async()=>{calls++;return{};},false,0,declarations);
  try {
    await assert.rejects(run("print((await audio.render()).telemetry.trackMetrics)"),/TS2339/);
    await assert.rejects(run("await studio.queryNotes({trackId:'x'})"),/trackIds/);
    assert.equal(calls,0);
    const r=await run("const c=project.tracks[0].clips[0],n=c.notes[0]; n.start+=1;print(n.end,n.projectStart,n.projectEnd,c.toLocal(10),c.toProject(2),midi.velocityFromNormalized(1),midi.velocityToNormalized(127))");
    assert.deepEqual(r.printed[0],[4,10,12,2,10,127,1]);
    assert.deepEqual(r.project.tracks[0].clips[0].notes[0],{start:2,duration:2});
  } finally {exec.close();}
});
test("model IDs round-trip across reload and leave protocol IDs untouched", async () => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-ids-"));
  try {
    const ids = await ShortIds.open(dir);
    const call = randomUUID();
    const values = [
      call,
      "11111111-0000-4000-8000-000000000102",
      "11111111-0000-4000-8000-000000000103",
      "f".repeat(64),
      "c_" + "f".repeat(24),
      "s_" + "a".repeat(24),
      "r_0123456789ab",
    ];
    const short = ids.short(values);
    assert.equal(new Set(short).size, values.length);
    assert.ok(short.every((x: string) => x.length <= 9));
    const messages = ids.messages([
      {
        role: "tool",
        content: [
          {
            type: "tool-result",
            toolName: "get_clip",
            toolCallId: call,
            output: { type: "json", value: values },
          },
        ],
      },
    ]);
    assert.equal((messages[0].content as Row[])[0].toolCallId, call);
    await ids.save();
    const loaded = await ShortIds.open(dir);
    assert.deepEqual(loaded.full(short), values);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("clip projections retain useful rows at scale", () => {
  const notes = Array.from({ length: 3000 }, (_, i) => ({
    id: "~abc1234",
    start: i * 0.25,
    duration: 0.25,
    pitch: 60,
    velocity: 100,
  }));
  assert.equal(compact(notes).rows[0][4], 100);
  const out = summarize([notes]);
  assert.ok(out[0].rows.length > 1);
  assert.ok(JSON.stringify(out).length < 3600);
  assert.equal(out[0].count, 3000);
  assert.equal(summarize(undefined), null);
});

test("page joins, local beats, atomic bindings and minimal note patches", async () => {
  const p = await hydrate(async (batch) =>
    batch.map(
      (q) =>
        ({
          get_project_overview: {
            project_id: "p",
            project_name: "piece",
            revision: 1,
            active_branch: "main",
            global: {},
            tracks: [{ id: "a" }],
          },
          get_track: { id: "a", kind: "instrument", mixer: {}, clips: [{ id: "b" }] },
          get_clip: {
            track_id: "a",
            id: "b",
            start_beat: 16,
            duration_beats: 4,
            ...(q.input.cursor
              ? { notes: [{ id: "d", start_beat: 0.25, duration_beats: 1, pitch: 61, velocity: 0.5 }] }
              : {
                  notes: [{ id: "c", start_beat: 0, duration_beats: 1, pitch: 60, velocity: 0.79 }],
                  next_cursor: "page2",
                }),
          },
        })[q.name]!,
    ),
  );
  const next = JSON.parse(JSON.stringify(p));
  assert.deepEqual(plan(p, next), []);
  const notes = next.tracks[0].clips[0].notes;
  assert.equal(notes[1].start, 0.25);
  assert.equal(notes[0].velocity, 100);
  notes[0].pitch = 67;
  next.tracks.push({
    name: "New",
    preset: "electric_piano",
    clips: [
      { name: "Theme", start: 0, duration: 4, notes: [{ pitch: 64, start: 0, duration: 0.5, velocity: 95 }] },
    ],
  });
  const edits = plan(p, next);
  assert.equal(edits.length, 3);
  assert.deepEqual(edits[0].args.patches, [{ note_id: "c", pitch: 67 }]);
  assert.equal(edits[2].args.track_id, "$" + edits[1].as);
  assert.equal(edits[2].args.notes[0].velocity, 95 / 127);
  notes[1].id = "c";
  assert.throws(() => plan(p, next), /duplicate/);
});
test("host API projection exposes registered operations and drill-down", () => {
  const tools = [
    "get_track",
    "render_and_analyze",
    "set_vst3_parameter",
    "find_sources",
    "read_source",
    "list_agent_tools",
  ].map((name) => ({ name, description: name, inputSchema: { type: "object" as const } }));
  assert.equal(Object.keys(methods(tools)).length, 5);
  assert.deepEqual((describe("sources.search", tools) as Row).method, "studio.findSources");
  assert.deepEqual(Object.keys(describe("Clip Note Section", tools)), ["Clip", "Note", "Section"]);
});
test("VM checks, isolation, music functions, seeded randomness, error recovery and parallel host calls", async () => {
  const exec = new Executor(base);
  const view = {
    tempoMap: [
      { beat: 0, bpm: 120 },
      { beat: 4, bpm: 60 },
    ],
    timeSignatures: [
      { beat: 0, numerator: 4, denominator: 4 },
      { beat: 8, numerator: 3, denominator: 4 },
    ],
    tracks: [],
  };
  let active = 0,
    peak = 0;
  const invoke = async (_method: string, args: Row) => {
    active++;
    peak = Math.max(active, peak);
    await new Promise((resolve) => setTimeout(resolve, 8));
    active--;
    return args;
  };
  const run = (code: string, check = false) => exec.run(code, ["getTrack"], view, invoke, check, 17);
  try {
    await assert.rejects(run("project.timeSignature=3"), /TS2551|TS2339/);
    assert.ok((await run('throw Error("not executed")', true)).checked);
    const r = await run(
      'print(music.chord("Am7"),time.bar(4),time.toSeconds(6),time.fromSeconds(4),typeof (globalThis as any).process);print(await Promise.all([studio.getTrack({id:1}),studio.getTrack({id:2})]))',
    );
    assert.deepEqual(r.printed[0], [[57, 60, 64, 67], 11, 4, 6, "undefined"]);
    assert.deepEqual(r.printed[1], [{ id: 1 }, { id: 2 }]);
    assert.equal(peak, 2);
    const units = await run('print(time.durationSeconds(3,2), time.durationBeats(3,1.5), music.pitchHz("A4"), music.midiNote(880), math.lerp(0,10,.7))');
    assert.deepEqual(units.printed[0], [1.5, 2, 440, 81, 7]);
    await assert.rejects(run('Function("return 1")()'), /code generation|Code generation|EvalError/);
    assert.deepEqual(
      (await run("print(Math.random())")).printed,
      (await run("print(Math.random())")).printed,
    );
    const spectrum = await run("print(audio.spectrum([0,1,0,-1])[1])");
    assert.equal(spectrum.printed[0], 1);
  } finally {
    exec.close();
  }
});
test("concurrent reads and edits remain separated at write boundaries", async () => {
  const lanes: string[] = [];
  const dispatch = dispatcher(
    async (method, p) => {
      lanes.push(method);
      if (method === "tool") return p.input;
      return p.calls.map((c: Row) => c.input);
    },
    ["get_track", "update_mixer"].map((name) => ({
      name,
      description: name,
      inputSchema: { type: "object" },
      parallelRead: name === "get_track",
      batchable: name === "update_mixer",
    })),
  );
  const values = await Promise.all(
    ["get_track", "get_track", "update_mixer", "update_mixer", "get_track"].map((k, i) =>
      dispatch(k, { i }, "" + i),
    ),
  );
  assert.deepEqual(lanes, ["reads", "edits", "tool"]);
  assert.deepEqual(
    values.map((v) => v.i),
    [0, 1, 2, 3, 4],
  );
});
test("comparison rejects mixed project versions", async () => {
  let n = 0;
  await assert.rejects(
    compare(async () => ({ version: { sequence: ++n }, telemetry: {}, referenceTelemetry: {} }), {
      start_beat: 0,
      end_beat: 4,
      variants: [
        { name: "x", steps: [] },
        { name: "y", steps: [] },
      ],
    }),
    /Baseline changed/,
  );
});

test("arrange across a meter change with a sustained note, CCs and a draft mix", async () => {
  const exec = new Executor(base);
  const view = {
    tempoMap: [{ beat: 0, bpm: 106 }],
    timeSignatures: [
      { beat: 0, numerator: 4, denominator: 4 },
      { beat: 8, numerator: 3, denominator: 4 },
    ],
    keySignature: { rootPitchClass: 2, mode: "major" },
    chords: [
      { start: 4, duration: 4, rootPitchClass: 2, quality: "maj7" },
      { start: 8, duration: 3, rootPitchClass: 7, quality: "major" },
    ],
    sections: [{ id: "s", name: "C1 留一颗星", start: 4, duration: 7 }],
    tracks: [
      { id: "g", name: "G3 回奏", clips: [] },
      { id: "b", name: "FX", clips: [], type: "bus" },
    ],
  };
  const run = (source: string) => exec.run(source, [], view, async () => assert.fail("no RPC during draft"));
  try {
    const r = await run(`
      project.bind("lead","G3");
      const {lead} = project.tracksByAlias;
      for(const bar of section("C1").bars) {
        print(bar.number,bar.duration,bar.chord.voicing(4),bar.nextChord?.root());
        if(bar.last) bar.note(lead,'D5',2.5,4.92,87);
        else {
          bar.phrase(lead,{degrees:"235",steps:[.5,.5],hold:.75});
          bar.cc(lead,64,0,127);
          bar.bend(lead,.5,0);
        }
      }
      lead.fx(eq(highpass(104),bell(310,1)),compressor(-21,2.3,12,91,1.4));
      lead.send("FX",-13);
      lead.automate("volume", [[0,-4],[16,-3]]);
    `);
    assert.deepEqual(r.printed, [
      [2, 4, [62, 66, 69, 73], 55],
      [3, 3, [67, 71, 74], null],
    ]);
    assert.deepEqual(r.bindings, { lead: "g" });
    const s = plan(view, r.project, r.queued);
    assert.deepEqual(
      s.map((x) => x.tool),
      [
        "write_notes",
        "edit_midi_events",
        "edit_effect_chain",
        "edit_effect_chain",
        "edit_send",
        "set_automation_lane",
      ],
    );
    assert.equal(s[0].args.clip_duration_beats, 11.42);
    assert.equal(s[1].args.clip_id, "$" + s[0].as);
    assert.equal(s[1].args.events[1].value, 8192);
    assert.equal(s[2].args.effect.bands.length, 4);
    assert.equal(s[4].args.target_bus, "b");
    assert.equal(s[5].args.lane.track_id, "g");
    await assert.rejects(run("track('G')"), /Missing track/);
    await assert.rejects(run("phrase({degrees:'135',steps:[.3],hold:1})"), /steps/);
    await assert.rejects(run("section('C1').bars[0].note('G3',60,0,1,'ff')"), /TS2345/);
    const t = await run(
      "const p=phrase({at:2,pitches:[60,64],steps:[1],hold:2}); print(p.reverse().stretch(2).transpose(5).shift(-1).notes,p.notes[0].pitch)",
    );
    assert.equal(t.printed[0][0][0].pitch, 69);
    assert.equal(t.printed[0][1], 60);
  } finally {
    exec.close();
  }
});

test("Chinese vocal phrasing uses exact note boundaries and validates syllables before submission", async () => {
  const exec = new Executor(base);
  const view = {
    keySignature: { rootPitchClass: 2, mode: "major" },
    timeSignatures: [{ beat: 0, numerator: 4, denominator: 4 }],
    tracks: [],
    sections: [],
  };
  const run = (source: string) => exec.run(source, [], view, async () => assert.fail());
  try {
    const tune = await run(`
      vocal.paint("v","c",{start:1,end:2,parameter:"pitch_cents",mode:"absolute",points:[{beat:1,value:6400}]});
      vocal.retake("v","c","n1",{endNoteId:"n2",scope:"pitch",seed:2});
      vocal.setup("v","c",{speakerWeights:{Soft:300,acoustic_Normal:700}});
      vocal.breath("v","c","n2",120);
      vocal.syllable("v","c",{noteIds:["n2"],language:"zh",text:"啦",phonemes:[{symbol:"l",durationPercent:125},{symbol:"a"}]});
      vocal.vibrato("v","c","n1",{rateHz:5,depthCents:30,delayMs:125,attackMs:100,replacePitch:true});
    `);
    const tuning = plan(view,tune.project,tune.queued);
    assert.equal(tuning[0].tool,"edit_vocal_score");
    assert.equal(tuning[0].args.edits[0].region.start_beat,1);
    assert.equal(tuning[1].args.edits[0].take.end_note_id,"n2");
    assert.deepEqual(tuning[2].args.edits[0].setup.speaker_weights,{Soft:300,acoustic_Normal:700});
    assert.equal(tuning[3].args.edits[0].duration_ms,120);
    assert.equal(tuning[4].args.edits[0].syllable.phonemes[0].duration_percent,125);
    assert.equal(tuning[5].args.edits[0].value.replace_pitch,true);
    const read = await exec.run(`
      const caps=await vocal.capabilities("lang");
      const trace=await vocal.traces("v","c","p",{maxPoints:128,parameter:"pitch_cents"});
      print(caps.speakers,trace.target.pitchCents);
      await vocal.audition("v","c","p","n2",{scope:"pitch",seed:1,endNoteId:"n2"});
    `,["findVocalVoices","getVocalClip","auditionVocal"],view,async(method,args)=>{
      if(method==="findVocalVoices")return {voices:[{voice:{id:"lang"},capabilities:{speakers:["soft"]}}]};
      if(method==="getVocalClip"){
        assert.equal(args.traces.maxPoints,128);
        return {traces:{target:{pitchCents:[6200]}}};
      }
      assert.equal(method,"auditionVocal");
      assert.equal(args.candidate.noteId,"n2");
      return {};
    });
    assert.deepEqual(read.printed[0],[["soft"],[6200]]);
    assert.equal(read.queued.length,0);
    const r = await run(`
      const a=vocal.line(1,'我留一颗星给你','2356865',[.25,.75,1.5,2,2.5,4.25,5],2.05);
      const b=vocal.line({at:8,lyrics:"天亮",degrees:"535",steps:[1,.5],hold:1,counts:[1,2]});
      b.notes[0].velocity=94;
      b.syllables[1].pronunciation="liang";
      vocal.submit(vocal.score({type:"new_clip",trackId:"v",clipName:"C1",start:80,duration:16},[a,b]));
    `);
    const [step] = plan(view, r.project, r.queued);
    assert.equal(step.tool, "submit_vocal_score");
    assert.equal(step.args.notes[7].pitch, 69);
    assert.equal(step.args.notes[7].velocity, 94 / 127);
    assert.deepEqual(step.args.lyrics.syllables.at(-1).note_keys, ["n8", "n9"]);
    assert.equal(
      step.args.notes[8].start_beat + step.args.notes[8].duration_beats,
      step.args.notes[9].start_beat,
    );
    await assert.rejects(run("vocal.line(1,'天亮','535',[0,1,2],1)"), /melismas/);
  } finally {
    exec.close();
  }
});

test("a 240-second master is captured once, listened to blind, and a failed window is resumable", async () => {
  const exec = new Executor(base);
  const calls: Row[] = [];
  const view = { tracks: [], sections: [] };
  const sample = {
    audioRender: { id: "a", seconds: 240.249 },
    master: { integratedLufs: -13, sampleRate: 48000 },
  };
  const run = (source: string) =>
    exec.run(
      source,
      ["review", "listen"],
      view,
      async (method, args) => {
        calls.push({ method, ...args });
        if (method === "review") return sample;
        if (args.samples.length === 1 && args.samples[0].startSeconds === 90) throw Error("cancelled");
        return { text: "heard" };
      },
      false,
      17,
    );
  try {
    const partial = (await run("print(await audio.reviewFull())")).printed[0];
    assert.equal(partial.complete, false);
    assert.equal(partial.resumeSeconds, 90);
    assert.equal(partial.windows.length, 2);
    assert.equal(calls[0].captureAudio, true);
    const rest = (
      await run("print(await audio.reviewFull({review:" + JSON.stringify(sample) + ",startSeconds:90.5}))")
    ).printed[0];
    assert.equal(rest.complete, true);
    assert.equal(rest.windows.at(-1).endSeconds, 240.249);
    assert.equal(calls.filter((x) => x.method === "review").length, 1);
    const both = (
      await run(
        "const a=" +
          JSON.stringify(sample) +
          "; print(await audio.compare(a,{audioRender:{id:'b',seconds:230},master:{integratedLufs:-18,sampleRate:48000}}))",
      )
    ).printed[0];
    assert.equal(both.secondsCompared, 230);
    assert.equal(both.windows.at(-1).endSeconds, 230);
    assert.equal(both.estimatedGainDb[both.order.indexOf(0)], -5);
    assert.ok(calls.slice(1).every((x) => x.blind === true && x.samples.every((s: Row) => !s.label)));
    assert.ok(
      calls
        .slice(1)
        .every(
          (x) =>
            x.samples.reduce((n: number, s: Row) => n + (s.endSeconds - s.startSeconds) * 192000, 0) <
            14_000_000,
        ),
    );
  } finally {
    exec.close();
  }
});
test("studio.readNoteCandidates resolves a chat reference and returns named note changes", async t => {
  const dir = await mkdtemp(join(tmpdir(), "hh-script-candidates-"));
  const path = process.argv[1];
  process.argv[1] = join(base, "..", "..", "main.cjs");
  t.after(async () => {
    process.argv[1] = path;
    await rm(dir, { recursive: true, force: true });
  });
  const workspace = await Workspace.open(dir);
  const snapshot = { project_id: "p", version: { branch: "main", sequence: 3, revision: 31, session_id: "s" } } as Snapshot;
  workspace.sync(snapshot);
  const start = { resultDirectory: dir, settings: {} } as StartRequest;
  const session = new ScriptSession(start, [{
    name: "read_note_candidates", description: "read audition",
    inputSchema: { type: "object", properties: { candidate_id: { type: "string" } }, required: ["candidate_id"] },
  }], async (method, data) => {
    assert.equal(method, "tool");
    assert.equal(data.name, "read_note_candidates");
    assert.deepEqual(data.input, { candidate_id: "2d8496f9" });
    return {
      base: { revision: 29 }, selection: { clip_id: "clip" },
      entries: [{ name: "原版", patches: [] }, { name: "B", patches: [{ note_id: "n1", pitch: 67 }] }],
    };
  }, () => {}, {} as never, workspace, {} as never);
  t.after(() => session.close());
  session.project = async () => ({ id: "p", tracks: [], sections: [], tempoMap: [], timeSignatures: [], chords: [], master: {} });
  const result = await session.execute("execute_script", {
    code: 'const g = await studio.readNoteCandidates({candidateId:"2d8496f9"}); print(g.base.revision, g.selection.clipId, g.entries[1].name, g.entries[1].patches[0].noteId, g.entries[1].patches[0].pitch);',
  }, snapshot, 1, "script-1");
  assert.equal(result.ok, true, JSON.stringify(result));
  assert.deepEqual(result.printed[0], [29, "clip", "B", "n1", 67]);
});

test("a native script task binds queued receipts in invocation order without handing audio to the VM", async t => {
  const dir = await mkdtemp(join(tmpdir(), "hh-script-audio-"));
  const path = process.argv[1];
  process.argv[1] = join(base, "..", "..", "main.cjs");
  t.after(async () => {
    process.argv[1] = path;
    await rm(dir, { recursive: true, force: true });
  });
  const workspace = await Workspace.open(dir);
  const snapshot = { project_id: "p", version: { branch: "main", sequence: 2, revision: 2, session_id: "s" } } as Snapshot;
  workspace.sync(snapshot);
  const start = { resultDirectory: dir, settings: { listen: null, nativeListen: true } } as StartRequest;
  const id = randomUUID(), wav = testWav();
  const native = new NativeListening();
  const events: Row[] = [];
  const hostCalls = new Set<string>();
  const session = new ScriptSession(start,
    [{ name: "listen", description: "listen", inputSchema: { type: "object", additionalProperties: true } }],
    async (method, data) => {
      assert.equal(method, "tool");
      assert.equal(data.input.samples[0].id, id);
      hostCalls.add(data.callId);
      const query = data.input.query;
      if (query === "first") await new Promise(resolve => setTimeout(resolve, 30));
      return { privateListenInput: await listenFixture(dir, { query, samples: [{ id, index: 1, start: 0, end: 1, wav }] }) };
    }, (kind, event) => events.push({kind, ...event}), {} as never, workspace, {} as never);
  t.after(() => session.close());
  session.project = async () => ({ id: "p", tracks: [], sections: [], tempoMap: [], timeSignatures: [], chords: [], master: {} });
  const result = await session.execute("execute_script", {
    task: "listen",
    code: `const samples=[{id:"${workspace.ids.encode(id)}"}];
      print(await Promise.all([studio.listen({query:"first",samples}),audio.listen({query:"second",samples})]));`,
  }, snapshot, 1, "script-1", undefined, native);
  assert.equal(result.ok, true, JSON.stringify(result));
  assert.equal(result.status, "queued");
  assert.ok(result.receipts.every((r: Row) => r.status === "queued"));
  const actions = events.find(e => e.kind === "tool_result")!.result.actions;
  assert.deepEqual(new Set(actions.map((a: Row) => a.hostCallId)), hostCalls);
  native.order(["script-1"]);
  assert.deepEqual(native.entries.map(e => e.input.query), ["first", "second"]);
  assert.deepEqual(native.entries.map(e => e.ordinal), [0, 1]);
  assert.deepEqual(native.entries.map(e => e.receipt), result.printed[0].map((r: Row) => workspace.ids.decode(r.receiptId)));
  assert.ok(result.printed[0].every((r: Row) => r.status === "queued" && !("text" in r)));
  assert.ok(!JSON.stringify([result, events, workspace.book]).includes(wav));
  assert.equal(workspace.verification.excerpts?.length ?? 0, 0);
});
test("native review queues only windows that fit together and resumes without a verdict or another render", async t => {
  const exec = new Executor(base);
  t.after(() => exec.close());
  const calls: Row[] = [];
  const sample = {
    audioRender: { id: "mix", seconds: 85 },
    master: { integratedLufs: -13, sampleRate: 48_000 },
  };
  const run = (retry?: Row[]) => exec.run(
    `const report = await audio.reviewFull({review:${JSON.stringify(sample)},windowSeconds:30,overlapSeconds:3,
      retryWindows:${JSON.stringify(retry)}}); print(report);`,
    ["listen"], { tracks: [], sections: [], nativeListen: true }, async (method, args) => {
      assert.equal(method, "listen");
      calls.push(args);
      return { status: "queued", receiptId: "r" + calls.length, windows: [{ index: 1, status: "queued" }] };
    });
  const first = await run();
  assert.ok(!("nativeListen" in first.project));
  const report = first.printed[0];
  assert.equal(report.status, "queued");
  assert.equal(report.complete, false);
  assert.equal(report.error, undefined);
  assert.deepEqual(report.windows.map((w: Row) => w.receiptId), ["r1", "r2"]);
  assert.ok(report.windows.every((w: Row) => w.status === "queued" && !("text" in w)));
  assert.equal(report.windows[0].measuredWindows[0].status, "queued");
  assert.deepEqual(report.missing, [{ index: 3, startSeconds: 54, endSeconds: 84 }, { index: 4, startSeconds: 81, endSeconds: 85 }]);
  assert.equal(report.resumeSeconds, 54);
  const last = (await run(report.missing)).printed[0];
  assert.equal(last.complete, false);
  assert.equal(last.status, "queued");
  assert.deepEqual(last.missing, []);
  assert.deepEqual(calls.map(c => c.samples[0].startSeconds), [0, 27, 54, 81]);
  assert.ok(calls.every(c => c.blind && c.samples[0].id === "mix"));
});
test("native comparisons keep paired samples and the same anonymous order across queued steps", async t => {
  const exec = new Executor(base);
  t.after(() => exec.close());
  const calls: Row[] = [];
  const run = (seed: number, resume?: Row) => exec.run(
    `const sample = id => ({audioRender:{id,seconds:50},master:{integratedLufs:-12,sampleRate:48000}});
     print(await audio.compare(sample("a"),sample("b"),"A/B",undefined,${JSON.stringify(resume)}));`,
    ["listen"], { tracks: [], sections: [], nativeListen: true }, async (_method, args) => {
      calls.push(args);
      return { status: "queued", receiptId: "r" + calls.length };
    }, false, seed);
  const first = (await run(1)).printed[0];
  assert.equal(first.status, "queued");
  assert.equal(first.windows.length, 1);
  assert.equal(first.missing.length, 1);
  assert.equal(calls.length, 1);
  const last = (await run(98765, { order: first.order, missing: summarize(first.missing) })).printed[0];
  assert.deepEqual(last.order, first.order);
  assert.equal(last.windows[0].endSeconds, 50);
  assert.deepEqual(last.missing, []);
  assert.equal(calls.length, 2);
  assert.equal(calls[1].samples[0].startSeconds, first.missing[0].startSeconds);
  for (const c of calls) {
    assert.ok(c.blind);
    assert.deepEqual(c.samples.map((s: Row) => s.id), first.order.map((i: number) => ["a", "b"][i]));
    assert.equal(c.samples[0].startSeconds, c.samples[1].startSeconds);
    assert.equal(c.samples[0].endSeconds, c.samples[1].endSeconds);
  }
  await assert.rejects(run(1, { order: [0, 0], missing: first.missing }), /previous order/);
  assert.equal(calls.length, 2);
});
test("SDK prefix diagnostics and usage calibration retain no plaintext", async () => {
  const { ordered, WireMonitor, sizeOfPrompt } = await import("./runtime/context/context.ts");
  const w = new WireMonitor();
  w.begin();
  w.observe(JSON.stringify({ model: "test", messages: [ordered({ b: 2, a: "private" })] }));
  const first = w.end()!;
  assert.equal(first.stats.wireReason, "cold");
  assert.ok(!JSON.stringify(first).includes("private"));
  w.begin(first.prefix);
  w.observe(JSON.stringify({ model: "test", messages: [{ a: "private", b: 2 }, { a: 3 }] }));
  assert.equal(w.end()!.stats.wireReason, "append");
  w.begin(first.prefix);
  w.observe(JSON.stringify({ model: "test", messages: [{ b: 2, a: "private" }] }));
  assert.equal(w.end()!.stats.wireReason, "history");
  const sample = sizeOfPrompt(
    "system",
    [],
    [
      {
        role: "assistant",
        content: [
          { type: "text", text: "fine", providerOptions: { openai: { encrypted: "x".repeat(50000) } } },
        ],
      },
    ],
    "a",
  );
  assert.ok(sample.raw < 100);
  assert.equal(
    sizeOfPrompt("", [], [], "a", { raw: 10, actual: 5, model: "a" }).estimatedInput,
    Math.ceil(sizeOfPrompt("", [], [], "a").raw / 2),
  );
});

test("doctor distinguishes overlaps, held notes, missing metrics, supplied ranges and monitoring", async () => {
  const exec = new Executor(base);
  const view = {
    revision: 3,
    projectEndBeat: 12,
    sections: [{ name: "B", start: 8, duration: 4 }],
    tracks: [
      {
        id: "v",
        name: "Vocal",
        muted: true,
        clips: [
          {
            name: "phrase",
            start: 4,
            duration: 7,
            notes: [
              { start: 3, duration: 2, pitch: 72 },
              { start: 4.5, duration: 1, pitch: 72 },
            ],
          },
        ],
        automation: [{ target: "volume", points: [{ beat: 14 }] }],
      },
    ],
  };
  try {
    const r = await exec.run(
      "print(project.doctor({review:{revision:3,tracks:[],master:{truePeakDbtp:.4}},ranges:{Vocal:[52,69]}}))",
      [],
      view,
      async () => assert.fail(),
    );
    const d = r.printed[0];
    assert.deepEqual(d.edges[0].held, [72]);
    assert.deepEqual(
      d.issues.map((x: Row) => x.type),
      [
        "overlappingPitch",
        "checkMonitoring",
        "unmeasured",
        "automationBeyondEnd",
        "outsideRange",
        "overFullScale",
      ],
    );
  } finally {
    exec.close();
  }
});
test("concurrent sound searches install on one version and retain input order", async () => {
  const { dispatcher } = await import("./execution/script/batch.ts");
  const calls: Row[] = [];
  const dispatch = dispatcher(
    async (method, args) => {
      calls.push({ method, ...args });
      return {
        resources: { privateDeltaMiB: 64 },
        instruments: args.input.assignments.map((x: Row) => ({ ...x, committed_version: { revision: 2 } })),
      };
    },
    [{ name: "load_instruments", description: "", inputSchema: {} }],
  );
  const assigned = await Promise.all(
    ["a", "b"].map((id) =>
      dispatch("set_track_source", { track_id: id, source: { type: "instrument", id: "s" + id } }, id),
    ),
  );
  assert.equal(calls.length, 1);
  assert.equal(calls[0].name, "load_instruments");
  assert.equal(assigned.reduce((sum, x) => sum + (x.resources?.privateDeltaMiB ?? 0), 0), 64);
  assert.deepEqual(
    assigned.map((x) => x.instrument_id),
    ["sa", "sb"],
  );
});

test("Astra sequential and Sol timed lines use native tuples and the same bar writer", async () => {
  const exec = new Executor(base);
  const view = {
    tracks: [],
    tempoMap: [{ beat: 0, bpm: 106 }],
    timeSignatures: [{ beat: 0, numerator: 4, denominator: 4 }],
    sections: [{ name: "A", start: 4, duration: 4 }],
    chords: [],
  };
  try {
    const script = `
      const f=project.addTrack('F1','concert_flute',{volumeDb:-5});
      const b=section("A").bars[0];
      b.line(f,[[null,.5],[69,.5],[72,1]],{gate:.9,velocity:84});
      b.line(f,[[69,2,1,88],[72,3.5,1.5]]);
      print(music.line([[0,1],[1,1]],{timing:.01,dynamics:3}).notes)
    `;
    const run = () => exec.run(script, [], view, async () => assert.fail(), false, 82);
    const result = await run();
    assert.deepEqual(result.printed, (await run()).printed);
    const c = result.project.tracks[0].clips[0];
    assert.equal(c.duration, 5);
    assert.deepEqual(
      c.notes.map((n: Row) => [n.pitch, n.start, n.duration, n.velocity]),
      [
        [69, 0.5, 0.45, 84],
        [72, 1, 0.9, 84],
        [69, 2, 1, 88],
        [72, 3.5, 1.5, 90],
      ],
    );
    assert.equal(plan(view, result.project, result.queued).at(-1)?.args.notes.length, 4);
  } finally {
    exec.close();
  }
});

test("temporary sharing violations retry atomically and persistent errors keep the prior book", async () => {
  const fs = await import("node:fs/promises");
  const { tmpdir } = await import("node:os");
  const { storeFile } = await import("./runtime/receipts/data.ts");
  const dir = await fs.mkdtemp(join(tmpdir(), "hh-book-"));
  const path = join(dir, "work.json");
  const busy = Object.assign(Error("busy"), { code: "EPERM" });
  try {
    await storeFile(path, { revision: 1 });
    let calls = 0;
    await storeFile(path, { revision: 2 }, async (from, to) => {
      assert.equal(JSON.parse(await fs.readFile(path, "utf8")).revision, 1);
      if (++calls < 3) throw busy;
      await fs.rename(from, to);
    });
    assert.equal(calls, 3);
    await assert.rejects(
      storeFile(path, { revision: 3 }, async () => {
        throw busy;
      }),
      /busy/,
    );
    assert.equal(JSON.parse(await fs.readFile(path, "utf8")).revision, 2);
    assert.deepEqual(await fs.readdir(dir), ["work.json"]);
  } finally {
    await fs.rm(dir, { recursive: true, force: true });
  }
});

test("vocal bar numbers follow the destination meter and replacing a clip checks its actual length", async () => {
  const exec = new Executor(base);
  const view = {
    tracks: [{ id: "v", name: "Voice", clips: [{ id: "c", name: "B", start: 8, duration: 6, notes: [] }] }],
    sections: [],
    timeSignatures: [
      { beat: 0, numerator: 4, denominator: 4 },
      { beat: 8, numerator: 3, denominator: 4 },
    ],
    keySignature: { rootPitchClass: 0, mode: "major" },
  };
  const run = (hold: number) =>
    exec.run(
      `const line=vocal.line(2,"云","1",[0],${hold});
    vocal.submit(vocal.score({type:"replace_clip",trackId:"v",clipId:"c"},[line]))`,
      [],
      view,
      async () => assert.fail(),
    );
  try {
    const result = await run(3);
    assert.equal(result.queued[0].spec.notes[0].start, 3);
    await assert.rejects(run(3.1), /out-of-range/);
  } finally {
    exec.close();
  }
});

test("instrument load reuses isolated probes, including quiet or unavailable results", async () => {
  const checks = new SourceChecks();
  checks.set("keys");
  checks.set("keys", { status: "measured", peak_dbfs: -16, onset_ms: 12 });
  checks.set("bass", { status: "no_signal", window_ms: 500 });
  checks.set("gtr", { status: "unavailable", error: "offline" });
  const rows = await checks.results(async () => assert.fail("unnecessary project bounce"));
  assert.deepEqual(rows.map(r => r?.status), ["signal", "quiet", "unmeasured"]);
  assert.equal(rows[0]?.peakDbfs, -16);
  assert.equal(rows[2]?.error, "offline");
  checks.set("keys");
  const mixed = await checks.results(async ids => {
    assert.deepEqual(ids, ["keys"]);
    return [{ id: "keys", status: "quiet" }];
  });
  assert.equal(mixed[0]?.status, "quiet");
});

test("one chat can alternate Tools and Script with one persistent ID dictionary", async () => {
  const { ShortIds: ToolIds } = await import("./runtime/receipts/shortIds.ts");
  const dir = await mkdtemp(join(tmpdir(), "humhum-modes-"));
  try {
    const original = { track_id: randomUUID() };
    const tools = await ToolIds.open(dir);
    const first = tools.convert(original, false);
    await tools.save();
    const script = await ShortIds.open(dir);
    const second = script.short(original);
    await script.save();
    assert.deepEqual(first, second);
    assert.deepEqual(script.full({ ...first as Row, text: (first as Row).track_id }), { ...original, text: (first as Row).track_id });
    assert.deepEqual((await ToolIds.open(dir)).convert(first, true), original);
    assert.deepEqual((await ShortIds.open(dir)).full(second), original);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("Gemini simultaneous parameter writes share a capture and respect read and instance boundaries", async () => {
  const calls: Row[] = [];
  const dispatch = dispatcher(async (_method, call) => {
    calls.push(call);
    if (call.name === "set_vst3_parameters") return {ok:true, observed_parameters: [...call.input.parameters].reverse(),
      resources:{privateDeltaMiB:15}, committed_version:{revision:2}};
    return {ok:true};
  }, [{name:"set_vst3_parameters",description:"",inputSchema:{}}]);
  const write = (param_id:number,instance_id="fx") =>
    dispatch("set_vst3_parameter",{instance_id,param_id,normalized_value:0.4},String(param_id));
  const r = await Promise.all([write(1),write(2),write(3,"fx2"),dispatch("get_track",{},"read"),write(4)]);
  assert.deepEqual(calls.map(c=>c.name),["set_vst3_parameters","set_vst3_parameter","get_track","set_vst3_parameter"]);
  assert.deepEqual(r.slice(0,2).map(x=>x.observed_parameter.param_id),[1,2]);
  assert.equal(r.filter(x=>x.resources).length,1);
  await Promise.all([write(5),write(5)]);
  assert.equal(calls.length,6);
});

test("VST parameter type checking catches a missing normalizedValue before any host call", async () => {
  const exec = new Executor(base);
  try {
    const check = (key:string) => exec.run("await studio.setVst3Parameter({instanceId:'fx',paramId:3,"+key+":0.5})",
      ["setVst3Parameter"], {}, async () => assert.fail(), true);
    await assert.rejects(check("value"), /TS\d+/);
    assert.ok((await check("normalizedValue")).checked);
  } finally { exec.close(); }
});

test("a batch of 17 vocal generations uses bounded preparation and keeps results ordered", async () => {
  const sizes: number[] = [];
  const dispatch = dispatcher(async (method, call) => {
    if (method === "tool") { sizes.push(1); return call.input; }
    assert.equal(method, "prepares");
    sizes.push(call.calls.length);
    return call.calls.map((c:Row)=>c.input);
  }, []);
  const results = await Promise.all(Array.from({length:17}, (_,i)=> dispatch("render_vocal",{index:i},String(i))));
  assert.deepEqual(sizes,[8,8,1]);
  assert.ok(results.every((r,i)=>r.index===i));
});

test("script projection preserves a long labelled excerpt and versioned line/symbol edits",async(t)=>{
  assert.match(JSON.stringify(summarize([["label","start-of-answer"+"文".repeat(10000)]])),/start-of-answer/);
  const dir=await mkdtemp(join(tmpdir(),"hh-symbol-"));
  t.after(()=>rm(dir,{recursive:true,force:true}));
  const book={scripts:{}};
  const call=(args:Row)=>library(book,dir,{key:"p",...args},async()=>({}));
  await call({value:"function hook(){return 6}\nconst second=1;"});
  await call({expectedVersion:1,patch:{symbol:"hook",replace:"function hook(){return 7}"}});
  await call({expectedVersion:2,patch:{lines:[2,2],replace:"const second=2;"}});
  assert.equal((await call({})).value,"function hook(){return 7}\nconst second=2;");
  await assert.rejects(call({expectedVersion:1,patch:{lines:[1,2],replace:""}}),/Stale/);
});

test("transaction-local singer gets mixer and replacement effects through the host alias",async t=>{
  const exec=new Executor(base);
  t.after(()=>exec.close());
  const view={tracks:[],sections:[]};
  const r=await exec.run(`
    const singer=vocal.submit(vocal.score({type:"new_track",trackName:"Lead",start:0,duration:4},[
      vocal.line({lyrics:"春",at:0,pitches:[62],hold:1})
    ]));
    singer.volumeDb=-5;
    track("Lead").appendFx(eq(highpass(70)));
    singer.replaceFx(eq(highpass(90)));
  `,[],view,async()=>assert.fail());
  const steps=plan(view,r.project,r.queued);
  assert.deepEqual(steps.map(s=>s.tool),["submit_vocal_score","update_mixer","edit_effect_chain"]);
  for(const s of steps.slice(1)) assert.equal(s.args.target,"$"+steps[0].as+".track_id");
});

test("review rejects beat ranges on a captured file and releases successful listeners independently",async t=>{
  const exec=new Executor(base);
  t.after(()=>exec.close());
  const view={tracks:[],sections:[]};
  await assert.rejects(exec.run("await audio.reviewFull({review:{},range:{start:135,end:183}})",["listen"],view,async()=>assert.fail()),/startSeconds/);
  const sequence:string[]=[];
  const r=await exec.run(`
    const both=await Promise.all([audio.listen({query:"slow"}),audio.listen({query:"fast"}).then(()=>audio.listen({query:"next"}))]);
    print(both);
  `,["listen"],view,async(_,args)=>{
    if(args.query==="slow"){
      await new Promise(resolve=>setTimeout(resolve,150));
      sequence.push("slow");throw Error("timeout")
    }
    sequence.push(args.query);
    return {text:"ok"};
  });
  assert.deepEqual(sequence,["fast","next","slow"]);
  assert.equal(r.printed[0][0].ok,false);
  assert.equal(r.printed[0][1].text,"ok");
});

test("phrase transformations preserve input and duplicate words require an explicit occurrence",async()=>{
 const exec=new Executor(base);
 const view={keySignature:{rootPitchClass:0,mode:"major"},tracks:[],timeSignatures:[{beat:0,numerator:4,denominator:4}],sections:[]};
 const run=(source:string)=>exec.run(source,[],view,async()=>assert.fail());
 try{
   const result=await run(`
     const a=music.line([[60,1],[64,1],[67,1]]);
     const p=a.invert(60).fit(55,72).replace(2,"A4").repeat(2,4).swing(.5,.1).dynamics(50,80).legato(.1);
     print(p.notes,a.notes,music.voicing([60,64,67],1,[64,67,72]),p.humanize(42).notes,p.humanize(42).notes);
     const l=vocal.line({at:0,lyrics:"你，你好",pitches:[60,61,62],steps:[1,1],hold:1}).transpose(2);
     l.notes[2].pitch="G4";l.words("你",2).vowelOffsetMs=-25;
     print(vocal.score({type:"new_clip",trackId:"v",clipName:"L",start:0,duration:4},[l]));
   `);
   const [p,a,v,x,y]=result.printed[0];
   assert.equal(p.length,6);assert.equal(a[1].pitch,64);assert.deepEqual(x,y);assert.deepEqual(v,[64,67,72]);
   assert.equal(result.printed[1].notes[2].pitch,67);
   assert.deepEqual(result.printed[1].controls,[{noteKey:"n1",vowelOffsetMs:-25}]);
   await assert.rejects(run('vocal.line(1,"你好你好","1234",[0,1,2,3],1).words("你好")'),/occurrence/);
 } finally {exec.close()}
});

test("doctor isolates harmony marker gaps without guessing chords from attacks", async () => {
  const exec = new Executor(base);
  const view = {
    revision: 3,
    sections: [],
    chords: [24, 0, 36].map((start) => ({ start, duration: start === 0 ? 16 : 4 })),
    tracks: [
      {id:"bass",name:"Bass",clips:[{name:"line",start:12,duration:16,notes:[{pitch:45,start:4,duration:1}]}]},
      {id:"copy",name:"Copy",muted:true,clips:[{name:"old",start:28,duration:4,notes:[{pitch:40,start:0,duration:1}]}]},
    ],
  };
  try {
    const r = await exec.run("print(project.doctor().issues);print(project.doctor({start:17,end:25}).issues)", [], view, async()=>assert.fail());
    assert.deepEqual(r.printed[0].map((issue: Row) => issue.type), ["checkMonitoring", "chordMarkerGap"]);
    assert.deepEqual(r.printed[0][1], { type: "chordMarkerGap", start: 16, end: 24, tracks: ["bass"] });
    assert.deepEqual(r.printed[1], []);
  } finally { exec.close(); }
});
