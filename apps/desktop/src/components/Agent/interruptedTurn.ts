import { recordInterruption } from "../../../agent/conversationState.ts";
import type { Conversation, TurnInterruption } from "../../../agent/protocol.ts";
import type { Trace, Turn } from "./agentStore.ts";
import { finishListening } from "./listeningState.ts";
import { fromRenderTool } from "./renderAudioState.ts";
import { fromCandidateTool } from "./candidateState.ts";
import { finalizeThinkingNodes, stripNodeMarkers } from "./turnDocument.ts";

export function responseText(turn: Pick<Turn, "markdown">) {
  return stripNodeMarkers(turn.markdown);
}

function outcome(trace: Trace): TurnInterruption["receipts"][number]["outcome"] {
  if (trace.state === "pending") return trace.decisionRequested === "approved" ? "unknown" : "unsubmitted";
  if (trace.state === "running") return trace.phase === "executing" ? "unknown" : "unsubmitted";
  if (trace.state === "cancelled" || trace.state === "deferred") return "unsubmitted";
  if (trace.state === "unconfirmed") return "unknown";
  if (trace.state === "partial") return "failed";
  return trace.state;
}

function receiptResult(result: unknown) {
  if (result == null || JSON.stringify(result).length <= 1600) return result;
  if (typeof result !== "object" || Array.isArray(result)) return undefined;
  const fields = result as Record<string, unknown>;
  const retained = Object.fromEntries(
    Object.entries(fields).filter(
      ([key, value]) =>
        [
          "revision",
          "committed_version",
          "branch",
          "path",
          "wav_path",
          "audio_id",
          "seconds",
          "model",
          "denied",
          "reason",
          "error",
          "summary",
          "stale",
          "rendered",
          "humhum_approval",
          "render_summary",
          "pronunciation_summary",
          "available_paths",
          "receipt_id",
        ].includes(key) && JSON.stringify(value).length <= 500
    )
  );
  if (Array.isArray(fields.diffs)) {
    retained.diffs = fields.diffs
      .slice(0, 5)
      .map((diff: { summary?: string }) =>
        typeof diff?.summary === "string" ? { summary: diff.summary.slice(0, 180) } : {}
      );
  }
  return Object.keys(retained).length ? retained : undefined;
}

export function persistentToolResult(result: unknown, name = "") {
  if (JSON.stringify(result ?? "").length <= 20_000) return result;
  const renders = fromRenderTool({ name, result }).filter((r) => r.clips.length > 0);
  const candidateGroups = fromCandidateTool({ name, result });
  // Mixed scripts interleave renders and note alternatives. Preserve that order
  // without retaining their full inputs, scores or measurement payloads.
  const actions = (result as { actions?: { tool: string; error?: unknown; candidateId?: string;
    receiptId?: string; renderAudio?: unknown }[] } | undefined)?.actions;
  if (name === "execute_script" && renders.length && candidateGroups.length && Array.isArray(actions)) {
    return {
      ...(receiptResult(result) as Record<string, unknown> | undefined),
      truncated: true,
      actions: actions.filter(a => a && !a.error && (a.tool === "render_and_analyze" ||
        a.tool === "create_note_candidates")).map(({ tool, candidateId, receiptId, renderAudio }) =>
          ({ tool, candidateId, receiptId, renderAudio })),
    };
  }
  return {
    ...(receiptResult(result) as Record<string, unknown> | undefined),
    ...(renders.length && { renderReceipts: renders }),
    ...(candidateGroups.length && { candidateGroups }),
    truncated: true,
  };
}

export function interruptTurn(
  history: Conversation,
  turn: Turn,
  kind: TurnInterruption["kind"],
  status: string
) {
  const now = Date.now();
  const trace = turn.trace.map(finishListening);
  const receipts = trace.slice(-16).map((tool): TurnInterruption["receipts"][number] => ({
    callId: tool.callId,
    tool: tool.name,
    stage: tool.state === "pending" ? "approval" : tool.phase === "queued" ? undefined : tool.phase,
    preview: tool.reviewedVersion
      ? {
          version: tool.reviewedVersion,
          summary: tool.summary?.slice(0, 300),
          changes: tool.diffs?.slice(0, 4).map(({ summary }) => summary.slice(0, 180)),
        }
      : undefined,
    outcome: outcome(tool),
    result: receiptResult(tool.result),
  }));
  const updatedTrace = trace.map((tool): Trace =>
    tool.state === "running" || tool.state === "pending"
      ? { ...tool, state: outcome(tool) === "unknown" ? "unconfirmed" : "cancelled" }
      : tool
  );
  const closedNodes = finalizeThinkingNodes(turn.nodes, undefined, now);
  const nextNodes: typeof closedNodes = { ...closedNodes };
  for (const [id, node] of Object.entries(nextNodes)) {
    if (node.kind === "step" && node.endedAt === undefined) {
      nextNodes[id] = { ...node, endedAt: now };
    }
  }
  return {
    history: recordInterruption(
      history,
      {
        id: turn.id,
        request: turn.user,
        model: turn.model,
        attachments: turn.attachments,
        references: turn.references.map((reference) => ({ ...reference })),
      },
      {
        kind,
        partialReply: responseText(turn).slice(-1600) || undefined,
        receipts,
      }
    ),
    turn: {
      ...turn,
      lifecycle: kind,
      status,
      error: kind === "failed" ? status : turn.error,
      completedAt: turn.completedAt ?? now,
      nodes: nextNodes,
      attempts: turn.attempts?.map(a => a.status === "running" ? { ...a, status: kind,
        elapsedMs: Math.max(0, now - a.startedAt), message: status } : a),
      trace: updatedTrace,
    },
  };
}
