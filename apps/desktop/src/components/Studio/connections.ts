import { tr } from "../../i18n/index.ts";
import { candidates, enableModel, modelKey, styleOf, type AgentConfig, type CatalogItem,
  type EnabledModel, type Provider, type ProviderConnection, type Role, type Source } from "../../../agent/modelCatalog.ts";

export const roles = { get chat() { return tr("models.reasoning"); }, get listen() { return tr("models.listen"); }, get speech() { return tr("models.speech"); }, get music() { return tr("models.music"); }, get decision() { return tr("models.decision"); } };
export const roleKeys = Object.keys(roles) as Role[];

// The listening preference lives in behavior but is edited and saved with the model defaults.
export function preferenceChanges(saved: AgentConfig, draft: AgentConfig) {
  const { bindings, search } = draft;
  const { preferNativeAudio } = draft.behavior;
  const behavior = { ...draft.behavior, preferNativeAudio: saved.behavior.preferNativeAudio };
  return {
    conversation: { ...saved, behavior },
    defaults: { ...saved, bindings, search, behavior: { ...saved.behavior, preferNativeAudio } },
    conversationDirty: JSON.stringify(behavior) !== JSON.stringify(saved.behavior),
    defaultsDirty: preferNativeAudio !== saved.behavior.preferNativeAudio ||
      JSON.stringify(search) !== JSON.stringify(saved.search) ||
      JSON.stringify(bindings) !== JSON.stringify(saved.bindings),
  };
}

export const sdkNames: Record<Provider,string> = {
  openai: "openai-response", "openai-compatible": "openai-compatible",
  anthropic: "anthropic", google: "google", deepseek: "deepseek",
};
export const sourceNames: Record<Source,string> = {
  google: "Google AI Studio", openai: "OpenAI API", get chatgpt() { return tr("models.subscription"); },
  anthropic: "Anthropic", deepseek: "DeepSeek", get custom() { return tr("models.customLimit"); },
};
export const connectionType = (p: ProviderConnection) =>
  p.source === "custom" ? sdkNames[styleOf(p)] + tr("models.custom") : sourceNames[p.source];

export interface Account {
  provider: ProviderConnection;
  models: EnabledModel[];
  inactive: EnabledModel[];
}
export function accountFor(config: AgentConfig, provider: ProviderConnection, copy = false): Account {
  const id = copy ? crypto.randomUUID() : provider.id;
  const forAccount = (list: EnabledModel[]) => list.filter(m => m.id.providerId === provider.id)
    .map(m => copy ? { ...structuredClone(m), id: { ...m.id, providerId: id } } : m);
  let name = provider.name;
  if (copy) {
    const base = name + tr("shell.copySuffix");
    name = base;
    let n = 2;
    while (config.providers.some(p => p.name.toLowerCase() === name.toLowerCase())) name = base + " " + n++;
  }
  return { provider: { ...provider, id, name }, models: forAccount(config.models), inactive: forAccount(config.inactiveModels ?? []) };
}

export function selectModels(account: Account, items: CatalogItem[], config: AgentConfig): Account {
  const { provider, models, inactive } = account;
  const selected = new Set(items.map(item => item.slug));
  const previous = new Map([...models, ...inactive].map(m => [m.id.slug, m]));
  const active = models.filter(m => selected.has(m.id.slug));
  const enabled = new Set(active.map(m => m.id.slug));
  for (const item of items) {
    if (enabled.has(item.slug)) continue;
    active.push(previous.get(item.slug) ?? enableModel(provider, item, config.facts));
    enabled.add(item.slug);
  }
  // Keep the last saved spec when deselecting, so unfinished edits cannot block saving.
  const saved = new Map([...config.models, ...(config.inactiveModels ?? [])]
    .filter(m => m.id.providerId === provider.id).map(m => [m.id.slug,m]));
  const parked = [...previous.values()].filter(m => !selected.has(m.id.slug) && (saved.has(m.id.slug) || inactive.includes(m)))
    .map(m => saved.get(m.id.slug) ?? m);
  return { provider, models: active, inactive: parked };
}

export function replaceAccount(config: AgentConfig, id: string, account?: Account) {
  const providers = config.providers.filter(p => p.id !== id);
  if (account) {
    const index = config.providers.findIndex(p => p.id === id);
    providers.splice(index < 0 ? providers.length : index, 0, account.provider);
  }
  function replace(list: EnabledModel[], added: EnabledModel[]) {
    const grouped = new Map<string, EnabledModel[]>();
    for (const model of list) {
      const key = model.id.providerId;
      if (!grouped.has(key)) grouped.set(key, []);
      grouped.get(key)!.push(model);
    }
    grouped.set(id, added);
    return providers.flatMap(p => grouped.get(p.id) ?? []);
  }
  const models = replace(config.models, account?.models ?? []);
  const inactive = replace(config.inactiveModels ?? [], account?.inactive ?? []);
  const next = { ...config, providers, models, inactiveModels: inactive.length ? inactive : undefined, bindings: { ...config.bindings } };
  const cleared = roleKeys.filter(role => {
    const binding = next.bindings[role];
    return binding?.providerId === id && !candidates(next, role).some(m => modelKey(m.id) === modelKey(binding));
  });
  for (const role of cleared) next.bindings[role] = null;
  return { next, cleared };
}
