import { ApiUsage } from "./runtime/telemetry/apiUsage.ts";
import { connectionRetry, listenModel } from "./media/listen.ts";
import { describe } from "./execution/script/types.ts";
import type { AgentSettings } from "./protocol.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { agentSpec, fromHost, toHost } from "./composition/shared/musicContract.ts";
import { plan } from "./execution/script/project.ts";

test("r88-scale cleanup reconciles unchanged notes on 181 clips, including 24 vocal clips", () => {
  const clips = Array.from({ length: 181 }, (_, i) => ({
    id: "c" + i,
    type: i < 24 ? "vocal" : "midi",
    notes: Array.from({ length: 48 }, (_, j) => ({
      id: i + "_" + j,
      pitch: 60 + (j % 12),
      start: j,
      duration: 1,
      velocity: 91,
      channel: 2,
    })),
  }));
  const p = { sections: [], tracks: [{ id: "t", clips }] };
  const next = {
    ...p,
    tracks: [
      {
        id: "t",
        clips: clips.map((c) => ({
          ...c,
          notes: c.notes.map(({ start, duration, pitch, velocity }) => ({
            start,
            duration,
            pitch,
            velocity,
          })),
        })),
      },
    ],
  };
  assert.deepEqual(plan(p, next), []);
  next.tracks[0].clips[9].notes[0].velocity = 100;
  const steps = plan(p, next);
  assert.equal(steps.length, 1);
  assert.equal(steps[0].tool, "patch_notes");
  assert.equal(steps[0].args.patches[0].note_id, "9_0");
});

test("automation ranges depend on lane and unknown nested keys do not widen selections", () => {
  const lane = (type: string, value: number) =>
    toHost("set_automation_lane", { lane: { target: { type }, points: [{ beat: 0, value }] } });
  assert.throws(() => lane("pan", -20), /points.*pan/);
  assert.throws(() => lane("low_pass", 0.3), /Hz/);
  assert.equal(lane("volume", -20).lane.points[0].value, -20);
  assert.throws(
    () =>
      toHost(
        "tool",
        { notes: [{ vel: 34 }] },
        {
          name: "tool",
          description: "",
          inputSchema: {
            properties: { notes: { items: { $ref: "#/$defs/N" } } },
            $defs: { N: { properties: { velocity: { type: "integer" } } } },
          },
        },
      ),
    /vel.*unknown field.*velocity/,
  );
  assert.equal(toHost("edit_arrangement", { type: "set_clip_muted", muted: true }).muted, true);
});

test("agent schema, batch, tuple and vocal inputs share the MIDI scale including ambiguous 1", () => {
  const spec = agentSpec({
    name: "write_notes",
    description: "",
    inputSchema: {
      $defs: {
        Note: {
          properties: {
            start_beat: { type: "number" },
            duration_beats: { type: "number" },
            velocity: { type: "number" },
          },
          required: ["velocity", "start_beat"],
        },
      },
    },
  });
  const note = (spec.inputSchema as any).$defs.Note;
  assert.deepEqual(note.required, ["velocity", "start"]);
  assert.equal(note.properties.velocity.maximum, 127);
  assert.equal(note.properties.velocity.type, "integer");
  const mixed = toHost("apply_project_edits", {
    steps: [
      {
        tool: "write_notes",
        args: { notes: [{ pitch: 60, start: 0, duration: 1, velocity: 1 }, [61, 0, 1, 127]] },
      },
      { tool: "submit_vocal_score", args: { notes: [{ pitch: 60, start: 1, duration: 2, velocity: 127 }] } },
      { tool: "update_mixer", args: { muted: true, pan: -0.2 } },
    ],
  });
  assert.deepEqual(mixed.steps[0].args.notes, [
    { pitch: 60, start_beat: 0, duration_beats: 1, velocity: 1 / 127 },
    [61, 0, 1, 127],
  ]);
  assert.equal(mixed.steps[1].args.notes[0].velocity, 1);
  assert.deepEqual(mixed.steps[2].args, { mute: true, pan: -0.2 });
  const vocal = fromHost("get_vocal_clip", {
    clip: {
      content: { type: "symbolic", notes: mixed.steps[1].args.notes, vocal: { syllables: [{ text: "歌" }] } },
    },
  });
  assert.equal(vocal.clip.notes[0].velocity, 127);
  assert.equal(vocal.clip.notes[0].start, 1);
  assert.equal(vocal.clip.syllables[0].text, "歌");
  assert.equal(fromHost("set_track_source", { probe: { velocity: 1, pitches: [60] } }).probe.velocity, 1);
  assert.equal(
    fromHost("probe_instrument", { responses: [{ pitch: 36, velocity: 96 }] }).responses[0].velocity,
    96,
  );
});

