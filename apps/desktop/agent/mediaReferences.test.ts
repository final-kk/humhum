import { createServer } from "node:http";
import { once } from "node:events";
import { fixture } from "./fixtures.ts";
import { run } from "./runtime/loop/run.ts";
import type { Row } from "./runtime/receipts/data.ts";
import assert from "node:assert/strict";
import test from "node:test";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { execFileSync, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import type { SourceAttachment, SourcePin, StartRequest } from "./protocol.ts";
import { digest } from "./references/store.ts";
import { loadCanvas } from "./references/images.ts";
import { ReferenceTools } from "./references/tools.ts";
import { analyze, separate } from "./references/signal.ts";
import { estimateTokens } from "./runtime/context/tokens.ts";
import { compactConversation } from "./runtime/context/conversation.ts";

const identity = (s: string) => s;
const root = async () => mkdtemp(join(tmpdir(), "humhum-source-"));
const cleanup = (dir: string) => rm(dir, { recursive: true, force: true });
const open = (
  dir: string,
  library: SourceAttachment[],
  pins: SourcePin[] = [],
  vision = true,
  attachments: SourceAttachment[] = [],
) =>
  new ReferenceTools(join(dir, "references"), {
    searchBackends: [],
    views: new Set(vision ? ["image", "text"] : ["text"]),
    session: {
      history: { schema: 3, turns: [], sourcePins: pins },
      library,
      attachments,
      attachmentDirectory: dir,
    },
  });
const unused = () => {
  throw Error("unexpected visual payload");
};

test("image pins have distinct lifetimes and survive compaction without media bytes", async (t) => {
  const dir = await root();
  t.after(() => cleanup(dir));
  const image = loadCanvas().createCanvas(32, 32).toBuffer("image/png");
  const file: SourceAttachment = {
    id: randomUUID(),
    name: "林.png",
    mediaType: "image/png",
    bytes: image.length,
    sha256: digest(image),
    hasAudio: false,
  };
  await writeFile(join(dir, file.id), image);
  const first = open(dir, [], [], true, [file]);
  assert.equal((await first.project(identity, 4, [])).length, 2);
  first.session.consumed();
  assert.equal((await first.project(identity, 4, [])).length, 2);
  assert.equal(first.session.persistent.length, 0);
  const next = open(dir, [file]);
  assert.deepEqual(await next.project(identity, 4, []), []);
  const id = { source_id: file.id };
  const inspect = await next.call("inspect_source", id, unused);
  assert.equal(inspect.result.source_id, file.id);
  assert.equal((inspect.result.suggested_read as Row).source_id, file.id);
  let delivered = false;
  const read = await next.call("read_source", inspect.result.suggested_read, () => {
    delivered = true;
  });
  assert.ok(delivered);
  assert.equal(read.result.source_id, file.id);
  await next.call("pin_source", { ...id, scope: "once" }, unused);
  await next.project(identity, 0, []);
  next.session.consumed();
  assert.equal((await next.project(identity, 4, [])).length, 2);
  next.session.consumed();
  assert.deepEqual(await next.project(identity, 4, []), []);
  await next.call("pin_source", { ...id, scope: "session" }, unused);
  const history: StartRequest["history"] = {
    schema: 3,
    turns: [{ request: "look", attachments: [file], replies: [] }],
    sourcePins: next.session.persistent,
  };
  const compact = await compactConversation(history, 0, undefined as never, true);
  assert.equal(compact?.conversation.turns.length, 0);
  assert.deepEqual(compact?.conversation.sourcePins, next.session.persistent);
  assert(!JSON.stringify(compact).includes("Uint8Array"));
  const restored = open(dir, [file], compact?.conversation.sourcePins);
  const media = await restored.project(identity, 4, []);
  assert.equal(media.length, 2);
  assert(estimateTokens(media) < 4600);
  assert.equal((await restored.project(identity, 4, [media[1]])).length, 2);
  assert.match(JSON.stringify(await restored.project(identity, 0, [])), /budget/);
  const textOnly = open(dir, [file], next.session.persistent, false);
  assert.match(JSON.stringify(await textOnly.project(identity, 4, [])), /unavailable/);
  await restored.call("unpin_source", id, unused);
  assert.equal(restored.session.persistent.length, 0);
  assert.equal(restored.session.list().total, 1);
  await assert.rejects(open(dir, []).call("pin_source", { ...id, scope: "session" }, unused));
  await writeFile(join(dir, file.id), Buffer.alloc(file.bytes));
  await assert.rejects(open(dir, [file]).call("read_source", id, unused), /变化/);
});

test("measure tempo, overlapping pitches and silence with absolute time offsets", () => {
  const pcm = Float64Array.from({ length: 64000 }, (_, i) =>
    i % 8000 < 4000
      ? 0.35 * Math.sin((2 * Math.PI * 440 * i) / 16000) + 0.25 * Math.sin((2 * Math.PI * 523.25 * i) / 16000)
      : 0,
  );
  const result = analyze(pcm, 3, false);
  assert.ok("estimated_bpm" in result);
  assert.equal(result.estimated_bpm, 120);
  assert.equal(result.beat_candidates_seconds?.length, 8);
  const transcription = analyze(pcm, 3, true);
  assert.ok("candidate_notes" in transcription);
  const { candidate_notes } = transcription;
  assert.deepEqual([...new Set(candidate_notes?.map((n) => n.pitch))].sort(), [69, 72]);
  assert.equal(candidate_notes?.length, 16);
  assert.equal(candidate_notes[0].start_seconds, 3);
  const silence = new Float64Array(32000);
  const quiet = analyze(silence, 0, false),
    empty = analyze(silence, 0, true);
  assert.ok("estimated_bpm" in quiet && "candidate_notes" in empty);
  assert.equal(quiet.estimated_bpm, null);
  assert.deepEqual(empty.candidate_notes, []);
});

test("harmonic and transient separation preserves alignment and isolates clicks", () => {
  const samples = Float64Array.from({ length: 32000 }, (_, i) => 0.08 * Math.sin((2 * Math.PI * 440 * i) / 16000));
  samples[16000] += 0.8;
  const { harmonic, percussive } = separate(samples);
  assert.ok(percussive[16000] > 0.6);
  assert.ok(harmonic[8009] > 0.065);
  assert.ok(samples.every((x, i) => Math.abs(x - harmonic[i] - percussive[i]) < 1e-9));
});

test("a saved video supports precise frame, soundtrack, analysis and transcription without import", async (t) => {
  if (spawnSync("ffmpeg", ["-version"]).error) return t.skip("FFmpeg unavailable");
  const dir = await root();
  t.after(() => cleanup(dir));
  const id = randomUUID(),
    path = join(dir, id);
  execFileSync(
    "ffmpeg",
    [
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      "color=red:size=64x64:duration=2",
      "-f",
      "lavfi",
      "-i",
      "sine=frequency=440:duration=2",
      "-f",
      "mp4",
      path,
    ],
    { windowsHide: true },
  );
  const data = await readFile(path);
  const file: SourceAttachment = {
    id,
    name: "视频.mp4",
    mediaType: "video/mp4",
    bytes: data.length,
    sha256: digest(data),
    durationSeconds: 2,
    hasAudio: true,
  };
  const tools = open(dir, [file]);
  assert.equal(tools.session.audio[0].id, id);
  const range = { start_seconds: 0.25, end_seconds: 1.25 };
  const source = { source_id: id };
  const args = { ...source, view: "audio", range };
  const audio = await tools.call("read_source", args, unused);
  assert.deepEqual(audio.result.sample, { id, ...range });
  const pin = await tools.call("pin_source", { ...args, scope: "session" }, unused);
  assert.ok(pin.result.pin);
  assert.match(JSON.stringify(await tools.project(identity, 0, [])), /selector/);
  const measured = await tools.call("analyze_source", { ...source, range }, unused);
  assert.ok(Number(measured.result.rms) > 0.01);
  const notes = await tools.call("transcribe_source", { ...source, range }, unused);
  assert.equal((notes.result.candidate_notes as { pitch: number }[])[0].pitch, 69);
  const stems = await tools.call("read_source", { ...args, view: "stems" }, unused);
  for (const key of ["harmonic", "percussive"]) {
    const { id: stem } = stems.result[key] as { id: string };
    const wav = await readFile(join(dir, "references", "stems", stem + ".wav"));
    assert.equal(wav.readUInt32LE(24), 16000);
    assert.equal(wav.length, 32044);
  }
  const frame = { ...source, view: "frame", range: { seconds: 1.25 } };
  await tools.call("pin_source", { ...frame, scope: "session" }, unused);
  const media = await open(dir, [file], tools.session.persistent).project(identity, 1, []);
  assert.equal(media.length, 2, JSON.stringify(media[0]));
  assert.match(JSON.stringify(media[0]), /1.25/);
  assert.match(JSON.stringify(media[1]), /image\/jpeg/);
  await assert.rejects(tools.call("read_source", { ...frame, range: { seconds: 2 } }, unused), /超出/);
  await assert.rejects(tools.call("read_source", { ...args, range: { start_seconds: -1 } }, unused), /非负/);
  await assert.rejects(open(dir, [{ ...file, hasAudio: false }]).call("read_source", args, unused));
  assert.deepEqual(await readFile(path), data);
});

test(
  "Tools and Script share the delivery queue across a mode change and reopen",
  { timeout: 25000 },
  async (t) => {
    const dir = await root();
    t.after(() => cleanup(dir));
    const image = loadCanvas().createCanvas(12, 12).toBuffer("image/png");
    const file: SourceAttachment = {
      id: randomUUID(),
      name: "test.png",
      mediaType: "image/png",
      bytes: image.length,
      sha256: digest(image),
      hasAudio: false,
    };
    await writeFile(join(dir, file.id), image);
    const bodies: Row[] = [];
    const server = createServer(async (req, res) => {
      const chunks = [];
      for await (const c of req) chunks.push(c);
      const body = JSON.parse(Buffer.concat(chunks).toString());
      bodies.push(body);
      const id =
        JSON.stringify(body.contents).match(/"source_id":"(@u\d+)"/)?.[1] ??
        JSON.stringify(body.contents).match(/@u\d+/)?.[0];
      const call = [
        { name: "pin_source", args: { source_id: id, scope: "session" } },
        {
          name: "execute_script",
          args: {
            summary: "read",
            code: "const {result}=await sources.list({}); const sourceId=result.sources[0].sourceId; await sources.pin({sourceId,view:'image',scope:'session'}); print(result.sources[0].name);",
          },
        },
        null,
        { name: "unpin_source", args: { source_id: id } },
        null,
      ][bodies.length - 1];
      const parts = call ? [{ functionCall: call }] : [{ text: "OK" }];
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      res.end(
        "data: " +
          JSON.stringify({
            candidates: [{ content: { parts, role: "model" }, finishReason: "STOP" }],
            usageMetadata: { promptTokenCount: 3000, candidatesTokenCount: 20, totalTokenCount: 3020 },
          }) +
          "\n\n",
      );
    });
    t.after(() => {
      server.closeAllConnections();
      server.close();
    });
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const addr = server.address();
    assert.ok(addr && typeof addr === "object");
    const start: StartRequest = {
      kind: "run",
      mode: "tools",
      turnId: "first",
      history: { schema: 3, turns: [] },
      settings: {
        chat: fixture("gemini-4-hydrogen", "http://127.0.0.1:" + addr.port + "/v1beta"),
        listen: null,
        promptScript: "",
        proxyMode: "direct",
        proxyUrl: "",
        noProxy: "",
      },
      tools: ["list_sources", "pin_source", "unpin_source"].map((name) => ({
        name,
        description: name,
        inputSchema: { type: "object", additionalProperties: true },
      })),
      attachments: [file],
      attachmentDirectory: dir,
      resultDirectory: dir,
      prompt: "look",
      context: {},
    };
    const events: Row[] = [];
    const io = {
      event: (kind: string, data?: Row) => events.push({ kind, ...data }),
      request: async <T>(method: string, data?: Row): Promise<T> => {
        if (method === "snapshot")
          return {
            requestedMode: bodies.length === 1 || bodies.length === 2 ? "script" : "tools",
            project_id: "p",
            project_name: "song",
            references: [],
            listenAssets: [],
            transport: { generation: 0 },
            version: { session_id: "instance", branch: "main", sequence: 0, revision: 0 },
          } as T;
        if (method === "reads")
          return data!.calls.map(() => ({
            project_id: "p",
            project_name: "song",
            active_branch: "main",
            revision: 0,
            tracks: [],
            global: {
              tempo_map: [{ beat: 0, bpm: 120 }],
              time_signatures: [{ beat: 0, numerator: 4, denominator: 4 }],
            },
            master: { volume_db: 0 },
            constraints: [],
          })) as T;
        throw Error(method);
      },
    };
    const original = process.argv[1];
    t.after(() => {
      process.argv[1] = original;
    });
    process.argv[1] = fileURLToPath(new URL("../../../target/humhum-agent/main.cjs", import.meta.url));
    await run(start, io);
    const history = events.at(-1)?.history;
    assert.equal(
      history?.sourcePins?.[0].source_id,
      file.id,
      JSON.stringify(events.filter((e) => e.kind === "tool_result")),
    );
    assert(!JSON.stringify(history).includes(image.toString("base64")));
    const script = events.find((e) => e.name === "execute_script" && e.kind === "tool_result");
    assert.match(JSON.stringify(script?.result ?? {}), /test.png/);
    await run({ ...start, history, turnId: "second", attachments: [], library: [file] }, io);
    assert.deepEqual(events.at(-1)?.history.sourcePins, []);
    assert.deepEqual(
      bodies.map((b) => JSON.stringify(b.contents).includes(image.toString("base64"))),
      [true, true, true, true, false],
    );
  },
);
