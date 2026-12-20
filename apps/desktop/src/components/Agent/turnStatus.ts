import { tr } from "../../i18n/index.ts";

export type TurnStatus =
  | string
  | { phase: "preparing" | "compressing" | "thinking" | "requesting" | "replying" | "approval" | "questions" | "tools" }
  | { phase: "generating"; characters: number }
  | { phase: "retry"; continued: boolean; retry: number; max: number };

export function turnStatus(status?: TurnStatus): string | undefined {
  if (typeof status === "string" || !status) return status;
  switch (status.phase) {
    case "preparing": return tr("agent.preparingStep");
    case "compressing": return tr("agent.compressing");
    case "thinking": return tr("agent.thinking");
    case "requesting": return tr("agent.requesting");
    case "replying": return tr("agent.replying");
    case "approval": return tr("agent.waitingConfirmation");
    case "questions": return tr("questions.waiting");
    case "tools": return tr("agent.toolsRunning");
    case "generating": return tr("agent.generating", { count: status.characters });
    case "retry": return tr("agent.retryStatus", {
      action: status.continued ? tr("agent.continuing") : tr("agent.retrying"),
      retry: status.retry,
      max: status.max,
    });
  }
}
