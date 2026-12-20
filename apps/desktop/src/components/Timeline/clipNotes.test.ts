import assert from "node:assert/strict";
import test from "node:test";
import type { Clip, SemanticNote } from "../../types/schema";
import { drawNoteSpans, notePreviewWindow, samePitchLayout, trackPitchLayout } from "./clipNotes.ts";

function note(pitch: number, start = 0, duration = 1, velocity = 0.75): SemanticNote {
  return { id: String(pitch), pitch, start_beat: start, duration_beats: duration,
    velocity, articulation: "normal", humanize_offset_ms: 0 };
}

function clip(notes: SemanticNote[]): Clip {
  return { id: "clip", name: "test", start_beat: 96, duration_beats: 32, muted: false,
    content: { type: "symbolic", notes, expression_lanes: [] } };
}

function render(notes: SemanticNote[], width: number, layout = trackPitchLayout([clip(notes)], false)) {
  const spans: { x: number; y: number; w: number; h: number; velocity: number }[] = [];
  drawNoteSpans(notes, layout, 32, width, 38, (x, y, w, h, velocity) => spans.push({ x, y, w, h, velocity }));
  return spans.sort((a, b) => a.x - b.x || a.y - b.y);
}

test("zoom retains melody, timing and sustain across the old clip width thresholds", () => {
  const notes = [note(60, 0), note(67, 4, 3), note(62, 16, 8)];
  const reference = render(notes, 256);
  for (const width of [16, 31, 32, 47, 48, 80, 127, 128, 129, 2048]) {
    const spans = render(notes, width);
    assert.deepEqual(spans.map((s) => s.y), reference.map((s) => s.y));
    assert.ok(spans[1].y < spans[2].y && spans[2].y < spans[0].y);
    assert.ok(spans.every((s) => s.h === 5));
    assert.ok(Math.abs(spans[1].x - width / 8) <= 0.5);
    assert.ok(Math.abs(spans[2].w - width / 4) <= 1);
  }
});

test("capsules keep the original 38-unit proportions across pitch ranges and display densities", () => {
  const notes = [note(60, 2)];
  for (const [low, high, expected] of [[60, 60, 5.2], [36, 96, 3.75]]) {
    for (const height of [24, 38, 48, 96, 152]) {
      drawNoteSpans(notes, { low, high }, 32, 512, height, (_, y, __, h) => {
        assert.equal(h, Math.round(expected * height / 38));
        assert.ok(y >= 0 && y + h <= height);
      });
    }
  }
});

test("repeated notes of equal pitch and velocity have separate rounded ends", () => {
  const notes = [note(60, 2, 1), note(60, 0, 1), note(60, 1, 1)];
  assert.deepEqual(render(notes, 1024).map(({ x, w }) => [x, w]), [[0, 32], [32, 32], [64, 32]]);
  assert.deepEqual(render([note(60, 0, 3), note(60, 1, 1)], 1024).map(s => s.w), [96]);
});

test("one track scale aligns equal pitches in different clips and takes", () => {
  const verse = [note(48), note(60, 2)];
  const chorus = [note(60), note(72, 2)];
  const layout = trackPitchLayout([clip(verse), clip(chorus)], false);
  assert.equal(render(verse, 96, layout)[1].y, render(chorus, 144, layout)[0].y);
  assert.ok(samePitchLayout(layout, trackPitchLayout([clip(chorus), clip(verse)], false)));
  assert.ok(!samePitchLayout(layout, trackPitchLayout([clip(verse)], false)));
});

test("simultaneous drum hits stay on separate rows even in one pixel", () => {
  const notes = [note(36), note(38), note(42), note(80)];
  const kit = trackPitchLayout([clip(notes)], true);
  const midi = trackPitchLayout([clip(notes.map((n) => ({ ...n, channel: 10 })))], false);
  assert.ok(samePitchLayout(kit, midi));
  const spans = render(notes, 1, kit);
  assert.equal(new Set(spans.map((s) => s.y)).size, 4);
  assert.ok(spans.every((s) => s.x === 0 && s.w === 1));
  assert.ok(!samePitchLayout(kit, trackPitchLayout([clip([note(36), note(40), note(42), note(80)])], true)));
});

