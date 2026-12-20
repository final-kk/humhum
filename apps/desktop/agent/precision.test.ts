import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Workspace } from "./runtime/memory/workspace.ts";
import { Session as ScriptSession } from "./execution/script/session.ts";
import { fixture } from "./fixtures.ts";
import { toHost } from "./composition/shared/musicContract.ts";
import type { StartRequest, Snapshot } from "./protocol.ts";
import { modelToolResult, readToolResult } from "./runtime/receipts/toolResults.ts";

test("Script independent listener passes all four candidate IDs to the desktop", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "hh-candidates-"));
  const path = process.argv[1];
  t.after(async () => {
    process.argv[1] = path;
    await rm(dir, { recursive: true, force: true });
  });
  process.argv[1] = fileURLToPath(new URL("../../../target/humhum-agent/main.cjs", import.meta.url));
  const w = await Workspace.open(dir);
  const start = {
    turnId: "turn",
    resultDirectory: dir,
    settings: { listen: fixture("gemini-4-neon") },
  } as StartRequest;
  const snapshot = {
    version: { sequence: 1, revision: 1, branch: "main", session_id: "s" },
    project_id: "p",
  } as Snapshot;
  w.sync(snapshot);
  const ids = Array.from({ length: 4 }, () => crypto.randomUUID());
  const short = w.ids.short(ids);
  const calls: unknown[] = [];
  const session = new ScriptSession(
    start,
    [{ name: "listen", description: "listen", inputSchema: { type: "object", additionalProperties: true } }],
    async (method, data) => {
      calls.push([method, data.name, data.input?.samples?.map((s: { id: string }) => s.id)]);
      return { text: "heard" };
    },
    () => {},
    {} as never,
    w,
    {} as never,
  );
  t.after(() => session.close());
  session.project = async () => ({
    tracks: [],
    tempoMap: [],
    timeSignatures: [],
    sections: [],
    chords: [],
    master: {},
  });
  const result = await session.execute(
    "execute_script",
    {
      task: "listen",
      code:
        "print(await studio.listen({transcription:true,samples:" +
        JSON.stringify(short) +
        ".map(id=>({id}))}))",
    },
    snapshot,
    1,
    "trial",
  );
  assert.deepEqual(calls, [["tool", "listen", ids]], JSON.stringify(result));
  assert.equal(result.ok, true, JSON.stringify(result));
});

test("ask_user ranges use the same beat contract and long direct hearings have window receipts", async (t) => {
  const q = toHost("ask_user", {
    questions: [{ id: "a", question: "vote?", range: { start: 140, end: 144 } }],
  });
  assert.deepEqual(q.questions[0].range, { start_beat: 140, end_beat: 144 });
  const dir = await mkdtemp(join(tmpdir(), "hh-window-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const r = await modelToolResult(
    dir,
    "listen",
    { text: "歌词".repeat(6000), windows: [{ index: 1, status: "heard" }] },
    300,
  );
  assert.ok(r.receipt_id);
  const page = await readToolResult(dir, { view: "windows", receipt_id: r.receipt_id });
  assert.match(JSON.stringify(page), /heard/);
});
