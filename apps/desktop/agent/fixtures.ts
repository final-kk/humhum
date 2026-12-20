import { enableModel, endpoints, protocolStyle, builtInFacts, type ModelEntry } from "./modelCatalog.ts";

export function fixture(slug: string, baseUrl?: string): ModelEntry {
  const fact = builtInFacts.find(f => f.slug === slug)!;
  const provider = protocolStyle(fact.spec.protocol);
  if (provider === "openai-compatible") throw new Error("测试需要官方接入");
  const id = crypto.randomUUID();
  return { ...enableModel({ id, name: "测试", source: provider }, {slug, label:slug}, []),
    source: baseUrl ? "custom" : provider, baseUrl: baseUrl ?? endpoints[provider], provider, providerId: id, apiKey: "mock", oauthDirectory: null };
}