test("reject mistaken selections and collect all batch unit errors with paths", () => {
  assert.throws(() => toHost("query_notes", { track_id: "t", clip_id: "c" }), /track_ids/);
  assert.throws(
    () =>
      toHost("apply_project_edits", {
        steps: [
          { tool: "update_mixer", args: { pan: -20 } },
          { tool: "write_notes", args: { notes: [{ velocity: 0.9, start: -0.1 }, [60, 0, 1, 0]] } },
        ],
      }),
    /steps\[0\].*pan[\s\S]*steps\[1\].*velocity[\s\S]*start[\s\S]*notes\[1\]/,
  );
});

test("render, nested preview, voice and parameter self-identities", () => {
  const telemetry = {
    track_metrics: [{ track_id: "t", track_name: "p", integrated_lufs: -23 }],
    integrated_lufs: -14,
    masking_hotspots: [],
  };
  const r = fromHost("render_and_analyze", { telemetry, reference_telemetry: telemetry });
  assert.equal(r.master.integrated_lufs, -14);
  assert.deepEqual(r.tracks, [{ id: "t", name: "p", integrated_lufs: -23 }]);
  assert.deepEqual(r.reference.tracks, r.tracks);
  assert.equal(
    fromHost("find_vocal_voices", { voices: [{ voice: { voice_id: "v", language: "zh" } }] }).voices[0].voice
      .id,
    "v",
  );
  assert.equal(fromHost("list_vst3_parameters", { parameters: [{ param_id: 7 }] }).parameters[0].id, 7);
});

test("identity-free cleaning cannot replace vocal bindings or lose incidental metadata", () => {
  const clip = {
    id: "c",
    type: "vocal",
    syllables: [{ text: "歌", noteIds: ["n"] }],
    notes: [{ id: "n", pitch: 60, start: 0, duration: 1, velocity: 94, channel: 2, humanizeOffsetMs: 4 }],
  };
  const p = { tracks: [{ id: "t", clips: [clip] }], sections: [] };
  const next: any = structuredClone(p);
  const edited = next.tracks[0].clips[0];
  edited.notes = [{ pitch: 60, start: 0, duration: 1, velocity: 90 }];
  assert.deepEqual(plan(p, next), [
    {
      tool: "patch_notes",
      args: { track_id: "t", clip_id: "c", patches: [{ note_id: "n", velocity: 90 / 127 }] },
    },
  ]);
  edited.notes[0].pitch = 72;
  assert.throws(() => plan(p, next), /binding|syllable|vocal/i);
});

test("draft and direct reads use the same track, clip and mixer field names", () => {
  const track = { id: "t", name: "Bass", kind: "instrument", source: { type: "native_synth" } };
  const mix = { pan: -0.2, volume_db: -4, mute: true };
  const overview = fromHost("get_project_overview", {
    project_id: "p",
    project_name: "Demo",
    tracks: [{ ...track, ...mix }],
  });
  const details = fromHost("get_track", { ...track, mixer: mix });
  for (const key of ["id", "name", "type", "source", "muted", "volume_db", "pan"])
    assert.deepEqual(overview.tracks[0][key], details[key]);
  assert.equal(overview.name, "Demo");
  assert.equal(details.type, "instrument");
  assert.equal(details.muted, true);
  assert.deepEqual(fromHost("get_clip", { midi_events: [], expression_lanes: [] }), {
    events: [],
    expressions: [],
  });
  const info = describe("studio.queryNotes", [
    {
      name: "query_notes",
      description: "",
      inputSchema: {
        type: "object",
        properties: { track_ids: { type: "array" } },
        required: ["track_ids"],
      },
    },
  ]) as any;
  assert.deepEqual(info.schema.required, ["trackIds"]);
  assert.ok(info.schema.properties.trackIds);
});

