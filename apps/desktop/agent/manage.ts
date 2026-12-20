import { externalProvider } from "./references/providers.ts";
import { makeTransport, networkFetch } from "./providers/transport.ts";
import { requestBudget, requireModel, type CatalogItem, type Connection, type ModelEntry, type Role } from "./modelCatalog.ts";
import type { Network } from "./protocol.ts";
import { login, logout, manageUsage } from "./providers/subscription.ts";
import { listenTransport } from "./media/listen.ts";
import { decide } from "./media/decision.ts";
import { generateAudio } from "./media/audio.ts";
import { loadCapabilities, verifyCapabilities } from "./providers/modelCapabilities.ts";
import { loadPrompt } from "./execution/tools/prompt.ts";

export type ManageRequest = { kind: "manage"; network: Network } & (
  { action: "login" | "logout" | "usage" | "catalog"; connection: Connection }
  | { action: "capabilities"; model:ModelEntry; capabilityDirectory:string }
  | { action: "test"; model: ModelEntry; role: Role; output: string; capabilityDirectory: string }
  | { action: "search_test" | "fetch_test"; provider:import("./modelCatalog.ts").SearchProvider; key?:string }
  | { action: "script"; script: string }
);

interface RemoteModel {
  name?: string; displayName?: string; inputTokenLimit?: number; outputTokenLimit?: number;
  id?: string; slug?: string; display_name?: string; visibility?: string; context_window?: number;
  max_input_tokens?: number; max_tokens?: number; max_output_tokens?: number;
  effort?: { supported_levels?: string[] };
  capabilities?: { effort?: Record<string, { supported: boolean } | boolean>; image_input?: { supported: boolean } };
  supported_reasoning_levels?: { effort: string }[]; input_modalities?: string[];
}
interface Page { models?: RemoteModel[]; data?: RemoteModel[]; nextPageToken?: string; has_more?: boolean; last_id?: string }

export async function discoverModels(network: Network, connection: Connection): Promise<CatalogItem[]> {
  const transport = makeTransport(network, connection);
  const result = new Map<string, CatalogItem>();
  const seen = new Set<string>();
  let cursor = "";
  const google = connection.provider === "google", subscription = connection.source === "chatgpt";
  const signal = AbortSignal.timeout(60_000);
  do {
    if (seen.has(cursor) || seen.size >= 200) throw new Error("模型目录分页无效。");
    seen.add(cursor);
    const url = new URL(transport.baseUrl + "/models");
    if (google) url.searchParams.set("pageSize", "100");
    if (cursor) url.searchParams.set(google ? "pageToken" : connection.provider === "anthropic" ? "after_id" : "after", cursor);
    const response = await transport.fetch(url, { signal });
    if (!response.ok) throw new Error("模型目录请求失败，HTTP " + response.status + "。");
    const page = await response.json() as Page;
    const models = google || subscription ? page.models : page.data;
    if (!Array.isArray(models)) throw new Error("模型目录格式不符。");
    for (const item of models) {
      if (subscription && item.visibility !== "list") continue;
      const slug = google ? item.name?.replace(/^models\//, "") : subscription ? item.slug : item.id;
      if (!slug || typeof slug !== "string") throw new Error("模型目录缺少有效标识。");
      const details = google ? { maxInput: item.inputTokenLimit, maxOutput: item.outputTokenLimit }
        : subscription ? { contextWindow: item.context_window, images: item.input_modalities?.includes("image"),
          efforts: item.supported_reasoning_levels?.map(l => l.effort) }
        : connection.provider === "deepseek" ? { contextWindow: item.context_window, maxOutput: item.max_output_tokens,
          images: item.input_modalities?.includes("image"), efforts: item.effort?.supported_levels }
        : connection.provider === "anthropic" ? { maxInput: item.max_input_tokens, maxOutput: item.max_tokens,
          images: item.capabilities?.image_input?.supported, efforts: item.capabilities?.effort &&
            Object.entries(item.capabilities.effort).filter(([, flag]) => typeof flag === "object" && flag?.supported).map(([name]) => name) }
        : {};
      const label = item.displayName || item.display_name || (connection.provider === "deepseek" && item.name) || slug;
      result.set(slug, { slug, label, ...details });
    }
    if (page.has_more && !page.last_id) throw new Error("模型目录缺少后续分页标识。");
    cursor = google ? page.nextPageToken ?? "" : page.has_more ? page.last_id! : "";
  } while (cursor);
  return [...result.values()];
}

export function testWav() {
  const rate = 16_000;
  const wav = Buffer.alloc(44 + rate * 2);
  wav.write("RIFF"); wav.writeUInt32LE(wav.length - 8, 4); wav.write("WAVEfmt ", 8); wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(rate, 24); wav.writeUInt32LE(rate * 2, 28);
  wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34); wav.write("data", 36); wav.writeUInt32LE(rate * 2, 40);
  for (let i = 0; i < rate; i++) wav.writeInt16LE(Math.round(4000 * Math.sin(i * 440 * 2 * Math.PI / rate)), 44 + i * 2);
  return wav.toString("base64");
}

