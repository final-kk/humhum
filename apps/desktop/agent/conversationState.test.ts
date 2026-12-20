import assert from "node:assert/strict";
import test from "node:test";
import { interruptTurn, persistentToolResult, responseText } from "../src/components/Agent/interruptedTurn.ts";
import type { Turn } from "../src/components/Agent/agentStore.ts";
import { boundedFacts, updateWork, historyMessages, memoryFacts } from "./runtime/context/conversation.ts";
import type { Conversation } from "./protocol.ts";

test("keeps completed tool receipts that arrived before the model checkpoint", () => {
  const turn: Turn = {
    id: "run",
    user: "Rename a clip",
    createdAt: 1000,
    markdown: ':::humhum-node{id="think_1_0"}:::\n\nI will verify\n\n:::humhum-node{id="step_1"}:::\n\n',
    nodes: {
      think_1_0: {
        kind: "thinking",
        id: "think_1_0",
        step: 1,
        segment: "0",
        text: "thinking...",
        streaming: true,
        startedAt: 1000,
      },
      step_1: {
        kind: "step",
        id: "step_1",
        step: 1,
        callIds: ["known", "write", "pending", "approved", "applying", "queued"],
        startedAt: 1001,
      },
    },
    references: [],
    usage: [],
    trace: [
      { callId: "known", name: "get_clip", state: "complete" },
      { callId: "write", name: "apply_project_edits", state: "complete", result: { revision: 9, extra: "x".repeat(3000) } },
      {
        callId: "pending",
        name: "apply_project_edits",
        state: "pending",
        summary: "Rename to Studio take",
        reviewedVersion: { session_id: "session", branch: "main", revision: 9, sequence: 9 },
      },
      { callId: "approved", name: "update_clip", state: "pending", decisionRequested: "approved" },
      { callId: "applying", name: "set_vst3_parameter", state: "running", phase: "executing" },
      { callId: "queued", name: "get_track", state: "running", phase: "queued" },
    ],
  };
  const history: Conversation = {
    schema: 3,
    turns: [
      {
        id: turn.id,
        request: turn.user,
        replies: [
          {
            role: "tool",
            content: [{ type: "tool-result", toolCallId: "known", toolName: "get_clip", output: { type: "json", value: {} } }],
          },
        ],
      },
    ],
  };

  assert.equal(responseText(turn), "I will verify");

  const recovered = interruptTurn(history, turn, "disconnected", "closed");
  assert.equal(recovered.history.turns.length, 1);
  const saved = recovered.history.turns[0];
  assert.equal(saved.replies.length, 1);
  assert.deepEqual(
    saved.interruption?.receipts.map(({ callId, outcome }) => [callId, outcome]),
    [
      ["write", "complete"],
      ["pending", "unsubmitted"],
      ["approved", "unknown"],
      ["applying", "unknown"],
      ["queued", "unsubmitted"],
    ]
  );
  assert.deepEqual(saved.interruption?.receipts[0].result, { revision: 9 });
  assert.equal(saved.interruption?.receipts[1].stage, "approval");
  assert.equal(saved.interruption?.receipts[1].preview?.summary, "Rename to Studio take");
  assert.deepEqual(
    recovered.turn.trace.map((item) => item.state),
    ["complete", "complete", "cancelled", "unconfirmed", "unconfirmed", "cancelled"]
  );
  assert.equal(saved.interruption?.partialReply, "I will verify");
  assert.equal(
    recovered.turn.nodes.think_1_0.kind === "thinking" && recovered.turn.nodes.think_1_0.streaming,
    false
  );
  assert.match(JSON.stringify(historyMessages(recovered.history).at(-1)?.content), /interrupted_turn/);
  assert.ok(memoryFacts(saved).some((fact) => fact.tool === "apply_project_edits" && fact.outcome === "complete"));
});

test("retains an interrupted first request in the current session format", () => {
  const recovered = interruptTurn(
    { schema: 3, turns: [] },
    {
      id: "new",
      user: "New message",
      createdAt: 1000,
      markdown: "",
      nodes: {},
      references: [],
      usage: [],
      trace: [],
    },
    "cancelled",
    "stopped"
  );

  assert.deepEqual(
    recovered.history.turns.map((turn) => turn.request),
    ["New message"]
  );
  assert.deepEqual(recovered.history.turns[0].interruption, {
    kind: "cancelled",
    partialReply: undefined,
    receipts: [],
  });
});

test("saving oversized tool results preserves their authoritative receipt", () => {
  assert.deepEqual(persistentToolResult({ revision: 12, extra: "x".repeat(25_000) }), {
    revision: 12,
    truncated: true,
  });
});

test("long work preserves prior failure and a listening verdict even after many successful writes", () => {
  const failed = {tool:"patch_notes", error:"no matching notes",receipt_id:"r1"};
  const verdict = {tool:"listen",heard:"hard cut",receipt_id:"r2"};
  const recent = Array.from({length: 100}, (_,revision) => ({tool:"write_notes",revision}));
  const kept = boundedFacts([failed,verdict,...recent], 350);
  assert.ok(kept.includes(failed) && kept.includes(verdict));
  assert.ok(kept.some(f => f.revision === 99));
  const work = updateWork({goal:"song",phase:"writing"}, {phase:"mixing"});
  assert.deepEqual(work,{goal:"song",phase:"mixing"});
  assert.throws(() => updateWork(work,{facts: "success"}));
});
