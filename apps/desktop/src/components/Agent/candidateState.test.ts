import assert from "node:assert/strict";
import test from "node:test";
import type { Trace } from "./agentStore.ts";
import { adoptionParts, candidateReadOnly, type CandidateEntry, isPlayable, matchedGain, turnCandidates } from "./candidateState.ts";
import { persistentToolResult } from "./interruptedTurn.ts";
import { claimPreview } from "./previewOwner.ts";

function call(name: string, result: unknown): Trace {
  return { callId: name, name, state: "complete", result };
}

test("Tools, script and pending or historical questions share one card per group after compaction", () => {
  const tool = "create_note_candidates";
  const large = "x".repeat(21_000);
  const direct = call(tool, persistentToolResult({ candidate_id: "one", large }, tool));
  const script = call("execute_script", persistentToolResult({ large, actions: [
    { tool, candidateId: "two" }, { tool, candidateId: "one" },
    { tool, candidateId: "failed", error: "skipped" },
    { tool: "search", candidateId: "reference" },
    { tool: "render_and_analyze", receiptId: "render", renderAudio: [{ id: "mix", name: "Master" }] },
  ] }, "execute_script"));
  const ask = {
    ...call("ask_user", { question_id: "question" }),
    input: { questions: [
      { candidate_id: "two" }, { candidate_id: "prior" },
      { candidate_id: "mix", receipt_id: "render" }, { audio_id: "clip" },
    ] },
  };
  assert.deepEqual(turnCandidates([direct, script]), ["one", "two"]);
  for (const questionAnswer of [undefined, { status: "unanswered" }, { responses: [] }]) {
    assert.deepEqual(turnCandidates([direct, script, { ...ask, questionAnswer }]), ["one", "two", "prior"]);
  }
});

const original: CandidateEntry = { name: "Original", patches: [], audio_id: "mix", lufs: -21 };
const take = { name: "B", patches: [{ note_id: "n1" }], audio_id: "b", lufs: -15, trial: { mix: [{}] } };
const failed = { ...take, error: "failed", audio_id: null, lufs: null };

test("only an acknowledged linked response closes a live comparison, including its rebuilt versions", () => {
  const ask = { ...call("ask_user", { question_id: "batch" }),
    input: { questions: [{ id: "q", candidate_id: "first" }, { id: "other", candidate_id: "second" }] } };
  const closed = (questionAnswer: unknown, id = "first", rebuilt_from?: string) =>
    candidateReadOnly("turn", [{ id: "turn", trace: [{ ...ask, questionAnswer }] }], [{ id, rebuilt_from, adoptions: [] }]);
  const reply = { responses: [{ id: "q", answer: "B" }] };
  assert.equal(closed(undefined), false);
  assert.equal(closed({ status: "unanswered" }), false);
  assert.equal(closed(reply), true);
  assert.equal(closed(reply, "rebuilt", "first"), true);
  assert.equal(closed(reply, "second"), false);
  assert.equal(closed({ responses: [{ id: "q", answer: null, skipped: true }] }), true);
});

test("a chat reply archives the previous card only after the host accepts a staged feedback request", () => {
  const initial = { id: "initial", trace: [] };
  const next = { id: "next", trace: [], candidateFeedback: { candidate_id: "first", index: 1, marks: [] } };
  const groups = [{ id: "first", adoptions: [] }];
  assert.equal(candidateReadOnly("initial", [initial, next], groups, "next"), false);
  assert.equal(candidateReadOnly("initial", [initial, next], groups), true);
  assert.equal(candidateReadOnly("initial", [initial, { id: "normal", trace: [] }], groups), true);
  assert.equal(candidateReadOnly("next", [initial, next], [{ id: "child", adoptions: [] }]), false);
  const version = { session_id: "project", branch: "main", head_commit: "old", sequence: 1, revision: 1 };
  assert.equal(candidateReadOnly("initial", [initial], [...groups, {
    id: "rebuilt", rebuilt_from: "first", adoptions: [{ version, parts: [[1, ["n"]]] }],
  }]), true);
});

test("whole-take adoption checks every note, transmits no mix and skips original, mix-only and failed renders", () => {
  const selection = { track_id: "t", clip_id: "c", range: { start_beat: 0, end_beat: 2 }, note_ids: ["n1", "n2"] };
  const group = { selection, entries: [original, take, { ...take, patches: [] }, failed] };
  assert.deepEqual(adoptionParts(group, 1), [[1, ["n1", "n2"]]]);
  const child = { ...group, entries: [take], parent: { candidate_id: "first", index: 2 } };
  assert.deepEqual(adoptionParts(child, 0), [[0, ["n1", "n2"]]]);
  assert.deepEqual(adoptionParts({ ...child, parent: undefined }, 0), []);
  assert.deepEqual(adoptionParts({ ...child, entries: [take, { ...take, audition_only: true }] }, 1), []);
  assert.deepEqual(adoptionParts({ ...group, entries: [original, { ...take, audition_only: true }] }, 1),
    [[1, ["n1", "n2"]]]);
  for (const index of [0, 2, 3, -1, 4]) assert.deepEqual(adoptionParts(group, index), []);
});

test("level matching attenuates louder takes, disregards unavailable audio and never amplifies", () => {
  const entries = [original, take, failed, { ...take, lufs: NaN }, { ...take, lufs: -70 }];
  assert.deepEqual(entries.filter(isPlayable), [original, take]);
  assert.equal(matchedGain(entries, original), 1);
  assert.ok(Math.abs(matchedGain(entries, take) - 0.501187) < 1e-6);
  assert.equal(matchedGain(entries, failed), 0);
});

test("late cleanup from one chat preview cannot interrupt a newer clip or comparison", () => {
  const stopped: number[] = [];
  const release = claimPreview(() => stopped.push(1));
  claimPreview(() => stopped.push(2));
  release();
  const finish = claimPreview(() => stopped.push(3));
  finish();
  assert.deepEqual(stopped, [1, 2]);
});
