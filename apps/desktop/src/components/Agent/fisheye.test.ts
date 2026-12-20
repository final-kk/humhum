import assert from "node:assert/strict";
import test from "node:test";
import { fisheyeWeight, pickActiveTurnIndex, turnSnippet } from "./fisheye.ts";

test("fisheyeWeight peaks at focusPos, drops to 0 outside radius, and decays monotonically", () => {
  assert.equal(fisheyeWeight(2, null), 0);
  assert.equal(fisheyeWeight(2, 2), 1);
  assert.equal(fisheyeWeight(5, 2, 2.6), 0);
  assert.equal(fisheyeWeight(0, 2.6, 2.6), 0);

  const w0 = fisheyeWeight(2, 2);
  const w1 = fisheyeWeight(3, 2);
  const w2 = fisheyeWeight(4, 2);
  assert.ok(w0 > w1 && w1 > w2 && w2 > 0);
  assert.equal(fisheyeWeight(1, 2), w1);
});

test("pickActiveTurnIndex handles empty lists, bottom pinning, and scroll anchor", () => {
  assert.equal(pickActiveTurnIndex([], 0, 600, 600), -1);
  const tops = [0, 400, 900, 1500, 2100];
  assert.equal(pickActiveTurnIndex(tops, 2000, 600, 2600), 4);
  assert.equal(pickActiveTurnIndex(tops, 0, 600, 2600), 0);
  assert.equal(pickActiveTurnIndex(tops, 350, 600, 2600), 1);
  assert.equal(pickActiveTurnIndex(tops, 850, 600, 2600), 2);
  assert.equal(pickActiveTurnIndex(tops, 1450, 600, 2600), 3);
  assert.equal(pickActiveTurnIndex([100, 500], 0, 600, 2000), 0);
});

test("turnSnippet normalizes whitespace and falls back when empty", () => {
  assert.equal(turnSnippet("  line 1\n\n  line\t2  ", "Turn 1"), "line 1 line 2");
  assert.equal(turnSnippet("   \n\t ", "Turn 2"), "Turn 2");
  assert.equal(turnSnippet("", "Image"), "Image");
});
