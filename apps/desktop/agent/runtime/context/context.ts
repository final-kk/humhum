import { digest, type Row } from "../receipts/data.ts";
import { estimateTokens } from "./tokens.ts";
import type { ModelMessage } from "ai";

// Desktop history passes through serde_json maps. Keep the model-visible JSON order
// identical on both sides of a restart, including serialized tool arguments.
export function ordered<T>(input: T): T {
  if (Array.isArray(input)) return input.map(ordered) as T;
  if (input && typeof input === "object" && Object.getPrototypeOf(input) === Object.prototype)
    return Object.fromEntries(
      Object.entries(input)
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([k, v]) => [k, ordered(v)]),
    ) as T;
  return input;
}

export type Calibration = { model: string; raw: number; actual: number };
export function sizeOfPrompt(
  system: string,
  tools: unknown,
  messages: ModelMessage[],
  model: string,
  last?: Calibration,
) {
  // Opaque provider reasoning tokens are billed independently of their base64 byte length.
  const raw = estimateTokens([
    system,
    tools,
    messages.map((m) =>
      m.role !== "assistant" || typeof m.content === "string"
        ? m
        : { ...m, content: m.content.map((p) => ({ ...p, providerOptions: undefined })) },
    ),
  ]);
  const valid = last?.model === model && last.actual > 0 && last.raw > 0;
  const ratio = valid ? Math.min(2, Math.max(0.25, last.actual / last.raw)) : 1;
  return { raw, estimatedInput: Math.ceil(raw * ratio) };
}

export interface WirePrefix {
  header: string;
  messages: string[];
  timestamp: number;
}
export class WireMonitor {
  private current?: WirePrefix;
  private previous?: WirePrefix;
  private active = false;
  private hasKey = false;
  private bytes = 0;
  begin(previous?: WirePrefix) {
    this.previous = previous;
    this.current = undefined;
    this.active = true;
  }
  observe = (body: string) => {
    if (!this.active) return;
    const data: Row = JSON.parse(body);
    const content = data.messages ?? data.input ?? data.contents;
    if (!Array.isArray(content)) return;
    this.bytes = Buffer.byteLength(body);
    this.hasKey = typeof data.prompt_cache_key === "string";
    const { messages, input, contents, ...header } = data;
    this.current = {
      header: digest(JSON.stringify(header)),
      messages: content.map((x) => digest(JSON.stringify(x))),
      timestamp: Date.now(),
    };
  };
  end() {
    this.active = false;
    const a = this.previous,
      b = this.current;
    if (!b) return;
    let same = 0;
    if (a?.header === b.header)
      while (same < a.messages.length && a.messages[same] === b.messages[same]) same++;
    return {
      prefix: b,
      stats: {
        wireCommon: same,
        wirePrevious: a?.messages.length ?? 0,
        wireKey: this.hasKey,
        wireBytes: this.bytes,
        wireReason: !a
          ? "cold"
          : a.header !== b.header
            ? "settings"
            : same === a.messages.length
              ? "append"
              : "history",
        wireGapMs: a ? Math.max(0, b.timestamp - a.timestamp) : undefined,
      },
    };
  }
}
