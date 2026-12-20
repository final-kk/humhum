import type { ModelMessage, ToolSet } from "ai";
import type { Snapshot, StartRequest, ToolSpec, Conversation } from "../../protocol.ts";
import { soundEvidence } from "../../media/soundCards.ts";
import { probe } from "../../media/review.ts";
import { InvalidPage } from "../../references/store.ts";
import { observe, registerHearing, listeningContext } from "../../media/verification.ts";
import { updateWork } from "../../runtime/context/conversation.ts";
import { modelToolResult, readToolResult } from "../../runtime/receipts/toolResults.ts";
import { ReferenceReads, type ReferenceTools, sourceResultForModel } from "../../references/tools.ts";
import {
  InterruptedListening,
  listenModel,
  listenTransport,
  type Hearing,
} from "../../media/listen.ts";
import { readListenInput } from "../../media/listenFiles.ts";
import type { NativeListening, QueuedListening } from "../../media/nativeListening.ts";
import { describeError } from "../../runtime/recovery/modelRequests.ts";
import type { Row, Emit } from "../../runtime/receipts/data.ts";
import type { Workspace } from "../../runtime/memory/workspace.ts";
import type { BatchRepair } from "../../runtime/recovery/batchRepair.ts";

interface DirectCall {
  start: StartRequest;
  snapshot: Snapshot;
  step: number;
  toolName: string;
  toolCallId: string;
  input: unknown;
  repairError?: string;
  grouped?: { value: unknown };
  deferred: boolean;
  batchBudget: number;
  toolSpecs: ToolSpec[];
  tools: ToolSet;
  conversation: Conversation;
  event: Emit;
  workspace: Workspace;
  references: ReferenceTools;
  modelReferenceImages: ModelMessage[];
  repairs: BatchRepair;
  resultDirectory: string;
  confirmedEdits: { name: string; revision: number }[];
  dispatch(method: string, data: Row): Promise<unknown>;
  onAudioReady?: () => void;
  native?: NativeListening;
  annotations(name: "afterTool", data: unknown): unknown;
}
export async function executeTool({
  start,
  snapshot,
  step,
  toolName,
  toolCallId,
  input,
  repairError,
  grouped,
  deferred,
  batchBudget,
  toolSpecs,
  tools,
  conversation,
  event,
  workspace,
  references,
  modelReferenceImages,
  repairs,
  resultDirectory,
  confirmedEdits,
  dispatch,
  onAudioReady,
  native,
  annotations,
}: DirectCall) {
  const { ids } = workspace;
  let observed: unknown;
  let localBytes: number | undefined;
  if (deferred) {
    observed = {
      deferred: true,
      error_code: "branch_switch_requires_own_step",
      reason: "请单独切换分支，收到回执并重新读取后再调用其他工具。",
    };
    event("tool_result", { step, callId: toolCallId, name: toolName, result: observed });
  } else if (toolName === "working_memory") {
    try {
      const work = updateWork(conversation.work ?? {}, input);
      conversation = { ...conversation, work };
      observed = Object.keys(input as object).length
        ? { updated: Object.keys(input as object) }
        : { task_notes: work };
    } catch (e) {
      observed = { error: describeError(e), error_code: "invalid_task_notes" };
    }
    event("tool_result", { step, callId: toolCallId, name: toolName, result: observed });
    localBytes = Buffer.byteLength(JSON.stringify(observed ?? null));
    observed = await modelToolResult(resultDirectory, toolName, observed, batchBudget);
  } else if (toolName === "list_agent_tools") {
    const { prefix, query } = input as { prefix?: string; query?: string };
    const candidates = toolSpecs.filter((spec) => !prefix || spec.name.startsWith(prefix.toLowerCase()));
    if (query?.trim()) {
      const synonyms: Record<string, string> = {
        发送: "send",
        混响: "reverb",
        效果: "effect",
        混音: "mixer",
        歌声: "vocal",
        声库: "voices",
        插件: "plugin",
        片段: "clip",
        音色: "instrument",
        音符: "notes",
        检查点: "checkpoint",
        试听: "audition",
        资料: "source",
        分支: "branch",
      };
      const words = new Set(query.toLowerCase().trim().split(/\s+/));
      for (const [chinese, english] of Object.entries(synonyms)) {
        if (query.includes(chinese)) words.add(english);
      }
      const ranked = candidates
        .map((spec) => {
          let score = 0;
          const description = spec.description.toLowerCase();
          for (const word of words) {
            if (spec.name.includes(word)) score += 4;
            else if (description.includes(word)) score += 1;
          }
          return { spec, score };
        })
        .filter((entry) => entry.score > 0)
        .sort((a, b) => b.score - a.score);
      observed = {
        tools: ranked.slice(0, 4).map(({ spec }) => ({
          name: spec.name,
          description: spec.description,
          inputSchema: spec.inputSchema,
        })),
      };
    } else {
      observed = { tools: candidates.map((spec) => spec.name) };
    }
    event("tool_result", { step, callId: toolCallId, name: toolName, result: observed });
    localBytes = Buffer.byteLength(JSON.stringify(observed ?? null));
    observed = await modelToolResult(resultDirectory, toolName, observed, batchBudget);
  } else if (ReferenceReads.has(toolName)) {
    event("tool_running", { step, callId: toolCallId, name: toolName, phase: "executing" });
    const started = Date.now();
    try {
      observed = await references.call(toolName, input, (media, reference) => {
        if (modelReferenceImages.length >= 4 || !Array.isArray(media))
          throw new Error("本步最多读取四张图片。");
        modelReferenceImages.push({
          role: "user",
          content: [
            { type: "text", text: ids.encode(JSON.stringify({ humhum_host: "source_image", ...reference })) },
            ...media,
          ],
        });
      });
    } catch (error) {
      observed = {
        ...references.describe(toolName, input),
        ...(error instanceof InvalidPage && { error_code: error.code }),
        elapsed_ms: Date.now() - started,
        error: describeError(error),
      };
    }
    event("tool_result", { step, callId: toolCallId, name: toolName, result: observed });
    localBytes = Buffer.byteLength(JSON.stringify(observed ?? null));
    observed = await modelToolResult(
      resultDirectory,
      toolName,
      sourceResultForModel(observed),
      batchBudget,
    );
  } else if (toolName === "read_tool_result") {
    try {
      observed = await readToolResult(resultDirectory, input);
    } catch {
      observed = { error_code: "receipt_unavailable", error: "无法读取当前会话的回执存档。" };
    }
    event("tool_result", { step, callId: toolCallId, name: toolName, result: observed });
    localBytes = Buffer.byteLength(JSON.stringify(observed ?? null));
    observed = ids.page(observed);
  } else {
    let outcome: unknown;
    const hearing: Hearing[] = [];
    let queued: QueuedListening | undefined;
    if (repairError) {
      outcome = { error_code: "invalid_batch_repair", error: repairError };
      event("tool_result", { step, callId: toolCallId, name: toolName, result: outcome });
    } else if (toolName === "listen") {
      try {
        if (!start.settings.nativeListen) listenModel(start.settings);
        outcome = await dispatch("tool", { name: toolName, input, callId: toolCallId });
        if (outcome && typeof outcome === "object" && "privateListenInput" in outcome) {
          const { privateListenInput, ...approval } = outcome;
          onAudioReady?.();

          try {
            event("tool_running", {
              step,
              callId: toolCallId,
              name: toolName,
              phase: "executing",
              summary: "正在听辨",
            });
            const prepared = listeningContext(workspace.verification,
              await readListenInput(resultDirectory, privateListenInput));
            if (start.settings.nativeListen) {
              if (!native) throw Error("本轮无法使用主模型听辨。");
              queued = native.queue(toolCallId, prepared, snapshot);
              hearing.push(...queued.windows);
              outcome = { status: "queued" };
            } else outcome = await listenTransport(
              start.settings,
              prepared,
              (summary) =>
                event("tool_running", {
                  step,
                  callId: toolCallId,
                  name: toolName,
                  phase: "executing",
                  summary,
                }),
              (item) => hearing.push(item),
              workspace.hearingCache(snapshot, start.settings.listen?.id),
            );
          } catch (error) {
            outcome = {
              ...approval,
              error_code: "listen_failed",
              error: describeError(error),
              ...(error instanceof InterruptedListening && { completed: error.completed }),
            };
          }

          event("tool_result", { step, callId: toolCallId, name: toolName, result: outcome, hearing });
        }
      } catch (error) {
        outcome = { error_code: "listen_unavailable", error: describeError(error) };
        event("tool_result", { step, callId: toolCallId, name: toolName, result: outcome });
      }
    } else {
      outcome = grouped
        ? grouped.value
        : await dispatch("tool", { name: toolName, input, callId: toolCallId });
    }
    if (typeof outcome === "object" && outcome !== null && !Array.isArray(outcome)) {
      const raw = outcome as Row;
      soundEvidence(workspace.book, toolName, raw);
      if (raw.committed_version && !raw.replayed && !raw.error && tools.probe_instrument) {
        const steps =
          toolName === "apply_project_edits"
            ? ((input as Row).steps ?? [])
            : [{ tool: toolName, args: input }];
        const ids = new Set<string>();
        for (const [i, s] of steps.entries()) {
          const row = raw.steps?.[i] ?? raw;
          const track = row.track_id ?? s.args?.track_id;
          if (!track || track.startsWith("$") || row.error) continue;
          if (s.tool === "set_track_source") ids.delete(track);
          if (
            !row.probe &&
            ((s.tool === "add_track" && s.args.kind === "instrument" && s.args.preset) ||
              (s.tool === "set_track_source" && ["plugin", "native_synth"].includes(s.args.source?.type)))
          )
            ids.add(track);
        }
        if (ids.size)
          raw.probe = await probe(
            (name, args) =>
              dispatch("tool", { name, input: args, callId: toolCallId + ":probe:" + args.track_id }),
            [...ids],
          );
      }
      const { revision, error, ...fields } = raw;
      if (!error && !fields.replayed && fields.committed_version && typeof revision === "number") {
        confirmedEdits.push({ name: toolName, revision });
      }
      observed = {
        ...fields,
        ...(revision === undefined ? {} : { revision }),
        ...(error === undefined ? {} : { error }),
      };
    } else {
      observed = outcome;
    }
    if (hearing.length)
      observed =
        typeof observed === "string"
          ? { text: observed, windows: hearing }
          : { ...(observed as Row), windows: hearing };
    const rawBytes = Buffer.byteLength(JSON.stringify(observed ?? null));
    observed = await modelToolResult(resultDirectory, toolName, observed, batchBudget, ids, input);
    if (queued) queued.receipt = (observed as Row)?.receipt_id;
    else if (hearing.length)
      registerHearing(workspace.verification, hearing, (observed as Row)?.receipt_id, snapshot);
    if ((observed as Row)?.receipt_id)
      observe(
        workspace.verification,
        snapshot,
        toolName,
        input as Row,
        outcome as Row,
        (observed as Row).receipt_id,
      );
    if (toolName === "apply_project_edits") {
      const retry_batch = repairs.remember(input, observed);
      if (retry_batch) observed = { ...(observed as object), retry_batch };
    }
    event("tool_size", {
      callId: toolCallId,
      bytes: { raw: rawBytes, model: Buffer.byteLength(JSON.stringify(observed)) },
    });
    if (observed && typeof observed === "object" && "receipt_id" in observed) {
      event("tool_receipt", {
        step,
        callId: toolCallId,
        result: {
          receipt_id: observed.receipt_id,
          ...("available_paths" in observed ? { available_paths: observed.available_paths } : {}),
        },
      });
    }
    const annotation = annotations("afterTool", { tool: toolName, input, result: observed, snapshot });
    if (annotation !== undefined) {
      observed =
        observed && typeof observed === "object" && !Array.isArray(observed)
          ? { ...observed, hook_annotation: annotation }
          : { result: observed, hook_annotation: annotation };
    }
  }
  return { observed, localBytes, work: conversation.work };
}
