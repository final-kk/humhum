import { createHash } from "node:crypto";

export function streamWatchdog(firstMs = 240_000, idleMs = 120_000) {
  const controller = new AbortController();
  let streaming = false;
  const expire = () => controller.abort(new DOMException(
    streaming ? "模型流长时间没有有效进展。" : "等待模型首次响应超时。", "TimeoutError"));
  let timer = setTimeout(expire, firstMs);
  return {
    signal: controller.signal,
    progress() {
      if (controller.signal.aborted) return;
      streaming = true;
      clearTimeout(timer);
      timer = setTimeout(expire, idleMs);
    },
    close() { clearTimeout(timer); },
  };
}

function fingerprint(value: unknown) {
  return createHash("sha256").update(JSON.stringify(value) ?? "").digest("hex").slice(0, 16);
}

// Hash the final wire representation. No request bodies, HTTP headers or API keys
// are attached to diagnostics. Common bytes are an upper bound, not billable tokens.
export function prefixDiagnostics() {
  let prior: { system: string; tools: string; messages: string[] } | undefined;
  return (body: string) => {
    const data = JSON.parse(body);
    const list = data.input ?? data.messages ?? data.contents;
    if (!Array.isArray(list)) return undefined;
    const tools = fingerprint(data.tools);
    const system = fingerprint([data.instructions, data.system, data.systemInstruction]);
    const messages = list.map(fingerprint);
    let count = 0;
    let bytes = 0;
    if (prior && prior.tools === tools && prior.system === system) {
      while (count < messages.length && prior.messages[count] === messages[count]) {
        bytes += Buffer.byteLength(JSON.stringify(list[count++]));
      }
    }
    prior = { tools, system, messages };
    return { tools, system, prefixMessages: count, messages: messages.length, prefixBytes: bytes,
      requestBytes: Buffer.byteLength(body), cacheKey: fingerprint(data.prompt_cache_key) };
  };
}
