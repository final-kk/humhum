import type { Trace, Turn } from "./agentStore.ts";
import { fromCandidateTool, turnCandidates } from "./candidateState.ts";
import { questionBatch } from "./questionState.ts";
import { fromRenderTool, turnRenders } from "./renderAudioState.ts";
import { appendNodeMarker, makeNodeMarker, NODE_MARKER_EXACT_RE, type ChatNode } from "./turnDocument.ts";

type Document = Pick<Turn, "nodes" | "markdown">;
type EventKind = "toolOutput" | "answer";

// Tool calls can finish out of order. Mark the position of the result, separately
// from the step in which the call was queued. The trace owns the actual payload.
export function markEvent<T extends Document>(turn: T, tool: Trace, kind: EventKind): T {
  if (kind === "toolOutput" && !questionBatch(tool) && !fromCandidateTool(tool).length &&
      !fromRenderTool(tool).some(r => r.clips.length)) return turn;
  if (Object.values(turn.nodes).some(n => n.kind === kind && n.callId === tool.callId)) return turn;
  let i = Object.keys(turn.nodes).length;
  while (turn.nodes[kind + i]) i++;
  const id = kind + i;
  const node: ChatNode = { kind, id, callId: tool.callId };
  return { ...turn, markdown: appendNodeMarker(turn.markdown, id), nodes: { ...turn.nodes, [id]: node } };
}

// A retry may discard speculative prose but must keep a submitted answer or
// completed preview received while that prose was streaming.
export function rewindProse(turn: Document, length: number) {
  let markdown = turn.markdown.slice(0, length);
  for (const node of Object.values(turn.nodes)) {
    if (node.kind === "answer" || node.kind === "toolOutput") {
      if (turn.markdown.indexOf(makeNodeMarker(node.id), length) >= 0) {
        markdown = appendNodeMarker(markdown, node.id);
      }
    }
  }
  return markdown;
}

export function toolGroup(turn: Document, step: number, callId: string) {
  const base = "step_" + step;
  if (!turn.nodes[base]) return base;
  const groups = Object.values(turn.nodes).filter((n): n is Extract<ChatNode, { kind: "step" }> =>
    n.kind === "step" && n.step === step);
  const existing = groups.find(n => n.callIds.includes(callId));
  if (existing) return existing.id;
  const last = groups.at(-1);
  if (last && turn.markdown.trimEnd().endsWith(makeNodeMarker(last.id))) return last.id;
  // A new call after a message cannot join a group above that message.
  let suffix = groups.length;
  while (turn.nodes[base + "_" + suffix]) suffix++;
  return base + "_" + suffix;
}

type Item = ChatNode
  | { kind: "candidate"; id: string; candidateId: string }
  | { kind: "render"; id: string; previews: ReturnType<typeof turnRenders> };

// A script reports a single result. Keep consecutive audio renders together,
// splitting at each note comparison so their order matches the script.
function sources(tool: Trace): Trace[] {
  if (tool.name !== "execute_script") return [tool];
  const actions = (tool.result as { actions?: { tool: string; error?: unknown; candidateId?: string }[] })?.actions;
  if (!Array.isArray(actions) || !actions.some(a => a?.tool === "create_note_candidates" && !a.error && a.candidateId)) {
    return [tool];
  }
  const parts: Trace[] = [];
  let renders: typeof actions = [];
  function flush() {
    if (renders.length) parts.push({ ...tool, result: { actions: renders } });
    renders = [];
  }
  for (const action of actions) {
    if (!action || action.error) continue;
    if (action.tool === "render_and_analyze") renders.push(action);
    if (action.tool === "create_note_candidates" && action.candidateId) {
      flush();
      parts.push({ ...tool, result: { actions: [action] } });
    }
  }
  flush();
  return parts;
}

export function timelineBlocks(blocks: string[], { nodes, trace }: Pick<Turn, "nodes" | "trace">) {
  const byId = new Map(trace.map(t => [t.callId, t]));
  const outputs = new Set<string>();
  const replies = new Set<string>();
  const candidates = new Set<string>();
  const audio = new Set<string>();
  const items: (string | Item)[] = [];
  const markers = blocks.map(block => {
    const match = NODE_MARKER_EXACT_RE.exec(block);
    if (!match) return block;
    const node = nodes[match[1]];
    if (node?.kind === "toolOutput") outputs.add(node.callId);
    if (node?.kind === "answer") replies.add(node.callId);
    return node;
  });

  function output(tool: Trace) {
    if (tool.name !== "ask_user" && tool.name !== "create_note_candidates" &&
        tool.name !== "render_and_analyze" && tool.name !== "execute_script") return;
    for (const source of sources(tool)) {
      for (const candidateId of turnCandidates([source], trace)) {
        if (candidates.has(candidateId)) continue;
        candidates.add(candidateId);
        items.push({ kind: "candidate", id: "candidate:" + candidateId, candidateId });
      }
      const previews = turnRenders([source], audio);
      if (previews.groups.length) {
        items.push({ kind: "render", id: "render:" + previews.groups[0].clips[0].id, previews });
      }
    }
    if (questionBatch(tool)) items.push({ kind: "toolOutput", id: "question:" + tool.callId, callId: tool.callId });
  }

  // Older conversations have the tool's step marker but no answer timestamp.
  // Keep the pair at that step without rewriting any saved conversation.
  function atStep(tool: Trace) {
    if (!outputs.has(tool.callId)) {
      outputs.add(tool.callId);
      output(tool);
    }
    if (tool.questionAnswer && !replies.has(tool.callId)) {
      replies.add(tool.callId);
      items.push({ kind: "answer", id: "reply:" + tool.callId, callId: tool.callId });
    }
  }

  for (const node of markers) {
    if (node === undefined) continue;
    if (typeof node === "string") items.push(node);
    else if (node.kind === "toolOutput") {
      const tool = byId.get(node.callId);
      if (tool) output(tool);
    } else if (node.kind === "step") {
      const calls = node.callIds.flatMap(id => byId.get(id) ?? []);
      const visible = calls.filter(tool => !questionBatch(tool));
      if (visible.length) items.push(visible.length === calls.length ? node :
        { ...node, callIds: visible.map(tool => tool.callId) });
      calls.forEach(atStep);
    } else items.push(node);
  }
  // A trace without any step markers still needs to be playable.
  for (const tool of trace) atStep(tool);
  return items;
}
