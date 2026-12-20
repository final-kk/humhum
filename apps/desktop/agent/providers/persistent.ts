import type { ModelMessage } from "ai";
import { supportsPersistent, type ModelEntry } from "../modelCatalog.ts";

type Item = { type: string; [key: string]: unknown };
export interface PersistentFrame {
  marker: string;
  items: Item[];
}

// Stateless Responses requires the exact output array, including hosted clock calls,
// encrypted reasoning and phase. These items live only for the active turn.
export class PersistentTurn {
  private deadline?: Item;
  private output?: Item[];
  private frames = new Map<string, Item[]>();
  private readonly slug: string;

  constructor(model: ModelEntry) {
    if (!supportsPersistent(model, model.source) || model.spec.reasoning !== "default")
      throw new Error("持续模式需要支持该功能的 OpenAI API 模型，且不能指定固定推理强度。");
    this.slug = model.id.slug;
  }

  messages(frame: { replies: ModelMessage[]; replay?: PersistentFrame }): ModelMessage[] {
    if (!frame.replay) return frame.replies;
    const { marker, items } = frame.replay;
    this.frames.set(marker, items);
    // Only the SDK's request is substituted. Keep portable replies for history and compaction.
    return [{ role: "user", content: marker }, ...frame.replies.filter(m => m.role === "user")];
  }

  wrap(send: typeof fetch): typeof fetch {
    return async (url, init) => {
      if (typeof init?.body !== "string") throw new Error("持续模式缺少 Responses 请求。");
      const data = JSON.parse(init.body);
      if (data.model !== this.slug || !Array.isArray(data.input) || !data.stream || data.store !== false ||
          data.reasoning?.effort != null || data.truncation || data.multi_agent || data.conversation)
        throw new Error("持续模式请求与无状态 Responses 协议不符。");
      if (this.deadline && Date.parse(String(this.deadline.deadline)) <= Date.now())
        throw new Error("本轮持续模式已到期，请发送新消息继续。");
      this.output = undefined;
      const replaced = new Set<string>();
      data.input = data.input.flatMap((item: { role?: string; content?: { text?: string }[] }) => {
        const marker = item.role === "user" && item.content?.length === 1 && item.content[0].text;
        if (!marker || !this.frames.has(marker)) return [item];
        replaced.add(marker);
        return this.frames.get(marker)!;
      });
      if (replaced.size !== this.frames.size) throw new Error("持续模式上下文不完整，已停止本轮。");
      // Compaction may have removed the frame that established the original cutoff.
      if (this.deadline && !data.input.some((i: Item) => i.type === "reasoning_deadline"))
        data.input.push(this.deadline);
      data.reasoning = { ...data.reasoning, experimental: { persistent: { deadline: "24h" } } };
      data.tools = [...(data.tools ?? []), { type: "clock" }];
      data.include = [...new Set([...(data.include ?? []), "reasoning.encrypted_content"])];
      return send(url, { ...init, body: JSON.stringify(data) });
    };
  }

  beginStep() {
    this.frames.clear();
  }

  observe(raw: unknown) {
    const event = raw as { type?: string; response?: { output?: Item[]; incomplete_details?: { reason?: string } } };
    if (event?.type !== "response.completed" && event?.type !== "response.incomplete") return;
    if (event.response?.incomplete_details?.reason === "reasoning_deadline_exceeded")
      throw new Error("本轮持续模式已到期，请发送新消息继续。");
    const output = event.response?.output;
    if (!Array.isArray(output)) throw new Error("持续模式没有返回完整的响应记录。");
    const deadline = output.find(i => i.type === "reasoning_deadline");
    if (deadline) {
      const cutoff = Date.parse(String(deadline.deadline));
      if (!Number.isFinite(cutoff) || (this.deadline && cutoff !== Date.parse(String(this.deadline.deadline))))
        throw new Error("持续模式返回了无效或意外变更的截止时间。");
      this.deadline = deadline;
    }
    if (!this.deadline) throw new Error("服务端未确认持续模式的截止时间。");
    this.output = output;
  }

  private completed() {
    if (!this.output) throw new Error("持续模式缺少完成事件。");
    return this.output;
  }

  verifyCalls(calls: readonly { toolCallId: string; toolName: string }[]) {
    const expected = this.completed().filter(item => item.type === "function_call");
    const byId = new Map(calls.map(call => [call.toolCallId, call.toolName]));
    if (byId.size !== calls.length || expected.length !== calls.length ||
        new Set(expected.map(item => item.call_id)).size !== expected.length ||
        expected.some(item => typeof item.call_id !== "string" || typeof item.name !== "string" ||
          byId.get(item.call_id) !== item.name))
      throw new Error("持续模式的工具调用与完成事件不一致，已停止执行。");
  }

  frame(results: Map<string, unknown>): PersistentFrame {
    const output = this.completed();
    const calls = output.filter(i => i.type === "function_call");
    const replies = calls.map(call => {
      if (typeof call.call_id !== "string" || !results.has(call.call_id))
        throw new Error("持续模式缺少工程工具回执。");
      return { type: "function_call_output", call_id: call.call_id, output: JSON.stringify(results.get(call.call_id)) };
    });
    return { marker: crypto.randomUUID(), items: [...output, ...replies] };
  }
}