test("CC, pitch bend, probe and multi-part draft report all bad fields before dispatch", () => {
  assert.throws(
    () =>
      toHost("edit_midi_events", {
        events: [
          { type: "control_change", cc: 150, channel: 17, value: 0.25 },
          { type: "pitch_bend", value: 16384 },
        ],
      }),
    /channel[\s\S]*cc[\s\S]*127[\s\S]*16383/,
  );
  assert.throws(
    () => toHost("probe_instrument", { velocities: [0.3], pitches: [135] }),
    /velocities[\s\S]*pitches/,
  );
  assert.throws(
    () =>
      plan(
        { tracks: [] },
        {
          tracks: [
            { name: "A", pan: -20 },
            { name: "B", clips: [{ notes: [{ pitch: 62, velocity: 0.9, start: -1, duration: 0.1 }] }] },
          ],
        },
      ),
    /A.pan[\s\S]*B.*velocity[\s\S]*start/,
  );
});

test("inspection telemetry distinguishes first uses, repeated lookups and failures after a lookup", () => {
  const usage = new ApiUsage();
  assert.equal(usage.record("inspect_api", { query: "studio.queryNotes" }).repeatedInspection, false);
  assert.equal(usage.record("inspect_api", { query: "studio.queryNotes" }).repeatedInspection, true);
  const input = { code: "Object.keys(await studio.queryNotes({trackId:'t'}))" };
  const r = usage.record("execute_script", input, "TS2353 unknown field");
  assert.ok(r.fieldError && r.failedAfterInspection);
  assert.equal(r.objectKeysInSource, 1);
  assert.deepEqual(r.firstUses, ["studio.queryNotes"]);
  assert.deepEqual(usage.record("execute_script", input).firstUses, []);
  assert.equal(usage.record("write_notes", {}, "velocity expected 1..127").unitError, true);
});

test("only consecutive typed connection errors pause the listening route within this run", () => {
  const settings = {} as AgentSettings;
  const check = connectionRetry(settings);
  const timeout = { cause: { code: "UND_ERR_CONNECT_TIMEOUT" } };
  check(timeout);
  check({ statusCode: 503 });
  check(timeout);
  assert.throws(() => check(timeout), /UND_ERR_CONNECT_TIMEOUT/);
  assert.throws(() => listenModel(settings), /秒后重试/);
});

test("allOf, nullable refs and discriminated unions retain both flattened fields and constraints",()=>{
  const inputSchema={$defs:{Selector:{properties:{plugin_id:{type:"string"}}}},type:"object" as const,properties:{
    source:{anyOf:[{type:"null"},{allOf:[{$ref:"#/$defs/Selector"},{oneOf:[{properties:{type:{const:"external"},bank:{}},required:["type"]},{properties:{type:{const:"other"},value:{}},required:["type"]}]}]}]}
  }};
  const run=(source:any)=>toHost("tool",{source},{name:"tool",description:"",inputSchema});
  run(null);
  run({type:"external",plugin_id:"p",bank:"b"});
  assert.throws(()=>run({type:"external",plugin_id:"p",value:3}),/value/);
});
test("direct and queued batch steps validate the same tool properties", () => {
  const registry = [
    {
      name: "update_mixer",
      description: "",
      inputSchema: {
        type: "object" as const,
        properties: { target: { type: "string" }, pan: { type: "number" } },
      },
    },
  ];
  const step = { tool: "update_mixer", args: { target: "guitar", panning: 0.5 } };
  assert.throws(
    () => toHost("apply_project_edits", { steps: [step] }, undefined, registry),
    /steps.*panning.*unknown/,
  );
  const view = { tracks: [], sections: [] };
  assert.throws(() => plan(view, view, [{ kind: "edit", ...step }], registry), /panning.*unknown/);
  assert.throws(() => toHost("probe_instrument", { controls: [[7, 129]] }), /CC/);
  assert.equal(
    fromHost("load_instruments", { instruments: [{ instrument_id: "p", plugin_name: "A" }] }).instruments[0]
      .id,
    "p",
  );
});
