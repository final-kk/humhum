export const MAX_ZOOM = 128;
export const DEFAULT_HEIGHT = 86;

export function fitScale(width: number, beats: number) {
  return Math.min(MAX_ZOOM, Math.max(1, width) / Math.max(0.01, beats));
}

export function zoomPosition(scale: number, min: number, max: number) {
  return max <= min ? 0 : Math.log(Math.max(min, scale) / min) / Math.log(max / min);
}

export function zoomScale(position: number, min: number, max: number) {
  if (position <= 0) return min;
  if (position >= 1) return max;
  return min * Math.pow(max / min, position);
}

export function movedBounds(
  base: { start: number; end: number; top: number; bottom: number },
  dx: number,
  dy: number,
  beats: number,
  count: number,
) {
  const w = base.end - base.start,
    h = base.bottom - base.top;
  const start = Math.max(0, Math.min(beats - w, base.start + dx));
  const top = Math.max(0, Math.min(count - h, base.top + dy));
  return { start, end: start + w, top, bottom: top + h };
}

export function rowOffsets(ids: string[], height: number, folded: string[], sizes: Record<string, number>) {
  const hidden = new Set(folded);
  const offsets = [0];
  for (const id of ids)
    offsets.push(
      offsets[offsets.length - 1] + (hidden.has(id) ? Math.min(38, height) : (sizes[id] ?? height)),
    );
  return offsets;
}
