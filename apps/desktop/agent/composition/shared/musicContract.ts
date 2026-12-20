import type { ToolSpec } from "../../protocol.ts";
import type { Row } from "../../runtime/receipts/data.ts";

// Desktop tools and the script bridge share a projection. Daemon commands, state
// and UI events keep their native units. Never infer the velocity scale from its value.
const names = new Map([
  ["start_beat", "start"],
  ["end_beat", "end"],
  ["duration_beats", "duration"],
  ["trim_start_sec", "trim_start_seconds"],
  ["mute", "muted"],
  ["voice_id", "id"],
  ["global_start_beat", "project_start"],
]);
const wire = new Map([...names].map(([k, v]) => [v, k]));
export const musicUnits = {
  notes:
    "pitch MIDI 0..127, velocity integer 1..127, channel 1..16, CC number/value 0..127, raw pitch_bend 0..16383 centered at 8192",
  position:
    "start/duration/end in quarter-note beats relative to the containing timeline. Clips use project beats, notes use clip beats. Bars and beat positions begin at 1.",
  mix: "gain in dB, pan -1..1 (0 center), normalizedValue 0..1, frequency in Hz, loudness LUFS, peak dBFS, true peak dBTP",
  timing:
    "audio offsets in seconds, fine timing in ms. time.durationSeconds(start,beats) and time.durationBeats(start,seconds) cross tempo changes.",
  automation: "volume/reverb_send -90..12 dB, pan -1..1, low_pass 20..20000 Hz, vst3_parameter 0..1",
};
const ranges = new Map<string, [number, number, string]>([
  ["velocity", [1, 127, "MIDI note velocity (integer)"]],
  ["pan", [-1, 1, "Pan, left to right, 0 center"]],
  ["normalized_value", [0, 1, "Normalized plugin parameter"]],
]);
const automation = new Map<string, [number, number, string]>([
  ["volume", [-90, 12, "dB"]],
  ["reverb_send", [-90, 12, "dB"]],
  ["pan", [-1, 1, "pan"]],
  ["low_pass", [20, 20000, "Hz"]],
  ["vst3_parameter", [0, 1, "normalized"]],
]);
// An object can be a referenced selector AND carry a local discriminator.
// Expand only the current object level. Recurse into child schemas on demand
// so a recursive definition cannot expand the entire registry.
type Shape = { fields: Record<string, Row>; required: string[]; open: boolean };
function shapes(root: Row, schema: Row, seen = new Set<Row>()): Shape[] {
  if (!schema || typeof schema !== "object" || seen.has(schema)) return [];
  const next = new Set(seen).add(schema);
  let choices: Shape[] = [
    { fields: schema.properties ?? {}, required: schema.required ?? [], open: !!schema.additionalProperties },
  ];
  const intersect = (items: Shape[]) => {
    if (!items.length) return;
    choices = choices.flatMap((a) =>
      items.map((b) => ({
        fields: { ...b.fields, ...a.fields },
        required: [...new Set([...a.required, ...b.required])],
        open: a.open || b.open,
      })),
    );
  };
  if (schema.$ref) intersect(shapes(root, resolveRef(root, schema), next));
  for (const part of schema.allOf ?? []) intersect(shapes(root, part, next));
  for (const list of [schema.oneOf, schema.anyOf])
    if (list) {
      const objects = list
        .flatMap((s: Row) => shapes(root, s, next))
        .filter((s: Shape) => Object.keys(s.fields).length || s.open);
      intersect(objects);
    }
  return choices;
}
function resolveRef(root: Row, s: Row) {
  return (root.$defs ?? root.definitions)?.[s.$ref.split("/").at(-1)];
}
function checkFields(value: any, root: Row, report: (key: string, why: string) => void) {
  function check(item: any, s: Row, path: string) {
    if (!item || typeof item !== "object" || !s) return;
    if (Array.isArray(item)) {
      const def = s.$ref ? resolveRef(root, s) : s;
      const arr = def?.items ? def : def?.anyOf?.find((x: Row) => x.items);
      if (arr?.items && !Array.isArray(arr.items))
        item.forEach((v, i) => check(v, arr.items, path + "[" + i + "]."));
      return;
    }
    const variants = shapes(root, s).filter((o) => Object.keys(o.fields).length || o.open);
    if (!variants.length) return;
    const fitting = variants.filter((o) =>
      Object.entries(o.fields).every(([key, raw]) => {
        if (!Object.hasOwn(item, key)) return true;
        const field = raw.$ref ? resolveRef(root, raw) : raw;
        return (
          (!field?.enum || field.enum.includes(item[key])) &&
          (field?.const === undefined || field.const === item[key])
        );
      }),
    );
    if (!fitting.length) {
      report(
        path,
        "invalid discriminator. Expected " +
          [
            ...new Set(
              variants.flatMap((o) =>
                Object.entries(o.fields)
                  .filter(([, v]) => v.const !== undefined)
                  .map(([k, v]) => k + "=" + v.const),
              ),
            ),
          ].join(", "),
      );
      return;
    }
    const keys = Object.keys(item);
    const cost = (o: Shape) =>
      keys.filter((k) => !o.open && !Object.hasOwn(o.fields, k)).length * 2 +
      o.required.filter((k) => !Object.hasOwn(item, k)).length;
    const best = fitting.sort((a, b) => cost(a) - cost(b))[0];
    for (const key of best.required) if (!Object.hasOwn(item, key)) report(path + key, "required field");
    for (const key of keys) {
      if (Object.hasOwn(best.fields, key)) check(item[key], best.fields[key], path + key + ".");
      else if (!best.open)
        report(path + key, "unknown field. Expected " + Object.keys(best.fields).join(", "));
    }
  }
  check(value, root, "");
}
export const velocityMidi = (v: number) => Math.max(1, Math.round(v * 127));
export function agentSpec(spec: ToolSpec): ToolSpec {
  function project(schema: any): any {
    if (Array.isArray(schema)) return schema.map(project);
    if (!schema || typeof schema !== "object") return schema;
    const out: Row = {};
    for (const [k, v] of Object.entries(schema)) {
      if (k === "properties") {
        const properties: Row = {};
        for (const [key, child] of Object.entries(v as Row)) {
          if (key === "velocity_midi") continue;
          const field = project(child);
          const range = ranges.get(key);
          if (range) {
            const [minimum, maximum, description] = range;
            Object.assign(field, { minimum, maximum, description });
            if (key === "velocity") {
              field.type = Array.isArray(field.type) ? ["integer", "null"] : "integer";
              delete field.format;
              if (typeof field.default === "number") field.default = velocityMidi(field.default);
            }
          }
          properties[names.get(key) ?? key] = field;
        }
        out.properties = properties;
      } else if (k === "required" && Array.isArray(v)) out.required = v.map((x) => names.get(x) ?? x);
      else if (k === "description" && typeof v === "string")
        out[k] = v.replace(/\b(start_beat|end_beat|duration_beats|voice_id|mute)\b/g, (x) => names.get(x)!);
      else if (k !== "format" || v !== "uuid") out[k] = project(v);
    }
    return out;
  }
  const description = spec.description
    .replace(/velocity \(0\.\.1\),velocity_midi \(1\.\.127\)/g, "velocity (1..127)")
    .replace(/velocity 0\.\.1\)/g, "velocity 1..127)")
    .replace(
      /\b(start_beat|end_beat|duration_beats|voice_id|mute|velocity_midi)\b/g,
      (x) => names.get(x) ?? "velocity",
    );
  return { ...spec, description, inputSchema: project(spec.inputSchema) };
}

