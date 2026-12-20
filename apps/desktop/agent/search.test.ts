import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fixture } from "./fixtures.ts";
import { defaultSearchSettings, type SearchProvider } from "./modelCatalog.ts";
import { externalProvider } from "./references/providers.ts";
import { searchBackends } from "./references/search.ts";
import { publicProxy } from "./references/publicWeb.ts";
import { ReferenceTools, referenceTools, sourceResultForModel } from "./references/tools.ts";
import { nativeSearchSources } from "./providers/modelCapabilities.ts";
import { aiOptions } from "./providers/transport.ts";
import { subscriptionRequest } from "./providers/subscriptionResponses.ts";

const p: SearchProvider = {
  kind: "deepseek",
  id: "primary",
  name: "DeepSeek",
  baseUrl: "https://api.deepseek.com",
  credentialId: "account",
  search: true,
  fetch: true,
  timeoutMs: 5000,
  concurrency: 2,
};
const url = "https://example.org/score";

test("tool schemas expose only configured services and keep HTTP available without search", () => {
  const entry = fixture("gpt-6.3-astra");
  const transport = { baseUrl: entry.baseUrl, apiKey: "mock", fetch: async () => assert.fail("unexpected network") };
  const tools = ["native_search", "find_sources", "inspect_source", "read_source"].map((name) => ({
    name,
    description: name,
    inputSchema: { type: "object" as const, properties: {} },
  }));
  function plan(providers: SearchProvider[], native = false, external = true) {
    const caps = { connectionVerified: true, images: false, nativeSearch: native ? ("openai" as const) : undefined };
    const backends = searchBackends(entry, transport, caps, {
      chat: entry, listen: null, promptScript: "", proxyMode: "direct", proxyUrl: "", noProxy: "",
      search: { ...defaultSearchSettings, external, providers },
    });
    const selected = referenceTools(tools, true, caps, backends).tools;
    return Object.fromEntries(selected.map(({ name, inputSchema }) => {
      const schema = inputSchema as { properties: { provider?: { enum: string[] } } };
      return [name, schema.properties.provider?.enum];
    }));
  }
  const http = { inspect_source: ["http"], read_source: ["http"] };
  assert.deepEqual(plan([]), http);
  assert.deepEqual(plan([], true), { native_search: undefined, ...http });
  assert.deepEqual(plan([p], false, false), http);
  const fetchOnly = { ...p, id: "reader", search: false };
  const readers = { inspect_source: ["reader", "http"], read_source: ["reader", "http"] };
  assert.deepEqual(plan([fetchOnly]), readers);
  assert.deepEqual(plan([fetchOnly, { ...p, fetch: false }], true), {
    native_search: undefined, find_sources: [p.id], ...readers,
  });
});

