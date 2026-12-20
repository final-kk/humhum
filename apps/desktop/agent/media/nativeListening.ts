import type { ModelMessage, UserModelMessage } from "ai";
import type { Snapshot } from "../protocol.ts";
import type { Row } from "../runtime/receipts/data.ts";
import { estimateTokens } from "../runtime/context/tokens.ts";
import { MAX_REQUEST_BYTES, requireInlineEndpoint, sampleLabel, type Hearing, type ListenInput } from "./listen.ts";

export interface QueuedListening {
  callId: string;
  windows: Hearing[];
  receipt?: string;
  ordinal?: number;
  input: ListenInput;
  snapshot: Snapshot;
}

// Only the active step owns the media. Neither serialized tool receipts nor the
// portable conversation contain model request bytes or transport placeholders.
export class NativeListening {
  readonly entries: QueuedListening[] = [];
  readonly marker = crypto.randomUUID();
  bytes = 0;
  tokens = 0;
  delivered = false;

  queue(callId: string, input: ListenInput, snapshot: Snapshot): QueuedListening {
    if (!input.samples.length) throw Error("没有可供听辨的片段。");
    let bytes = Buffer.byteLength(JSON.stringify(input.query)) + 512;
    let tokens = estimateTokens(input.query) + 64;
    const windows = input.samples.map(({ wav, ...sample }): Hearing => {
      const label = sampleLabel(sample);
      bytes += wav.length + Buffer.byteLength(JSON.stringify(label)) + 128;
      // Reserve audio by duration, not the size of its base64 representation.
      tokens += estimateTokens(label) + Math.ceil(32 * Math.max(1, (sample.end ?? 0) - (sample.start ?? 0)));
      return { ...sample, question: input.query.slice(0, 500), transcription: input.transcription,
        batch: 1, total: 1, status: "queued" };
    });
    if (this.bytes + bytes > MAX_REQUEST_BYTES - 40_000)
      throw Error("本步原生听辨音频超出预算。请在下一步缩短窗口后重试，比较组需同时缩短所有样本。");
    this.bytes += bytes;
    this.tokens += tokens;
    const entry = { callId, snapshot, input, windows };
    this.entries.push(entry);
    return entry;
  }

  // Concurrent approvals and disk reads can finish out of order.
  order(callIds: string[]) {
    this.entries.sort((a, b) => callIds.indexOf(a.callId) - callIds.indexOf(b.callId)
      || (a.ordinal ?? 0) - (b.ordinal ?? 0));
  }

  private *parts(entry: QueuedListening) {
    yield { type: "text" as const, text: JSON.stringify({
      humhum_host: "listen", receipt_id: entry.receipt, query: entry.input.query,
    }) };
    for (const sample of entry.input.samples) {
      yield { type: "text" as const, text: sampleLabel(sample) };
      yield { type: "file" as const, mediaType: "audio/wav", data: sample.wav };
    }
  }

  message(responses: boolean): ModelMessage {
    if (responses) return { role: "user", content: this.marker };
    const content: UserModelMessage["content"] = this.entries.flatMap(entry => [...this.parts(entry)]);
    return { role: "user", content };
  }

  // The installed Responses SDK would encode WAV as input_file. Expand only
  // host-created markers, after persistent playback restores function calls.
  inject(input: Row[]) {
    const index = input.findIndex(item => item.role === "user" && item.content?.length === 1 &&
      item.content[0].text === this.marker);
    if (index < 0) throw Error("原生听辨上下文缺失。");
    const outputs = new Map<string, Row>();
    for (let i = index - 1; i >= 0 && input[i].role !== "assistant" && input[i].type !== "function_call"; i--) {
      const item = input[i];
      if (item.type === "function_call_output") outputs.set(item.call_id, item);
    }
    const fallback: Row[] = [];
    for (const entry of this.entries) {
      const parts = [...this.parts(entry)].map(part => part.type === "text"
        ? { type: "input_text", text: part.text }
        : { type: "input_audio", audio_url: "data:audio/wav;base64," + part.data });
      const output = outputs.get(entry.callId);
      if (output) {
        if (typeof output.output === "string")
          output.output = [{ type: "input_text", text: output.output }];
        output.output.push(...parts);
      } else {
        // A mode switch converts earlier tool exchanges to portable messages.
        fallback.push(...parts);
      }
    }
    input.splice(index, 1, ...(fallback.length ? [{ role: "user", content: fallback }] : []));
  }
}

export function nativeAudioFetch(
  send: typeof fetch, protocol: string, audio: () => NativeListening[], withoutAudio = send,
): typeof fetch {
  return async (url, init) => {
    const frames = audio();
    if (!frames.length) return withoutAudio(url, init);
    requireInlineEndpoint(url, protocol, true);
    if (protocol === "gemini") return send(url, init);
    if (typeof init?.body !== "string") throw Error("原生听辨需要 Responses 请求。");
    const body = JSON.parse(init.body);
    if (!Array.isArray(body.input) || !body.stream) throw Error("原生听辨只能随主模型请求发送。");
    for (const frame of frames) frame.inject(body.input);
    return send(url, { ...init, body: JSON.stringify(body) });
  };
}
