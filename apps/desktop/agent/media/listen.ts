import { createHash } from "node:crypto";
import { setTimeout as wait } from "node:timers/promises";
import { generateText, type UserModelMessage } from "ai";
import { requireModel, requestBudget } from "../modelCatalog.ts";
import { describeError, MAX_MODEL_RETRIES, withModelRetries } from "../runtime/recovery/modelRequests.ts";
import { aiModel, aiOptions, makeTransport } from "../providers/transport.ts";
import type { AgentSettings } from "../protocol.ts";

export const MAX_REQUEST_BYTES = 19_000_000;

// Listening approval covers inline inference only, never a Files API upload.
export function requireInlineEndpoint(input: Parameters<typeof fetch>[0], protocol: string, streaming: boolean) {
  const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
  const suffix = protocol === "responses" ? "/responses" : streaming ? ":streamGenerateContent" : ":generateContent";
  if (!url.pathname.endsWith(suffix)) throw Error("听辨只允许将音频内联发送至模型推理接口。");
}

export interface ListenInput {
  comparison?:boolean;
  transcription?:boolean;
  query: string;
  samples: (ListeningWindow & { wav: string })[];
}

const system = [
  "根据附带的音频回答用户的问题。每段音频以紧邻的片段编号为准。",
  "比较时用编号指代片段，报告时间时以该片段起点为零。",
  "只在明确标有 isSongEnd=true 的窗口判断整曲结尾。中间窗口前后人为截取，忽略边界造成的切断感。给出片段内时间与置信度，无法确定时说明原因。",
].join("\n");

const retryAfter = new WeakMap<AgentSettings,number>();
export function connectionRetry(settings:AgentSettings) {
  let consecutive=0;
  return (error:unknown)=>{
    let current:any=error;
    const seen=new Set();
    while(current && !seen.has(current)){
      seen.add(current);
      if(["UND_ERR_CONNECT_TIMEOUT","ECONNREFUSED","EAI_AGAIN"].includes(current.code)){
        if(++consecutive>=2) {
          retryAfter.set(settings,Date.now()+30000);
          throw Error("听辨服务连续两次无法连接（"+current.code+"），30 秒后可重试。保留已听区间，未完成部分仍待听辨。");
        }
        return;
      }
      current=current.cause;
    }
    consecutive=0;
  };
}
export function listenModel(settings: AgentSettings) {
  const delay=(retryAfter.get(settings)??0)-Date.now();
  if(delay>0) throw Error("听辨服务连接失败，请在 "+Math.ceil(delay/1000)+" 秒后重试。");
  return requireModel(settings.listen, "listen");
}

export interface ListeningWindow {
  liveProject?:boolean;
  index: number;
  inputLufs?:number; targetLufs?:number; matchGainDb?:number;
  id?: string;
  label?: string;
  boundary?: { isSongStart:boolean; isSongEnd:boolean; projectStartSeconds:number;projectEndSeconds:number;projectDurationSeconds:number };
  start?: number;
  end?: number;
  range?: { start_beat: number; end_beat: number };
}
export type Hearing = ListeningWindow & { question?:string;transcription?:boolean; batch: number; total: number; status: "queued" | "heard" | "cached" | "failed" };
export function sampleLabel(sample: ListeningWindow) {
  return "片段 " + sample.index + (sample.label ? " · " + sample.label : "") +
    (sample.boundary ? " · " + JSON.stringify(sample.boundary) : "");
}
// Settings are scoped to the active run. Keep text only, never the base64 audio.
const partial = new WeakMap<AgentSettings, Map<string, string>>();
const listeners = new WeakMap<AgentSettings, ReturnType<typeof listeningPool>>();
export function listeningPool() {
  let running = 0;
  const waiting: (() => void)[] = [];
  return async (send: () => Promise<string>) => {
    if (running >= 3) await new Promise<void>((resolve) => waiting.push(resolve));
    else running++;
    try {
      return await send();
    } finally {
      const next = waiting.shift();
      if (next) next();
      else running--;
    }
  };
}
export interface ListeningCache {
  scope:string;
  read(key:string):string|undefined;
  write(key:string,text:string):Promise<void>;
}
export function listenTransport(
  settings: AgentSettings,
  input: ListenInput,
  onRetry: (message: string) => void,
  record?: (item: Hearing) => void,
  saved?: ListeningCache,
) {
  let cache = partial.get(settings);
  if (!cache) partial.set(settings, (cache = new Map()));
  let pool = listeners.get(settings);
  if (!pool) listeners.set(settings, (pool = listeningPool()));
  return runBatches(
    input,
    cache,
    onRetry,
    (batch) => pool(() => listenBatch(settings, batch, onRetry)),
    record,MAX_REQUEST_BYTES,saved,
  );
}
export class InterruptedListening extends Error {
  completed: string[];
  constructor(errors: string[], completed: string[]) {
    super(errors.join("\n"));
    this.completed = completed;
  }
}

