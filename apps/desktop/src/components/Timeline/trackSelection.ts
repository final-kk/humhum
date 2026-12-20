export interface TrackSelection {
  ids: string[];
  primary: string | null;
  anchor: string | null;
}

export function selectTrackHeader(
  order: readonly string[], previous: TrackSelection, id: string,
  modifiers: { toggle?: boolean; range?: boolean; context?: boolean } = {},
): TrackSelection {
  const selected = new Set(previous.ids);
  const inOrder = () => order.filter(key => selected.has(key));
  const anchor = previous.anchor && order.includes(previous.anchor) ? previous.anchor : id;
  if (modifiers.context && selected.has(id)) return previous;
  if (modifiers.range) {
    if (!modifiers.toggle) selected.clear();
    const a = order.indexOf(anchor), b = order.indexOf(id);
    for (const key of order.slice(Math.min(a, b), Math.max(a, b) + 1)) selected.add(key);
    return { ids: inOrder(), primary: id, anchor };
  }
  if (modifiers.toggle) {
    if (selected.delete(id)) {
      const ids = inOrder();
      const primary = previous.primary === id ? ids.at(-1) ?? null : previous.primary;
      return { ids, primary, anchor: primary };
    }
    selected.add(id);
    return { ids: inOrder(), primary: id, anchor: id };
  }
  return { ids: [id], primary: id, anchor: id };
}
