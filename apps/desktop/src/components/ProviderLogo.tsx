import { Plug } from "lucide-react";
import {
  builtInFacts, modelKey, modelTitle, protocolStyle,
  type AgentConfig, type EnabledModel, type ProviderConnection,
} from "../../agent/modelCatalog.ts";

function brandOf(provider: ProviderConnection, slug?: string) {
  if (provider.source === "chatgpt") return "openai";
  if (provider.source !== "custom") return provider.source;
  // A compatible endpoint can route models from several different vendors.
  const namespace = slug?.split("/", 1)[0];
  if (slug?.includes("/") && (namespace === "openai" || namespace === "anthropic"
    || namespace === "google" || namespace === "deepseek")) return namespace;
  const fact = slug && builtInFacts.find(item => item.slug === slug);
  return fact ? protocolStyle(fact.spec.protocol) : "custom";
}

export function ProviderLogo({ provider, slug, framed }: {
  provider?: ProviderConnection; slug?: string; framed?: boolean;
}) {
  if (!provider) return null;
  const brand = brandOf(provider, slug);
  const logo = brand === "custom" || brand === "openai-compatible"
    ? <Plug className="provider-logo" data-brand="custom" aria-hidden />
    : <span className="provider-logo" data-brand={brand} aria-hidden />;
  return framed ? <span className="connection-logo">{logo}</span> : logo;
}

export function modelOption(config: AgentConfig, model: EnabledModel) {
  const provider = config.providers.find(p => p.id === model.id.providerId);
  return {
    value: modelKey(model.id),
    label: modelTitle(config, model),
    icon: <ProviderLogo provider={provider} slug={model.id.slug} />,
  };
}
