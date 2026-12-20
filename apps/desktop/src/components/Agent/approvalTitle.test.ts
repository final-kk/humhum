import assert from "node:assert/strict";
import test from "node:test";
import { applyLocale } from "../../i18n/index.ts";
import type { Trace } from "./agentStore.ts";
import { approvalTitle } from "./approvalTitle.ts";
import { formatToolCall, summarizeStep } from "./markdown/toolFormatter.ts";
import { effectTitle } from "./receipt.ts";

const pending = (name: string, input?: unknown): Trace => ({
  name, input, state: "pending", callId: "test", summary: name,
  reviewedVersion: { branch: "main", revision: 81, sequence: 95, session_id: "session" },
});

test("checkpoint identifies the pinned version and only promises a disk save for persist", () => {
  const call = pending("create_checkpoint", { name: "副歌改动前" });
  assert.deepEqual(approvalTitle(call), {
    title: "创建检查点", description: "「副歌改动前」 · main · r81", warnings: [],
  });
  const save = approvalTitle(pending("create_checkpoint", {
    name: "和声草稿", persist: true, target: { type: "checkpoint", name: "副歌改动前" },
  }));
  assert.match(save.description!, /和声草稿.*副歌改动前/);
  assert.match(save.warnings[0], /保存当前工程/);
  assert.match(formatToolCall({ ...call, state: "complete" }).title, /已创建检查点.*副歌改动前/);
});

test("edit intent is distinct from generated status and long descriptions are kept whole", () => {
  const call = pending("apply_project_edits", { summary: "让副歌旋律更舒展" });
  assert.equal(approvalTitle(call).title, "让副歌旋律更舒展");
  const long = "保留第 71–72 小节女声，前接原调双呼唤，后接第 77 小节升调回应，配齐和声与钢琴";
  assert.deepEqual(approvalTitle({ ...call, summary: long }), {
    title: "修改工程", description: long, warnings: [],
  });
  for (const summary of ["Script", "apply_project_edits", "批量编辑 · 312 项通过校验", "修改工程"]) {
    assert.equal(approvalTitle({ ...pending("apply_project_edits"), summary }).title, "修改工程");
  }
  assert.equal(approvalTitle(pending("edit_chords")).title, "调整和弦");
});

test("branch destination, destructive edits, fees and media sharing remain visible", () => {
  const moveDiff = { summary: "", movement: { branch: "main", from: "79ab", to: "1be3" } };
  const move = approvalTitle({
    ...pending("move_branch_head", { target: { type: "checkpoint", name: "副歌" } }),
    diffs: [moveDiff],
  });
  assert.match(move.warnings[0], /main.*79ab.*1be3/);
  assert.match(move.description!, /副歌/);
  assert.match(approvalTitle(pending("branch_replace", { source_branch: "demo" })).warnings[0], /demo.*main/);
  const del = pending("apply_project_edits", { steps: [{ tool: "edit_arrangement", args: { type: "delete_track" } }] });
  assert.match(approvalTitle(del).warnings[0], /删除轨道/);
  const fee = "向音乐模型发送生成请求及参考音频，允许服务端保留本次交互用于接续，可能产生费用";
  const media = pending("generate_music_clip", { music: { store: true, reference_id: "abc" } });
  assert.deepEqual(approvalTitle({ ...media, diffs: [{ summary: fee }] }).warnings, [fee]);
  assert.match(approvalTitle(media).warnings.join(" "), /费用.*参考音频.*服务端/);
  const listen = "向主模型 M 发送 2 段音频，音频会随对话上下文重发";
  assert.deepEqual(approvalTitle({ ...pending("listen"), summary: listen }).warnings, [listen]);
});

test("script preview summarizes actual edits ahead of inspection calls", () => {
  const script = { ...pending("execute_script"), state: "complete" } as const;
  const read = { tool: "inspect_composition" };
  const edit = { tool: "apply_project_edits", audit: {
    preview: true, entities: [{ kind: "patch_notes" }, { kind: "edit_chords" }], changes: [{}],
  } };
  assert.match(effectTitle({ ...script, result: { actions: [read] } })!, /查看作曲结构/);
  const title = effectTitle({ ...script, result: { mode: "preview", actions: [read, { tool: "get_clip" }, edit] } });
  assert.match(title!, /预览.*修改音符.*调整和弦.*1 项变更/);
  assert.doesNotMatch(title!, /查看作曲结构|读取片段/);
});

test("tool rows and groups localize at render time and hide internal identifiers", () => {
  const inspect = pending("inspect_composition");
  const unknown = pending("future_internal_call");
  assert.doesNotMatch(formatToolCall(unknown).title, /_/);
  assert.doesNotMatch(summarizeStep([unknown, inspect]).title, /_/);
  assert.doesNotMatch(summarizeStep([unknown, unknown]).title, /_/);
  try {
    applyLocale("en");
    assert.equal(approvalTitle(pending("create_checkpoint")).title, "Create checkpoint");
    assert.equal(approvalTitle(pending("apply_project_edits")).title, "Edit project");
    assert.match(formatToolCall({ ...inspect, state: "complete" }).title, /Inspected composition/);
  } finally {
    applyLocale("zh-CN");
  }
});
