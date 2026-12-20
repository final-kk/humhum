import { setTimeout as wait } from "node:timers/promises";
import { StreamProviderError } from "ai";

export const MAX_MODEL_RETRIES = 3;

type ModelError = {
  name?: string;
  message?: string;
  statusCode?: number;
  responseBody?: string;
  responseHeaders?: Record<string, string>;
  isRetryable?: boolean;
  code?: string;
  status?: unknown;
  details?: unknown;
  cause?: unknown;
};

function modelError(error: unknown): ModelError {
  return typeof error === "object" && error !== null ? error as ModelError : {};
}

function providerStatus(value: ModelError): ModelError {
  if (!value.responseBody || value.responseBody.length > 32_768) return {};
  try {
    const body = JSON.parse(value.responseBody);
    if (value.statusCode !== undefined && value.statusCode >= 200 && value.statusCode < 300)
      return modelError(Array.isArray(body) ? body[0]?.error : body?.error);
    return modelError(Array.isArray(body) ? body[0]?.error : body?.error ?? body);
  } catch {
    return {};
  }
}

export function isInvalidStreamArgument(error: unknown) {
  return StreamProviderError.isInstance(error) && error.statusCode === 400 && error.type === "INVALID_ARGUMENT"
    && error.message === "Request contains an invalid argument.";
}

const transientCodes = new Set(["ECONNRESET", "ECONNREFUSED", "EPIPE", "ETIMEDOUT", "EAI_AGAIN",
  "UND_ERR_CONNECT_TIMEOUT", "UND_ERR_HEADERS_TIMEOUT", "UND_ERR_BODY_TIMEOUT", "UND_ERR_SOCKET"]);

// A streaming response can fail long after the HTTP headers arrived. Examine
// typed causes only, since validation errors often embed model output.
function responseFailure(value: ModelError) {
  if (value.statusCode === undefined || value.statusCode < 200 || value.statusCode >= 300) return;
  const seen = new Set<ModelError>();
  for (let part = value; !seen.has(part); part = modelError(part.cause)) {
    seen.add(part);
    if (part.name === "AbortError") return { title: "模型响应已取消" };
    if (part.name === "AI_JSONParseError" || part.name === "AI_TypeValidationError" || part.name === "SyntaxError")
      return { title: "模型响应格式无效" };
    if (part.name === "TimeoutError") return { title: "模型响应超时", code: "TimeoutError", retry: true };
    if (part.code && transientCodes.has(part.code)) return { title: "模型响应中断", code: part.code, retry: true };
    if (!part.cause) break;
  }
  return { title: "模型响应处理失败" };
}

function retryable(error: unknown): boolean {
  const value = modelError(error);
  const failure = responseFailure(value);
  if (failure) return failure.retry === true;
  if (value.statusCode !== undefined)
    return [408, 425, 429, 500, 502, 503, 504].includes(value.statusCode);
  if (value.name === "TimeoutError" || value.code && transientCodes.has(value.code) || value.isRetryable === true) return true;
  return value.cause !== undefined && value.cause !== error && retryable(value.cause);
}

function retryDelay(error: unknown, retry: number) {
  const value = modelError(error);
  const after = value.responseHeaders?.["retry-after"];
  if (after?.trim()) {
    const seconds = Number(after);
    const milliseconds = Number.isFinite(seconds) ? seconds * 1000 : Date.parse(after) - Date.now();
    if (Number.isFinite(milliseconds) && milliseconds >= 0) return milliseconds;
  }
  if (value.statusCode === 429) {
    const { details } = providerStatus(value);
    const info = Array.isArray(details) && details.find(item => item?.["@type"] === "type.googleapis.com/google.rpc.RetryInfo");
    const delay = info && info.retryDelay;
    if (typeof delay === "string" && /^\d+(?:\.\d{1,9})?s$/.test(delay)) {
      return Math.ceil(parseFloat(delay) * 1000);
    }
  }
  return 350 * 2 ** (retry - 1) * (0.75 + Math.random() * 0.5);
}

export async function withModelRetries<T>(
  attempt: () => Promise<T>,
  onRetry: (retry: number, error: unknown, delay: number) => void = () => {},
  pause: (milliseconds: number) => Promise<unknown> = wait,
  retryLimit = MAX_MODEL_RETRIES,
): Promise<T> {
  for (let retries = 0; ; retries++) {
    try {
      return await attempt();
    } catch (error) {
      if (retries >= retryLimit || !retryable(error)) throw error;
      const delay = retryDelay(error, retries + 1);
      if (delay > 240_000) throw error;
      onRetry(retries + 1, error, delay);
      await pause(delay);
    }
  }
}

const secrets = new Set<string>();
export function registerSecret(value: string) {
  if (value) secrets.add(value);
  return value;
}

export function describeError(error: unknown, maxLength = 400) {
  const value = modelError(error);
  const failure = responseFailure(value);
  const headers = value.responseHeaders;
  const requestId = headers?.["x-request-id"] ?? headers?.["x-goog-request-id"] ?? headers?.["request-id"];
  let detail = value.message ?? String(error);
  let providerCode = value.code ?? modelError(value.cause).code;
  if (StreamProviderError.isInstance(error)) {
    providerCode = error.type ?? providerCode;
  } else if (value.statusCode) {
    const provider = providerStatus(value);
    detail = typeof provider.message === "string" ? provider.message : "";
    const identifier = typeof provider.code === "string" ? provider.code : provider.status;
    if (typeof identifier === "string" && /^[a-z0-9_.-]{1,80}$/i.test(identifier)) providerCode = identifier;
    providerCode = failure?.code ?? providerCode;
  }
  const redacted = [...secrets]
    .reduce<string>((message, key) => key ? message.replaceAll(key, "[密钥已隐去]") : message, detail)
    .replace(/\b(?:bearer\s+|(?:api[_ -]?key|authorization)\s*[:=]\s*)[\w.\-/+=]{8,}/gi, "[凭据已隐去]")
    .replace(/([?&](?:key|token|signature|api_key)=)[^\s&#]+/gi, "$1[已隐去]")
    .replace(/[a-zA-Z0-9+/=]{120,}/g, "[数据已隐去]");
  const status = value.statusCode ? `${failure?.title ?? "模型请求失败"}（HTTP ${value.statusCode}）` : "";
  const code = typeof providerCode === "string" && /^[a-z0-9_.-]{1,80}$/i.test(providerCode) ? providerCode : "";
  const id = typeof requestId === "string" && /^[a-z0-9_.:-]{1,120}$/i.test(requestId) ? `请求 ID ${requestId}` : "";
  return [status, code, redacted.slice(0, maxLength), id].filter(Boolean).join(" · ");
}
