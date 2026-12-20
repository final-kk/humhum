export function textWindow(value: string, start: number, limit: number) {
  // Keep UTF-16 offsets for stored cursors without splitting a Unicode character.
  const splitsPair = (offset: number) => {
    const before = value.charCodeAt(offset - 1);
    const after = value.charCodeAt(offset);
    return before >= 0xd800 && before <= 0xdbff && after >= 0xdc00 && after <= 0xdfff;
  };
  if (splitsPair(start)) start--;
  let end = Math.min(start + limit, value.length);
  if (splitsPair(end)) end++;
  const text = value.slice(start, end).replace(/[\uD800-\uDFFF]/gu, "\uFFFD");
  return { text, start, end };
}
