import assert from "node:assert/strict";
import { test } from "node:test";
import { applyLocale } from "../../i18n/index.ts";
import { appendStarter, starterPrompts } from "./starterPrompts.ts";

const track = { kind: "track", id: "t", label: "Crotales" };
const clip = { kind: "clip", id: "c", label: "Verse B" };
const range = { kind: "range", id: "r", label: "9–16" };

test("blank and existing projects each offer four distinct starting points", () => {
  assert.deepEqual(starterPrompts(true, []).map((item) => item.id), ["song", "melody", "chords", "drums"]);
  assert.deepEqual(starterPrompts(false, []).map((item) => item.id), ["structure", "layers", "masking", "mix"]);
});

test("only available references inform the prompt, preferring ranges over clips and tracks", () => {
  const hidden = { ...range, available: false };
  assert.equal(starterPrompts(false, [track, clip, range])[1].id, "range");
  assert.equal(starterPrompts(false, [track, hidden, clip])[1].id, "clip");
  assert.equal(starterPrompts(false, [hidden, track])[1].id, "track");
  assert.equal(starterPrompts(false, [hidden])[1].id, "layers");
});

test("localized starter text preserves the target name in both languages", () => {
  for (const locale of ["zh-CN", "en"] as const) {
    applyLocale(locale);
    for (const ref of [track, clip, range]) {
      const item = starterPrompts(false, [ref])[1];
      assert.ok(item.prompt.includes(ref.label));
      if (ref === track) assert.ok(item.label.includes(track.label));
    }
  }
});

test("a starter preserves draft text and starts on its own line", () => {
  assert.equal(appendStarter("", "Idea"), "Idea");
  assert.equal(appendStarter("Notes", "Idea"), "Notes\nIdea");
  assert.equal(appendStarter("Notes\n", "Idea"), "Notes\nIdea");
});
