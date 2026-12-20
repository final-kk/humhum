import { host, root, lab } from "./host.mjs";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { createServer } from "node:http";
import { createInterface } from "node:readline";
import { spawn } from "node:child_process";
import { once } from "node:events";
import assert from "node:assert/strict";
import { hydrate } from "../../apps/desktop/agent/execution/script/project.ts";

const h = await host();
const name = "check-" + randomUUID();
const project = join(lab, name);
const turnId = randomUUID();
let sessionId;
const call = h.call;
const read = () => hydrate((batch) => Promise.all(batch.map((c) => call(c.name, c.input))));
const sequence = [
  [
    "library",
    {
      key: "motif",
      dependsOn: ["sections"],
      value: "const notes=music.chord('Dm7').map((pitch,i)=>({pitch,start:i/2,duration:.45,velocity:82}));",
    },
  ],
  [
    "execute_script",
    {
      mode: "preview",
      include: ["motif"],
      code: "project.tracks.push({name:'Piano',preset:'acoustic_piano',clips:[{name:'A',start:0,duration:4,notes}]})",
    },
  ],
  [
    "execute_script",
    {
      include: ["motif"],
      code: "project.tracks.push({name:'Piano',preset:'acoustic_piano',clips:[{name:'A',start:0,duration:4,notes}]})",
    },
  ],
  [
    "execute_script",
    { code: "project.tracks[0].clips[0].notes[0].pitch=61;print(project.tracks[0].clips[0].notes)" },
  ],
  [
    "execute_script",
    {
      code: "const id=project.tracks[0].id; const diff=await audio.experiment({...time.bars(1,1),variants:[{name:'test',steps:[{tool:'update_mixer',args:{target:id,gainDeltaDb:-6}}]}]});print(diff.variants[0].deltaPeakDb)",
    },
  ],
  ["execute_script", { code: "print((await audio.review(time.bars(1,1))).receiptId)" }],
  ["execute_script", { code: "project.tracks[0].clips[0].notes[0].velocity=400" }],
  ["memory", { key: "goal", value: "Keep motif" }],
  [
    "execute_script",
    {
      code: `
    project.bind("keys","Piano");
    project.sections.push({name:"C1",start:4,duration:8});
    project.tracks.push({name:"Return",type:"bus",clips:[]});
    for(const b of section("C1").bars){
      b.stroke("keys",[57,60,64],0,2,84);
      b.cc("keys",64,.25,127);
      b.cc("keys",64,2.25,0);
      b.bend("keys",3,0);
    }
    const keys=track("keys");
    keys.fx(eq(highpass(50),bell(300,-1)),compressor(-18,2,10,80));
    keys.automate("volume",[[0,-4],[8,-2]]);
    keys.send("Return",-12);
  `,
    },
  ],
  [
    "execute_script",
    {
      code: "print(track('keys').clips[1].events.length); print(project.doctor({review:await audio.review()}).parts[0].notes); const d=await audio.diagnose({...time.bars(1,2),tracks:['keys']});print(d.variants[0].deltaPeakDb)",
    },
  ],
  ["execute_script", { mode: "preview", code: "timeline.insertBars([{at:3,count:4}])" }],
  ["execute_script", { code: "timeline.insertBars([{at:3,count:4}])" }],
  [
    "execute_script",
    {
      operationId: "large",
      code: "for(let i=0;i<70;i++) project.edit('update_mixer',{target:track('keys').id,gainDeltaDb:-.1})",
    },
  ],
  [
    "execute_script",
    {
      operationId: "large",
      code: "for(let i=0;i<70;i++) project.edit('update_mixer',{target:track('keys').id,gainDeltaDb:-.1})",
    },
  ],
  ["library", { key: "motif" }],
  ["execute_script", { include: ["motif"], code: "print(notes.length)" }],
  ["execute_script", { include: ["motif"], acceptFormChange: true, code: "print(notes.length)" }],
  ["memory", {}],
  ["memory", { value: "Corrected velocity", issue: "", status: "resolved" }],
  ["memory", {}],
];
let index = 0,
  previous = [],
  problem;
