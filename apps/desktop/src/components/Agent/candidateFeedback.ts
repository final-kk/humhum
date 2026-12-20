export type FeedbackMark = {
  index: number;
  seconds: number;
  /** Position in the user's text, in UTF-16 code units. Markers consume no text. */
  offset: number;
};

export type CandidateFeedback = {
  candidate_id: string;
  index: number;
  marks: FeedbackMark[];
};

export function feedbackParts(text: string, feedback: CandidateFeedback) {
  let start = 0;
  const parts: (string | FeedbackMark)[] = [];
  for (const mark of feedback.marks) {
    if (!Number.isInteger(mark.offset) || mark.offset < start || mark.offset > text.length) continue;
    if (mark.offset > start) parts.push(text.slice(start, mark.offset));
    parts.push(mark);
    start = mark.offset;
  }
  if (start < text.length) parts.push(text.slice(start));
  return parts;
}
