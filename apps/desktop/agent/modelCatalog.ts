import bundled from "./models.json" with { type: "json" };

export type Provider = "openai" | "google" | "anthropic" | "deepseek" | "openai-compatible";
export type Source = Exclude<Provider, "openai-compatible"> | "chatgpt" | "custom";
export type Role = "chat" | "listen" | "speech" | "music" | "decision";
export type Protocol = "anthropic" | "deepseek" | "responses" | "chat" | "gemini" | "gemini_tts" | "openai_speech" | "lyria" | "gemini_decisions";
export const levels = ["default", "low", "medium", "high", "xhigh", "max"] as const;
export type Reasoning = typeof levels[number];
export const endpoints = { deepseek: "https://api.deepseek.com", anthropic: "https://api.anthropic.com/v1", openai: "https://api.openai.com/v1", chatgpt: "https://api.openai.com/v1", google: "https://generativelanguage.googleapis.com/v1beta" };
export interface ProviderConnection {
  id: string; name: string; source: Source;
  custom?: { baseUrl: string; apiStyle: Provider; requiresKey: boolean };
}
export interface ModelRef { providerId: string; slug: string }
export interface ContextProfile { contextWindow: number; maxInput: number; maxOutput: number; outputReserve: number; budget: number | null }
export interface MusicCapabilities {
  continuation: boolean; wavOutput: boolean; maxSeconds: number;
  referenceAudio?: { minSeconds:number; maxSeconds:number; instrumentalOnly:boolean };
}
export interface ModelSpec {
  music?: MusicCapabilities;
  protocol: Protocol; tools: boolean; streaming: boolean; images: boolean; audioInput: boolean;
  nativeSearch: boolean; directions: boolean; voice: string;
  context: ContextProfile | null;
  reasoning: Reasoning; reasoningMap: Partial<Record<Exclude<Reasoning, "default">, string | number | null>>;
}
export interface ModelFact { slug: string; label: string; sourceUrl: string; verifiedOn: string; spec: ModelSpec; persistentReasoning?: boolean }
export interface Rates { currency:"CNY"|"USD"|"EUR"; input:number; cached:number; output:number; call:number }
export interface EnabledModel { rates?:Rates;priceFrom?:ModelRef; id: ModelRef; label: string; spec: ModelSpec }
export type SearchKind = "deepseek" | "tavily" | "exa" | "searxng";
export interface SearchProvider {
  id: string; name: string; kind: SearchKind; baseUrl: string; credentialId: string | null;
  search: boolean; fetch: boolean; timeoutMs: number; concurrency: number;
}
export interface SearchSettings {
  native: boolean; external: boolean; defaultSearch: string | null; defaultFetch: string | null; providers: SearchProvider[];
}
export const defaultSearchSettings: SearchSettings = { native:true, external:true, defaultSearch:null, defaultFetch:null, providers:[] };
export interface AgentConfig {
  search?: SearchSettings;
  revision: number;
  behavior: { scriptMode?:boolean; preferNativeAudio: boolean; autoAttachSelection: boolean; promptScript: string; scriptEnabled: boolean };
  providers: ProviderConnection[]; models: EnabledModel[]; inactiveModels?: EnabledModel[]; facts: ModelFact[];
  bindings: Record<Role, ModelRef | null>;
}
export interface CatalogItem {
  slug: string; label: string; maxInput?: number | null; maxOutput?: number | null; contextWindow?: number | null;
  efforts?: string[] | null; images?: boolean | null;
}
export interface Connection {
  providerId: string; source: Source; provider: Provider; baseUrl: string; apiKey: string | null; oauthDirectory: string | null;
}
export interface ModelEntry extends EnabledModel, Connection {}
export const modelKey = (id?: ModelRef | null) => id ? id.providerId + "/" + id.slug : "";
export function modelById(config: AgentConfig, id?: ModelRef | null) {
  return config.models.find(m => modelKey(m.id) === modelKey(id));
}
export function supports(spec: ModelSpec, source: Source, role: Role) {
  if (source === "chatgpt" && (role !== "chat" || spec.protocol !== "responses")) return false;
  switch (role) {
    case "chat": return spec.tools && spec.streaming && ["gemini", "responses", "chat", "anthropic", "deepseek"].includes(spec.protocol);
    case "listen": return spec.audioInput && ["gemini", "responses"].includes(spec.protocol);
    case "speech": return ["gemini_tts", "openai_speech"].includes(spec.protocol);
    case "decision": return spec.protocol === "gemini_decisions";
    case "music": return spec.protocol === "lyria";
  }
}
export function candidates(config: AgentConfig, role: Role) {
  return config.models.filter(m => config.providers.some(p => p.id === m.id.providerId && supports(m.spec, p.source, role)));
}
export function modelTitle(config: AgentConfig, model: EnabledModel) {
  return (config.providers.find(p => p.id === model.id.providerId)?.name ?? "") + " · " + model.label;
}
export function requireModel(model: ModelEntry | null, role: Role) {
  if (!model || protocolStyle(model.spec.protocol) !== model.provider || model.providerId !== model.id.providerId || !supports(model.spec, model.source, role)) throw new Error("模型未启用或不支持此用途。");
  return model;
}
export const supportedLevels = (spec: ModelSpec) => levels.filter(level => level === "default" || Object.hasOwn(spec.reasoningMap, level));
export function effort(spec: ModelSpec) {
  if (spec.reasoning === "default") return;
  const value = spec.reasoningMap[spec.reasoning];
  if (value === undefined) throw new Error("所选模型没有此推理档位。");
  return value ?? undefined;
}
export function requestBudget(model: EnabledModel) {
  const context = model.spec.context;
  if (!context) throw new Error("未配置模型上下文。");
  const { contextWindow, maxInput, maxOutput, budget, outputReserve: output } = context;
  const limit = Math.min(maxInput, contextWindow - output);
  if (output > maxOutput || output < 1 || limit < 1 || (budget != null && budget <= 0)) throw new Error("上下文或输出预留无效。");
  return { input: Math.min(budget ?? limit, limit), output, limit };
}
export function styleOf(p: ProviderConnection): Provider {
  return p.source === "custom" ? p.custom!.apiStyle : p.source === "chatgpt" ? "openai" : p.source;
}
export function protocolStyle(protocol: Protocol): Provider {
  if (protocol === "chat") return "openai-compatible";
  if (protocol === "deepseek" || protocol === "anthropic") return protocol;
  return ["gemini", "gemini_tts", "lyria", "gemini_decisions"].includes(protocol) ? "google" : "openai";
}
export const defaultProtocol: Record<Provider, Protocol> = {
  google: "gemini", openai: "responses", "openai-compatible": "chat", anthropic: "anthropic", deepseek: "deepseek",
};
export const builtInFacts = bundled.facts as ModelFact[];
// Only the bundled API capability is trusted. SIWC and compatible endpoints have separate tool policies.
export function supportsPersistent(model: EnabledModel, source: Source | undefined) {
  return source === "openai" && model.spec.protocol === "responses" &&
    builtInFacts.some(f => f.slug === model.id.slug && f.spec.protocol === model.spec.protocol && f.persistentReasoning);
}
export function createSpec(protocol: Protocol): ModelSpec {
  const text = ["chat", "responses", "gemini", "anthropic", "deepseek"].includes(protocol);
  return { protocol, tools: false, streaming: false, images: false, audioInput: false, nativeSearch: false,
    directions: false, voice: "", reasoning: "default", reasoningMap: {},
    context: text ? { contextWindow: 0, maxInput: 0, maxOutput: 0, outputReserve: 0, budget: null } : null };
}
export function enableModel(p: ProviderConnection, item: CatalogItem, facts: ModelFact[], template?: ModelSpec): EnabledModel {
  const style = styleOf(p);
  const known = [...facts, ...builtInFacts].find(f => f.slug === item.slug && protocolStyle(f.spec.protocol) === style);
  const spec = structuredClone(template ?? known?.spec ?? createSpec(defaultProtocol[style]));
  if (spec.context && !template) {
    const c = spec.context;
    c.maxInput = item.maxInput ?? item.contextWindow ?? c.maxInput;
    c.maxOutput = item.maxOutput ?? c.maxOutput;
    c.contextWindow = item.contextWindow ?? item.maxInput ?? c.contextWindow;
    c.outputReserve = Math.min(c.outputReserve || 16384, c.maxOutput, Math.max(0, c.contextWindow - 1));
  }
  if (p.source === "chatgpt") {
    spec.audioInput = false;
  }
  if (!known && (style === "anthropic" || style === "deepseek") && item.maxOutput && !template) {
    spec.tools = true;
    spec.streaming = true;
  }
  if (p.source === "chatgpt" || (!template && (style === "anthropic" || style === "deepseek"))) {
    if (item.images != null) spec.images = item.images;
    if (item.efforts) {
      spec.reasoningMap = Object.fromEntries(levels.slice(1).filter(v => item.efforts!.includes(v)).map(v => [v, v]));
      if (!supportedLevels(spec).includes(spec.reasoning)) spec.reasoning = "default";
    }
  }
  if (p.source === "custom") spec.nativeSearch = false;
  return { id: { providerId: p.id, slug: item.slug }, label: item.label === item.slug && known ? known.label : item.label, spec };
}
