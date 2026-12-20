import { createDeepSeek } from "@ai-sdk/deepseek";
import { createAnthropic } from "@ai-sdk/anthropic";
import { createOpenAICompatible } from "@ai-sdk/openai-compatible";
import { createOpenAI } from "@ai-sdk/openai";
import { createGoogleGenerativeAI } from "@ai-sdk/google";
import { generateText, isStepCount, tool, jsonSchema, type UserModelMessage } from "ai";
import { Agent, EnvHttpProxyAgent, ProxyAgent, fetch as undiciFetch } from "undici";
import { isIP } from "node:net";
import { withModelRetries, registerSecret } from "../runtime/recovery/modelRequests.ts";
import type { Network } from "../protocol.ts";
import { effort, endpoints, requestBudget, type Connection, type ModelEntry } from "../modelCatalog.ts";
import { accessToken } from "./subscription.ts";
import { completedResponse, subscriptionRequest } from "./subscriptionResponses.ts";

export function networkFetch(settings: Network): typeof fetch {
  const bypass = settings.noProxy.split(/[\s,;]+/).filter(Boolean);
  const direct = new Agent({ connectTimeout: 30_000 });
  const proxy =
    settings.proxyMode === "system"
      ? new EnvHttpProxyAgent()
      : settings.proxyMode === "direct"
        ? direct
        : new ProxyAgent(settings.proxyUrl);
  return async (input, init) => {
    const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
    const dispatcher = isLoopback(url.hostname) || bypass.some((entry) => matchesHost(url.hostname, entry))
      ? direct : proxy;
    return undiciFetch(input as Parameters<typeof undiciFetch>[0], {
      ...(init as Parameters<typeof undiciFetch>[1]),
      dispatcher,
      redirect: "error",
    }) as unknown as Response;
  };
}

export function makeTransport(settings: Network, entry: Connection | ModelEntry, send = networkFetch(settings), onRequest?: (body: string) => void) {
  const origin = new URL(entry.baseUrl);
  if ((origin.protocol !== "https:" && !(origin.protocol === "http:" && isLoopback(origin.hostname)))
      || origin.username || origin.password || origin.search || origin.hash) throw new Error("模型接入地址无效。");
  const baseUrl = origin.href.replace(/\/$/, "");
  if (entry.source !== "custom" && (endpoints[entry.source] !== baseUrl || entry.provider !== (entry.source === "chatgpt" ? "openai" : entry.source))) throw new Error("接入地址与来源不一致。");
  const subscribed = entry.source === "chatgpt";
  if (subscribed && (!entry.oauthDirectory || entry.apiKey)) throw new Error("订阅认证配置无效。");
  if (!subscribed && !entry.apiKey && entry.source !== "custom") throw new Error("缺少 API Key。");
  const apiKey = registerSecret(entry.apiKey ?? "");
  const fetch: typeof globalThis.fetch = async (input, init) => {
    const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
    if (url.origin !== origin.origin || !url.href.startsWith(baseUrl + "/") || url.username || url.password) throw new Error("模型请求目的地与所配置的地址不一致。");
    const headers = new Headers(init?.headers);
    headers.delete("authorization");
    headers.delete("x-goog-api-key");
    headers.delete("x-api-key");
    if (entry.provider === "anthropic" && !headers.has("anthropic-version")) headers.set("anthropic-version", "2023-06-01");
    if (apiKey) {
      if (entry.provider === "google") headers.set("x-goog-api-key", apiKey);
      else if (entry.provider === "anthropic") headers.set("x-api-key", apiKey);
      else headers.set("authorization", "Bearer " + apiKey);
    }
    let body = init?.body;
    let streaming = false;
    if (typeof body === "string" && "spec" in entry && entry.spec.context) {
      const data = JSON.parse(body);
      const mapped = effort(entry.spec);
      if (mapped !== undefined) {
        // Apply user-defined values after SDK validation, including levels added upstream.
        if (entry.spec.protocol === "responses") data.reasoning = { ...data.reasoning, effort: mapped };
        if (entry.spec.protocol === "chat" || entry.spec.protocol === "deepseek") data.reasoning_effort = mapped;
        if (entry.spec.protocol === "anthropic") data.output_config = { ...data.output_config, effort: mapped };
        if (entry.spec.protocol === "gemini") {
          data.generationConfig ??= {};
          data.generationConfig.thinkingConfig = { includeThoughts: true, ...(typeof mapped === "number" ? { thinkingBudget: mapped } : { thinkingLevel: mapped }) };
        }
      }
      streaming = data.stream === true;
      body = subscribed ? subscriptionRequest(data) : JSON.stringify(data);
    }
    if (typeof body === "string" && !url.pathname.endsWith("/input_tokens")) onRequest?.(body);
    const dispatch = () => send(url, { ...init, body, headers });
    if (!subscribed) return dispatch();
    const catalog = url.pathname === "/v1/models" && !body;
    if (!catalog && (url.pathname !== "/v1/responses" || typeof body !== "string")) throw new Error("订阅请求超出支持范围。");
    const token = await accessToken(entry.oauthDirectory!, send);
    headers.set("authorization", "Bearer " + token);
    let reply = await dispatch();
    if (reply.status === 401) {
      await reply.body?.cancel();
      headers.set("authorization", "Bearer " + await accessToken(entry.oauthDirectory!, send, token));
      reply = await dispatch();
    }
    return catalog || streaming ? reply : completedResponse(reply);
  };
  return { fetch, apiKey, baseUrl };
}

