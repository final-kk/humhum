import { fixture } from "./fixtures.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { historyMessages } from "./runtime/context/conversation.ts";
import { requestBudget, requireModel } from "./modelCatalog.ts";
import { estimateTokens } from "./runtime/context/tokens.ts";
import { rejectsContext } from "./providers/transport.ts";
import type { Conversation } from "./protocol.ts";

test("context presets honor the documented input and unified limits", () => {
  const sol = fixture("gpt-6.3-astra");
  for (const budget of [131072, 262144, 524288, null]) {
    sol.spec.context!.budget = budget;
    for (const level of ["default", "low", "high", "max"] as const) {
      sol.spec.reasoning = level;
      assert.equal(requestBudget(sol).input, budget ?? 922000);
      assert.equal(requestBudget(sol).output, 16384);
    }
  }
  const neon = fixture("gemini-4-neon");
  const { input, output } = requestBudget(neon);
  assert.equal(input + output, 1048576);
  assert.throws(() => requireModel(fixture("lyria-3.5"), "chat"));
});

test("image bytes become AI SDK parts without consuming their serialized byte length", () => {
  const message = { role:"user", content:[{ type:"image", image:new Uint8Array(200_000), mediaType:"image/png" }] };
  assert.ok(estimateTokens(message) < 4500);
});

test("changing chat model replaces provider tool parts with portable receipts", () => {
  const history: Conversation = { schema: 3, turns: [{ model: "gemini-4-neon", request: "Read tracks", replies: [
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "call", toolName: "get_track", input: { name: "Piano" } }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "call", toolName: "get_track", output: { type: "json", value: { revision: 6 } } }] },
  ] }] };
  assert.ok(historyMessages(history, "gemini-4-neon").some((message) => message.role === "tool"));
  const switched = historyMessages(history, "gpt-6.2-sol");
  assert.ok(!switched.some((message) => message.role === "tool"));
  assert.match(JSON.stringify(switched), /historical_tool_receipts.*revision/);
});

test("recognizes context rejections reported inside a provider stream", () => {
  assert.ok(rejectsContext({ statusCode: 400, message: "Your input exceeds the context window of this model. Please adjust your input and try again." }));
  assert.ok(rejectsContext({ statusCode: 413, responseBody: '{"error":{"code":"context_length_exceeded"}}' }));
  assert.ok(!rejectsContext({ statusCode: 400, message: "Invalid type for instructions." }));
  assert.ok(!rejectsContext({ statusCode: 429, message: "Input exceeds TPM quota." }));
});