export function toHost(tool: string, input: Row, spec?: ToolSpec, registry?: readonly ToolSpec[]): Row {
  const errors: string[] = [];
  const issue = (path: string, why: string) => errors.push(path + " " + why);
  const schema = spec?.inputSchema as Row | undefined;
  if (
    spec?.name === "find_vocal_voices" &&
    input.scope !== "available" &&
    ("voice_type" in input || "monolingual" in input)
  )
    issue(
      "scope",
      "choose available for voice_type or monolingual, or omit those filters to query installed voices",
    );
  if (schema) checkFields(input, schema, issue);
  if(Array.isArray(input.fields)&&["get_clip","getClip","get_track","getTrack","query_notes","queryNotes","get_project_overview","getProjectOverview","inspect_composition","inspectComposition"].includes(tool)){
    input={...input,fields:input.fields.map((f:unknown)=>typeof f==="string"
      ? f.split(".").map(k=>k==="id"?k:wire.get(k)??k).join("."):f)};
  }
  if ((tool === "query_notes" || tool === "queryNotes") && ("track_id" in input || "clip_id" in input))
    issue("query_notes", "Use track_ids: [id] for tracks, or get_clip for one clip.");
  function walk(x: any, path: string, parent: string): any {
    // Decision keys and criteria labels may themselves be named velocity, start, etc.
    if ((tool === "judge_audio" || tool === "judgeAudio") && parent === "questions") return x;
    if (Array.isArray(x)) {
      if (parent === "notes" && x.length && typeof x[0] === "number") {
        if (x.length !== 4 || !Number.isInteger(x[3]) || x[3] < 1 || x[3] > 127)
          issue(path, "expected [pitch,start,duration,velocity 1..127]");
        if (!Number.isInteger(x[0]) || x[0] < 0 || x[0] > 127 || !(x[1] >= 0) || !(x[2] > 0))
          issue(path, "invalid pitch, start or duration");
        return x;
      }
      return x.map((item, i) => walk(item, path + "[" + i + "]", parent));
    }
    if (!x || typeof x !== "object") return x;
    if (registry && x.tool && x.args && (parent === "steps" || parent === "replace_steps")) {
      const nested = registry.find((s) => s.name === x.tool)?.inputSchema;
      if (nested)
        checkFields(x.args, nested as Row, (field, reason) => issue(path + ".args." + field, reason));
    }
    const integer = (key: string, lo: number, hi: number) => {
      const v = x[key];
      if (v != null && (!Number.isInteger(v) || v < lo || v > hi))
        issue(path + "." + key, "expected integer " + lo + ".." + hi + ", got " + String(v));
    };
    if (
      ["control_change", "pitch_bend", "channel_pressure", "poly_pressure", "program_change"].includes(x.type)
    ) {
      integer("channel", 1, 16);
      for (const key of ["cc", "key", "program"]) integer(key, 0, 127);
      integer("value", 0, x.type === "pitch_bend" ? 16383 : 127);
    }
    if (tool === "probe_instrument" || tool === "probeInstrument") {
      if (Array.isArray(x.controls))
        x.controls.forEach((pair: unknown, i: number) => {
          if (
            !Array.isArray(pair) ||
            pair.length !== 2 ||
            pair.some((v) => !Number.isInteger(v) || v < 0 || v > 127)
          )
            issue(path + ".controls[" + i + "]", "expected [CC, value] integers 0..127");
        });
      integer("channel", 1, 16);
      for (const [k, min] of [
        ["velocities", 1],
        ["pitches", 0],
      ] as const)
        if (Array.isArray(x[k]))
          x[k].forEach((v: unknown, i: number) => {
            if (typeof v !== "number" || !Number.isInteger(v) || v < min || v > 127)
              issue(path + "." + k + "[" + i + "]", "expected integer " + min + "..127");
          });
    }
    const unit = automation.get(x.target?.type);
    if (unit && Array.isArray(x.points))
      for (const [i, point] of x.points.entries()) {
        if (!Number.isFinite(point?.value) || point.value < unit[0] || point.value > unit[1])
          issue(path + ".points[" + i + "].value", "expected " + unit[0] + ".." + unit[1] + " " + unit[2]);
      }
    return Object.fromEntries(
      Object.entries(x).map(([key, v]) => {
        const at = path + "." + key;
        if ((names.has(key) && key !== "global_start_beat") || key === "velocity_midi")
          issue(at, "use " + (names.get(key) ?? "velocity"));
        const dest =
          key === "muted" && x.type === "set_clip_muted"
            ? "muted"
            : key === "id"
              ? parent === "voice" || ("backend" in x && "language" in x)
                ? "voice_id"
                : key
              : (wire.get(key) ?? key);
        if (v != null) {
          const range = ranges.get(key);
          if (
            range &&
            (typeof v !== "number" ||
              !Number.isFinite(v) ||
              v < range[0] ||
              v > range[1] ||
              (key === "velocity" && !Number.isInteger(v)))
          )
            issue(at, range[2] + " expected " + range[0] + ".." + range[1] + ", got " + String(v));
          if (parent === "notes" || parent === "patches" || parent === "set") {
            if (key === "channel" && !(typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= 16))
              issue(at, "MIDI channel must be 1..16");
            if (key === "start" && !(typeof v === "number" && v >= 0))
              issue(at, "clip-local beats must be >= 0");
            if (key === "duration" && !(typeof v === "number" && v > 0))
              issue(at, "duration must be positive");
            if (key === "pitch" && !(typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 127))
              issue(at, "MIDI pitch must be 0..127");
          }
          if (key === "velocity") return [dest, Number(v) / 127];
        }
        return [dest, walk(v, at, key)];
      }),
    );
  }
  const result = walk(input, tool, "");
  if (errors.length) throw Error(errors.join("\n"));
  return result;
}

