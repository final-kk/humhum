export function fisheyeWeight(index: number, focusPos: number | null, radius = 2.6): number {
  if (focusPos === null || radius <= 0) return 0;
  const dist = Math.abs(index - focusPos);
  if (dist >= radius) return 0;
  return Math.cos((dist / radius) * (Math.PI / 2)) ** 1.35;
}

export function pickActiveTurnIndex(
  turnTops: readonly number[],
  scrollTop: number,
  viewportHeight: number,
  scrollHeight: number,
): number {
  if (turnTops.length === 0) return -1;
  if (scrollHeight - viewportHeight - scrollTop <= 12) return turnTops.length - 1;
  const anchor = scrollTop + Math.min(120, viewportHeight * 0.28);
  let active = 0;
  for (let i = 0; i < turnTops.length; i++) {
    if (turnTops[i] <= anchor) active = i;
    else break;
  }
  return active;
}

export function turnSnippet(userText: string, fallback: string): string {
  const normalized = userText.replace(/\s+/g, " ").trim();
  return normalized.length > 0 ? normalized : fallback;
}
