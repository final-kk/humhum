import type { StartRequest } from "../../protocol.ts";

// Offsets address the untouched text. Number the marks before sending it to the
// model so adjacent comments stay with the correct recording across mode changes.
export function markedPrompt(text: string, audition: StartRequest["audition"]) {
  if (!audition?.marks.length) return text;
  let cursor = 0;
  let result = "";
  for (const [i, mark] of audition.marks.entries()) {
    result += text.slice(cursor, mark.offset_utf16) + "[mark " + (i + 1) + "]";
    cursor = mark.offset_utf16;
  }
  return result + text.slice(cursor);
}
