import { fixture } from "./fixtures.ts";
import { listenFixture } from "./listenFixture.ts";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build } from "esbuild";
import { once } from "node:events";
import { createInterface } from "node:readline";
import test from "node:test";
import type { StartRequest } from "./protocol.ts";

test("routes captured WAV only to the dedicated listen request and retries a temporary provider failure and an empty answer", { timeout: 20_000 }, async () => {
  const rate = 48_000;
  const wav = Buffer.alloc(44 + 40 * rate * 4);
  wav.write("RIFF"); wav.writeUInt32LE(wav.length - 8, 4); wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(2, 22); wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * 4, 28); wav.writeUInt16LE(4, 32); wav.writeUInt16LE(16, 34);
  wav.write("data", 36); wav.writeUInt32LE(wav.length - 44, 40);
  wav.writeInt16LE(771, 44); wav.writeInt16LE(-92, 46);
  const encoded = wav.toString("base64");
  const second = Buffer.from(wav.subarray(0, 44 + rate * 4));
  second.writeUInt32LE(second.length - 8, 4);
  second.writeUInt32LE(second.length - 44, 40);
  second.writeInt16LE(-127, 44);
  const other = second.toString("base64");
  const invocations: string[] = [];
  const version = { session_id: "replay", revision: 28, sequence: 28, branch: "main" };
  const rendered = { id: "cccccccc-0000-4000-8000-000000000000", version, seconds: 40 };
  const attachment = "aaaaaaaa-0000-4000-8000-000000000000";
  const requests: { inline?: string; hasInvalidCall?: boolean; serialWriteRequired: boolean; listen: boolean; body: unknown }[] = [];
  const server = createServer(async (request, response) => {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const body = JSON.parse(Buffer.concat(chunks).toString());
    const parts = body.contents?.flatMap((content: { parts: Record<string, unknown>[] }) => content.parts) ?? [];
    const listen = request.url?.endsWith(':generateContent') ?? false;
    requests.push({
      listen, body,
      inline: parts.find((part: { inlineData?: { mimeType: string } }) => part.inlineData?.mimeType === "audio/wav")?.inlineData?.data,
      hasInvalidCall: parts.some((part: { functionCall?: { name: string } }) => part.functionCall?.name === "missing_audio_tool"),
      serialWriteRequired: JSON.stringify(parts).includes("serial_write_required"),
    });
    const step = requests.length;
    if (step === 4) {
      response.writeHead(503, { "Content-Type": "application/json", "Retry-After": "0" });
      response.end(JSON.stringify({ error: { message: "try again", status: "UNAVAILABLE" } }));
      return;
    }
    if (listen) {
      assert.ok(step === 5 || step === 6);
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({ candidates: [{ content: {
        parts: [{ text: step === 5 ? " " : "片段 46 有起始瞬态。片段 5 的起始瞬态不同。" }],
        role: "model",
      }, finishReason: "STOP" }] }));
      return;
    }
    const next = step === 1 ? [
      { functionCall: { name: "missing_audio_tool", args: {} } },
      { functionCall: { name: "search_instruments", args: {query:"piano"} } },
      { functionCall: { name: "list_agent_tools", args: {} } },
      { functionCall: { name: "search_instruments", args: {query:"bass"} } },
      { functionCall: { name: "write_notes", args: { track_id: "a" } } },
      { functionCall: { name: "write_notes", args: { track_id: "b" } } },
      { functionCall: { name: "set_track_source", args: { track_id: "piano", source: {type:"instrument",id:"one"} } } },
      { functionCall: { name: "set_track_source", args: { track_id: "bass", source: {type:"instrument",id:"two"} } } },
      { functionCall: { name: "render_vocal", args: { clip_id: "lead" } } },
    ]
      : step === 2 ? { functionCall: { name: "render_and_analyze", args: { capture_audio: true } } }
      : step === 3 ? { functionCall: { name: "listen", args: { samples: [{ id: rendered.id, index: 46 }, { id: attachment, index: 5 }], query: "Assess this master" } } }
      : step === 7 ? [
        { functionCall: { name: "branch_switch", args: {} } },
        { functionCall: { name: "write_notes", args: { track_id: "wrong-branch" } } },
      ]
      : { text: "收到 40 秒总线混音。" };
    response.writeHead(200, { "Content-Type": "text/event-stream" });
    response.end(`data: ${JSON.stringify({
      candidates: [{ content: { parts: Array.isArray(next) ? next : [next], role: "model" }, finishReason: "STOP" }],
      usageMetadata: { promptTokenCount: 1, candidatesTokenCount: 1, totalTokenCount: 2 },
    })}\n\n`);
  });
  const directory = await mkdtemp(join(tmpdir(), "humhum-mix-replay-"));
  const sidecar = join(directory, "replay.cjs");
  await build({
    entryPoints: ["agent/main.ts"], outfile: sidecar, bundle: true, platform: "node", format: "cjs",
    logLevel: "silent",

  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const child = spawn(process.execPath, [sidecar], {
    stdio: ["pipe", "pipe", "pipe"],
  });
  let stderr = "";
  child.stderr.setEncoding("utf8").on("data", (data) => { stderr += data; });
  const exited = once(child, "close");
  const send = (value: unknown) => child.stdin.write(JSON.stringify(value) + "\n");
  const events: Record<string, unknown>[] = [];
  try {
    const start: StartRequest = {
      kind: "run", mode: "tools", parallelInstruments: true, tools: ["set_track_source","render_vocal","search_instruments","render_and_analyze", "listen", "list_agent_tools", "write_notes", "branch_switch"].map((name) => ({
        name, description: name, inputSchema: { type: "object", additionalProperties: true },
        ...(name === "search_instruments" && {parallelRead:true}),
        ...(name === "write_notes" && { batchable: true }),
        ...(name === "branch_switch" && { inputSchema: {
          type: "object", properties: { name: { type: "string" } }, required: ["name"], additionalProperties: false,
        } }),
      })),
      settings: { chat: fixture("gemini-4-hydrogen", "http://127.0.0.1:" + address.port + "/v1beta"),
        listen: fixture("gemini-4-neon", "http://127.0.0.1:" + address.port + "/v1beta"), proxyMode: "direct", proxyUrl: "", noProxy: "", promptScript: "" },
      turnId: "mix-replay", prompt: "请听最终混音。", context: {}, history: { schema: 3, turns: [] }, resultDirectory: directory,
    };
    send(start);
    for await (const line of createInterface({ input: child.stdout, crlfDelay: Infinity })) {
      const message = JSON.parse(line);
      if (message.kind === "event") {
        events.push(message.event);
        if (["failed", "done"].includes(message.event.kind)) child.stdin.end();
        continue;
      }
      let result;
      if (message.method === "snapshot") {
        result = { version, project_name: "Replay", project_id: "project", listenAssets: [{ id: attachment, name: "source" }], references: [], transport: { generation: 0 } };
      } else if (message.method === "reads") {
        assert.deepEqual(message.calls.map((c:{input:{query:string}})=>c.input.query),["piano","bass"]);
        invocations.push(message.method);
        result=[{instruments:["piano"]},{instruments:["bass"]}];
      } else if (message.method === "prepares") {
        assert.deepEqual(message.calls.map((c:{name:string})=>c.name),["set_track_source","set_track_source","render_vocal"]);
        invocations.push(message.method);
        result=[{revision:30},{revision:31},{render_summary:{ready:1}}];
      } else if (message.method === "edits") {
        assert.deepEqual(message.calls.map((c:{input:{track_id:string}})=>c.input.track_id),["a","b"]);
        invocations.push(message.method);
        result=[{revision:29,committed_version:version},{error:"unknown track"}];
      } else {
        invocations.push(message.name);
        assert.equal(message.expected, undefined);
        result = message.name === "render_and_analyze" ? { audio_render: rendered }
          : { privateListenInput: await listenFixture(directory, { query: "Assess this master", samples: [
            { index: 46, label: "混音 A", wav: encoded }, { index: 5, wav: other },
          ] }) };
      }
      send({ kind: "response", id: message.id, result });
    }
    assert.deepEqual(await exited, [0, null], stderr);
    const terminal = events.filter((item) => item.kind === "failed" || item.kind === "done").at(-1);
    assert.equal(terminal?.kind, "done", JSON.stringify(terminal));
    assert.equal(requests.length, 8);
    assert.deepEqual(invocations, ["reads","edits","prepares","render_and_analyze", "listen"]);
    assert.ok(requests.every((request) => !request.hasInvalidCall));
    assert.equal(requests[1]?.serialWriteRequired, false);
    assert.equal(events.filter(item => item.kind === "tool_result"
      && (item.result as { error_code?: string }).error_code === "serial_write_required").length, 0);
    assert.equal(requests[3]?.inline, encoded);
    assert.equal(requests[4]?.inline, encoded);
    assert.ok(requests.filter(item => !item.listen).every(item => !item.inline));
    assert.equal(requests[6]?.listen, false);
    const contract = requests[5]?.body as {
      systemInstruction: { parts: { text: string }[] };
      contents: { parts: { text?: string; inlineData?: { data: string } }[] }[];
      generationConfig?: { responseSchema?: unknown; responseMimeType?: string };
    };
    assert.match(contract.systemInstruction.parts[0]!.text, /紧邻的片段编号/);
    assert.equal(contract.generationConfig?.responseSchema, undefined);
    assert.equal(contract.generationConfig?.responseMimeType, undefined);
    const parts = contract.contents[0]!.parts;
    assert.equal(parts.length, 5);
    assert.equal(parts[0]?.text, "Assess this master");
    assert.equal(parts[1]?.text, "片段 46 · 混音 A");
    assert.equal(parts[2]?.inlineData?.data, encoded);
    assert.equal(parts[3]?.text, "片段 5");
    assert.equal(parts[4]?.inlineData?.data, other);
    assert.ok(!JSON.stringify(contract).includes(rendered.id));
    const receipts = events.filter(item => item.kind === "tool_result" && item.name === "listen");
    assert.equal(receipts.length, 1);
    assert.equal(receipts[0]!.result, "片段 46 有起始瞬态。片段 5 的起始瞬态不同。");
    assert.equal(events.filter(item => item.kind === "tool_running" && String(item.summary).includes("重试")).length, 2);
    assert.ok(events.some((item) => item.kind === "tool_result" && (item.result as { error_code?: string }).error_code === "unknown_tool"));
    assert.ok(events.some((item) => item.kind === "tool_result" && item.name === "branch_switch"
      && (item.result as { error_code?: string }).error_code === "branch_switch_requires_own_step"));
    assert.ok(events.some((item) => item.kind === "tool_result" && item.name === "write_notes"
      && (item.result as { error_code?: string }).error_code === "branch_switch_requires_own_step"));
    assert.ok(!JSON.stringify(terminal.history).includes(encoded));
  } finally {
    child.kill();
    server.closeAllConnections();
    await new Promise<void>((resolve) => server.close(() => resolve()));
    await rm(directory, { recursive: true, force: true });
  }
});
