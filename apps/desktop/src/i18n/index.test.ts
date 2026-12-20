import { test } from "node:test";
import assert from "node:assert/strict";
import { applyLocale, currentLocale, languages, tr, type MessageKey } from "./index.ts";
import { resources } from "./resources.ts";
import { formatCosts } from "./format.ts";
import { failure, failureText } from "./failure.ts";
import { turnStatus } from "../components/Agent/turnStatus.ts";
import { manageMessage } from "../components/Studio/manageResult.ts";
import { confirmUnsavedChanges, dialogs } from "../services/dialogs.ts";

test("every bundled message resolves without network, fallback, or leaked placeholders", () => {
  assert.deepEqual(languages.map(l => l.value), ["zh-CN", "en"]);
  for (const { value: language } of languages) {
    applyLocale(language);
    for (const [group, dictionary] of Object.entries(resources[language].translation)) {
      for (const [key, text] of Object.entries(dictionary)) {
        const id = (group + "." + key.replace(/_(one|other)$/, "")) as MessageKey;
        const count = key.endsWith("_one") ? 1 : 2;
        const values: Record<string, string | number> = {};
        const expected = text.replace(/\{\{(\w+)\}\}/g, (_, name) => {
          values[name] = name === "count" ? count : "<" + name + ">";
          return String(values[name]);
        });
        assert.equal(tr(id, values), expected, language + " " + id);
      }
    }
  }
});

test("plural rules, forced first-launch labels and project names are independent", () => {
  applyLocale("en");
  assert.deepEqual([0, 1, 2].map(count => tr("common.tracks", { count })), ["0 tracks", "1 track", "2 tracks"]);
  assert.equal(tr("common.chooseLanguage", undefined, "zh-CN"), "选择语言");
  assert.equal(currentLocale(), "en");
  const value = '曲目 <A&B> {{name}} $t(common.close) $&';
  assert.equal(tr("common.quoted", { text: value }), "“" + value + "”");
  applyLocale("zh-CN");
  assert.deepEqual([0, 1, 2].map(count => tr("common.tracks", { count })), ["0 条轨道", "1 条轨道", "2 条轨道"]);
  assert.equal(tr("common.quoted", { text: value }), "「" + value + "」");
});

test("a pending confirmation changes language without replacing the request", async () => {
  applyLocale("zh-CN");
  const result = confirmUnsavedChanges("quit", "乐曲 / Demo");
  const current = dialogs.current()!;
  assert.match(current.prompt.message, /乐曲 \/ Demo/);
  const before = current.prompt.title;
  applyLocale("en");
  assert.equal(dialogs.current(), current);
  assert.notEqual(current.prompt.title, before);
  assert.match(current.prompt.message, /乐曲 \/ Demo.*unsaved changes/);
  dialogs.answer(current.id, false);
  assert.equal(await result, false);
});

test("a host error changes its summary and preserves its diagnostic", () => {
  const detail = "示例工程 / Demo & {{title}} · E_ACCESS";
  const issue = failure("errors.loadProject", new Error(detail));
  for (const locale of ["zh-CN", "en"] as const) {
    applyLocale(locale);
    assert.equal(failureText(issue), resources[locale].translation.errors.loadProject + "\n" + detail);
  }
  assert.equal(failureText(null), null);
});

test("running tasks and costs reformat without changing service results or model answers", () => {
  const status = { phase: "generating", characters: 123 } as const;
  const result = { status: { kind: "search", count: 1, ms: 105 } } as const;
  const model = { status: { kind: "listen", text: "原始回复，A < B" } } as const;
  const costs = { totals: new Map([["USD", 0.000001], ["CNY", 1288.15]]), unpriced: 1, partial: 2 };
  applyLocale("en");
  assert.match(turnStatus(status)!, /123 characters/);
  assert.match(manageMessage(result), /1 result · 105 ms/);
  assert.equal(manageMessage(model), model.status.text);
  assert.match(formatCosts(costs), /USD\s0\.000001 \+ CNY\s1,288\.15 · 1 unpriced call · 2 calls/);
  applyLocale("zh-CN");
  assert.match(turnStatus(status)!, /123 字符/);
  assert.match(manageMessage(result), /1 条结果 · 105 ms/);
  assert.equal(manageMessage(model), model.status.text);
  assert.match(formatCosts(costs), /1 次未定价 · 2 次用量不全/);
  assert.equal(costs.totals.get("USD"), 0.000001);
});
