import { strict as assert } from "node:assert";
import test from "node:test";
import type { Conversation, Snapshot } from "./protocol.ts";
import { currentHistory, retrieve, review, visible } from "./runtime/memory/intent.ts";
import { compactConversation, historyMessages } from "./runtime/context/conversation.ts";

const snapshot = () =>
  ({
    project_id: "p",
    version: { branch: "main", head_commit: "aa" },
    composition: { intent: "context", model: "score" },
    references: [],
    creativeMemory: { revision: "1/0", generation: "0/0", entries: [] },
    experiments: [
      {
        id: "c",
        base: { branch: "main", head_commit: "aa" },
        preferences_only_for_this_selection: [{ choice: "A", matched: true }],
      },
    ],
  }) as unknown as Snapshot;

test("100 turns, expiry, restart and a different model never resummarize a withdrawn note", async () => {
  const s = snapshot();
  let history: Conversation = currentHistory({ schema: 3, turns: [] }, s);
  for (let i = 0; i < 100; i++)
    history.turns.push({
      request: "Retired " + i,
      replies: [{ role: "assistant", content: "Old swing " + i }],
    });
  const compact = async (h: Conversation) =>
    (await compactConversation(h, 800, {} as never, true))!.conversation;
  history = await compact(history);
  assert.match(JSON.stringify(history), /Retired/);
  s.creativeMemory!.generation = "1/1";
  history = currentHistory(JSON.parse(JSON.stringify(history)), s);
  history.turns.push({ request: "Play straight", replies: [] });
  history = await compact(history);
  const wire = JSON.stringify(historyMessages(history, "second-provider"));
  assert.doesNotMatch(wire, /Retired|swing/);
  assert.match(wire, /Play straight/);
  s.version.branch = "remix";
  assert.equal(currentHistory(history, s).turns.length, 0);
});
test("scope injection is bounded, user pins survive and other sections stay private", () => {
  const s = snapshot();
  for (let i = 0; i < 30; i++)
    s.creativeMemory!.entries.push({
      note: { scope: "branch", key: String(i), value: "abc".repeat(120), pinned: i === 0 },
      branch: "main",
      source: "user",
      updated_at: i,
    });
  const notes = retrieve(s);
  assert.equal(notes[0].key, "0");
  assert.ok(JSON.stringify(notes).length <= 3220);
  assert.equal("creativeMemory" in visible(s), false);
});
test("only active uses current matched evidence to propose a preview, never approval", () => {
  const s = snapshot();
  assert.equal(review(s), undefined);
  s.composition!.intent = "active";
  assert.equal(review(s)![0].choice, "A");
  assert.equal(review(s)![0].approval, false);
  (s.experiments as any)[0].preferences_only_for_this_selection.push({ choice: "B", matched: true });
  assert.equal(review(s)![0].status, "compare_or_ask");
  s.version.head_commit = "bb";
  assert.equal(review(s)![0].status, "recheck");
  s.composition!.intent = "off";
  assert.equal(visible(s).experiments, undefined);
  assert.equal(review(s), undefined);
  assert.deepEqual(retrieve(s), []);
  assert.equal(currentHistory({ schema: 3, turns: [{ request: "old", replies: [] }] }, s).turns.length, 0);
});
