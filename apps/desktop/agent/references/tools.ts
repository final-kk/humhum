import {SessionSources} from "./session.ts";
import type { ModelMessage } from "ai";
import type { ModelCapabilities } from "../providers/modelCapabilities.ts";
import type { ToolSpec, StartRequest } from "../protocol.ts";
import { textWindow } from "../textWindow.ts";
import { discoverSources, type SearchBackend, type SearchRequest } from "./search.ts";
import { BaseViews, ImageViews, pdfAvailable, readers, type View } from "./readers.ts";
import { fetchPublic, publicUrl, type PublicItem } from "./publicWeb.ts";
import { browsePublic, browserAvailable } from "./browser.ts";
import { InvalidPage, ReferenceStore, type Candidate } from "./store.ts";

export const ReferenceReads = new Set(["native_search", "find_sources", "inspect_source", "read_source", "list_sources", "pin_source", "unpin_source", "analyze_source", "transcribe_source"]);

export function referenceTools(
  tools: ToolSpec[],
  enabled: boolean,
  capabilities: ModelCapabilities,
  backends?: SearchBackend[],
) {
  const views = new Set<View>(BaseViews);
  if (capabilities.images) {
    views.add(ImageViews[0]);
    if (pdfAvailable()) views.add(ImageViews[1]);
  }
  const selected = tools.filter(
    (tool) => enabled || (!ReferenceReads.has(tool.name) && tool.name !== "insert_from_reference"),
  );
  return {
    views,
    tools: selected
      .filter(
        (t) =>
          !backends ||
          ((t.name !== "native_search" || backends.some((b) => b.id === "native")) &&
            (t.name !== "find_sources" || backends.some((b) => b.id !== "native" && b.search))),
      )
      .map((tool) => {
        if (backends && ["find_sources","native_search","read_source","inspect_source"].includes(tool.name)) {
          const schema = structuredClone(tool.inputSchema) as { properties?: Record<string, unknown> };
          if (schema.properties) {
            const search = tool.name === "find_sources";
            const available = backends.filter((b) => (search ? b.search && b.id !== "native" : b.fetchPage));
            if (tool.name === "native_search") {
              delete schema.properties.provider;
              delete schema.properties.need_content;
            } else
              schema.properties.provider = {
                type: "string",
                enum: [...available.map((b) => b.id), ...(search ? [] : ["http"])],
                description:
                  "Omit for configured default. " +
                  available.map((b) => b.id + " = " + b.name).join(", ") +
                  (search ? "" : ". http = original file."),
              };
          }
          tool = { ...tool, inputSchema: schema };
        }
        if (tool.name !== "read_source" && tool.name !== "inspect_source") return tool;
        const schema = structuredClone(tool.inputSchema);
        if (schema && typeof schema === "object" && "properties" in schema && schema.properties) {
          if (tool.name === "read_source") schema.properties.view = { type: "string", enum: [...views, "audio", "stems", ...(capabilities.images ? ["frame"] : [])] };
          else if (!browserAvailable()) {
            delete schema.properties.browser;
            delete schema.properties.download_label;
          }
        }
        return { ...tool, inputSchema: schema };
      }),
  };
}

interface ReferenceToolOptions {
  searchBackends: SearchBackend[];
  defaultSearch?: string | null;
  defaultFetch?: string | null;
  download?: typeof fetchPublic;
  session?: Pick<StartRequest, "library" | "attachments" | "attachmentDirectory" | "history">;
  views: ReadonlySet<View>;
}
export class ReferenceTools {
  private store: ReferenceStore;
  readonly session: SessionSources;
  private options: ReferenceToolOptions;
  private searches = new Map<string, ReturnType<ReferenceTools["search"]>>();
  private opened = new Map<string, Promise<string>>();
  private bodies = new Map<string, string>();
  private usage = new Map<string, number>();

  constructor(directory: string, options: ReferenceToolOptions) {
    this.options = options;
    this.store = new ReferenceStore(directory);
    this.session = new SessionSources(options.session ?? {history:{schema:3,turns:[]}}, this.store, options.views);
  }

  project(encode:(s:string)=>string, maxImages:number, pending:ModelMessage[]) {
    return this.session.project(this.read.bind(this), encode, maxImages, pending);
  }

  private async search(backend: SearchBackend, request: SearchRequest) {
    const { hits } = await discoverSources(backend, request);
    const { query, count } = request;
    const candidates: (Candidate & { source_id?: string; view?: string; content_error?:string })[] = [];
    let skipped = 0;
    for (const hit of hits.slice(0, count)) {
      let url: string;
      try {
        url = publicUrl(hit.url).href;
      } catch {
        skipped++;
        continue;
      }
      if (candidates.some((c) => c.url === url)) continue;
      const item = await this.store.candidate({
        url,
        title: textWindow(hit.title, 0, 160).text,
        found_by: backend.id,
        snippet: hit.snippet,
        query,
        retrieved_at: new Date().toISOString(),
      });
      if (hit.content && !this.bodies.has(item.candidate_id)) {
        try {
          const { source } = await this.store.acquire(item.candidate_id, async () => ({
            url,
            bytes: Buffer.from(hit.content!),
            contentType: "text/plain; charset=utf-8",
            readingMethod: "search",
            provider: backend.id,
          }));
          this.bodies.set(item.candidate_id, source.source_id);
        } catch (e) {
          if (!(e instanceof InvalidPage)) throw e;
          candidates.push({ ...item, content_error: e.code });
          continue;
        }
      }
      const source_id = this.bodies.get(item.candidate_id);
      candidates.push({ ...item, ...(source_id && { source_id, view: "text" }) });
    }
    return { backend: backend.id, provider: backend.name, query, count: candidates.length, skipped, candidates };
  }

