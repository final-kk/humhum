import type { ModelEntry } from "../modelCatalog.ts";
import { googleUrlPreview, nativeSearchSources, type ModelCapabilities } from "../providers/modelCapabilities.ts";
import type { makeTransport } from "../providers/transport.ts";
import { externalProvider, limiter } from "./providers.ts";
import type { AgentSettings } from "../protocol.ts";
import { networkFetch } from "../providers/transport.ts";
import type { PublicItem } from "./publicWeb.ts";

import {measureCalls} from "../runtime/telemetry/services.ts";
export interface SearchResult {
  snippet?: string;
  content?: string;
  title: string;
  url: string;
}
export interface SearchRequest {
  count?: number;
  needContent?: boolean;
  query: string;
  domain?: string;
  format?: string;
}
export interface SearchBackend {
  id: string;
  name?: string;
  fetchPage?: (url: string) => Promise<PublicItem>;
  search?: (request: SearchRequest) => Promise<SearchResult[]>;
}

export function searchBackends(
  entry: ModelEntry,
  transport: ReturnType<typeof makeTransport>,
  capabilities: ModelCapabilities,
  settings: AgentSettings,
) {
  const backends: SearchBackend[] = [];
  const config = settings.search;
  if (config?.native !== false && capabilities.nativeSearch) {
    const run = limiter(3);
    backends.push({
      id: "native",
      name: "原生搜索 · " + capabilities.nativeSearch,
      search: ({ query, domain, format }) =>
        run(() =>
          nativeSearchSources(entry, transport, [query, format, domain && "site:" + domain].filter(Boolean).join(" ")),
        ),
    });
  }
  if (config?.native !== false && capabilities.urlContext) {
    const run = limiter(3);
    backends.push({
      id: "url_context",
      name: "Google URL Context · 摘要",
      fetchPage: (url) =>
        run(async () => {
          const result = await googleUrlPreview(entry, transport, url);
          return {
            url: result.url,
            bytes: Buffer.from(result.text),
            contentType: "text/plain",
            readingMethod: "url_context",
            provider: "url_context",
          };
        }),
    });
  }
  if (config?.external && config.providers.length) {
    const send = networkFetch(settings);
    for (const p of config.providers)
      if (p.search || p.fetch) {
        const backend=externalProvider(p,settings.searchKeys?.[p.id],send);
        backends.push({...backend,
          search:backend.search?q=>measureCalls("search",p.id)(()=>backend.search!(q)):undefined,
          fetchPage:backend.fetchPage?url=>measureCalls("fetch",p.id)(()=>backend.fetchPage!(url)):undefined});
      }
  }
  return backends;
}

export async function discoverSources(backend: SearchBackend, request: SearchRequest) {
  if (!backend.search) throw new Error("请指定一个已启用的搜索接入。");
  const hits = await backend.search(request);
  if (backend.id === "native" && !hits.length)
    throw new Error("原生搜索未返回可验证的引用。请更换查询或明确选择外部搜索服务。");
  return { backend: backend.id, hits };
}
