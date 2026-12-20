import { tr, type MessageKey } from "./index.ts";

type Summary = Extract<MessageKey, `errors.${string}`>;
export type Failure = string | { summary: Summary; detail: string };

// Classification comes from the attempted operation. Keep native diagnostics intact.
export function failure(summary: Summary, cause: unknown): Failure {
  return { summary, detail: cause instanceof Error ? cause.message : String(cause) };
}

export function failureText(issue: Failure | null) {
  if (typeof issue === "string" || !issue) return issue;
  return tr(issue.summary) + "\n" + issue.detail;
}

export function failureMessage(issue: Failure | null, summary: MessageKey) {
  return () => failureText(issue) || tr(summary);
}

export function failureFeedback(issue: Failure | null, summary: MessageKey) {
  const message = failureMessage(issue, summary);
  return { get text() { return message(); }, error: true };
}