  describe(name: string, input: unknown) {
    const args = (input ?? {}) as Record<string, unknown>;
    const backend =
      name === "native_search"
        ? "native"
        : name === "find_sources"
          ? (args.provider ?? this.options.defaultSearch)
          : args.source_id || name === "list_sources"
            ? "local"
            : args.browser || args.download_label
              ? "browser"
              : (args.provider ?? this.options.defaultFetch ?? "http");
    const provider =
      this.options.searchBackends.find((b) => b.id === backend)?.name ??
      (backend === "local" ? "本地资料" : backend === "http" ? "HTTP" : backend === "browser" ? "浏览器" : "未指定接入");
    return { backend, provider };
  }

  async call(name: string, input: unknown, attach: Parameters<ReferenceTools["read"]>[2]) {
    const start = Date.now();
    const result = await this.session.call(name, (input ?? {}) as Record<string,unknown>, attach, this.read.bind(this))
      ?? await this.read(name, input, attach);
    return {
      ...result,
      ...this.describe(name, input),
      cached: result.result.cached === true,
      elapsed_ms: Date.now() - start,
    };
  }

  private async read(
    name: string,
    input: unknown,
    attach: (
      media: Extract<ModelMessage, { role: "user" }>["content"],
      reference: { evidence_id: string; source_id: string; page?: number },
    ) => void,
  ): Promise<{ result: Record<string, unknown> }> {
    if (!input || typeof input !== "object") throw new Error("资料工具参数无效。");
    const args = input as Record<string, unknown>;
    if (name === "find_sources" || name === "native_search") {
      const query = typeof args.query === "string" ? args.query.trim() : "";
      if (!query || query.length > 500) throw new Error("请输入 1–500 个字符的搜索词。");
      const filters = (args.filters ?? {}) as { domain?: string; format?: string };
      const domain = filters.domain ?? "",
        format = filters.format ?? "";
      if ((domain && !/^[a-z0-9.-]{3,160}$/i.test(domain)) || (format && !/^[a-z0-9 .+-]{1,24}$/i.test(format)))
        throw new Error("搜索筛选条件无效。");
      const id = name === "native_search" ? "native" : (args.provider ?? this.options.defaultSearch);
      const backend = this.options.searchBackends.find((b) => b.id === id && b.search);
      if (!id) throw new Error("未选择默认搜索服务。请在 provider 中指定已启用的搜索接入 ID。");
      if (!backend || (name === "find_sources" && id === "native"))
        throw new Error("未启用指定的搜索服务。");
      const count = typeof args.count === "number" ? args.count : 8;
      if (!Number.isInteger(count) || count < 1 || count > 50) throw new Error("搜索数量应为 1–50。");
      const needContent = args.need_content === true;
      const key = JSON.stringify([id, query, format, domain, count, needContent]);
      const cached = this.searches.has(key);
      if (!cached) {
        this.usage.set(backend.id, (this.usage.get(backend.id) ?? 0) + 1);
        this.searches.set(
          key,
          this.search(backend, { query, domain, format, count, needContent }).catch((error) => {
            this.searches.delete(key);
            throw error;
          }),
        );
      }
      return { result: { ...(await this.searches.get(key)!), cached, calls: this.usage.get(backend.id) } };
    }
    if (
      name === "read_source" &&
      [args.source_id, args.candidate_id, args.url].filter((value) => typeof value === "string").length !== 1
    ) {
      throw new Error("请选择一个资料 ID、附件候选 ID 或 URL。");
    }
    if (name === "inspect_source" || (name === "read_source" && !args.source_id)) {
      if ((typeof args.candidate_id === "string") === (typeof args.url === "string")) {
        throw new Error("请选择一个候选 ID 或 URL。");
      }
      const id =
        typeof args.candidate_id === "string"
          ? args.candidate_id
          : (
              await this.store.candidate({
                url: args.url as string,
                title: new URL(args.url as string).hostname,
                found_by: "direct",
              })
            ).candidate_id;
      const label = typeof args.download_label === "string" ? args.download_label : undefined;
      const browser = args.browser === true || !!label;
      const method = browser ? "browser" : (args.provider ?? this.options.defaultFetch ?? "http");
      const backend = this.options.searchBackends.find((b) => b.id === method && b.fetchPage);
      if (!browser && method !== "http" && !backend) throw new Error("未启用指定的抓取服务。");
      const key = JSON.stringify([id, method, label]);
      const existing = this.opened.get(key);
      const body = !browser && !args.provider && this.bodies.get(id);
      if (!existing && !body) {
        const job = this.store
          .acquire(id, async (url): Promise<PublicItem> => {
            if (browser) return browsePublic(url, label);
            if (backend?.fetchPage) {
              this.usage.set(backend.id, (this.usage.get(backend.id) ?? 0) + 1);
              return backend.fetchPage(url);
            }
            return (this.options.download ?? fetchPublic)(url);
          })
          .then((item) => item.source.source_id)
          .catch((error) => {
            this.opened.delete(key);
            throw error;
          });
        this.opened.set(key, job);
      }
      const {source,bytes}=await this.store.open(body || (await this.opened.get(key)!)).catch(e=>{
        this.opened.delete(key);
        this.bodies.delete(id);
        throw e;
      });
      const details = (await readers[source.format].inspect(source, bytes, this.options.views)) as Record<string, unknown>;
      if (name === "read_source") {
        const defaults = details.suggested_read as Record<string, unknown> | undefined;
        const reading = await this.read(
          "read_source",
          {
            source_id: source.source_id,
            view: args.view ?? defaults?.view,
            range: args.range ?? (!args.view || args.view === defaults?.view ? defaults?.range : undefined),
            cursor: args.cursor,
          },
          attach,
        );
        return { result: { ...reading.result, cached: !!existing || !!body || !!source.candidate.attachment } };
      }
      return {
        result: {
          cached: !!existing || !!body || !!source.candidate.attachment,
          ...source,
          ...details,
          ...(source.format === "html" &&
            browserAvailable() &&
            args.browser !== true && {
              browser_option: { candidate_id: id, browser: true },
            }),
          ...(typeof details.suggested_read === "object" &&
            details.suggested_read !== null && {
              suggested_read: { source_id: source.source_id, ...(details.suggested_read as Record<string, unknown>) },
            }),
        },
      };
    }
    if (name === "read_source") {
      if (
        typeof args.source_id !== "string" ||
        typeof args.view !== "string" ||
        !this.options.views.has(args.view as View)
      ) {
        throw new Error("请使用检查结果中的资料 ID 和读法。");
      }
      const { source, bytes } = await this.store.open(args.source_id);
      const view = args.view as View;
      let range = (args.range ?? {}) as Record<string, number>;
      if (typeof args.cursor === "string") {
        const previous = await this.store.readEvidence(args.cursor);
        if (previous.source_id !== source.source_id || previous.view !== view || !previous.next_range) {
          throw new Error("续读位置与当前资料或读法不匹配。");
        }
        range = previous.next_range;
      }
      if (
        !range ||
        typeof range !== "object" ||
        Array.isArray(range) ||
        Object.values(range).some((value) => typeof value !== "number" || !Number.isFinite(value))
      ) {
        throw new Error("请按工具回执提供数字范围。");
      }
      const { record, media, links } = await readers[source.format].read(source, bytes, view, range);
      const evidence = await this.store.saveEvidence(source, { ...record, view });
      const candidates = await Promise.all(
        (links ?? []).map((link) =>
          this.store.candidate({
            ...link,
            found_by: "page_link",
            parent_source_id: source.source_id,
          }),
        ),
      );
      if (media)
        attach(media, { evidence_id: evidence.evidence_id, source_id: source.source_id, page: evidence.range.page });
      const { notes, next_range, payload, ...summary } = evidence;
      return {
        result: {
          ...summary,
          ...payload,
          ...(notes && { note_count: notes.length, note_sample: notes.slice(0, 12) }),
          ...(candidates.length && { candidates }),
          ...(media && { image_attached: true }),
          ...(next_range && { next_read: { source_id: source.source_id, view, cursor: evidence.evidence_id } }),
        },
      };
    }
    throw new Error("未知资料工具。");
  }
}

export function sourceResultForModel(outcome: unknown) {
  if (
    !outcome ||
    typeof outcome !== "object" ||
    !("result" in outcome) ||
    !outcome.result ||
    typeof outcome.result !== "object" ||
    !("candidates" in outcome.result) ||
    !Array.isArray(outcome.result.candidates)
  )
    return outcome;
  return {
    ...outcome,
    result: {
      ...outcome.result,
      candidates: outcome.result.candidates.map((item: Candidate) => {
        const url = item.url && new URL(item.url);
        const domain = url ? url.hostname : undefined;
        const file = url ? url.pathname.match(/\.(midi?|pdf|mxl|musicxml|xml|png|jpe?g|webp)$/i)?.[1] : undefined;
        return {
          candidate_id: item.candidate_id,
          title: item.title,
          ...(item.snippet && { snippet: item.snippet }),
          ...("content_error" in item && {content_error:item.content_error}),
          ...("source_id" in item && { source_id: item.source_id, view: "text" }),
          ...(domain && { domain }),
          ...(file && { file }),
        };
      }),
    },
  };
}
