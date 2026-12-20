export type RenderAsset = { id: string; name: string };

// Keep the actual host IDs for playback, independently of the model's short references.
export function renderAssets(result: unknown): RenderAsset[] {
  if (!result || typeof result !== "object") return [];
  const { comparisons, audio_render: mix } = result as {
    comparisons?: unknown[];
    audio_render?: { stems?: unknown[] };
  };
  const rows = Array.isArray(comparisons) && comparisons.length
    ? comparisons : [mix, ...(Array.isArray(mix?.stems) ? mix.stems : [])];
  return renderClips(rows);
}

export function renderClips(rows: unknown): RenderAsset[] {
  if (!Array.isArray(rows)) return [];
  return rows.flatMap(row => {
    if (!row || typeof row !== "object") return [];
    const { id, name } = row as Partial<RenderAsset>;
    return typeof id === "string" && id && typeof name === "string" ? [{ id, name }] : [];
  });
}
