import type { AudioArtifact } from "../../../agent/protocol.ts";
import type { AudioCardMessage } from "./AudioCard.tsx";

export type ChatNode =
  | {
      kind: "toolOutput" | "answer";
      id: string;
      callId: string;
    }
  | {
      kind: "thinking";
      id: string;
      step: number;
      segment: string;
      text: string;
      streaming: boolean;
      startedAt: number;
      endedAt?: number;
    }
  | {
      kind: "step";
      id: string;
      step: number;
      callIds: string[];
      startedAt: number;
      endedAt?: number;
    }
  | {
      kind: "chart";
      id: string;
      callId?: string;
      chart: AudioCardMessage;
    }
  | {
      kind: "audio";
      id: string;
      callId?: string;
      audio: AudioArtifact;
    }
  | {
      kind: "warning";
      id: string;
      text: string;
    };

export const NODE_MARKER_EXACT_RE = /^:::humhum-node\{id="([a-zA-Z0-9_-]+)"\}:::$/;
const NODE_MARKER_LINE_RE = /^[ \t]*:::humhum-node\{id="[a-zA-Z0-9_-]+"\}:::[ \t]*$/gm;

export function sanitizeNodeId(raw: string): string {
  const cleaned = raw.replace(/[^a-zA-Z0-9_-]/g, "_");
  return cleaned || "node";
}

export function makeNodeMarker(nodeId: string): string {
  return `:::humhum-node{id="${sanitizeNodeId(nodeId)}"}:::`;
}

export function hasUnclosedFence(markdown: string): boolean {
  let fenceChar: "`" | "~" | null = null;
  let fenceLen = 0;
  const lines = markdown.split(/\r?\n/);
  for (const line of lines) {
    const trimmed = line.trimStart();
    if (!fenceChar) {
      const match = /^(`{3,}|~{3,})(.*)$/.exec(trimmed);
      if (match) {
        const marker = match[1];
        const rest = match[2];
        if (marker[0] === "`" && rest.includes("`")) continue;
        fenceChar = marker[0] as "`" | "~";
        fenceLen = marker.length;
      }
    } else {
      const closeRe = new RegExp(`^\\${fenceChar}{${fenceLen},}[ \\t]*$`);
      if (closeRe.test(trimmed)) {
        fenceChar = null;
        fenceLen = 0;
      }
    }
  }
  return fenceChar !== null;
}

export function appendNodeMarker(markdown: string, nodeId: string): string {
  const id = sanitizeNodeId(nodeId);
  const marker = makeNodeMarker(id);
  if (markdown.includes(marker)) return markdown;
  let base = markdown;
  if (hasUnclosedFence(base)) {
    if (base.length > 0 && !base.endsWith("\n")) base += "\n";
    base += "```\n";
  }
  const sep =
    base.length === 0 || base.endsWith("\n\n")
      ? ""
      : base.endsWith("\n")
        ? "\n"
        : "\n\n";
  return `${base}${sep}${marker}\n\n`;
}

export function stripNodeMarkers(markdown: string): string {
  return markdown
    .replace(NODE_MARKER_LINE_RE, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

export function finalizeThinkingNodes(
  nodes: Record<string, ChatNode>,
  step?: number,
  now = Date.now()
): Record<string, ChatNode> {
  let changed = false;
  const next: Record<string, ChatNode> = { ...nodes };
  for (const [id, node] of Object.entries(nodes)) {
    if (node.kind === "thinking" && node.streaming && (step === undefined || node.step === step)) {
      next[id] = { ...node, streaming: false, endedAt: node.endedAt ?? now };
      changed = true;
    }
  }
  return changed ? next : nodes;
}