test("pixel aggregation keeps chords and uses the strongest velocity only during the overlap", () => {
  const notes = [note(60, 0, 24, 0.25), note(60, 8, 8, 127), note(72, 8, 8, 0.5)];
  const spans = render(notes, 4);
  assert.deepEqual(spans.map(({ x, w, velocity }) => [x, w, velocity]),
    [[0, 1, 0.25], [1, 1, 0.5], [1, 1, 1], [2, 1, 0.25]]);
  assert.equal(spans[0].y, spans[2].y);
  assert.notEqual(spans[1].y, spans[2].y);
});

test("velocity affects shade only, including zero and the MIDI maximum", () => {
  const spans = render([note(60, 0, 4, 0), note(60, 8, 4, 0.5), note(60, 16, 4, 127)], 64);
  assert.deepEqual(spans.map((s) => s.velocity), [0, 0.5, 1]);
  assert.ok(spans.every((s) => s.y === spans[0].y && s.h === spans[0].h && s.w === 8));
});

test("clip boundaries keep partial and very short notes without folding outside events onto the edge", () => {
  const spans = render([note(60, -1, 3), note(60, 31.99, 0.02), note(72, 32), note(72, -5)], 32);
  assert.deepEqual(spans.map(({ x, w }) => [x, w]), [[0, 2], [31, 1]]);
  assert.deepEqual(render([], 32), []);
});

test("long clips use a bounded, native-scale window at the start, middle and end", () => {
  for (const zoom of [24, 52.125, 128]) {
    const total = 448 * zoom;
    for (const x of [-245, 0, 3840.25, total - 1024, total - 80]) {
      const { left, width, clipWidth } = notePreviewWindow(total, x, 1024);
      assert.equal(clipWidth, total);
      assert.equal(width, 1792);
      assert.ok(left >= 0 && left <= Math.max(0, x));
      assert.ok(left + width >= Math.min(total, x + 1024 + 512));
      assert.ok(left + width <= total);
    }
  }
});

test("overview reuses a higher-resolution bucket and never stretches a smaller one", () => {
  const cached = notePreviewWindow(1750, 0, 1024);
  assert.deepEqual(notePreviewWindow(1650, 512, 1024), cached);
  assert.deepEqual(notePreviewWindow(1024, 0, 1024), cached);
  assert.deepEqual(notePreviewWindow(2130, 512, 1024), cached);
  for (const width of [0.5, 23, 1750, 2049, 2559.5]) {
    const view = notePreviewWindow(width, 0, 1024);
    assert.equal(view.left, 0);
    assert.equal(view.width, view.clipWidth);
    assert.ok(view.width >= width && view.width <= 2560);
  }
});

test("a scrolled window matches the full raster, including unsorted, sustained and tiny notes", () => {
  const notes = [note(62, 81), note(60, 0, 100), note(63, 78, 0.0001), note(60, 79, 2, 1),
    note(60, 1), note(60, 75, 1), note(60, 77, 1), note(62, 82.5)];
  const layout = trackPitchLayout([clip(notes)], false);
  const pixels = (offset: number, width: number) => {
    const result = new Float32Array(width * 76);
    drawNoteSpans(notes, layout, 448, width, 76, (x, y, w, h, velocity) => {
      for (let row = y; row < y + h; row++) result.fill(velocity, row * width + x, row * width + x + w);
    }, { offset, clipWidth: 448 * 104 });
    return result;
  };
  const full = pixels(0, 448 * 104);
  const left = 78 * 104, width = 416;
  const part = pixels(left, width);
  assert.ok(part.includes(1) && part.includes(0.75));
  for (let i = 0; i < 76; i++) {
    const x = i * 448 * 104 + left;
    assert.deepEqual(part.subarray(i * width, (i + 1) * width), full.subarray(x, x + width));
  }
});