function isLoopback(host: string) {
  return host === "localhost" || host === "[::1]" || (isIP(host) === 4 && host.startsWith("127."));
}

export function matchesHost(host: string, entry: string) {
  if (entry.toLowerCase() === "<local>") return !host.includes(".") && !host.includes(":");
  const suffix = entry.replace(/^\*?\./, "").toLowerCase();
  return entry === "*" || host === suffix || ((entry.startsWith(".") || entry.startsWith("*.")) && host.endsWith(`.${suffix}`));
}

export function aiModel(transport: ReturnType<typeof makeTransport>, entry: ModelEntry) {
  const options = { baseURL: transport.baseUrl, apiKey: transport.apiKey || "unauthenticated", fetch: transport.fetch };
  if (entry.spec.protocol === "gemini") return createGoogleGenerativeAI(options)(entry.id.slug);
  if (entry.spec.protocol === "deepseek") return createDeepSeek(options)(entry.id.slug);
  if (entry.spec.protocol === "anthropic") return createAnthropic(options)(entry.id.slug);
  if (entry.spec.protocol === "chat") return createOpenAICompatible({ ...options, name: "openai-compatible" })(entry.id.slug);
  if (entry.spec.protocol === "responses") return createOpenAI(options).responses(entry.id.slug);
  throw new Error("此模型协议不支持对话。");
}

export function checkOpenAIContext(transport: ReturnType<typeof makeTransport>, inputBudget: number) {
  let overflow: number | undefined;
  const checked: typeof fetch = async (input, init) => {
    const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
    if (url.pathname.endsWith("/responses") && typeof init?.body === "string" && init.body.length >= 110_000) {
      const { model, input: messages, instructions, tools, tool_choice, parallel_tool_calls, text, reasoning } = JSON.parse(init.body);
      const result = await transport.fetch(`${transport.baseUrl}/responses/input_tokens`, {
        method: "POST", headers: { "content-type": "application/json", Authorization: `Bearer ${transport.apiKey}` },
        body: JSON.stringify({ model, input: messages, instructions, tools, tool_choice, parallel_tool_calls, text, reasoning }),
        signal: init.signal,
      });
      if (result.ok) {
        const { input_tokens: count } = await result.json() as { input_tokens?: number };
        if (typeof count === "number" && count > inputBudget) {
          overflow = count;
          return new Response(JSON.stringify({ error: { message: "本步输入超过所选上下文预算。" } }), {
            status: 400, headers: { "content-type": "application/json" },
          });
        }
      } else if (result.status !== 404 && result.status !== 405 && result.status !== 501) {
        return result;
      }
    }
    return transport.fetch(input, init);
  };
  return { transport: { ...transport, fetch: checked }, takeOverflow: () => {
    const current = overflow;
    overflow = undefined;
    return current;
  } };
}

