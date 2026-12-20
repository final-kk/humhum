import assert from "node:assert/strict";
import test from "node:test";
import type { Trace, Turn } from "./agentStore.ts";
import { persistentToolResult } from "./interruptedTurn.ts";
import { makeNodeMarker } from "./turnDocument.ts";
import { markEvent, rewindProse, timelineBlocks, toolGroup } from "./turnTimeline.ts";

type Doc = Pick<Turn, "nodes" | "markdown" | "trace">;
function step(...trace: Trace[]): Doc {
  return {
    trace,
    nodes: { step_1: { id: "step_1", kind: "step", callIds: trace.map(t => t.callId), step: 1, startedAt: 1 } },
    markdown: makeNodeMarker("step_1") + "\n\n",
  };
}

function layout(doc: Doc) {
  return timelineBlocks(doc.markdown.split(/\n+/).filter(Boolean), doc).map(item => {
    if (typeof item === "string") return item;
    if (item.kind === "render") return item.previews.groups.flatMap(g => g.clips.map(c => c.id)).join(",");
    if (item.kind === "candidate") return item.candidateId;
    if (item.kind === "step") return item.callIds.join(",");
    return item.kind + ":" + ("callId" in item ? item.callId : "");
  });
}

function question(callId: string): Trace {
  return {
    callId, name: "ask_user", state: "complete", result: { question_id: callId },
    input: { questions: [{ id: "q", question: "Which?", candidate_id: "set" }] },
    questionAnswer: { question_id: callId, responses: [{ id: "q", answer: "B" }] },
  };
}

test("late confirmations update a reply in place, even when multiple batches are answered out of order", () => {
  const first = question("q1"), second = question("q2");
  let doc = step(first, second);
  for (const q of [first, second]) doc = markEvent(doc, q, "toolOutput");
  doc.markdown += "read history";
  doc = markEvent(doc, second, "answer");
  doc.markdown += "r39";
  doc = markEvent(doc, first, "answer");
  doc.markdown += "r40";
  for (const q of [first, second]) assert.equal(markEvent(doc, q, "answer"), doc);
  assert.deepEqual(layout(doc), ["set", "toolOutput:q1", "toolOutput:q2", "read history", "answer:q2",
    "r39", "answer:q1", "r40"]);
  assert.equal(toolGroup(doc, 1, "q1"), "step_1");
  assert.notEqual(toolGroup(doc, 1, "new"), "step_1");
});

test("the original question and response stay near their tool in history without placement markers", () => {
  const doc = step(question("q1"));
  doc.markdown += "r39\n\nr40";
  assert.deepEqual(layout(doc), ["set", "toolOutput:q1", "answer:q1", "r39", "r40"]);
});

test("retry drops uncommitted prose without dropping a concurrent user reply", () => {
  const q = question("q1");
  let doc = markEvent(step(q), q, "toolOutput");
  const boundary = doc.markdown.length;
  doc.markdown += "discard";
  doc = markEvent(doc, q, "answer");
  doc.markdown = rewindProse(doc, boundary) + "next";
  assert.deepEqual(layout(doc), ["set", "toolOutput:q1", "answer:q1", "next"]);
});

test("parallel completions and mixed script actions keep arrival order, including after compaction", () => {
  const render = (id: string) => ({ tool: "render_and_analyze", renderAudio: [{ id, name: "Master" }] });
  const result = { printed: "x".repeat(21_000), actions: [
    render("first"), render("second"), { tool: "create_note_candidates", candidateId: "set" },
    render("third"), { tool: "create_note_candidates", candidateId: "bad", error: "failed" },
  ] };
  for (const data of [result, persistentToolResult(result, "execute_script")]) {
    const slow: Trace = { callId: "slow", name: "execute_script", state: "partial", result: data };
    const fast: Trace = { callId: "fast", name: "create_note_candidates", state: "complete",
      result: { candidate_id: "early" } };
    const q = question("q1");
    let doc = markEvent(step(slow, fast, q), fast, "toolOutput");
    doc.markdown += "waiting";
    doc = markEvent(doc, slow, "toolOutput");
    doc = markEvent(doc, q, "toolOutput");
    doc = markEvent(doc, q, "answer");
    assert.deepEqual(layout(doc), ["slow,fast", "early", "waiting", "first,second", "set", "third",
      "toolOutput:q1", "answer:q1"]);
  }
});
