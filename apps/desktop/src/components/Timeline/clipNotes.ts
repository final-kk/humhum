import type { Clip, SemanticNote } from "../../types/schema";

type Note = Pick<SemanticNote, "pitch" | "channel" | "start_beat" | "duration_beats" | "velocity">;
type PitchSummary = { pitches: number[]; percussion: boolean };
export type PitchLayout = { low: number; high: number; lanes?: number[] };

// Note arrays are immutable. Panning and dragging must not rescan the score.
const summaries = new WeakMap<readonly Note[], PitchSummary>();
function summarize(notes: readonly Note[]): PitchSummary {
  const cached = summaries.get(notes);
  if (cached) return cached;
  const pitches = new Set<number>();
  let percussion = false;
  for (const note of notes) {
    pitches.add(note.pitch);
    if (note.channel === 10) percussion = true;
  }
  const result = { pitches: [...pitches].sort((a, b) => a - b), percussion };
  summaries.set(notes, result);
  return result;
}

export function trackPitchLayout(clips: readonly Clip[], drumKit: boolean): PitchLayout {
  let low = 127, high = 0, drums = drumKit;
  for (const { content } of clips) {
    if (content.type !== "symbolic" || !content.notes.length) continue;
    const { pitches, percussion } = summarize(content.notes);
    low = Math.min(low, pitches[0]);
    high = Math.max(high, pitches[pitches.length - 1]);
    drums ||= !!content.drummer || percussion;
  }
  if (high < low) return { low: 60, high: 60 };
  if (!drums) return { low, high };
  const used = new Set<number>();
  for (const { content } of clips) {
    if (content.type === "symbolic") {
      for (const pitch of summarize(content.notes).pitches) used.add(pitch);
    }
  }
  return { low, high, lanes: [...used].sort((a, b) => a - b) };
}

export function samePitchLayout(a?: PitchLayout, b?: PitchLayout) {
  if (a === b) return true;
  if (!a || !b || a.low !== b.low || a.high !== b.high) return false;
  if (!a.lanes || !b.lanes) return a.lanes === b.lanes;
  return a.lanes.length === b.lanes.length && a.lanes.every((pitch, i) => pitch === b.lanes?.[i]);
}

export const PREVIEW_SCROLL_STEP = 512;
export const PREVIEW_MARGIN = 128;
export const NOTE_VIEW_HEIGHT = 38;

export function notePreviewWindow(clipWidth: number, localX: number, viewportWidth: number) {
  const capacity = Math.ceil(viewportWidth) + 3 * PREVIEW_SCROLL_STEP;
  if (clipWidth <= capacity) {
    // Keep an entire song in one bucket across small zoom changes around "fit".
    const bucket = clipWidth >= capacity / 3 ? capacity : 2 ** Math.ceil(Math.log2(Math.max(1, clipWidth)));
    return { left: 0, width: bucket, clipWidth: bucket };
  }
  // The quantized scroll anchor can lag the viewport by one step in addition to both margins.
  const width = Math.ceil(viewportWidth) + PREVIEW_SCROLL_STEP + 2 * PREVIEW_MARGIN;
  const left = Math.max(0, Math.min(clipWidth - width, localX - PREVIEW_MARGIN));
  return { left, width, clipWidth };
}

type TimeIndex = { ordered: readonly Note[]; ends: Float64Array };
const indices = new WeakMap<readonly Note[], TimeIndex>();

function timeIndex(notes: readonly Note[]) {
  const cached = indices.get(notes);
  if (cached) return cached;
  const ordered = notes.every((n, i) => !i || n.start_beat >= notes[i - 1].start_beat)
    ? notes : [...notes].sort((a, b) => a.start_beat - b.start_beat);
  // Prefix maxima include sustains that start before many shorter, already-ended notes.
  const ends = new Float64Array(ordered.length);
  let end = 0;
  for (let i = 0; i < ordered.length; i++) {
    end = Math.max(end, ordered[i].start_beat + ordered[i].duration_beats);
    ends[i] = end;
  }
  const index = { ordered, ends };
  indices.set(notes, index);
  return index;
}

export function drawNoteSpans(
  notes: readonly Note[], layout: PitchLayout, duration: number, width: number, height: number,
  draw: (left: number, top: number, width: number, height: number, velocity: number) => void,
  { offset = 0, clipWidth = width, buffers = [] }: {
    offset?: number; clipWidth?: number; buffers?: Float32Array[];
  } = {},
) {
  if (!(duration > 0) || width < 1 || height < 1 || !notes.length) return;
  const { low, high, lanes } = layout;
  const count = lanes?.length ?? high - low + 1;
  // Match the original SVG's 38-unit viewBox. Wide chords can overlap vertically
  // without reducing every note on the track to the height of a semitone.
  const pitchSpan = Math.max(10, count - 1 + 4);
  const barHeight = Math.min(5.2, (NOTE_VIEW_HEIGHT - 8) / Math.min(8, pitchSpan * 0.45));
  const unit = height / NOTE_VIEW_HEIGHT;
  const step = (NOTE_VIEW_HEIGHT - 6 - barHeight) * unit / pitchSpan;
  const thickness = Math.max(1, Math.round(barHeight * unit));
  const { ordered, ends } = timeIndex(notes);
  const scale = clipWidth / duration;
  const from = offset / scale, to = Math.min(duration, (offset + width) / scale);
  let first = 0, last = ordered.length;
  while (first < last) {
    const mid = (first + last) >>> 1;
    if (ends[mid] <= from) first = mid + 1;
    else last = mid;
  }
  const rows = new Map<number, { pixels: Float32Array; start: number; stop: number; joins: number[] }>();
  for (let i = first; i < ordered.length; i++) {
    const n = ordered[i];
    if (n.start_beat >= to) break;
    const end = n.start_beat + n.duration_beats;
    if (end <= from || n.duration_beats <= 0) continue;
    const index = lanes ? lanes.indexOf(n.pitch) : n.pitch - low;
    const y = Math.round((height - thickness) / 2 + ((count - 1) / 2 - index) * step);
    let row = rows.get(y);
    if (!row) {
      let pixels = buffers[rows.size];
      if (!pixels || pixels.length < width) pixels = buffers[rows.size] = new Float32Array(width);
      pixels.fill(-1, 0, width);
      row = { pixels, start: width, stop: 0, joins: [] };
      rows.set(y, row);
    }
    const left = Math.max(0, Math.min(width - 1, Math.round(n.start_beat * scale - offset)));
    const right = Math.min(width, Math.max(left + 1, Math.round(end * scale - offset)));
    // Equal-velocity reattacks still need two caps. A sustain crossing the onset stays continuous.
    if (left > 0 && left === row.stop) row.joins.push(left);
    row.start = Math.min(row.start, left);
    row.stop = Math.max(row.stop, right);
    // Only combine notes occupying the same time and pitch pixel. Zero is a valid velocity.
    const level = n.velocity > 1 ? n.velocity / 127 : n.velocity;
    for (let x = left; x < right; x++) row.pixels[x] = Math.max(row.pixels[x], level);
  }
  for (const [y, { pixels, start, stop, joins }] of rows) {
    let nextJoin = 0;
    for (let x = start; x < stop;) {
      if (x === joins[nextJoin]) nextJoin++;
      const left = x, level = pixels[x++];
      if (level < 0) continue;
      const limit = joins[nextJoin] ?? stop;
      while (x < limit && pixels[x] === level) x++;
      draw(left, y, x - left, thickness, level);
    }
  }
}
