import { memo, useLayoutEffect, useRef } from "react";
import { noteColorForBand, noteVelocityBand, type DerivedTrackTokens } from "../../design/trackPalette";
import type { Polarity } from "../../design/oklch";
import type { SemanticNote } from "../../types/schema";
import { drawNoteSpans, NOTE_VIEW_HEIGHT, samePitchLayout, type notePreviewWindow, type PitchLayout } from "./clipNotes";

interface NoteProps {
  notes: SemanticNote[];
  durationBeats: number;
  tokens: DerivedTrackTokens;
  polarity: Polarity;
  layout: PitchLayout;
  view: ReturnType<typeof notePreviewWindow>;
}

type OverviewCache = Omit<NoteProps, "view"> & { image: OffscreenCanvas; dpr: number };

export const NotePreview = memo(
  function NotePreview({ notes, durationBeats, tokens, polarity, layout, view }: NoteProps) {
    const canvas = useRef<HTMLCanvasElement>(null);
    const buffers = useRef<Float32Array[]>([]);
    const batches = useRef<number[][]>([[], [], []]);
    const overview = useRef<OverviewCache>(undefined);
    const size = useRef({ height: 0, dpr: 1 });
    const repaint = useRef<() => void>(undefined);
    const { left, width, clipWidth } = view;

    useLayoutEffect(() => {
      const c = canvas.current;
      if (!c) return;
      const paint = () => {
        const { height, dpr } = size.current;
        if (!height) return;
        const w = Math.ceil(width * dpr);
        if (c.width !== w) c.width = w;
        if (c.height !== height) c.height = height;
        const ctx = c.getContext("2d");
        if (!ctx) return;
        ctx.clearRect(0, 0, w, height);
        const saved = overview.current;
        if (saved && (saved.notes !== notes || saved.tokens !== tokens || saved.polarity !== polarity ||
            saved.durationBeats !== durationBeats || !samePitchLayout(saved.layout, layout) ||
            saved.image.height !== height || saved.dpr !== dpr)) {
          overview.current = undefined;
        }
        // Keep at most one whole-clip bitmap across detail zooms, only for dense scores.
        const denseOverview = width === clipWidth && notes.length > w;
        if (denseOverview && overview.current?.image.width === w) {
          ctx.globalAlpha = 1;
          ctx.drawImage(overview.current.image, 0, 0);
          return;
        }
        const scale = w / width;
        // Resolve overlapping notes before batching to avoid changing the canvas style per note.
        const groups = batches.current;
        for (const group of groups) group.length = 0;
        drawNoteSpans(notes, layout, durationBeats, w, height, (x, y, length, thickness, velocity) => {
          groups[noteVelocityBand(velocity)].push(x, y, length, thickness);
        }, { offset: left * scale, clipWidth: clipWidth * scale, buffers: buffers.current });
        // Preserve the SVG cap width as track height changes. Stroke each pitch separately
        // so translucent notes in a chord still blend where they overlap.
        const capScale = NOTE_VIEW_HEIGHT * scale / height;
        ctx.save();
        ctx.scale(capScale, 1);
        ctx.lineCap = "round";
        for (const band of [0, 1, 2] as const) {
          const group = groups[band];
          if (!group.length) continue;
          const { fill, opacity } = noteColorForBand(tokens, band, polarity);
          ctx.strokeStyle = fill;
          ctx.globalAlpha = opacity;
          const h = group[3];
          ctx.lineWidth = h;
          let row = group[1];
          ctx.beginPath();
          for (let i = 0; i < group.length; i += 4) {
            if (row !== group[i + 1]) {
              ctx.stroke();
              ctx.beginPath();
              row = group[i + 1];
            }
            const x = group[i] / capScale + h / 2;
            const y = row + h / 2;
            const length = Math.max(group[i + 2], 4.5 * scale) / capScale;
            ctx.moveTo(x, y);
            // A nonzero segment keeps the caps visible for very short notes.
            ctx.lineTo(x + Math.max(0.01, length - h), y);
          }
          ctx.stroke();
        }
        ctx.restore();
        if (denseOverview && typeof OffscreenCanvas !== "undefined") {
          const image = new OffscreenCanvas(w, height);
          const copy = image.getContext("2d");
          if (copy) {
            copy.drawImage(c, 0, 0);
            overview.current = { image, notes, tokens, polarity, layout, durationBeats, dpr };
          }
        }
      };
      repaint.current = paint;
      paint();
    }, [left, width, clipWidth, notes, durationBeats, layout, tokens, polarity]);

    useLayoutEffect(() => {
      const c = canvas.current;
      if (!c) return;
      // CSS owns the flex height. Observe it before paint without forcing layout per clip on zoom.
      const observer = new ResizeObserver(([entry]) => {
        const dpr = window.devicePixelRatio;
        const height = Math.round(entry.contentRect.height * dpr);
        if (size.current.height === height && size.current.dpr === dpr) return;
        size.current = { height, dpr };
        repaint.current?.();
      });
      // WebKit versions without device pixel boxes reject this option.
      if ("devicePixelContentBoxSize" in ResizeObserverEntry.prototype) {
        observer.observe(c, { box: "device-pixel-content-box" });
      } else {
        observer.observe(c);
      }
      return () => observer.disconnect();
    }, []);

    return <canvas ref={canvas} className="clip-waveform clip-notes" aria-hidden="true"
      style={{ left, width: width === clipWidth ? "100%" : width }} />;
  },
  (a, b) =>
    a.notes === b.notes &&
    a.tokens === b.tokens &&
    samePitchLayout(a.layout, b.layout) &&
    a.polarity === b.polarity &&
    a.durationBeats === b.durationBeats &&
    a.view.left === b.view.left &&
    a.view.width === b.view.width &&
    a.view.clipWidth === b.view.clipWidth,
);

