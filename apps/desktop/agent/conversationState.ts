import type { Conversation, ConversationTurn, TurnInterruption } from "./protocol.ts";

export function recordInterruption(
  conversation: Conversation,
  turn: Pick<ConversationTurn, "id" | "request" | "references" | "model" | "attachments"> & { id: string },
  interruption: TurnInterruption,
): Conversation {
  const existing = conversation.turns.find((item) => item.id === turn.id);
  const existingReceipts = new Set(existing?.replies.flatMap((message) => message.role === "tool"
    ? message.content.flatMap((part) => part.type === "tool-result" ? [part.toolCallId] : []) : []) ?? []);
  const interrupted = {
    ...interruption,
    receipts: interruption.receipts.filter((receipt) => !existingReceipts.has(receipt.callId)),
  };
  return {
    ...conversation,
    turns: existing ? conversation.turns.map((item) => item === existing ? { ...item, interruption: interrupted } : item)
      : [...conversation.turns, { ...turn, replies: [], interruption: interrupted }],
  };
}
