import { randomUUID } from "node:crypto";
import { includeSource } from "../../runtime/scripting/include.ts";
import { Executor } from "../../runtime/scripting/executor.ts";
import { digest, stamp, type Row, type Invoke } from "../../runtime/receipts/data.ts";
import type { Snapshot } from "../../protocol.ts";

// Results never cross session boundaries. A hit reuses computation only. The
// current version, manual edits and any approval are checked again on publish.
const caches = new WeakMap<Executor, Map<string, Row>>();
export async function generate(
  input: Row,
  snapshot: Snapshot,
  project: Row,
  dispatch: Invoke,
  executor: Executor,
  library: { scripts: Record<string, string> } = { scripts: {} },
  verify?: (evidence: Row) => void,
) {
  if (snapshot.composition?.model !== "procedural") throw Error("Select a Procedural project");
  const clips = new Map<string, Row>();
  for (const track of project.tracks)
    for (const c of track.clips) clips.set(c.id, { ...c, track: track.id });
  const target = clips.get(input.clip_id);
  if (!target || ["audio", "vocal"].includes(target.type)) throw Error("Select an existing MIDI clip");
  const [view] = await dispatch("reads", {
    calls: [
      {
        name: "inspect_composition",
        input: { clip_id: target.id, source: true },
        callId: "script-read:" + randomUUID(),
      },
    ],
  });
  if (view.error || !view.version || stamp(view.version) !== stamp(snapshot.version))
    throw Error(view.error ?? "Project changed before generator evaluation");
  const prior = view.occurrences.find((x: Row) => x.clip_id === target.id)?.program;
  if (
    input.include !== undefined &&
    (!Array.isArray(input.include) ||
      input.include.some((k: unknown) => typeof k !== "string") ||
      !input.code)
  )
    throw Error("Supply code alongside the list of library keys. Reruns use the saved source snapshot.");
  const code = input.include?.length
    ? [...includeSource(library, input.include), input.code].join("\n")
    : (input.code ?? prior?.source);
  const seed = input.seed ?? prior?.seed ?? 0;
  if (typeof code !== "string" || !code.trim() || Buffer.byteLength(code) > 131072)
    throw Error("Provide generator code on first use (up to 128 KiB)");
  if (!Number.isInteger(seed) || seed < 0 || seed > 0xffffffff)
    throw Error("Expected an unsigned 32-bit seed");
  const dependencies: string[] = input.input_clip_ids ?? prior?.inputs ?? [];
  if (!Array.isArray(dependencies) || new Set(dependencies).size !== dependencies.length)
    throw Error("Use distinct input clips");
  const inputs = dependencies.map((id) => {
    const c = clips.get(id);
    if (!c || id === target.id) throw Error("Missing or self-referencing input clip " + id);
    return {
      start: c.start,
      duration: c.duration,
      notes: c.notes.map(({ pitch, velocity, start, duration, channel = 1 }: Row) => ({
        pitch,
        velocity,
        start,
        duration,
        channel,
      })),
    };
  });
  const parameters = input.parameters ?? prior?.parameters ?? {};
  if (Object.values(parameters).some((n) => !Number.isFinite(n)))
    throw Error("Expected numeric parameters");
  const chords = project.chords.map(
    ({ start, duration, rootPitchClass, quality, bassPitchClass }: Row) => ({
      start,
      duration,
      rootPitchClass,
      quality,
      bassPitchClass,
    }),
  );
  const data = { inputs, parameters, chords, start: target.start, duration: target.duration };
  const hash = digest(JSON.stringify({ data, code, seed }));
  const cache = caches.get(executor) ?? new Map<string, Row>();
  caches.set(executor, cache);
  const cached = cache.get(hash);
  const evaluate = () => executor.run(
      code,
      [],
      data,
      async () => {
        throw Error("Generator has no studio access");
      },
      false,
      seed,
      undefined,
      true,
    );
  const result = cached ?? (await evaluate());
  if (!Array.isArray(result.events) || result.events.length > 131072)
    throw Error("Return an array of at most 131072 events");
  const keys = new Set<string>();
  const events = result.events.map((event: Row, i: number) => {
    const { key, pitch, start, duration, velocity, channel = 1 } = event;
    if (
      typeof key !== "string" ||
      !key.trim() ||
      keys.has(key) ||
      !Number.isInteger(pitch) ||
      pitch < 0 ||
      pitch > 127 ||
      !Number.isInteger(velocity) ||
      velocity < 1 ||
      velocity > 127 ||
      !Number.isInteger(channel) ||
      channel < 1 ||
      channel > 16 ||
      !Number.isFinite(start) ||
      start < 0 ||
      start >= target.duration ||
      !Number.isFinite(duration) ||
      duration <= 0
    )
      throw Error(
        "Invalid generator event " +
          i +
          ". Use unique keys, MIDI pitch 0..127, velocity 1..127 and positive duration in clip-local beats",
      );
    keys.add(key);
    return { key, pitch, start, duration, velocity, channel };
  });
  if (verify) {
    // Re-evaluate from the same immutable inputs without consulting the result
    // cache. Publish only once, even if the diagnostic run fails.
    try {
      const replay = await evaluate();
      verify({ clip: target.id, hash, equal: JSON.stringify(result.events) === JSON.stringify(replay.events) });
    } catch (error) {
      verify({ clip: target.id, hash, equal: false, error: String(error) });
    }
  }
  if (!cached && result.events.length <= 8192) {
    if (cache.size >= 16) cache.delete(cache.keys().next().value!);
    cache.set(hash, result);
  }
  const revision = (prior?.revision ?? 0) + 1;
  const program = { source: code, seed, revision, inputs: dependencies, parameters, input_hash: hash };
  const args = {
    program,
    track_id: target.track,
    clip_id: target.id,
    events,
    replace_manual: input.replace_manual === true,
  };
  const reply = await dispatch("tool", {
    callId: "script-call:" + randomUUID(),
    name: "apply_project_edits",
    input: {
      summary: "生成 " + target.name + " · v" + revision,
      preview: input.preview === true,
      steps: [{ tool: "publish_program", args }],
    },
  });
  return {
    ...reply,
    preview: input.preview === true,
    programRevision: revision,
    generated: events.length,
    seed,
    inputHash: hash,
    cacheHit: !!cached,
    compileMs: cached ? 0 : result.compileMs,
    sample: events.slice(0, 6),
  };
}