function waveformWidth(px: number) {
  return Math.min(2048, Math.max(1, px <= 96 ? Math.ceil(px) : Math.ceil(px / 24) * 24));
}

interface WaveformProps {
  peaks: number[];
  widthPx: number;
  tokens: DerivedTrackTokens;
}

export const WaveformPreview = memo(
  function WaveformPreview({ peaks, widthPx, tokens }: WaveformProps) {
    const canvas = useRef<HTMLCanvasElement>(null);
    const drawn = useRef<number[]>(undefined);
    const resolution = waveformWidth(widthPx);
    useLayoutEffect(() => {
      const c = canvas.current;
      if (!c) return;
      const paint = () => {
        const dpr = Math.min(2, window.devicePixelRatio || 1);
        const w = resolution, h = 38;
        c.width = Math.round(w * dpr);
        c.height = Math.round(h * dpr);
        const ctx = c.getContext("2d");
        if (!ctx) return;
        ctx.scale(dpr, dpr);
        drawn.current = peaks;
        const bins = Math.min(peaks.length, Math.ceil(w / 3));
        ctx.fillStyle = tokens.waveformBar;
        for (let i = 0; i < bins; i++) {
          let peak = 0;
          for (let k = Math.floor((i * peaks.length) / bins); k < Math.floor(((i + 1) * peaks.length) / bins); k++)
            peak = Math.max(peak, Math.abs(peaks[k]));
          const size = Math.max(1, h * Math.min(1, peak));
          ctx.fillRect((i * w) / bins, (h - size) / 2, Math.max(1, w / bins - 1), size);
        }
      };
      if (drawn.current !== peaks) paint();
      else {
        const timer = setTimeout(paint, 90);
        return () => clearTimeout(timer);
      }
    }, [resolution, tokens, peaks]);
    return <canvas ref={canvas} className="clip-waveform" aria-hidden="true" />;
  },
  (a, b) => a.peaks === b.peaks && a.tokens === b.tokens && waveformWidth(a.widthPx) === waveformWidth(b.widthPx),
);
