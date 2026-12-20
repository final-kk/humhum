import type { Target } from "../../store/studioLink";
import type { Clip, Track } from "../../types/schema";

type Span = Pick<Clip, "id" | "start_beat" | "duration_beats">;
type Row = Pick<Track, "id"> & { clips: Span[] };
type Pen = Pick<CanvasRenderingContext2D, "beginPath" | "moveTo" | "lineTo" | "rect" | "stroke" | "lineWidth">;

export function drawHighlights(
  pen: Pen, tracks: Row[], targets: Target[], beats: number, width: number, height: number,
) {
  if (!tracks.length || !targets.length || !(beats > 0) || width < 1 || height < 1) return;
  const rows = new Map(tracks.map((track, row) => [track.id, row]));
  const clips = new Map<string, { row: number; span: Span }>();
  if (targets.some((target) => target.clip)) {
    tracks.forEach((track, row) => {
      for (const span of track.clips) clips.set(span.id, { row, span });
    });
  }
  const scale = width / beats, rowHeight = height / tracks.length;
  const marked = new Set<number>(), outlines = new Set<string>();
  pen.beginPath();
  for (const target of targets) {
    const clip = target.clip ? clips.get(target.clip) : undefined;
    const row = clip?.row ?? (target.track ? rows.get(target.track) : undefined);
    // A deleted object is not a selection across every track.
    if (row == null && (target.track || target.clip)) continue;
    const top = row == null ? 0 : row * rowHeight;
    const h = row == null ? height : rowHeight;
    const start = clip ? clip.span.start_beat : target.start;
    const end = clip ? clip.span.start_beat + clip.span.duration_beats : target.end;
    if (start == null || end == null || !Number.isFinite(start) || !Number.isFinite(end) || end <= start) {
      if (row != null) marked.add(row);
      continue;
    }
    const left = Math.max(0, start) * scale, right = Math.min(beats, end) * scale;
    if (right <= left) continue;
    // Several edits can point to the same clip or the same pixels at this zoom.
    const key = `${row}:${Math.round(left)}:${Math.round(right)}`;
    if (outlines.has(key)) continue;
    outlines.add(key);
    // At low zoom two long horizontal edges would look like a solid clip.
    if (h < 4 || right - left < 3) {
      for (const x of [left, right]) {
        pen.moveTo(x, top);
        pen.lineTo(x, top + h);
      }
    } else {
      pen.rect(left + 0.5, top + 0.5, right - left - 1, h - 1);
    }
  }
  pen.lineWidth = 1;
  pen.stroke();
  if (!marked.size) return;
  pen.beginPath();
  for (const row of marked) {
    const center = (row + 0.5) * rowHeight, half = Math.min(4, rowHeight * 0.35);
    pen.moveTo(3, center - half);
    pen.lineTo(3, center + half);
  }
  pen.lineWidth = 2;
  pen.stroke();
}
