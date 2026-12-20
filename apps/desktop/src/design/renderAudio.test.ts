import assert from "node:assert/strict";
import test from "node:test";
import type { Trace } from "../components/Agent/agentStore.ts";
import { persistentToolResult } from "../components/Agent/interruptedTurn.ts";
import { questionAudioId, turnRenders } from "../components/Agent/renderAudioState.ts";

const original = { id: "mix", name: "baseline" };
const clips = ["A", "B", "C"].map((name) => ({ id: "audio-" + name, name }));
const render = { tool: "render_and_analyze", receiptId: "render-1" };
function call(name: string, result: unknown, step = 1): Trace {
  return { callId: name + step, state: "complete", name, result, step };
}
function ask(questions: unknown[]): Trace {
  return { ...call("ask_user", { question_id: "batch" }), input: { questions } };
}

test("script questions resolve an old render ID only through their associated render receipt", () => {
  const trace = [call("execute_script", { actions: [render, { tool: "create_note_candidates", receiptId: "other" }] })];
  for (const clip of clips) {
    assert.equal(questionAudioId({ candidate_id: clip.id, receipt_id: "render-1" }, trace), clip.id);
    assert.equal(questionAudioId({ candidate_id: clip.id, receipt_id: "other" }, trace), undefined);
    assert.equal(questionAudioId({ candidate_id: clip.id }, trace), undefined);
  }
  assert.equal(questionAudioId({ audio_id: "clip" }, []), "clip");
  for (const renderAudio of [clips, []]) {
    assert.equal(questionAudioId({ candidate_id: "group", receipt_id: "render-1" }, [
      call("execute_script", { actions: [{ ...render, renderAudio }] }),
    ]), undefined);
  }
});

test("script audio survives compaction and stays at its original position when referenced later", () => {
  const action = { ...render, renderAudio: [original, ...clips] };
  const raw = { actions: [action], printed: "x".repeat(21_000) };
  const saved = persistentToolResult(raw, "execute_script");
  assert.ok(JSON.stringify(saved).length < 1_000);
  for (const result of [raw, saved, persistentToolResult(saved, "execute_script")]) {
    const tool = call("execute_script", result);
    const previews = turnRenders([tool]);
    assert.equal(previews.expanded, true);
    assert.deepEqual(previews.groups[0].clips, action.renderAudio);
    const preview = turnRenders([tool, ask(clips.map((clip) => ({ audio_id: clip.id })))]);
    assert.deepEqual(preview, previews);
    const historical = turnRenders([tool, ask(clips.map((clip) => ({ candidate_id: clip.id, receipt_id: "render-1" })))]);
    assert.deepEqual(historical, preview);
  }
});

test("Tools previews keep real comparison, mix and stem IDs without treating measurements as playable", () => {
  const large = { telemetry: "x".repeat(21_000), receipt_id: "render-2" };
  const direct = call("render_and_analyze", persistentToolResult({
    ...large, comparisons: clips.map((clip) => ({ ...clip, diagnosis: "discard" })),
  }, "render_and_analyze"));
  const main = { id: "track", name: "Master" };
  const mix = call("render_and_analyze", persistentToolResult({
    ...large, audio_render: { ...main, stems: [clips[0], { id: null }, null] },
  }, "render_and_analyze"), 2);
  assert.deepEqual(turnRenders([direct]).groups[0].clips, clips);
  assert.deepEqual(turnRenders([mix]).groups[0].clips, [main, clips[0]]);
  assert.equal(turnRenders([direct, mix]).groups.flatMap((g) => g.clips).length, 4);
  assert.equal(turnRenders([call("render_and_analyze", { audio_render: main })]).expanded, false);
  assert.equal(turnRenders([call("compare_audio", { comparisons: clips }), call("render_and_analyze", large)]).groups.length, 0);
});
