import assert from "node:assert/strict";
import test from "node:test";
import { dynamicTool, jsonSchema, streamText, type ModelMessage } from "ai";
import { fixture } from "./fixtures.ts";
import { supportsPersistent } from "./modelCatalog.ts";
import { PersistentTurn } from "./providers/persistent.ts";
import { aiModel, aiOptions, makeTransport } from "./providers/transport.ts";

const network = { proxyMode: "direct" as const, proxyUrl: "", noProxy: "" };
const deadline = { type: "reasoning_deadline", id: "rd_1", reason: "activated", deadline: new Date(Date.now() + 86_400_000).toISOString() };
const astra = () => fixture("gpt-6.3-astra");

test("persistent capability is independent of max and requires the documented model and official API", () => {
  const m = astra();
  assert.ok(supportsPersistent(m, "openai"));
  for (const source of ["chatgpt", "custom", "deepseek"] as const) {
    assert.throws(() => new PersistentTurn({ ...m, source }));
  }
  assert.throws(() => new PersistentTurn(fixture("gpt-6.2-astra")));
  assert.throws(() => new PersistentTurn({ ...m, spec: { ...m.spec, protocol: "chat" } }));
  m.spec.reasoning = "max";
  assert.throws(() => new PersistentTurn(m));
});

test("Responses stream replays the complete stateless output and pairs only project tools with receipts", async () => {
  const model = astra();
  const turn = new PersistentTurn(model);
  const output = [
    deadline,
    { type: "current_time_reminder", id: "ctr_1", current_time: new Date().toISOString() },
    { type: "clock_call", id: "cc_1", call_id: "clock" },
    { type: "clock_call_output", id: "cco_1", call_id: "clock", output: new Date().toISOString() },
    { type: "reasoning", id: "rs_1", encrypted_content: "opaque", summary: [] },
    { type: "message", role: "assistant", id: "msg_1", phase: "commentary", content: [{ type: "output_text", text: "checking", annotations: [] }] },
    { type: "function_call", id: "fc_1", call_id: "local", name: "probe", arguments: "{}", status: "completed" },
  ];
  let count = 0;
  const transport = makeTransport(network, model, async (url, init) => {
    assert.equal(String(url), "https://api.openai.com/v1/responses");
    const body = JSON.parse(String(init?.body));
    assert.deepEqual(body.reasoning.experimental, { persistent: { deadline: "24h" } });
    assert.ok(!("effort" in body.reasoning));
    assert.equal(body.store, false);
    assert.ok(body.include.includes("reasoning.encrypted_content"));
    assert.deepEqual(body.tools.map((t: {type:string}) => t.type), ["function", "clock"]);
    if (count) {
      assert.deepEqual(body.input.slice(1, -1), [...output, { type: "function_call_output", call_id: "local", output: '{"ok":true}' }]);
      assert.equal(body.input.at(-1).content[0].text, "next");
    }
    const events: unknown[] = [];
    if (!count++) {
      for (const [output_index, item] of output.entries()) {
        if (item.type === "message" || item.type === "reasoning") continue;
        events.push({ type: "response.output_item.added", item: { ...item, arguments: "" }, output_index });
        events.push({ type: "response.output_item.done", item, output_index });
      }
    }
    events.push({ type: "response.completed", response: { output: count === 1 ? output : [],
      usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } });
    return new Response(events.map(e => "data: " + JSON.stringify(e) + "\n\n").join(""), {
      headers: { "content-type": "text/event-stream" },
    });
  });
  const main = aiModel({ ...transport, fetch: turn.wrap(transport.fetch) }, model);
  async function step(messages: ModelMessage[]) {
    const result = streamText({ model: main, messages, maxRetries: 0, include: { rawChunks: true },
      tools: { probe: dynamicTool({ inputSchema: jsonSchema({ type: "object", properties: {} }) }) },
      providerOptions: aiOptions(model), onError: () => {},
    });
    for await (const part of result.fullStream) {
      if (part.type === "error") throw part.error;
      if (part.type === "raw") turn.observe(part.rawValue);
    }
    const calls = await result.toolCalls;
    turn.verifyCalls(calls);
    return calls;
  }
  const first = { role: "user" as const, content: "start" };
  const calls = await step([first]);
  assert.deepEqual(calls.map(c => c.toolCallId), ["local"]);
  assert.throws(() => turn.verifyCalls([]), /不一致/);
  assert.throws(() => turn.verifyCalls([{ toolCallId: "local", toolName: "wrong" }]), /不一致/);
  assert.throws(() => turn.frame(new Map()));
  const replay = turn.frame(new Map([["local", { ok: true }]]));
  turn.beginStep();
  await step([first, ...turn.messages({ replay, replies: [] }), { role: "user", content: "next" }]);
  assert.equal(count, 2);
});

test("persistent mode fails closed on missing confirmation and does not renew expired deadlines", async () => {
  const turn = new PersistentTurn(astra());
  assert.throws(() => turn.observe({ type: "response.completed", response: { output: [] } }), /未确认/);
  assert.throws(() => turn.observe({ type: "response.incomplete",
    response: { incomplete_details: { reason: "reasoning_deadline_exceeded" } } }), /已到期/);
  turn.observe({ type: "response.completed", response: { output: [{ ...deadline, deadline: new Date(0).toISOString() }] } });
  const request = turn.wrap(async () => { throw new Error("unexpected network call"); });
  await assert.rejects(request("https://api.openai.com/v1/responses", {
    body: JSON.stringify({ model: astra().id.slug, store: false, stream: true, input: [] }),
  }), /已到期/);
});
