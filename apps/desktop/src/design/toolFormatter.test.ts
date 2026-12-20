import assert from "node:assert/strict";
import test from "node:test";
import { labelSourceCalls } from "../components/Agent/sourceLabels.ts";
import type { Trace } from "../components/Agent/agentStore.ts";
import { formatToolCall, summarizeStep } from "../components/Agent/markdown/toolFormatter.ts";

const selection: Trace = {
  callId: "load-1", name: "set_track_source", state: "failed",
  sourceLabel: { track: "钢琴", plugin: "Kontakt 8", sound: "The Grandeur" },
  input: { track_id: "12345678-1234-4567-8901-123456789012", source: { type: "instrument", id: "i_example" } },
};

test("a rejected sound assignment shows the failure and the full diagnostic", () => {
  const error = "adapter rejected the request (-32003): " + "library/".repeat(12) + "operation.lua:120: path doesn't exist";
  const call = { ...selection, result: { error } };
  const view = formatToolCall(call);
  assert.equal(view.title, "分配失败 · 「钢琴」 → Kontakt 8 · The Grandeur");
  assert.equal(view.errorNote, error);
  assert.equal(summarizeStep([call]).title, view.title);
  assert.equal(formatToolCall({ ...selection, state: "running" }).title, "正在为「钢琴」分配 Kontakt 8 · The Grandeur");
  assert.equal(formatToolCall({ ...selection, state: "complete" }).title, "已为「钢琴」分配 Kontakt 8 · The Grandeur");
});

test("a group of attempts never claims that failed assignments succeeded", () => {
  const failed = summarizeStep([selection, { ...selection, callId: "load-2" }]);
  assert.equal(failed.failedCount, 2);
  assert.doesNotMatch(failed.title, /已分配/);
  const mixed = summarizeStep([selection, { ...selection, callId: "load-2", state: "complete" }]);
  assert.equal(mixed.failedCount, 1);
  assert.doesNotMatch(mixed.title, /已分配/);
});

test("track and sound names come from earlier turns and committed step receipts", () => {
  const source = { type: "instrument", id: "i_piano" };
  const load: Trace = { name: "set_track_source", input: { track_id: "t1", source }, callId: "load", state: "failed" };
  const turns: { trace: Trace[] }[] = [
    { trace: [{
      name: "search_instruments", state: "complete", callId: "search",
      result: { instruments: [{ id: "i_piano", name: "Pop Clean", plugin: "Kontakt 8" }] },
    }] },
    { trace: [{
      name: "apply_project_edits", state: "complete", callId: "batch",
      input: { steps: [
        { tool: "add_track", args: { name: "吉他" } },
        { tool: "set_track_source", args: { track_id: "$guitar", source: { type: "none" } } },
        { tool: "add_track", args: { name: "钢琴" } },
      ] },
      result: { steps: [{ track_id: "t0" }, { track_id: "t0" }, { track_id: "t1" }] },
    }, load, {
      name: "get_track", state: "complete", callId: "later", result: { id: "t1", name: "后来的名字" },
    }] },
  ];
  const labeled = labelSourceCalls(turns, { trackMetaById: { t1: { name: "现在的名字" } }, vst3Plugins: [] });
  const call = labeled[1].trace[1];
  assert.equal(formatToolCall(call).title, "分配失败 · 「钢琴」 → Kontakt 8 · Pop Clean");
  assert.equal(load.sourceLabel, undefined);
  assert.equal(call.input, load.input);
  assert.equal(labeled[0], turns[0]);
  assert.equal(labelSourceCalls(labeled), labeled);
});

test("live names are stable and the confirmed plugin and sound take precedence", () => {
  const track = { name: "主音" };
  const plugin = { catalog_id: "p_abc", name: "Massive" };
  const load: Trace = {
    name: "set_track_source", state: "running", callId: "call",
    input: { track_id: "t2", source: { type: "plugin", plugin_id: "p_abc" } },
  };
  const [turn] = labelSourceCalls([{ trace: [load] }], { trackMetaById: { t2: track }, vst3Plugins: [plugin] }, true);
  track.name = "新名字";
  const call = turn.trace[0];
  assert.equal(formatToolCall(call).title, "正在为「主音」分配 Massive");
  assert.equal(formatToolCall({ ...call, state: "complete", result: { plugin_name: "Massive X" } }).title, "已为「主音」分配 Massive X");
  const result = { plugin_name: "Kontakt 8", name: "NOIRE Pure" };
  assert.equal(formatToolCall({ ...selection, state: "complete", result }).title, "已为「钢琴」分配 Kontakt 8 · NOIRE Pure");
  assert.doesNotMatch(formatToolCall(load).title, /t2|p_abc/);
});
