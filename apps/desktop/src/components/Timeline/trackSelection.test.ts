import test from "node:test";
import assert from "node:assert/strict";
import { selectTrackHeader, type TrackSelection } from "./trackSelection.ts";

const order = ["bass", "kit", "keys", "vox", "fx"];
const none: TrackSelection = { ids: [], primary: null, anchor: null };

test("track range keeps its anchor, follows arrangement order and supports additive selection", () => {
  const start = selectTrackHeader(order, none, "vox");
  const backwards = selectTrackHeader(order, start, "kit", { range: true });
  assert.deepEqual(backwards, { ids: ["kit", "keys", "vox"], primary: "kit", anchor: "vox" });
  const shrink = selectTrackHeader(order, backwards, "keys", { range: true });
  assert.deepEqual(shrink.ids, ["keys", "vox"]);
  const add = selectTrackHeader(order, shrink, "bass", { toggle: true });
  assert.deepEqual(selectTrackHeader(order, add, "kit", { toggle: true, range: true }).ids, order.slice(0, 4));
  assert.deepEqual(selectTrackHeader(order, add, "bass", { toggle: true }),
    { ids: ["keys", "vox"], primary: "vox", anchor: "vox" });
  assert.deepEqual(selectTrackHeader(order, start, "vox", { toggle: true }), none);
});

test("right-click inside a selection preserves it, outside it retargets just that header", () => {
  const group: TrackSelection = { ids: ["bass", "keys"], primary: "keys", anchor: "bass" };
  assert.equal(selectTrackHeader(order, group, "bass", { context: true }), group);
  assert.deepEqual(selectTrackHeader(order, group, "kit", { context: true }),
    { ids: ["kit"], primary: "kit", anchor: "kit" });
  assert.deepEqual(selectTrackHeader(order.slice(1), group, "fx", { range: true }).ids, ["fx"]);
});