export async function runBatches(
  input: ListenInput,
  cache: Map<string, string>,
  progress: (message: string) => void,
  send: (b: ListenInput) => Promise<string>,
  record?: (item: Hearing) => void,
  limit = MAX_REQUEST_BYTES,
  saved?: ListeningCache,
) {
  const batches: ListenInput["samples"][] = [];
  const budget = limit - 40000 - Buffer.byteLength(JSON.stringify(input.query));
  let size = 0;
  for (const sample of input.samples) {
    const bytes = sample.wav.length + Buffer.byteLength(JSON.stringify(sample.label ?? "")) + 512;
    if (bytes > budget) throw Error("听辨区间或问题过长，请缩短选区或问题。");
    if (!batches.length || size + bytes > budget) {
      batches.push([]);
      size = 0;
    }
    batches.at(-1)!.push(sample);
    size += bytes;
  }
  if (!batches.length) throw Error("没有可供听辨的片段。");
  if(input.comparison && batches.length!==1) throw Error("比较组无法在同一次请求中听完。请保留所有候选，统一缩短试听窗口后重试。");
  const observations: string[] = [];
  const failures: string[] = [];
  const keys: string[] = [];
  const query =
    input.query + (batches.length > 1 ? "\n仅判断本批所附区间，时间标注使用原片段秒数。勿推断未听到的部分。" : "");
  for (const [i, samples] of batches.entries()) {
    const names = samples.map((s) => s.label ?? String(s.index)).join(", ");
    const batch = i + 1,
      total = batches.length;
    const report = (status: Hearing["status"]) =>
      samples.forEach(({ wav, ...window }) => record?.({ ...window, batch, total, status,question:input.query.slice(0,500),transcription:input.transcription }));
    const digest = createHash("sha256").update(JSON.stringify([saved?.scope,query,input.comparison,input.transcription]));
    for (const { wav, ...meta } of samples) digest.update(JSON.stringify(meta)).update(wav);
    const key = digest.digest("hex");
    keys.push(key);
    let text = cache.get(key)??saved?.read(key);
    progress((text ? "复用已听区间 " : "正在听辨 ") + batch + "/" + total + " · " + names);
    if (text) report("cached");
    else {
      try {
        text = await send({ query, samples });
      } catch (e) {
        report("failed");
        failures.push("听辨第 " + batch + "/" + total + " 批失败 · " + names + " · " + describeError(e));
        // Comparison groups never split. Independent later windows still have value.
        continue;
      }
      report("heard");
      if (cache.size >= 32) cache.delete(cache.keys().next().value!);
      cache.set(key, text);
      await saved?.write(key,text);
    }
    observations.push(total === 1 ? text : names + "\n" + text);
  }
  if (failures.length) throw new InterruptedListening(failures, observations);
  for (const key of keys) cache.delete(key);
  return observations.join("\n\n");
}

