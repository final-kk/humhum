import assert from "node:assert/strict";
import test from "node:test";
import { createCanvas } from "@napi-rs/canvas";
import { drawHighlights } from "./overviewHighlights.ts";

const tracks = Array.from({ length: 10 }, (_, i) => ({
  id: String(i + 1),
  clips: i === 9 ? [
    { id: "A", start_beat: 96, duration_beats: 16 },
    { id: "B", start_beat: 112, duration_beats: 16 },
  ] : [],
}));

function render(targets: Parameters<typeof drawHighlights>[2], height = 60) {
  const canvas = createCanvas(704, height);
  const pen = canvas.getContext("2d");
  pen.globalAlpha = 0.62;
  drawHighlights(pen, tracks, targets, 352, canvas.width, canvas.height);
  const pixels = pen.getImageData(0, 0, canvas.width, height).data;
  return (x: number, y: number) => pixels[(y * canvas.width + x) * 4 + 3];
}

test("loading eight instruments marks only the left edge and leaves the vocal clips untouched", () => {
  const alpha = render(tracks.slice(0, 8).map(({ id }) => ({ track: id })));
  for (let i = 0; i < 8; i++) assert.ok(alpha(3, i * 6 + 3));
  for (let y = 0; y < 60; y++) {
    for (let x = y < 48 ? 5 : 0; x < 704; x++) assert.equal(alpha(x, y), 0);
  }
});

test("clip outlines follow live positions, have transparent centers and do not accumulate opacity", () => {
  const target = { clip: "A", start: 0, end: 352 };
  const alpha = render([target]);
  assert.ok(alpha(192, 57));
  assert.ok(alpha(223, 57));
  assert.equal(alpha(210, 57), 0);
  assert.equal(alpha(224, 57), 0);
  assert.equal(alpha(0, 57), 0);
  assert.equal(render(Array(50).fill(target))(192, 57), alpha(192, 57));
});

test("only explicit intervals span time, with no full-song fallback for incomplete or missing targets", () => {
  const alpha = render([{ start: 20, end: 40 }, { track: "3", start: 80, end: 100 },
    { track: "1", start: 0 }, { track: "gone", start: 12, end: 25 }, { clip: "gone", start: 64, end: 128 }]);
  assert.ok(alpha(40, 24));
  assert.equal(alpha(54, 24), 0);
  assert.ok(alpha(160, 14));
  assert.equal(alpha(160, 30), 0);
  assert.ok(alpha(3, 3));
  assert.equal(alpha(400, 0), 0);
  assert.equal(alpha(24, 12), 0);
  assert.equal(alpha(128, 55), 0);
});

test("compact rows keep only interval endpoints instead of merging horizontal outlines", () => {
  const alpha = render([{ clip: "B" }], 20);
  assert.ok(alpha(224, 19));
  assert.equal(alpha(240, 19), 0);
  assert.ok(alpha(256, 19));
});
