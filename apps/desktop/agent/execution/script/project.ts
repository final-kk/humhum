import { checkEditNumbers } from "../../../src/types/numeric.ts";
import { numericDraft } from "./numeric.ts";
import type { ToolSpec } from "../../protocol.ts";
import { fromHost, toHost, velocityMidi } from "../../composition/shared/musicContract.ts";
import { isDeepStrictEqual as eq } from "node:util";
import { camel, snake, transform, type Row } from "../../runtime/receipts/data.ts";
export type Call = { name: string; input: Row };
export type ReadBatch = (queries: Call[]) => Promise<Row[]>;

async function pages(read: ReadBatch, queries: Call[]) {
  const data: Row[] = [];
  for (let i = 0; i < queries.length; i += 16) {
    const page = queries.slice(i, i + 16);
    const batch = await read(page.map((q) => ({ ...q, input: { ...q.input, limit: 1024 } })));
    if (batch.length !== page.length) throw Error("Incomplete project read");
    for (const [j, v] of batch.entries()) {
      if (v.error) throw Error(v.error);
      let cursor = v.next_cursor;
      const q = page[j];
      const seen = new Set();
      while (cursor) {
        if (seen.has(cursor)) throw Error("Repeated page cursor");
        seen.add(cursor);
        const [next] = await read([{ name: q.name, input: { ...q.input, limit: 1024, cursor } }]);
        if (next.error) throw Error(next.error);
        for (const k of ["tracks", "clips", "notes", "syllables", "midi_events", "expression_lanes", "take_groups"]) {
          if (!next[k]) continue;
          for (const item of next[k]) {
            const existing =
              k === "expression_lanes"
                ? v[k]?.find((a: Row) => a.kind === item.kind)
                : k === "take_groups"
                  ? v[k]?.find((a: Row) => a.group_id === item.group_id)
                  : undefined;
            if (existing) {
              for (const part of ["points", "takes", "comp"])
                if (item[part]) existing[part].push(...item[part]);
            } else (v[k] ??= []).push(item);
          }
        }
        cursor = next.next_cursor;
      }
      data.push(v);
    }
  }
  return data;
}
const from = (v: any) => transform(fromHost("project",v), camel);
const to = (v: any) => toHost("draft",transform(v, snake));
export async function hydrate(read: ReadBatch) {
  const [overview] = await pages(read, [{ name: "get_project_overview", input: {} }]);
  const tracks = await pages(
    read,
    overview.tracks.map((t: Row) => ({ name: "get_track", input: { track_id: t.id } })),
  );
  const clips = await pages(
    read,
    tracks.flatMap((t) =>
      t.clips.map((c: Row) => ({ name: "get_clip", input: { track_id: t.id, clip_id: c.id } })),
    ),
  );
  const { tempo_map, time_signatures, sections, chord_track, ...other } = overview.global;
  let index = 0;
  return {
    id: overview.project_id,
    name: overview.project_name,
    revision: overview.revision,
    branch: overview.active_branch,
    tempoMap: from(tempo_map),
    timeSignatures: from(time_signatures),
    sections: from(sections ?? []),
    chords: from(chord_track ?? []),
    ...from(other),
    master: from(overview.master),
    constraints: from(overview.constraints),
    tracks: tracks.map((t) => ({
      id: t.id,
      name: t.name,
      type: t.kind,
      color: t.color,
      profileId: t.profile_id,
      source: from(t.source),
      input: from(t.input),
      volumeDb: t.mixer.volume_db,
      pan: t.mixer.pan,
      muted: t.mixer.mute,
      solo: t.mixer.solo,
      outputBusId: t.mixer.output_target?.bus_id ?? "master",
      automation: from(t.automation),
      effects: from(t.dsp_chain),
      sends: from(t.sends),
      takes: from(t.take_groups),
      clips: t.clips.map((idx: Row) => {
        const c = clips[index++];
        if (c.id !== idx.id || c.track_id !== t.id) throw Error("Clip selection changed");
        return {
          id: c.id,
          name: c.name,
          type: c.type ?? c.content?.type ?? "midi",
          ...(c.type === "vocal" && {syllables:from(c.syllables ?? [])}),
          start: c.start_beat,
          duration: c.duration_beats,
          muted: c.muted,
          notes: (c.notes ?? []).map(({ start_beat, duration_beats, velocity, ...n }: Row) => ({
            ...from(n),
            start: start_beat,
            duration: duration_beats,
            velocity: velocityMidi(velocity),
          })),
          events: from(c.midi_events ?? []),
          expressions: from(c.expression_lanes ?? []),
          ...(c.content ? { content: from(c.content) } : {}),
        };
      }),
    })),
  };
}

