import test from "node:test";
import assert from "node:assert/strict";
import { fitScale, MAX_ZOOM, movedBounds, rowOffsets, zoomPosition, zoomScale } from "./viewport.ts";

test("fit and log zoom remain continuous across short and very long projects", () => {
  for (const beats of [32, 128, 512, 55000, 1e6]) {
    const min = fitScale(1100, beats);
    assert.ok(Math.abs(beats * min - 1100) < 1e-7);
    assert.equal(zoomScale(0, min, MAX_ZOOM), min);
    assert.equal(zoomScale(1, min, MAX_ZOOM), MAX_ZOOM);
    for (const p of [0.001, 0.1, 0.5, 0.85]) {
      const scale = zoomScale(p, min, MAX_ZOOM);
      assert.ok(Math.abs(p - zoomPosition(scale, min, MAX_ZOOM)) < 1e-9);
    }
  }
  assert.equal(fitScale(5000, 32), 128);
  assert.equal(zoomPosition(128, 128, 128), 0);
});

test("dragging a thin viewport clamps position without changing its span", () => {
  const original = { start: 10, end: 11, top: 1, bottom: 1.5 };
  assert.deepEqual(movedBounds(original, -100, 100, 32, 8), { start: 0, end: 1, top: 7.5, bottom: 8 });
  assert.deepEqual(movedBounds(original, 100, -100, 32, 8), { start: 31, end: 32, top: 0, bottom: 0.5 });
  assert.deepEqual(movedBounds(original, 1, 1, 32, 8), { start: 11, end: 12, top: 2, bottom: 2.5 });
});

test("row offsets honor overrides, collapse and reset", () => {
  const ids = ["a", "b", "c"];
  assert.deepEqual(rowOffsets(ids, 86, ["b"], { a: 127, b: 200 }), [0, 127, 165, 251]);
  assert.deepEqual(rowOffsets(ids, 24, ["b"], {}), [0, 24, 48, 72]);
  assert.deepEqual(rowOffsets(ids, 86, ["b"], {}), [0, 86, 124, 210]);
});
