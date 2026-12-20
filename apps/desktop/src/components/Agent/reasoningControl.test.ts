import assert from "node:assert/strict";
import { test } from "node:test";
import { createSpec } from "../../../agent/modelCatalog.ts";
import { reasoningControl } from "./reasoningControl.ts";

test("the slider contains only explicit effort values, including zero budgets in canonical order", () => {
  const spec = createSpec("gemini");
  spec.reasoningMap = { high: 4096, medium: null, low: 0 };
  assert.deepEqual(reasoningControl(spec), { levels: ["low", "high"], index: -1, isDefault: true });
  assert.deepEqual(reasoningControl(spec, "medium"), reasoningControl(spec));
  assert.equal(reasoningControl(spec, "low").index, 0);
  assert.equal(reasoningControl(spec, "high").index, 1);
});

test("reset returns to Default even when the model starts at a configured effort", () => {
  const spec = createSpec("responses");
  spec.reasoningMap = { low: "low", high: "high", max: "max" };
  spec.reasoning = "high";
  assert.deepEqual(reasoningControl(spec), { levels: ["low", "high", "max"], index: 1, isDefault: false });
  assert.deepEqual(reasoningControl(spec, "default"), { levels: ["low", "high", "max"], index: -1, isDefault: true });
});

test("empty and single-level maps never synthesize stops, and stale overrides stay unselected", () => {
  const spec = createSpec("gemini");
  spec.reasoningMap = { medium: null };
  assert.deepEqual(reasoningControl(spec).levels, []);
  spec.reasoningMap = { high: "high" };
  assert.deepEqual(reasoningControl(spec, "high"), { levels: ["high"], index: 0, isDefault: false });
  assert.deepEqual(reasoningControl(spec, "low"), { levels: ["high"], index: -1, isDefault: false });
});
