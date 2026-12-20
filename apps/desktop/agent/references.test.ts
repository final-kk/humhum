import assert from "node:assert/strict";
import test from "node:test";
import { composeReferences, mentionQuery, referenceKey, resolveReference } from "../src/components/Agent/agentReferences.ts";
import type { AgentReference } from "../src/components/Agent/agentStore.ts";
import type { ProjectState } from "../src/types/schema.ts";

test("scopes matching expression lanes and suppression to their respective clips", () => {
  const first: AgentReference = { kind: "expression", id: "dynamics", label: "动态", clip_id: "a" };
  const second = { ...first, clip_id: "b" };
  assert.notEqual(referenceKey(first), referenceKey(second));
  assert.deepEqual(composeReferences([first, second], [referenceKey(first)], [first], null, "main"), [second]);
  assert.deepEqual(composeReferences([first, second], [], [first], null, "main"), [first, second]);
});

test("refreshes fixed note and lane data by clip ID and preserves missing references", () => {
  const project = { tracks: [{ id: "track", clips: [{ id: "clip", start_beat: 12, content: {
    type: "symbolic", notes: [{ id: "note", pitch: 72, start_beat: 1.25, duration_beats: 0.5, velocity: 0.86, articulation: "legato" }],
    expression_lanes: [{ kind: "dynamics", points: [{ beat: 0, value: 0.4 }] }],
  } }] }] } as unknown as ProjectState;
  const note: AgentReference = { kind: "note", id: "note", label: "C4", clip_id: "clip", start_beat: 1 };
  const resolved = resolveReference(note, project, "main");
  assert.equal(resolved.label, "C5");
  assert.equal(resolved.start_beat, 13.25);
  assert.equal(resolved.track_id, "track");
  assert.equal(resolveReference({ ...note, clip_id: "missing" }, project, "main").available, false);
  assert.deepEqual(resolveReference({ kind: "expression", id: "dynamics", clip_id: "clip", label: "动态" }, project, "main").details,
    { lane: "dynamics", point_count: 1 });
});

test("recognizes multiword @ queries at the caret without capturing email addresses", () => {
  const text = "请处理 @Warm Pad 的混音";
  const caret = text.indexOf(" 的");
  const mention = mentionQuery(text, caret);
  assert.deepEqual(mention, { start: text.indexOf("@"), end: caret, query: "warm pad" });
  assert.equal(mentionQuery("contact studio@example.com", 26), undefined);
});
