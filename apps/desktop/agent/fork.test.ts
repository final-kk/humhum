import { test } from "node:test";
import assert from "node:assert/strict";
import { forkSession } from "../src/components/Agent/fork.ts";
import type { Session } from "../src/components/Agent/agentStore";
test("a fork preserves artistic choices but no grants, assets or post-fork turns", () => {
  const v = { session_id: "s", sequence: 3, branch: "main", head_commit: "h", revision: 3 };
  const turn = {
    id: "a",
    user: "写三版",
    markdown: "片段",
    trace: [{ questionAnswer: { answer: "保留节奏" }, result: { permission: "old grant" } }],
    attachments: ["secret.wav"],
    progress: { version: v },
    lifecycle: "done",
  };
  const source = {
    id: "old",
    title: "song",
    turns: [turn, { ...turn, id: "b", user: "future" }],
  } as unknown as Session;
  const copy = forkSession(source, "a", 1, "new", v, "之后有修改");
  assert.equal(copy.turns.length, 1);
  assert.equal(copy.fork?.origin?.head_commit, "h");
  assert.match(JSON.stringify(copy.history), /保留节奏/);
  assert.doesNotMatch(JSON.stringify(copy), /old grant|secret.wav|future/);
  assert.equal(source.turns.length, 2);
});