import {measureCalls} from "../runtime/telemetry/services.ts";
async function listenBatch(settings: AgentSettings, input: ListenInput, onRetry: (message: string) => void) {
  const entry = listenModel(settings);
  const measure=measureCalls("listen",entry);
  const transport = makeTransport(settings, entry);
  const bounds = requestBudget(entry);
  const signal = AbortSignal.timeout(180_000);
  const checkConnection = connectionRetry(settings);
  const retryNotice = (retry: number, error: unknown) => {
    checkConnection(error);
    onRetry("正在重试听辨（" + retry + "/" + MAX_MODEL_RETRIES + "） · " + describeError(error));
  };
  const pause = (milliseconds: number) => wait(milliseconds, undefined, { signal });
  if (entry.spec.protocol === "responses") {
    const body = JSON.stringify({
      model: entry.id.slug,
      store: false,
      instructions: system,
      input: [
        {
          role: "user",
          content: [
            { type: "input_text", text: input.query },
            ...input.samples.flatMap((sample) => [
              { type: "input_text", text: sampleLabel(sample) },
              { type: "input_audio", audio_url: "data:audio/wav;base64," + sample.wav },
            ]),
          ],
        },
      ],
      max_output_tokens: bounds.output,
    });
    if (Buffer.byteLength(body) > MAX_REQUEST_BYTES) throw new Error("试听请求超过 19 MB，请缩短区间或减少片段。");
    return withModelRetries(
      () => measure(async capture=>{
        const result = await transport.fetch(transport.baseUrl + "/responses", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body,
          signal,
        });
        if (!result.ok) throw Object.assign(new Error("听辨失败"), { statusCode: result.status });
        const data = (await result.json()) as {
          usage?:{input_tokens?:number;output_tokens?:number;input_tokens_details?:{cached_tokens?:number}};
          output: { type: string; content?: { type: string; text?: string }[] }[];
        };
        capture({inputTokens:data.usage?.input_tokens,outputTokens:data.usage?.output_tokens,inputTokenDetails:{cacheReadTokens:data.usage?.input_tokens_details?.cached_tokens}});
        const text = data.output
          ?.filter((item) => item.type === "message")
          .flatMap((item) => item.content ?? [])
          .filter((part) => part.type === "output_text")
          .map((part) => part.text)
          .join("\n")
          .trim();
        if (!text) throw new Error("听辨回复为空。");
        return text;
      }),
      retryNotice,
      pause,
    );
  }
  const model = aiModel(
    {
      ...transport,
      fetch(url, init) {
        requireInlineEndpoint(url, entry.spec.protocol, false);
        if (typeof init?.body !== "string" || Buffer.byteLength(init.body) > MAX_REQUEST_BYTES) {
          throw new Error("试听请求超过 19 MB，请缩短区间或减少片段。");
        }
        return transport.fetch(url, init);
      },
    },
    entry,
  );

  const content: UserModelMessage["content"] = [{ type: "text", text: input.query }];
  for (const sample of input.samples) {
    content.push(
      { type: "text", text: sampleLabel(sample) },
      { type: "file", data: Buffer.from(sample.wav, "base64"), mediaType: "audio/wav" },
    );
  }
  let retriedEmpty = false;
  return withModelRetries(
    () => measure(async capture=>{
      const reply = await generateText({
        model,
        system,
        messages: [{ role: "user", content }],
        providerOptions: aiOptions(entry),
        maxRetries: 0,
        maxOutputTokens: bounds.output,
        abortSignal: signal,
      });
      capture(reply.totalUsage);
      const text = reply.text.trim();
      if (text) return text;
      const retry = !retriedEmpty;
      retriedEmpty = true;
      throw Object.assign(new Error("听辨模型回复为空。"), { isRetryable: retry });
    }),
    retryNotice,
    pause,
  );
}