const server = createServer(async (req, res) => {
  try {
    let body = "";
    for await (const chunk of req) body += chunk;
    const input = JSON.parse(body);
    assert.equal(input.tools.length, 4);
    assert.deepEqual(input.messages.slice(0, previous.length), previous);
    previous = input.messages;
    if (index > 0) {
      // The literal project name includes a UUID and must not be rewritten.
      const wire = JSON.stringify(input.messages);
      assert.ok(wire.includes(name));
      assert.ok(!wire.replaceAll("\\\\", "/").includes(lab.replaceAll("\\", "/")));
      // Memory returns the host turn and session in its request history.
      const content = wire.replaceAll(name, "project name")
        .replaceAll(String.raw`\"turn\":\"${turnId}\"`, "turn")
        .replaceAll(String.raw`\"session_id\":\"${sessionId}\"`, "session");
      assert.ok(!/\b[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\b/.test(content));
    }
    const next = sequence[index++];
    if (next?.[0] === "memory" && next[1].issue === "") next[1].issue = results[6].failureId;
    const delta = next
      ? {
          role: "assistant",
          tool_calls: [
            {
              index: 0,
              id: "command-" + index,
              type: "function",
              function: { name: next[0], arguments: JSON.stringify(next[1]) },
            },
          ],
        }
      : { role: "assistant", content: "Done" };
    res.writeHead(200, { "content-type": "text/event-stream" });
    for (const [d, finish_reason] of [
      [delta, null],
      [{}, next ? "tool_calls" : "stop"],
    ])
      res.write(
        "data: " +
          JSON.stringify({
            id: "mock",
            object: "chat.completion.chunk",
            created: 1,
            model: "mock",
            choices: [{ index: 0, delta: d, finish_reason }],
          }) +
          "\n\n",
      );
    res.end("data: [DONE]\n\n");
  } catch (e) {
    problem = e;
    res.writeHead(400);
    res.end();
  }
});
server.listen(0, "127.0.0.1");
await once(server, "listening");
const portable = process.argv.includes("--portable");
const bin = join(root, "target", "humhum-agent");
const child = spawn(
  portable ? join(bin, "humhum-agent" + (process.platform === "win32" ? ".exe" : "")) : process.execPath,
  portable ? [] : [join(bin, "main.cjs")],
  { windowsHide: true, stdio: ["pipe", "pipe", "inherit"] },
);
const send = (x) => child.stdin.write(JSON.stringify(x) + "\n");
const results = [];
const usage = [];
try {
  const created = await call("new_project", { name, directory: name });
  assert.ok(!created.error, created.error);
  const id = { slug: "mock", providerId: "test" };
  const chat = {
    id,
    providerId: id.providerId,
    source: "custom",
    provider: "openai-compatible",
    apiKey: null,
    baseUrl: "http://127.0.0.1:" + server.address().port + "/v1",
    spec: {
      tools: true,
      streaming: true,
      protocol: "chat",
      reasoning: "default",
      context: {
        contextWindow: 131072,
        maxInput: 131072,
        maxOutput: 4096,
        outputReserve: 4096,
        budget: null,
      },
    },
  };
  send({
    kind: "run",
    mode: "script",
    turnId,
    settings: { chat, proxyMode: "direct", proxyUrl: "", noProxy: "", listen: null, promptScript: "" },
    tools: h.specs,
    prompt: "Local integration check",
    history: { schema: 3, turns: [] },
    resultDirectory: join(project, "agent", "tool-results", randomUUID()),
  });
  let done = false;
  for await (const line of createInterface({ input: child.stdout })) {
    const m = JSON.parse(line);
    if (m.kind === "request") {
      const { method, id } = m;
      const execute = (c) => call(c.name, c.input);
      if (method === "snapshot") {
        const p = await call("get_project_overview");
        sessionId ??= p.version.session_id;
        send({
          kind: "response",
          id,
          result: { ...p, requestedMode: "script", references: [], listenAssets: [], transport: { generation: 0 } },
        });
      } else
        send({
          kind: "response",
          id,
          result: method === "tool" ? await execute(m) : await Promise.all(m.calls.map(execute)),
        });
    } else {
      const e = m.event;
      if (e.kind === "failed") throw problem ?? Error(e.message);
      if (e.kind === "tool_result") results.push(e.result);
      if (e.kind === "usage") usage.push(e);
      if (e.kind === "done") {
        done = true;
        break;
      }
    }
  }
  assert.ok(done);
  assert.equal(usage.length, sequence.length + 1);
  assert.equal(usage[0].wireReason, "cold");
  assert.ok(
    usage
      .slice(1)
      .every((u) => u.wireReason === "append" && u.wireCommon === u.wirePrevious && u.wireBytes > 0),
  );
  for (const [i, r] of results.entries()) if (i !== 6 && i !== 15) assert.ok(!r.error, r.error);
  assert.deepEqual(results[14].changed, ["sections"]);
  assert.match(results[15].error, /Form changed/);
  assert.equal(results[16].printed[0], 4);
  assert.equal(results[17].failures.length, 2);
  assert.equal(results[19].failures.length, 1);
  assert.equal(results[19].resolved[0].note, "Corrected velocity");
  assert.ok(results[1].preview);
  assert.equal(results[2].probe[0].status, "signal");
  assert.equal(results[3].printed[0].rows.length, 4);
  assert.ok(Math.abs(results[4].printed[0] + 6) < 0.1);
  assert.match(results[5].printed[0], /^@u[0-9]+$/);
  assert.match(results[6].error, /velocity/);
  assert.equal(results[9].printed[0], 6);
  assert.equal(results[9].printed[1], 10);
  assert.ok(results[9].printed[2] < -20);
  assert.ok(results[10].preview);
  assert.equal(results[12].steps, 70);
  assert.equal(results[13].replayed, true);
  const large = await read();
  assert.equal(large.revision, 6);
  await call("undo");
  const extended = await read();
  assert.ok(Math.abs(extended.tracks[0].volumeDb - large.tracks[0].volumeDb - 7) < 0.001);
  assert.equal(extended.sections[0].duration, 24);
  assert.equal(extended.tracks[0].clips[1].events[3].beat, 20.25);
  const pinned = await call("create_checkpoint", { name: "extended", persist: true });
  assert.equal(pinned.persisted, true, JSON.stringify(pinned));
  await call("undo");
  const arranged = await read();
  assert.equal(arranged.sections[0].duration, 8);
  assert.equal(arranged.tracks[0].clips[1].notes.length, 6);
  assert.equal(arranged.tracks[0].sends[0].targetBus, arranged.tracks[1].id);
  assert.equal(arranged.tracks[0].effects.length, 2);
  assert.equal(arranged.tracks[0].automation[0].points.length, 2);
  await call("undo");
  assert.equal((await read()).tracks.length, 1);
  await call("undo");
  assert.equal((await read()).tracks[0].clips[0].notes[0].pitch, 50);
  await call("redo");
  await call("redo");
  await call("redo");
  await call("save_project");
  await call("close_project");
  await call("open_project", { file_path: name });
  const saved = await read();
  assert.equal(saved.tracks[0].clips[0].notes[0].pitch, 61);
  assert.equal(saved.tracks[0].clips[1].events.length, 6);
  assert.equal(saved.sections[0].duration, 24);
  console.log(
    "PASS",
    portable ? "portable" : "Node",
    results.length,
    "calls, stable prefixes, preview, probe, A/B, receipt, rejected velocity, undo/redo and reopen",
  );
} finally {
  server.close();
  child.kill();
  await h.stop();
}