test("DeepSeek search shares concurrent queries, archives bodies, and does not send a second fetch", async (t) => {
  const root = await mkdtemp(join(tmpdir(), "humhum-queries-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  let requests = 0;
  const provider = externalProvider(p, "demo", async (input, init) => {
    requests++;
    assert.equal(input, p.baseUrl + "/v1/tools/search");
    assert.equal(init?.redirect, "error");
    assert.equal(new Headers(init.headers).get("Authorization"), "Bearer demo");
    assert.deepEqual(JSON.parse(String(init.body)), { query: "夜に駆ける site:example.org", count: 8, need_content: true });
    return Response.json({
      results: [
        { title: "score", url, content: "Sheet music", snippet: "short" },
        { title: "dup", url },
      ],
    });
  });
  const refs = new ReferenceTools(
    root,
    { searchBackends: [provider], defaultSearch: p.id, defaultFetch: p.id, views: new Set(["text"]) },
  );
  const search = () =>
    refs.call("find_sources", { query: "夜に駆ける", need_content: true, filters: { domain: "example.org" } }, () => {});
  const [first, second] = await Promise.all([search(), search()]);
  assert.equal(first.result.count, 1);
  assert.equal(second.cached, true);
  assert.equal(requests, 1);
  const modeled = sourceResultForModel(first) as typeof first;
  const [hit] = modeled.result.candidates as { candidate_id: string; source_id: string; snippet: string }[];
  assert.equal(hit.snippet, "short");
  assert.match(hit.source_id, /^s_/);
  const page = await refs.call("read_source", { candidate_id: hit.candidate_id }, () => {});
  assert.equal(page.result.text, "Sheet music");
  assert.equal(page.cached, true);
  assert.equal(requests, 1);
});

test("a provider failure never switches accounts, an empty result retains its identity", async (t) => {
  const root = await mkdtemp(join(tmpdir(), "humhum-provider-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  let calls = 0;
  const backend = externalProvider(p, "demo", async () =>
    ++calls === 1 ? new Response(null, { status: 402 }) : Response.json({ results: [] }),
  );
  const refs = new ReferenceTools(
    root,
    { views: new Set(), searchBackends: [backend, { id: "other", search: async () => assert.fail("implicit fallback") }] },
  );
  const search = () => refs.call("find_sources", { query: "test", provider: p.id }, () => {});
  await assert.rejects(search(), /402/);
  const result = await search();
  assert.equal(result.backend, "primary");
  assert.equal(result.result.count, 0);
  await assert.rejects(
    refs.call("find_sources", { query: "test", provider: "unconfigured" }, () => {}),
    /未启用指定的搜索服务/,
  );
  assert.equal(calls, 2);
  await assert.rejects(
    refs.call("find_sources", { query: "test" }, () => {}),
    /默认搜索/,
  );
  await assert.rejects(
    externalProvider({ ...p, baseUrl: "https://other.example" }, "demo", async () => assert.fail()).search!({
      query: "test",
    }),
    /端点/,
  );
});

test("fetch and search presets use separate contracts and enforce the configured concurrency", async () => {
  for (const kind of ["deepseek", "exa", "tavily", "searxng"] as const) {
    let active = 0,
      peak = 0;
    const backend = externalProvider(
      { ...p, kind, credentialId: null, fetch: kind !== "searxng" },
      "demo",
      async (input, init) => {
        const path = new URL(String(input));
        assert.equal(
          new Headers(init?.headers).get(kind === "exa" ? "x-api-key" : "authorization"),
          kind === "exa" ? "demo" : "Bearer demo",
        );
        if (kind === "searxng") {
          assert.equal(init?.method, "GET");
          assert.equal(path.searchParams.get("format"), "json");
        }
        if (path.pathname.endsWith("/search")) {
          peak = Math.max(peak, ++active);
          await new Promise((resolve) => setTimeout(resolve, 5));
          active--;
          return Response.json({ results: [{ url, title: "one" }] });
        }
        const body = JSON.parse(String(init?.body));
        if (kind === "deepseek") {
          assert.deepEqual(body, { url });
          return Response.json({ content: "text" });
        }
        if (kind === "exa") {
          assert.deepEqual(body.ids, [url]);
          return Response.json({ results: [{ text: "text" }] });
        }
        assert.deepEqual(body.urls, [url]);
        return Response.json({ results: [{ raw_content: "text" }] });
      },
    );
    await Promise.all(Array.from({ length: 5 }, (_, i) => backend.search!({ query: String(i) })));
    assert.equal(peak, 2);
    if (kind === "searxng") assert.equal(backend.fetchPage, undefined);
    else assert.equal((await backend.fetchPage!(url)).bytes.toString(), "text");
  }
});

test("native and external tools have independent availability and subscription preserves parallel calls", async () => {
  const tools = ["native_search", "find_sources", "read_source"].map((name) => ({
    name,
    description: name,
    inputSchema: { type: "object" as const, properties: {} },
  }));
  const caps = { images: false, connectionVerified: false };
  const native = { id: "native", search: async () => [] };
  const external = { id: "external", search: async () => [] };
  assert.deepEqual(
    referenceTools(tools, true, caps, [native, external]).tools.map((t) => t.name),
    tools.map((t) => t.name),
  );
  assert.deepEqual(
    referenceTools(tools, true, caps, [external]).tools.map((t) => t.name),
    ["find_sources", "read_source"],
  );
  const model = fixture("gpt-6.3-astra");
  const options = aiOptions({ ...model, source: "chatgpt" });
  const request = JSON.parse(
    subscriptionRequest({
      input: [],
      tools: [{ type: "function", name: "x" }],
      parallel_tool_calls: options.openai?.parallelToolCalls,
    }),
  );
  assert.equal(request.parallel_tool_calls, true);
  assert.equal(request.tools[0].type, "namespace");
  const hosted = JSON.parse(subscriptionRequest({ input: [], tools: [{ type: "web_search" }] }));
  assert.equal(hosted.tools[0].type, "web_search");
  const ds = { ...model, source: "deepseek" as const, provider: "deepseek" as const };
  const citations = await nativeSearchSources(
    ds,
    {
      baseUrl: p.baseUrl,
      apiKey: "demo",
      fetch: async (_, init) => {
        assert.equal(JSON.parse(String(init?.body)).tools[0].type, "deepseek_web_search");
        return Response.json({ choices: [{ message: { annotations: [{ url_citation: { url, title: "proof" } }] } }] });
      },
    },
    "test",
  );
  assert.equal(citations[0].url, url);
});

test("public downloads follow app network and bypass settings", () => {
  const network = { proxyMode: "socks5" as const, proxyUrl: "socks5://localhost:1234", noProxy: "*.example.com,localhost" };
  assert.equal(publicProxy(new URL(url), network), network.proxyUrl);
  assert.equal(publicProxy(new URL("https://cdn.example.com"), network), undefined);
  assert.equal(publicProxy(new URL(url), { ...network, proxyMode: "direct" }), undefined);
});
