import type { Trace } from "./agentStore";

export type Question = {
  id: string;
  question: string;
  options?: string[];
  receipt_id?: string;
  candidate_id?: string;
  audio_id?: string;
  range?: { start_beat: number; end_beat: number };
};
export type Answers = Record<string, string | null>;
export type QuestionDraft = {
  answers?: Answers;
  custom?: Record<string, boolean>;
  text?: Record<string, string>;
  engaging?: boolean;
  engaged?: boolean;
  submitted?: boolean;
  error?: string;
};

export function questionBatch(tool?: Trace) {
  if (tool?.name !== "ask_user") return;
  const receipt = tool.result as { question_id?: string; deadline_ms?: number } | undefined;
  const questions = (tool.input as { questions?: Question[] } | undefined)?.questions;
  if (!receipt?.question_id || !Array.isArray(questions) || !questions.length) return;
  const reply = tool.questionAnswer as {
    status?: string;
    responses?: { id: string; answer: string | null }[];
  } | undefined;
  return {
    id: receipt.question_id,
    callId: tool.callId,
    deadline: receipt.deadline_ms,
    questions,
    pending: !reply,
    timedOut: reply?.status === "unanswered",
    responses: reply?.responses ?? [],
  };
}

export function questionBatches(trace: Trace[]) {
  return trace.map(questionBatch).filter(batch => batch !== undefined);
}

export type QuestionBatch = ReturnType<typeof questionBatches>[number];

export function openQuestions(trace: Trace[], drafts: Record<string, QuestionDraft>) {
  return questionBatches(trace).filter(batch => batch.pending && !drafts[batch.id]?.submitted);
}

export function questionResponses(batch: QuestionBatch) {
  const answers: { number: number; text: string }[] = [];
  const skipped: number[] = [];
  const missing: number[] = [];
  // Only text acknowledged by the host belongs in the user's bubble.
  if (!batch.pending && !batch.timedOut) {
    batch.questions.forEach(({ id }, index) => {
      const value = batch.responses.find(response => response.id === id)?.answer;
      if (value === null) skipped.push(index + 1);
      else if (typeof value === "string" && value.trim()) answers.push({ number: index + 1, text: value });
      else missing.push(index + 1);
    });
  }
  return { answers, skipped, missing };
}

export function secondsLeft(deadline: number, now: number) {
  return Math.min(60, Math.max(0, Math.ceil((deadline - now) / 1000)));
}

export function timedQuestions(trace: Trace[], drafts: Record<string, QuestionDraft>) {
  return openQuestions(trace, drafts).filter(({ id, deadline }) => {
    const draft = drafts[id];
    return deadline != null && !draft?.engaging && !draft?.engaged;
  }).map(q => q.id);
}

// Keep the user's text when they switch back to a choice, but send only the visible answer.
export function activeAnswers(questions: Question[], draft?: QuestionDraft): Answers {
  const selected = { ...draft?.answers };
  for (const { id } of questions) {
    if (draft?.custom?.[id] === true) {
      selected[id] = draft.text && Object.hasOwn(draft.text, id) ? draft.text[id] : "";
    }
  }
  return selected;
}

export function answerPayload(questions: Question[], answers: Answers): Answers {
  return Object.fromEntries(questions.map(q => [q.id, Object.hasOwn(answers, q.id) ? answers[q.id]?.trim() || null : null]));
}
