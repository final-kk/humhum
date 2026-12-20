import { renderAssets, renderClips, type RenderAsset } from "../../../agent/media/renderAssets.ts";
import type { Trace } from "./agentStore.ts";
import type { Question } from "./questionState.ts";

type RenderReceipt = { receiptId?: string; clips: RenderAsset[]; missingIndex?: boolean };
type Link = Pick<Question, "candidate_id" | "audio_id" | "receipt_id">;
type Action = { tool: string; receiptId?: string; renderAudio?: RenderAsset[]; error?: unknown };
type Result = {
  receipt_id?: string;
  actions?: Action[];
  renderReceipts?: RenderReceipt[];
  truncated?: boolean;
};

// Keep only the references needed to replay a render when a large receipt is compacted.
export function fromRenderTool({ name, result }: Pick<Trace, "name" | "result">): RenderReceipt[] {
  if (name !== "render_and_analyze" && name !== "execute_script") return [];
  const data = result as Result | undefined;
  if (Array.isArray(data?.renderReceipts)) {
    return data.renderReceipts.map((r) => ({ receiptId: r?.receiptId, clips: renderClips(r?.clips) }));
  }
  if (name === "execute_script") {
    if (!Array.isArray(data?.actions)) return [];
    return data.actions.filter((action) => action?.tool === "render_and_analyze" && !action.error)
      .map((action) => ({
        receiptId: action.receiptId, clips: renderClips(action.renderAudio),
        ...(action.renderAudio === undefined && { missingIndex: true }),
      }));
  }
  const audio = renderAssets(result);
  if (audio.length) return [{ receiptId: data?.receipt_id, clips: audio }];
  return data?.truncated && data.receipt_id ? [{ receiptId: data.receipt_id, clips: [], missingIndex: true }] : [];
}

export function questionAudioId(question: Link, trace: readonly Trace[]) {
  if (question.audio_id) return question.audio_id;
  // Earlier questions sometimes linked a render as a variation. Only resolve it
  // when its own receipt came from the render tool in this turn.
  const { candidate_id, receipt_id } = question;
  if (candidate_id && receipt_id && trace.some((tool) => fromRenderTool(tool).some((r) =>
    r.receiptId === receipt_id && (r.missingIndex || r.clips.some((clip) => clip.id === candidate_id)),
  ))) return candidate_id;
}

// Keep a render at its original receipt even when a later question points to it.
export function turnRenders(trace: Trace[], seen = new Set<string>()) {
  const groups = trace.flatMap((tool) => fromRenderTool(tool).flatMap((receipt) => {
    const remaining = receipt.clips.filter(({ id }) => {
      if (seen.has(id)) return false;
      seen.add(id);
      return true;
    });
    if (!remaining.length) return [];
    const named = remaining.some((clip) => !["baseline", "repeat", "Master"].includes(clip.name));
    return [{ step: tool.step, clips: remaining, named }];
  }));
  return { groups, expanded: groups.some((g) => g.named) };
}
