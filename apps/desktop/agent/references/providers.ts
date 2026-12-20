import { setTimeout as delay } from "node:timers/promises";
import type { SearchProvider } from "../modelCatalog.ts";
import { registerSecret } from "../runtime/recovery/modelRequests.ts";
import { publicUrl, type PublicItem } from "./publicWeb.ts";
import type { SearchBackend, SearchRequest, SearchResult } from "./search.ts";

type Row = Record<string, unknown>;
function field(row: Row, name: string) {
  const value = row[name];
  return typeof value === "string" ? value.trim() : "";
}
function rows(data: Row): Row[] {
  if (!Array.isArray(data.results) || data.results.some((item) => !item || typeof item !== "object")) {
    throw new Error("供应商未返回有效的 results 列表。");
  }
  return data.results;
}

export function limiter(max: number) {
  const waiting: (() => void)[] = [];
  let free = max;
  return async <T>(job: () => Promise<T>) => {
    if (free) free--;
    else await new Promise<void>((resolve) => waiting.push(resolve));
    try {
      return await job();
    } finally {
      const next = waiting.shift();
      if (next) next();
      else free++;
    }
  };
}

async function decode(response: Response): Promise<Row> {
  if (!response.body) throw new Error("供应商响应为空。");
  const chunks: Uint8Array[] = [];
  let size = 0;
  for await (const chunk of response.body as unknown as AsyncIterable<Uint8Array>) {
    size += chunk.length;
    if (size > 16 * 1024 * 1024) throw new Error("资料响应超过 16 MiB，请减少结果数。");
    chunks.push(chunk);
  }
  try {
    const data = JSON.parse(Buffer.concat(chunks).toString());
    if (data && typeof data === "object" && !Array.isArray(data)) return data;
  } catch {
    /* Don't include provider response bodies in errors. */
  }
  throw new Error("供应商未返回 JSON 对象。");
}

export function externalProvider(
  p: SearchProvider,
  credential: string | null | undefined,
  send: typeof fetch,
): SearchBackend {
  const key = registerSecret(credential?.trim() ?? "");
  const run = limiter(p.concurrency);
  const base = p.baseUrl.replace(/\/+$/, "");
  const { kind } = p;
  const request = (path: string, params: Row) =>
    run(async () => {
      if (!key && kind !== "searxng") throw new Error("搜索服务缺少 API Key。");
      if (p.credentialId && (kind !== "deepseek" || base !== "https://api.deepseek.com"))
        throw new Error("凭据与端点不匹配。");
      const headers: Record<string, string> = { accept: "application/json" };
      if (key) {
        if (kind === "exa") headers["x-api-key"] = key;
        else headers.authorization = "Bearer " + key;
      }
      const get = kind === "searxng";
      if (!get) headers["content-type"] = "application/json";
      const url = base + path + (get ? "?" + new URLSearchParams(params as Record<string, string>) : "");
      const signal = AbortSignal.timeout(p.timeoutMs);
      for (let attempt = 0; ; attempt++) {
        const response = await send(url, {
          method: get ? "GET" : "POST",
          headers,
          signal,
          redirect: "error",
          ...(!get && { body: JSON.stringify(params) }),
        });
        if (response.ok) return decode(response);
        await response.body?.cancel();
        const status = response.status;
        const seconds = Number(response.headers.get("retry-after") ?? "1");
        if (attempt === 0 && (status === 408 || status === 429 || status >= 500) && seconds >= 0 && seconds <= 5) {
          await delay(Math.max(250, seconds * 1000), undefined, { signal });
          continue;
        }
        const hint: Record<number, string> = {
          401: "验证凭据失败",
          402: "余额不足或需要付费",
          403: "拒绝访问",
          404: "未找到接口或可读内容",
          429: "请求过于频繁",
        };
        throw new Error("HTTP " + status + " · " + (hint[status] ?? "供应商请求失败"));
      }
    });
  async function search({ query, domain, format, count = 8, needContent = false }: SearchRequest): Promise<SearchResult[]> {
    if (!p.search) throw new Error("此接入未启用搜索。");
    const q = [query, format, domain && "site:" + domain].filter(Boolean).join(" ");
    if (kind === "deepseek" && [...q].length > 128) throw new Error("DeepSeek 搜索词含筛选条件最多 128 个字符。");
    const data =
      kind === "deepseek"
        ? await request("/v1/tools/search", { query: q, count, need_content: needContent })
        : kind === "tavily"
          ? await request("/search", { query: q, max_results: Math.min(20, count), include_raw_content: needContent })
          : kind === "exa"
            ? await request("/search", {
                query: q,
                numResults: count,
                contents: { highlights: true, ...(needContent && { text: true }) },
              })
            : await request("/search", { q, format: "json" });
    const items = rows(data).slice(0, count);
    if (items.length && !items.some((row) => field(row, "url"))) throw new Error("搜索结果缺少 URL。");
    return items.map((row) => {
      const url = field(row, "url");
      const snippet =
        field(row, "snippet") ||
        field(row, "summary") ||
        (Array.isArray(row.highlights) ? row.highlights.filter((x) => typeof x === "string").join(" ") : "") ||
        (kind !== "deepseek" ? field(row, "content") : "");
      const content =
        needContent &&
        (kind === "deepseek" ? field(row, "content") : kind === "exa" ? field(row, "text") : field(row, "raw_content"));
      return { url, title: field(row, "title") || url, snippet: snippet.slice(0, 400), ...(content && { content }) };
    });
  }
  async function fetchPage(input: string): Promise<PublicItem> {
    if (!p.fetch || kind === "searxng") throw new Error("此接入不支持网页抓取。");
    const url = publicUrl(input).href;
    const data =
      kind === "deepseek"
        ? await request("/v1/tools/fetch", { url })
        : kind === "tavily"
          ? await request("/extract", { urls: [url], format: "markdown" })
          : await request("/contents", { ids: [url], text: true });
    const item = kind === "deepseek" ? data : rows(data)[0];
    const text = item && field(item, kind === "deepseek" ? "content" : kind === "exa" ? "text" : "raw_content");
    if (!text) throw new Error("未获取到正文。文件原件请使用 http 读取。");
    return {
      url,
      bytes: Buffer.from(text),
      contentType: "text/plain; charset=utf-8",
      readingMethod: "fetch",
      provider: p.id,
    };
  }
  return { id: p.id, name: p.name, ...(p.search && { search }), ...(p.fetch && { fetchPage }) };
}
