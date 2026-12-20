import assert from "node:assert/strict";
import test from "node:test";
import type { Hearing } from "../../agent/media/listen.ts";
import type { Trace, Turn } from "../components/Agent/agentStore.ts";
import { interruptTurn } from "../components/Agent/interruptedTurn.ts";
import {
  confirmedHearing, deliverListening, finishListening, hearingStatus, recordListening,
} from "../components/Agent/listeningState.ts";
import { formatToolCall, summarizeStep } from "../components/Agent/markdown/toolFormatter.ts";
import { actions, effectTitle, hearingLabel } from "../components/Agent/receipt.ts";
import { applyLocale } from "../i18n/index.ts";

const window: Hearing = Object.freeze({ index: 1, status: "queued", batch: 1, total: 1 });
function direct(callId: string) {
  const tool: Trace = {
    callId, name: "listen", state: "complete", summary: "准备听辨",
    result: Object.freeze({ status: "queued" }), hearing: [window],
  };
  return recordListening([tool], tool)[0];
}

test("native audio becomes visible in heard coverage only after its own delivery event", () => {
  const a = direct("a"), b = direct("b");
  const queued = formatToolCall(a);
  assert.equal(queued.title, "音频已准备，等待主模型");
  assert.equal(confirmedHearing(a, window), false);
  const summary = summarizeStep([a, b]);
  assert.doesNotMatch(summary.title, /已完成/);
  assert.equal(summary.meta, queued.title);
  const [delivered, waiting] = deliverListening([a, b], "a");
  assert.equal(waiting, b);
  assert.equal(delivered.result, a.result);
  assert.equal(actions(delivered)[0].hearing?.[0].status, "queued");
  assert.equal(confirmedHearing(delivered, window), true);
  assert.equal(formatToolCall(delivered).title, "音频已送达主模型");
  assert.equal(finishListening(delivered), delivered);
  assert.equal(hearingStatus(waiting, window), "queued");
  assert.equal(confirmedHearing(delivered, { ...window, status: "failed" }), false);
  assert.equal(confirmedHearing(waiting, { ...window, status: "cached" }), true);
  assert.equal(confirmedHearing(waiting, { ...window, status: "heard" }), true);
});

test("script approvals and windows follow the outer call without rewriting receipts", () => {
  const inner: Trace = { callId: "script-call:1", name: "listen", state: "running" };
  const action = { tool: "listen", hostCallId: inner.callId, status: "queued", hearing: [window] };
  const outer: Trace = {
    callId: "script", name: "execute_script", state: "complete", finishedAt: 50,
    result: { status: "queued", actions: [action] },
  };
  const queued = recordListening([inner, outer], outer);
  assert.equal(queued[0].finishedAt, 50);
  assert.equal(queued[0].state, "complete");
  assert.equal(effectTitle(queued[1]), "音频已准备，等待主模型");
  const delivered = deliverListening(queued, outer.callId);
  assert.equal(formatToolCall(delivered[0]).statusLabel, "音频已送达主模型");
  assert.equal(effectTitle(delivered[1]), "音频已送达主模型");
  assert.equal(actions(delivered[1])[0], action);
  assert.equal(action.status, "queued");
  const mixed = { ...queued[1], result: { status: "queued", actions: [action, { tool: "write_notes", revision: 2 }] } };
  assert.match(effectTitle(finishListening(mixed))!, /已提交.*未确认音频送达/);
});

test("a stopped run never claims to have heard prepared audio, even after session recovery", () => {
  const [sent, pending] = deliverListening([direct("a"), direct("b")], "a");
  const turn: Turn = {
    id: "run", user: "listen", createdAt: 1, markdown: "", nodes: {}, references: [], usage: [],
    trace: [sent, pending],
  };
  for (const kind of ["cancelled", "failed", "disconnected"] as const) {
    const recovered = interruptTurn({ schema: 3, turns: [] }, turn, kind, kind);
    const [heard, missed] = recovered.turn.trace;
    assert.equal(confirmedHearing(heard, window), true);
    assert.equal(missed.state, "unconfirmed");
    assert.equal(confirmedHearing(missed, window), false);
    assert.equal(formatToolCall(missed).title, "未确认音频送达");
    assert.equal(deliverListening([missed], missed.callId)[0], missed);
    assert.equal(recovered.history.turns.at(-1)?.interruption?.receipts.at(-1)?.outcome, "unknown");
  }
  applyLocale("en");
  try {
    assert.equal(hearingLabel(hearingStatus(pending, window)), "Audio ready for the main model");
    assert.equal(hearingLabel(hearingStatus(sent, window)), "Audio delivered to the main model");
    assert.equal(hearingLabel(hearingStatus(finishListening(pending), window)), "Audio delivery unconfirmed");
  } finally {
    applyLocale("zh-CN");
  }
});
