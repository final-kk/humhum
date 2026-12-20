import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import test, { type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { fixture } from "./fixtures.ts";
import type { AgentExecution, Snapshot, StartRequest } from "./protocol.ts";
import { Workspace } from "./runtime/memory/workspace.ts";
import type { Row } from "./runtime/receipts/data.ts";

type Answer = NonNullable<Snapshot["user_answers"]>[number];
const melody = "11111111-0000-4000-8000-111111111111";
const tone = "22222222-0000-4000-8000-222222222222";
const ask = (id: string) => ({
  functionCall: { name: "ask_user", args: { questions: [{ id, question: id + "?", options: ["A", "B"] }] } },
});
const independent = { functionCall: { name: "memory", args: { key: "phase", value: "标注段落" } } };
const finish = { text: "已整理。" };
const choice: Answer = {
  question_id: melody, responses: [{ id: "melody", question: "melody?", answer: "B", skipped: false }],
};

async function turn(t: TestContext, mode: AgentExecution, steps: (Row | Row[])[], host: {
  untimed?: boolean;
  early?: Answer;
  wake?: (Answer | "pause")[];
}) {
  const dir = await mkdtemp(join(tmpdir(), "humhum-questions-"));
  const bodies: Row[] = [];
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const part = steps[bodies.length] ?? finish;
    bodies.push(JSON.parse(Buffer.concat(chunks).toString()));
    res.writeHead(200, { "Content-Type": "text/event-stream" });
    res.end("data: " + JSON.stringify({
      candidates: [{ content: { role: "model", parts: Array.isArray(part) ? part : [part] }, finishReason: "STOP" }],
      usageMetadata: { promptTokenCount: 30, candidatesTokenCount: 10, totalTokenCount: 40 },
    }) + "\n\n");
  });
  t.after(async () => {
    server.closeAllConnections();
    server.close();
    await rm(dir, { recursive: true, force: true });
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const start: StartRequest = {
    kind: "run", turnId: "question-turn", mode, context: {}, prompt: "比较旋律并标注段落。",
    settings: {
      chat: fixture("gemini-4-hydrogen", "http://127.0.0.1:" + address.port + "/v1beta"),
      listen: null, proxyMode: "direct", proxyUrl: "", noProxy: "", promptScript: "",
    },
    tools: [{ name: "ask_user", description: "Ask", inputSchema: { type: "object", additionalProperties: true } }],
    history: { schema: 3, turns: [] }, resultDirectory: dir,
  };
  const entry = fileURLToPath(new URL("../../../target/humhum-agent/main.cjs", import.meta.url));
  const child = spawn(process.execPath, [entry], { timeout: 20_000 });
  t.after(() => { child.kill(); });
  const exited = once(child, "close");
  let stderr = "";
  child.stderr.on("data", data => { stderr += data; });
  const send = (message: unknown) => child.stdin.write(JSON.stringify(message) + "\n");
  const events: Row[] = [];
  const calls: string[] = [];
  const waits: { after: number; ids: string[] }[] = [];
  const answers: Answer[] = [];
  let pauseRequested = false;
  send(start);
  for await (const line of createInterface({ input: child.stdout })) {
    const message = JSON.parse(line);
    if (message.kind === "event") {
      events.push(message.event);
      if (["done", "failed"].includes(message.event.kind)) child.stdin.end();
      continue;
    }
    let result;
    if (message.method === "snapshot") {
      // The host retains delivered batches for the run, including on subsequent snapshots.
      result = {
        project_id: "p", project_name: "song", references: [], listenAssets: [], transport: { generation: 0 },
        version: { session_id: "instance", branch: "main", sequence: 1, revision: 1 },
        user_answers: answers, pauseRequested,
      };
    } else if (message.method === "tool") {
      assert.equal(message.name, "ask_user");
      const id = message.input.questions[0].id === "melody" ? melody : tone;
      calls.push(message.callId);
      result = { question_id: id, status: "pending", ...(!host.untimed && { deadline_ms: Date.now() + 60_000 }) };
      if (host.early) answers.push(host.early);
    } else {
      assert.equal(message.method, "wait_questions");
      const wake = host.wake?.[waits.length];
      assert.ok(wake, "unexpected wait for " + JSON.stringify(message.question_ids));
      waits.push({ after: bodies.length, ids: message.question_ids });
      if (wake === "pause") pauseRequested = true;
      else answers.push(wake);
      result = null;
    }
    send({ kind: "response", id: message.id, result });
  }
  assert.deepEqual(await exited, [0, null], stderr);
  const final = events.at(-1);
  assert.ok(final, stderr);
  assert.equal(final.kind, "done", stderr + JSON.stringify(final));
  assert.equal(bodies.length, steps.length);
  assert.equal(calls.length, steps.flat().filter(p => p.functionCall?.name === "ask_user").length);
  assert.deepEqual(final.history.turns.map((r: Row) => r.id), [start.turnId]);
  assert.equal(events.filter(e => e.kind === "question_waiting").length, waits.length);
  const delivered = events.filter(e => e.kind === "question_answered");
  assert.deepEqual(delivered.map(e => e.result), answers);
  assert.deepEqual(delivered.map(e => e.callId), calls.slice(0, answers.length));
  const feedback = (await Workspace.open(dir)).book.feedback ?? [];
  return { waits, feedback, bodies, history: final.history, events };
}

test("script mode waits before the next model request and records no preference on a full-access timeout", async t => {
  const timeout: Answer = { question_id: melody, status: "unanswered", approval: "full", responses: [] };
  const { waits, feedback, bodies, history } = await turn(t, "script", [ask("melody"), independent, finish], {
    wake: [timeout],
  });
  assert.equal(history.work.phase, "标注段落");
  assert.deepEqual(waits, [{ after: 1, ids: [melody] }]);
  assert.deepEqual(feedback, []);
  assert.doesNotMatch(JSON.stringify(bodies[0].contents), /用户未响应/);
  assert.match(JSON.stringify(bodies[1].contents), /完全授权.*用户未响应/);
  assert.match(JSON.stringify(bodies[1].contents), /unanswered/);
});

test("tools mode wakes on an answer, then on an explicit skip, each exactly once", async t => {
  const skip: Answer = {
    question_id: tone, responses: [{ id: "tone", question: "tone?", answer: null, skipped: true }],
  };
  const { waits, feedback, bodies } = await turn(t, "tools", [[ask("melody"), ask("tone")], finish], {
    untimed: true, wake: [choice, skip],
  });
  assert.deepEqual(waits, [{ after: 1, ids: [melody, tone] }, { after: 1, ids: [tone] }]);
  assert.deepEqual(feedback.map(a => a.responses), [choice.responses, skip.responses]);
  assert.match(JSON.stringify(bodies[1].contents), /user_answers/);
  assert.doesNotMatch(JSON.stringify(bodies[1].contents), /用户未响应/);
});

test("a reply received during the run appears in the next step without a final wait", async t => {
  const { waits, feedback, bodies } = await turn(t, "tools", [ask("melody"), independent, finish], { early: choice });
  assert.deepEqual(waits, []);
  assert.equal(feedback.length, 1);
  assert.match(JSON.stringify(bodies[1].contents), /user_answers/);
});

test("an untimed question blocks later work in the same step and waits for the user", async t => {
  const { waits, feedback, events, history } = await turn(t, "script", [[ask("melody"), independent], finish], {
    untimed: true, wake: [choice],
  });
  assert.deepEqual(waits, [{ after: 1, ids: [melody] }]);
  assert.deepEqual(feedback.map(a => a.responses), [choice.responses]);
  assert.ok(events.some(e => e.name === "memory" && e.result?.deferred === true));
  assert.notEqual(history.work?.phase, "标注段落");
});

test("pausing at the question wait ends the run without retrying or fabricating feedback", async t => {
  const { waits, feedback } = await turn(t, "tools", [ask("melody")], { untimed: true, wake: ["pause"] });
  assert.deepEqual(waits, [{ after: 1, ids: [melody] }]);
  assert.deepEqual(feedback, []);
});