export function rejectsContext(error: unknown) {
  const value = error as { statusCode?: number; message?: string; responseBody?: string } | null;
  if (!value || (value.statusCode !== 400 && value.statusCode !== 413)) return false;
  if (value.responseBody && /"code"\s*:\s*"context_length_exceeded"/.test(value.responseBody)) return true;
  return /(?:input|prompt)\b[^.\n]*(?:(?:exceeds?|exceeded)[^.\n]*(?:context window|maximum input)|maximum context length)/i.test(value.message ?? "");
}

export function aiOptions(entry: ModelEntry, cacheKey?: string): NonNullable<Parameters<typeof generateText>[0]["providerOptions"]> {
  if (entry.provider === "google") return { google: {} };
  if (entry.provider !== "openai") return {};
  return { openai: { store: false, ...(entry.source !== "custom" && { reasoningSummary: "auto", include: ["reasoning.encrypted_content"] }),
    parallelToolCalls: true, strictJsonSchema: false, ...(cacheKey ? { promptCacheKey: cacheKey } : {}) } };
}

const probeImage = "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAABHNCSVQICAgIfAhkiAAAAAFzUkdCAK7OHOkAAAAvSURBVFiF7c4xAQAwDIAwNv+eWxl9ggHyaqbD/uUcAAAAAAAAAAAAAAAAAACgagEu5QI++fX9iQAAAABJRU5ErkJggg==";

export async function probeModel(model: ReturnType<typeof aiModel>, entry: ModelEntry, verifyImage = false) {
  const content: UserModelMessage["content"] = verifyImage
    ? [{ type: "text", text: "Call the probe tool with ok=true if the attached image is blue, and ok=false otherwise." },
      { type: "file", mediaType: "image/png", data: Buffer.from(probeImage, "base64") }]
    : "Call the probe tool with ok=true.";
  const messages: UserModelMessage[] = [{ role: "user", content }];
  const reply = await withModelRetries(() => generateText({
    model,
    messages,
    toolChoice: entry.provider === "deepseek" ? "auto" : { type: "tool", toolName: "probe" },
    tools: { probe: tool({ inputSchema: jsonSchema({
      type: "object", properties: { ok: { type: "boolean" } }, required: ["ok"], additionalProperties: false,
    }) }) },
    stopWhen: isStepCount(1),
    maxRetries: 0,
    maxOutputTokens: Math.min(2048, requestBudget(entry).output),
    abortSignal: AbortSignal.timeout(45_000),
    providerOptions: aiOptions(entry),
  }));
  if (!reply.toolCalls.some((call) => call.toolName === "probe" && (call.input as { ok?: boolean }).ok === true)) {
    throw new Error("模型未通过函数调用测试。");
  }
  if (entry.source === "chatgpt") {
    const call = reply.toolCalls[0];
    const proof = crypto.randomUUID();
    const confirmation = await generateText({
      model, messages: [...messages, ...reply.response.messages, {
        role: "tool", content: [{ type: "tool-result", toolName: call.toolName, toolCallId: call.toolCallId,
          output: { type: "text", value: "Return this value verbatim: " + proof } }],
      }], maxRetries: 0, abortSignal: AbortSignal.timeout(45_000), providerOptions: aiOptions(entry),
    });
    if (!confirmation.text.includes(proof)) throw new Error("订阅工具调用结果回传校验失败。");
  }
}