export type ManageStatus =
  | { kind: "search"; count: number; ms: number }
  | { kind: "fetch"; bytes: number; ms: number }
  | { kind: "script" | "usage" | "login" | "no_session" | "signed_out" | "local_only" | "catalog" | "capabilities" | "audio" }
  | { kind: "chat"; image_failed: boolean }
  | { kind: "listen"; text: string }
  | { kind: "decision"; answer: string };

export interface ManageResult {
  status: ManageStatus;
  models?: CatalogItem[];
  capabilities?: Awaited<ReturnType<typeof verifyCapabilities>>;
}

export async function manage(request: ManageRequest): Promise<ManageResult> {
  const network = request.network;
  switch (request.action) {
    case "search_test":
    case "fetch_test": {
      const provider=externalProvider(request.provider,request.key,networkFetch(network));
      const start=Date.now();
      if(request.action==="search_test" && provider.search) {
        const hits=await provider.search({query:"IANA example domains",count:3});
        return {status:{kind:"search", count:hits.length, ms:Date.now()-start}};
      }
      if(request.action==="fetch_test" && provider.fetchPage) {
        const page=await provider.fetchPage("https://example.com/");
        return {status:{kind:"fetch", bytes:page.bytes.length, ms:Date.now()-start}};
      }
      throw new Error("请先启用对应的搜索或抓取能力。");
    }
    case "script": await loadPrompt(request.script); return { status: { kind: "script" } };
    case "usage": await manageUsage(); return { status: { kind: "usage" } };
    case "login": await login(request.connection.oauthDirectory!, networkFetch(network)); return { status: { kind: "login" } };
    case "logout": return { status: { kind: await logout(request.connection.oauthDirectory!, networkFetch(network)) } };
    case "catalog": {
      const models = await discoverModels(network, request.connection);
      return { models, status: { kind: "catalog" } };
    }
    case "capabilities": {
      const entry=requireModel(request.model,"chat");
      const capabilities=await loadCapabilities(request.capabilityDirectory,entry,
        {...network,chat:entry,listen:null,promptScript:""},makeTransport(network,entry));
      return { status: { kind: "capabilities" }, capabilities };
    }
    case "test": {
      const model = requireModel(request.model, request.role);
      if (request.role === "chat") {
        requestBudget(model);
        const profile = await verifyCapabilities(request.capabilityDirectory, model, { ...network, chat: model, listen: null, promptScript: "" }, makeTransport(network, model), true);
        return { capabilities: profile, status: { kind: "chat", image_failed: !!model.spec.images && !profile.images } };
      }
      if (request.role === "listen") {
        const text = await listenTransport({ ...network, chat: null, listen: model, promptScript: "" },
          { query: "简短描述这段测试音的音高。", samples: [{ index: 1, wav: testWav() }] }, () => {});
        return { status: { kind: "listen", text: text.slice(0, 240) } };
      }
      if(request.role==="decision"){
        const reply=await decide({kind:"decision",model,settings:network,input:"A piano is a musical instrument.",
          questions:{test:{type:"noul",instructions:"Does the sentence mention a piano?"}}});
        return {status:{ kind:"decision", answer:reply.answers.test.type }};
      }
      await generateAudio({ kind: "audio", settings: network, operation: request.role, model,
        text: request.role === "music" ? "A soft solo piano chord" : "欢迎使用 HumHum。", output: request.output });
      return { status: { kind: "audio" } };
    }
  }
}
