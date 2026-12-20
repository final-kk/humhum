import assert from "node:assert/strict";
import test from "node:test";
import type { Trace } from "./agentStore.ts";
import {
  activeAnswers, answerPayload, openQuestions, questionBatch, questionBatches,
  questionResponses, secondsLeft, timedQuestions,
} from "./questionState.ts";

const questions = [{ id: "a", question: "A?" }, { id: "b", question: "B?" }];
function ask(id: string, timed = true): Trace {
  return {
    callId: id, name: "ask_user", state: "complete", input: { questions },
    result: { question_id: id, status: "pending", ...(timed && { deadline_ms: 65_000 }) },
  };
}

test("ring derives remaining seconds from the host deadline even after remounting", () => {
  assert.deepEqual([0, 5000, 5010, 6000, 64001, 65000, 90000].map(now => secondsLeft(65000, now)),
    [60, 60, 60, 59, 1, 0, 0]);
});

test("chat interaction only engages open timed batches once, preserving old questions for replay", () => {
  const trace = [ask("full"), ask("optional", false), ask("held"), ask("busy"), ask("sent"),
    { ...ask("old"), questionAnswer: { status: "unanswered", responses: [] } },
    { ...ask("done"), questionAnswer: { responses: [{ id: "a", answer: "yes" }] } }];
  const batches = questionBatches(trace);
  assert.deepEqual(timedQuestions(trace, {
    held: { engaged: true }, busy: { engaging: true }, sent: { submitted: true },
  }), ["full"]);
  assert.equal(batches.length, 7);
  assert.equal(batches[5].timedOut, true);
  assert.equal(batches[5].pending, false);
  assert.equal(batches[6].responses[0].answer, "yes");
});

test("submitting hides only the current batch and rejection brings its draft back", () => {
  const trace = [ask("first"), ask("next"), { ...ask("old"), questionAnswer: { responses: [] } }];
  const draft = { text: { a: "换一下和声" }, custom: { a: true } };
  const sending = { ...draft, submitted: true };
  assert.deepEqual(openQuestions(trace, { first: sending }).map(q => q.id), ["next"]);
  const rejected = { ...sending, submitted: false, error: "failed" };
  assert.deepEqual(openQuestions(trace, { first: rejected }).map(q => q.id), ["first", "next"]);
  assert.deepEqual(activeAnswers(questions, rejected), { a: "换一下和声" });
  trace[0] = { ...trace[0], questionAnswer: { responses: [{ id: "a", answer: "换一下和声" }] } };
  assert.deepEqual(openQuestions(trace, { first: rejected }).map(q => q.id), ["next"]);
});

test("only acknowledged text belongs in the user bubble, in original question order", () => {
  const batch = questionBatch({ ...ask("batch"), callId: "tool", questionAnswer: {
    responses: [{ id: "b", answer: "后半句" }, { id: "a", answer: "保留\n弱起" }],
  } })!;
  assert.equal(batch.callId, "tool");
  assert.equal(batch.id, "batch");
  assert.deepEqual(questionResponses(batch), {
    answers: [{ number: 1, text: "保留\n弱起" }, { number: 2, text: "后半句" }],
    skipped: [], missing: [],
  });
  assert.deepEqual(questionResponses({ ...batch, responses: [{ id: "a", answer: null }] }),
    { answers: [], skipped: [1], missing: [2] });
  assert.deepEqual(questionResponses({ ...batch, timedOut: true }), { answers: [], skipped: [], missing: [] });
  assert.deepEqual(questionResponses({ ...batch, pending: true }), { answers: [], skipped: [], missing: [] });
});

test("a skip and a blank reply remain explicit in the payload", () => {
  const answers = { a: "   ", b: "  new line  ", other: "ignore" };
  assert.deepEqual(answerPayload(questions, answers), { a: null, b: "new line" });
  assert.deepEqual(answerPayload(questions, {}), { a: null, b: null });
});

test("a choice and its custom draft never duplicate or replace one another on submit", () => {
  const draft = { answers: { a: "option", b: null }, text: { a: "custom reply" }, custom: { a: true } };
  assert.deepEqual(activeAnswers(questions, draft), { a: "custom reply", b: null });
  assert.deepEqual(activeAnswers(questions, { ...draft, custom: { a: false } }), { a: "option", b: null });
  assert.deepEqual(activeAnswers(questions, { ...draft, text: {} }), { a: "", b: null });
  assert.equal(draft.text.a, "custom reply");
});
