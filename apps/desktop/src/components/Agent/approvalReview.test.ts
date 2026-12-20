import assert from "node:assert/strict";
import test from "node:test";
import { buildMeterMap } from "../../types/meter.ts";
import { applyLocale } from "../../i18n/index.ts";
import { categories, describeNote, globalNames, risks, type ApprovalReview } from "./approvalReview.ts";
import { approvalTitle } from "./approvalTitle.ts";

const counts = { total: 0, pitch: 0, velocity: 0, timing: 0, expression: 0, added: 0, removed: 0 };
const base: ApprovalReview = {
  track_count: 0, tracks: [], notes: counts, added_tracks: 0, removed_tracks: 0, clip_count: 0,
  added_clips: 0, removed_clips: 0, lyric_clips: 0, lost_bindings: 0, controllers: 0, sources: 0,
  mixers: 0, effects: 0, routing: false, automation: false, master: false, shared: false,
  shared_buses: [], removed_expression: 0, removed_automation: 0, chords: [], chord_count: 0,
  meter: [], global: [], structure: false, truncated: false,
  played: { added: 0, removed: 0, pitches: 0, onsets: 0, durations: 0, velocities: 0, expression: 0 },
};

test("approval overview uses full host totals, not the sampled rows or constraint playback counts", () => {
  const review = { ...base, track_count: 13, clip_count: 13, truncated: true,
    notes: { ...counts, total: 291, pitch: 71, removed: 105, added: 115 },
    chord_count: 2, lyric_clips: 3, lost_bindings: 94, played: { ...base.played, pitches: 301 } };
  assert.deepEqual(categories(base), []);
  const list = categories(review);
  assert.deepEqual(list.map(item => item.kind), ["notes", "voice", "chords"]);
  assert.equal(list[0].summary, "改音高 71 · 新增 115 · 移除 105");
  assert.deepEqual(risks(review), ["94 处歌词绑定被移除或改绑"]);
  const title = approvalTitle({ name: "apply_project_edits", state: "pending", callId: "edit", review });
  assert.equal(title.title, "调整音符、人声、和弦");
});

test("removals, expression loss and shared processing remain visible independently of categories", () => {
  const warnings = risks({ ...base, removed_tracks: 1, removed_clips: 2, sources: 3,
    removed_expression: 4, removed_automation: 5, shared: true });
  assert.match(warnings.join(" "), /1 条轨道.*2 个片段.*3 轨.*4 个音符.*5 条自动化.*选区外/);
  assert.deepEqual(categories({ ...base, structure: true }).map(row => row.kind), ["structure"]);
});

test("note changes use absolute musical time, pitch names and before/after values", () => {
  const meter = buildMeterMap([{ beat: 8, numerator: 6, denominator: 8 }]);
  const before = { beat: 11.5, duration: 1, pitch: 60, velocity: 0.5, channel: 1 };
  const after = { beat: 12, duration: 2, pitch: 61, velocity: 0.7, channel: 2 };
  const edit = describeNote({ before, after, expression: true }, meter);
  assert.equal(edit.position, "第 4 小节 · 2 拍");
  assert.match(edit.text, /C4 → C#4.*第 4 小节 · 3 拍.*1 → 2.*0.5 → 0.7.*通道 1 → 2/);
  assert.match(describeNote({ before: null, after, expression: false }, meter).text, /新增 · C#4/);
  assert.match(describeNote({ before, after: null, expression: false }, meter).text, /移除 · C4/);
});

test("global changes have readable names in either locale", () => {
  const review: ApprovalReview = { ...base, global: ["project_name", "meter", "key", "tempo"] };
  assert.deepEqual(globalNames(review).slice(1, 3), ["拍号", "调号"]);
  applyLocale("en");
  try {
    assert.deepEqual(globalNames(review), ["Project name", "Time signature", "Key signature", "Tempo"]);
    assert.match(String(categories(review)[0].summary), /Time signature.*2 more/);
  } finally { applyLocale("zh-CN"); }
});