export function fromHost(tool: string, value: any): any {
  if (tool === "judge_audio" || tool === "read_tool_result" || tool === "list_agent_tools") return value;
  function project(x: any, parent: string): any {
    if (Array.isArray(x)) return x.map((item) => project(item, parent));
    if (!x || typeof x !== "object") return x;
    const param =
      "param_id" in x &&
      (parent === "parameters" ||
        parent === "observed_parameter" ||
        parent === "observed_parameters" ||
        "is_automatable" in x);
    const out: Row = Object.fromEntries(
      Object.entries(x).map(([k, v]) => {
        const key =
          k === "duration_sec"
            ? "duration_seconds"
            : param && k === "param_id"
              ? "id"
              : param && k === "value"
                ? "normalized_value"
                : param && k === "default_value"
                  ? "default_normalized_value"
                  : (names.get(k) ?? k);
        if (k === "velocity" && typeof v === "number" && !("pitches" in x) && parent !== "responses")
          return [key, velocityMidi(v)];
        return [key, project(v, k)];
      }),
    );
    if (tool === "load_instruments" && parent === "instruments") {
      const { instrument_id: id, plugin_name: plugin, ...rest } = out;
      return { id, plugin, ...rest };
    }
    if (tool === "get_project_overview" && parent === "") {
      const { project_id: id, project_name: name, active_branch: branch, ...rest } = out;
      return { id, name, branch, ...rest };
    }
    if ((tool === "get_project_overview" && parent === "tracks") || (tool === "get_track" && parent === "")) {
      const { kind: type, mixer, dsp_chain: effects, take_groups: takes, ...rest } = out;
      const { output_target, ...mix } = mixer ?? {};
      return {
        ...rest,
        type,
        ...mix,
        ...(mixer && { output_bus_id: output_target?.bus_id ?? "master" }),
        ...(effects && { effects }),
        ...(takes && { takes }),
      };
    }
    if (tool === "get_clip" && !parent) {
      if (out.midi_events) {
        out.events = out.midi_events;
        delete out.midi_events;
      }
      if (out.expression_lanes) {
        out.expressions = out.expression_lanes;
        delete out.expression_lanes;
      }
    }
    if (tool === "get_clip" && parent === "" && out.content?.type === "audio") {
      out.type = "audio";
      out.notes = [];
    }
    if (tool === "query_notes" && parent === "tracks") {
      const { track_id: id, track_name: name, ...rest } = out;
      return { id, name, ...rest };
    }
    if (tool === "query_notes" && parent === "clips") {
      const {
        clip_id: id,
        clip_name: name,
        clip_start_beat: start,
        clip_duration_beats: duration,
        ...rest
      } = out;
      return { id, name, start, duration, ...rest };
    }
    if (parent === "clip" && tool === "get_vocal_clip" && out.content) {
      const { notes, vocal, ...rest } = out.content;
      delete out.content;
      Object.assign(out, rest, {
        type: "vocal",
        notes: notes ?? [],
        syllables: vocal?.syllables ?? [],
        curves: vocal?.curves ?? {},
        tuning: vocal?.tuning,
        vibrato: vocal?.vibrato ?? {},
      });
    }
    if (out.telemetry && typeof out.telemetry === "object") {
      if (!out.range && out.audio_render?.range) out.range = out.audio_render.range;
      if (out.version) out.revision = out.version.revision;
      Object.assign(out, metrics(out.telemetry));
      delete out.telemetry;
      delete out.telemetry_paths;
    }
    if (Array.isArray(out.other_telemetry)) out.other_telemetry = out.other_telemetry.map(metrics);
    if (out.reference_telemetry) {
      out.reference = metrics(out.reference_telemetry);
      delete out.reference_telemetry;
    }
    return out;
  }
  return project(value, "");
}

function metrics(t: Row) {
  const { track_metrics = [], masking_hotspots = [], spectrum_bands, waveform_peaks, ...master } = t;
  const tracks = track_metrics.map(({ track_id, track_name, ...m }: Row) => ({
    id: track_id,
    name: track_name,
    ...m,
  }));
  return { master, tracks, masking: masking_hotspots, spectrum: spectrum_bands, waveform_peaks };
}