type Step = { tool: string; args: Row; as?: string };
const omit = (o: Row, keys: string[]) =>
  Object.fromEntries(Object.entries(o).filter(([k]) => !keys.includes(k) && o[k] !== undefined));
function protect(a: Row, b: Row, keys: string[], target: string) {
  const field = Object.keys({ ...a, ...b }).find((k) => !keys.includes(k) && !eq(a[k], b[k]));
  if (field)
    throw Error(
      target + "." + field + " is read-only or unknown. Use inspect('studio') for dedicated operations.",
    );
}
function match(
  old: Row[],
  fresh: Row[],
  kind: string,
  remove: (x: Row) => void,
  edit: (x: Row, y: Row) => void,
  add: (x: Row) => void,
) {
  if (!Array.isArray(fresh)) throw Error(kind + " must be an array");
  const map = new Map(old.map((x) => [x.id, x]));
  for (const x of fresh) {
    if (x.id === undefined) {
      add(x);
      continue;
    }
    const prev = map.get(x.id);
    if (!prev)
      throw Error("Unknown or duplicate " + kind + " ID " + x.id + ". Omit id when creating copies.");
    map.delete(x.id);
    if (!eq(prev, x)) edit(prev, x);
  }
  for (const x of map.values()) remove(x);
}
const midi = (n: Row): Row => {
  return {
    ...to(omit(n, ["start", "duration", "velocity"])),
    start_beat: n.start,
    duration_beats: n.duration,
    velocity: n.velocity / 127,
  };
};
// A map over plain note data may omit identity and expression. Reattach only
// unambiguous matches. Never choose between unisons by array order.
function preserveNotes(before: Row[], after: Row[], clip: Row) {
  const kept = new Set(after.map(n => n.id).filter(Boolean));
  const missing = before.filter(n => !kept.has(n.id));
  if (!missing.length || !after.some(n => n.id === undefined)) return after;
  const key = (n: Row) => [n.start,n.pitch,n.duration].join("/");
  const byTime = new Map<string, Row[]>();
  for (const n of missing) {
    const k=key(n);
    if (!byTime.has(k)) byTime.set(k,[]);
    byTime.get(k)!.push(n);
  }
  const count = new Map<string,number>();
  for(const n of after) if(n.id===undefined) count.set(key(n),(count.get(key(n))??0)+1);
  const result = after.map(n => {
    if(n.id!==undefined || count.get(key(n))!==1) return n;
    const choices = byTime.get(key(n))?.filter(old=>n.channel===undefined || n.channel===(old.channel??1));
    if (choices?.length!==1) return n;
    kept.add(choices[0].id);
    return {...choices[0],...n,id:choices[0].id};
  });
  const lost=missing.filter(n=>!kept.has(n.id));
  if (lost.length && (clip.type==="vocal" || lost.some(n=>n.performance || n.articulation || n.humanizeOffsetMs || (n.channel??1)!==1)))
    throw Error("Clip "+clip.id+": ambiguous rebuild would lose "+lost.length+" note identities or vocal bindings. Keep note IDs, delete explicitly or submit a complete vocal score.");
  return result;
}
// Validate the full draft before constructing commands so one repair can cover
// independent mistakes across several parts. Do not quantize unchanged notes.
function preflight(after:Row) {
  const errors:string[]=[];
  const checkPan=(item:Row,path:string)=>{
    const pan=item?.pan;
    if(pan!=null && (!Number.isFinite(pan) || pan < -1 || pan > 1))
      errors.push(path+".pan = "+pan+" expected -1..1, 0 center (-0.2 is 20% left)");
  };
  checkPan(after.master,"master");
  for(const [i,t] of (after.tracks??[]).entries()) {
    const path="tracks["+i+"] "+(t.name??t.id??"");
    checkPan(t,path);
    for(const [j,c] of (t.clips??[]).entries()) {
      for(const [k,n] of (c.notes??[]).entries()) {
        const at=path+".clips["+j+"].notes["+k+"].";
        if(!Number.isInteger(n.pitch) || n.pitch<0 || n.pitch>127) errors.push(at+"pitch = "+n.pitch+" expected MIDI 0..127");
        if(!Number.isInteger(n.velocity) || n.velocity<1 || n.velocity>127) errors.push(at+"velocity = "+n.velocity+" expected MIDI integer 1..127");
        if(n.channel!==undefined && (!Number.isInteger(n.channel) || n.channel<1 || n.channel>16)) errors.push(at+"channel = "+n.channel+" expected 1..16");
        if(!Number.isFinite(n.start) || n.start<0) errors.push(at+"start = "+n.start+" expected clip-local beat >= 0");
        if(!Number.isFinite(n.duration) || n.duration<=0) errors.push(at+"duration = "+n.duration+" expected beats > 0");
        if(errors.length>=32) throw Error(errors.join("\n"));
      }
    }
  }
  if(errors.length) throw Error(errors.join("\n"));
}
export function plan(before: Row, after: Row, queued: Row[] = [], registry?: readonly ToolSpec[]): Step[] {
  after = numericDraft(before, after);
  preflight(after);
  const steps: Step[] = [];
  const references = new Map<Row, string>();
  const add = (tool: string, args: Row, alias?: string) => {
    steps.push({ tool, args, ...(alias ? { as: alias } : {}) });
  };
  const arrange = (type: string, fields: Row) => add("edit_arrangement", { type, ...fields });
  const global: Row = {};
  protect(
    before,
    after,
    [
      "tracks",
      "tempoMap",
      "timeSignatures",
      "name",
      "sections",
      "master",
      "chords",
      "keySignature",
      "loopRegion",
    ],
    "project",
  );
  for (const k of ["name", "tempoMap", "timeSignatures", "loopRegion"])
    if (!eq(before[k], after[k])) global[snake(k)] = to(after[k]);
  if (!eq(before.keySignature, after.keySignature)) {
    global.key_mode = after.keySignature.mode;
    global.key_root_pitch_class = after.keySignature.rootPitchClass;
  }
  if (Object.keys(global).length) add("set_global_context", global);
  if (!eq(before.chords, after.chords))
    add("edit_chords", {
      action: "replace_all",
      chords: to(after.chords.map((chord: Row) => omit(chord, ["id"]))),
    });
  match(
    before.sections,
    after.sections,
    "section",
    (x) => arrange("delete_section", { section_id: x.id }),
    (_, x) => arrange("update_section", { section: to(x) }),
    (x) => arrange("add_section", to(x)),
  );
  const mix = (target: string, a: Row, b: Row) => {
    const args: Row = { target };
    for (const k of ["volumeDb", "pan", "muted", "solo", "outputBusId"])
      if (!eq(a[k], b[k])) args[k === "muted" ? "mute" : snake(k)] = b[k];
    if (Object.keys(args).length > 1) add("update_mixer", args);
  };
  if (!eq(before.master, after.master)) {
    protect(before.master, after.master, ["volumeDb", "pan", "muted", "solo"], "master");
    mix("master", before.master, after.master);
  }
  function clips(track_id: string, prev: Row[], next: Row[]) {
    match(
      prev,
      next,
      "clip",
      (c) => arrange("delete_clip", { track_id, clip_id: c.id }),
      (a, c) => {
        protect(a, c, ["name", "start", "duration", "muted", "notes", "events", "expressions"], "clip");
        const ref = { track_id, clip_id: c.id };
        if (c.name !== a.name) arrange("rename_clip", { ...ref, name: c.name });
        if (c.muted !== a.muted) arrange("set_clip_muted", { ...ref, muted: c.muted });
        if (c.start !== a.start || c.duration !== a.duration)
          arrange("move_clip", { ...ref, start_beat: c.start, duration_beats: c.duration });
        const patches: Row[] = [],
          note_ids: string[] = [],
          notes: Row[] = [];
        match(
          a.notes,
          preserveNotes(a.notes, c.notes, a),
          "note",
          (n) => note_ids.push(n.id),
          (old, n) => {
            const p: Row = { note_id: n.id };
            protect(old, n, ["start", "duration", "velocity", "pitch", "channel"], "note");
            const v = midi({ ...n, velocity: n.velocity === old.velocity ? 1 : n.velocity });
            for (const k of ["start", "duration", "velocity", "pitch", "channel"])
              if (n[k] !== old[k]) {
                if (n[k] === undefined) throw Error("Cannot delete note." + k);
                const key = ["start", "duration"].includes(k) ? k + (k === "start" ? "_beat" : "_beats") : k;
                p[key] = v[key];
              }
            patches.push(p);
          },
          (n) => notes.push(midi(n)),
        );
        if (note_ids.length) add("delete_notes", { ...ref, note_ids });
        if (patches.length) add("patch_notes", { ...ref, patches });
        if (notes.length) add("write_notes", { ...ref, notes });
        if (!eq(a.events, c.events))
          add("edit_midi_events", { ...ref, action: "replace_all", events: to(c.events) });
        if (!eq(a.expressions, c.expressions)) {
          for (const kind of new Set([...a.expressions, ...c.expressions].map((l) => l.kind))) {
            const lane = c.expressions.find((l: Row) => l.kind === kind) ?? { kind, points: [] };
            add("set_expression_curve", { ...ref, action: "replace_all", lane: to(lane) });
          }
        }
      },
      (c) => {
        protect(
          {},
          c,
          ["type", "name", "start", "duration", "notes", "events", "expressions", "muted"],
          "new clip",
        );
        if (c.type && c.type !== "midi") throw Error("Create media and vocals via studio methods");
        const alias =
          c.events?.length || c.expressions?.length || c.muted ? "clip" + steps.length : undefined;
        add(
          "write_notes",
          {
            track_id,
            clip_name: c.name,
            clip_start_beat: c.start,
            clip_duration_beats: c.duration,
            notes: c.notes.map(midi),
          },
          alias,
        );
        if (alias) {
          const ref = { track_id, clip_id: "$" + alias };
          if (c.events?.length)
            add("edit_midi_events", { ...ref, action: "replace_all", events: to(c.events) });
          for (const lane of c.expressions ?? [])
            add("set_expression_curve", { ...ref, action: "replace_all", lane: to(lane) });
          if (c.muted) arrange("set_clip_muted", { ...ref, muted: true });
        }
      },
    );
  }
  const controls = ["volumeDb", "pan", "muted", "solo", "outputBusId"];
  match(
    before.tracks,
    after.tracks,
    "track",
    (t) => arrange("delete_track", { track_id: t.id }),
    (a, t) => {
      protect(a, t, [...controls, "name", "color", "clips"], "track");
      if (t.name !== a.name || t.color !== a.color)
        arrange("update_track_meta", { track_id: t.id, name: t.name, color: t.color !== a.color ? t.color : undefined });
      mix(t.id, a, t);
      clips(t.id, a.clips, t.clips);
    },
    (t) => {
      const vocal=queued.find(op=>op.kind==="vocalTrack" && after.tracks[op.track]===t);
      if (vocal) {
        protect({},t,[...controls,"name","type","clips"],"vocal track");
        if(t.clips.length || t.type!=="vocal") throw Error("Edit new vocal notes through the submitted score");
        const alias="singer"+steps.length;
        const score=to(vocal.spec);
        score.destination.track_name=t.name;
        references.set(t,"$"+alias+".track_id");
        add("submit_vocal_score",score,alias);
        mix("$"+alias+".track_id",{},t);
        return;
      }
      protect({}, t, [...controls, "name", "type", "clips", "preset", "color", "profileId"], "new track");
      const alias = "part" + steps.length;
      references.set(t, "$" + alias);
      add(
        "add_track",
        {
          name: t.name,
          kind: t.type ?? "instrument",
          preset: t.preset,
          profile_id: t.profileId,
          color: t.color,
        },
        alias,
      );
      mix("$" + alias, {}, t);
      clips("$" + alias, [], t.clips ?? []);
    },
  );
  const target = (index: number) => {
    const t = after.tracks[index];
    const id = t?.id ?? references.get(t);
    if (!Number.isInteger(index) || !id) throw Error("Draft references a removed track");
    return id;
  };
  for (const op of queued) {
    if (op.kind === "edit") {
      add(op.tool, toHost(op.tool, transform(op.args,snake), registry?.find(s=>s.name===op.tool)), op.as);
      continue;
    }
    if (op.kind === "insertBars") {
      if (steps.length || queued.length !== 1)
        throw Error("Insert bars in a separate draft using original bar positions");
      arrange("insert_bars", to(omit(op, ["kind"])));
      continue;
    }
    if (op.kind === "vocal") {
      add("submit_vocal_score", to(op.spec));
      continue;
    }
    const id = target(op.track);
    if (op.kind === "vocalTrack") continue;
    if (op.kind === "removeFx") add("edit_effect_chain",{action:"remove",target:id,node_id:op.nodeId});
    else if(op.kind==="updateFx") add("update_effect",{target:id,node_id:op.nodeId,enabled:op.enabled,params:to(op.params)});
    else if (op.kind === "fx") add("edit_effect_chain", { action: "insert", target: id, effect: to(op.effect) });
    else if (op.kind === "send")
      add("edit_send", {
        action: "upsert",
        track_id: id,
        target_bus: target(op.bus),
        gain_db: op.gain,
        pre_fader: op.pre,
      });
    else if (op.kind === "automation")
      add("set_automation_lane", toHost("set_automation_lane",{
        action: "replace_all",
        lane: { track_id: id, target: to(op.target), points: to(op.points) },
      }));
    else throw Error("Unknown queued edit: " + op.kind);
  }
  return checkEditNumbers(steps);
}
