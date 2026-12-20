import test from "node:test";
import assert from "node:assert/strict";
import { validateCatalog, validateSource } from "./check-i18n.mjs";

const en = { open: "Open {{name}}", clip_one: "{{count}} clip", clip_other: "{{count}} clips" };
const zh = { open: "打开{{name}}", clip_other: "{{count}} 个片段" };
const check = (english, chinese) => validateCatalog({ en: { demo: english }, "zh-CN": { demo: chinese } });

test("each language must contain all forms and the same interpolation variables", () => {
  assert.deepEqual(check(en, zh).errors, []);
  for (const [english, chinese, expected] of [
    [{ ...en, extra: "Extra" }, zh, /missing or empty/],
    [en, { ...zh, extra: "多余" }, /missing or empty/],
    [{ ...en, open: " " }, zh, /missing or empty/],
    [en, { ...zh, open: "打开{{file}}" }, /expected/],
    [{ ...en, open: "打开{{name}}" }, zh, /untranslated Chinese/],
    [{ ...en, open: "Open {{name}" }, zh, /malformed/],
    [{ ...en, clip_one: undefined }, zh, /missing or empty/],
    [en, { ...zh, clip_other: undefined }, /missing or empty/],
    [en, { ...zh, clip_one: "{{count}} 个片段" }, /invalid plural form/],
    [{ ...en, clip_one: "A clip" }, zh, /missing count/],
  ]) assert.match(check(english, chinese).errors.join("\n"), expected);
});

test("source scan checks UI literals, unknown keys, stale module labels and parameters", () => {
  const { parameters } = check(en, zh);
  const scan = s => validateSource("Example.tsx", s, parameters);
  assert.deepEqual(scan('const view = () => <button title={tr("demo.open", {name})}>MIDI</button>'), []);
  for (const invalid of [
    'const text = "忘记翻译";', '<button>Delete</button>', '<input aria-label="Language"/>',
    'const item = {label: "Search"}', 'const f = () => tr("demo.missing")',
    'const f = () => tr("demo.open", { other: "x" })', 'const f = () => tr("demo.clip")',
    'const stale = tr("demo.open", { name: "demo" })',
  ]) assert.ok(scan(invalid).length > 0, invalid);
});
