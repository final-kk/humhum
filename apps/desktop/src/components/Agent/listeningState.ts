import type { Hearing } from "../../../agent/media/listen.ts";
import type { Trace } from "./agentStore.ts";
import type { Action, Receipt } from "./receipt.ts";

export interface ListeningDelivery {
  callId: string;
  status: "queued" | "delivered" | "unconfirmed";
}

// An immutable tool receipt records preparation. Delivery belongs to the next model response.
export function recordListening(trace: Trace[], completed: Trace): Trace[] {
  if (completed.name !== "listen" && completed.name !== "execute_script") return trace;
  const result = completed.result as Receipt | undefined;
  const nested = new Map<string, Action>();
  if (completed.name === "execute_script" && Array.isArray(result?.actions)) {
    for (const action of result.actions) {
      if (action.tool === "listen" && action.hostCallId) nested.set(action.hostCallId, action);
    }
  }
  const queued = result?.status === "queued";
  if (!queued && !nested.size) return trace;
  const listening: ListeningDelivery = { callId: completed.callId, status: "queued" };
  return trace.map((tool) => {
    if (queued && tool.callId === completed.callId) return { ...tool, listening };
    // Script approvals have a separate host call ID. Audio never produces a public host result.
    const action = nested.get(tool.callId);
    if (!action || tool.name !== "listen" || (tool.state !== "running" && tool.state !== "pending")) return tool;
    return {
      ...tool, finishedAt: completed.finishedAt, state: action.error ? "failed" : "complete",
      listening: action.status === "queued" ? listening : undefined,
    };
  });
}

export function deliverListening(trace: Trace[], callId: string): Trace[] {
  return trace.map((tool) => tool.listening?.callId === callId && tool.listening.status === "queued"
    ? { ...tool, listening: { callId, status: "delivered" } }
    : tool);
}

export function finishListening(tool: Trace): Trace {
  if (tool.listening?.status !== "queued") return tool;
  return {
    ...tool,
    // A script can have committed unrelated edits before an interrupted model request.
    state: tool.name === "listen" && tool.state === "complete" ? "unconfirmed" : tool.state,
    listening: { ...tool.listening, status: "unconfirmed" },
  };
}

export function hearingStatus(tool: Trace, window: Hearing) {
  return window.status === "queued" ? tool.listening?.status ?? "queued" : window.status;
}

export function confirmedHearing(tool: Trace, window: Hearing) {
  const status = hearingStatus(tool, window);
  return status === "heard" || status === "cached" || status === "delivered";
}
