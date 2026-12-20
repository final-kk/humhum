import { Diagnostics } from "./ProjectNotice";
import type { ManageResult } from "../../../agent/manage.ts";
import { manageMessage } from "./manageResult.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Check, Copy, Pencil, Trash2, Plus } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import {
  defaultSearchSettings,
  type AgentConfig,
  type SearchKind,
  type SearchProvider,
  type SearchSettings,
} from "../../../agent/modelCatalog.ts";
import { confirmAction } from "../../services/dialogs";
import { useAgentStore, type SettingsView } from "../Agent/agentStore";
import { Select } from "./Select";
import { Switch } from "./Switch";

const presets = {
  deepseek: ["DeepSeek", "https://api.deepseek.com"],
  tavily: ["Tavily", "https://api.tavily.com"],
  exa: ["Exa", "https://api.exa.ai"],
  searxng: ["SearXNG", ""],
} as const;
function preset(kind: SearchKind, id: string): SearchProvider {
  return {
    id,
    kind,
    name: presets[kind][0],
    baseUrl: presets[kind][1],
    search: true,
    fetch: kind !== "searxng",
    credentialId: null,
    timeoutMs: 25000,
    concurrency: 4,
  };
}

export function SearchDefaults({
  config,
  change,
  busy,
}: {
  config: AgentConfig;
  change: (s: SearchSettings) => void;
  busy: boolean;
}) {
  const search = config.search ?? defaultSearchSettings;
  const chat = config.bindings.chat;
  const provider = config.providers.find((p) => p.id === chat?.providerId);
  const model = config.models.find((m) => m.id.providerId === chat?.providerId && m.id.slug === chat?.slug);
  const eligible =
    provider &&
    (["chatgpt", "deepseek"].includes(provider.source) ||
      (["openai", "google"].includes(provider.source) && model?.spec.nativeSearch));
  const [status, setStatus] = useState<ManageResult | string>("");
  useEffect(() => {
    let active = true;
    setStatus("");
    if (search.native && eligible && model && provider) {
      void invoke<ManageResult>("agent_draft", { draft: { action: "capabilities", provider, model, role: "chat" } })
        .then((r) => {
          if (active) setStatus(r);
        })
        .catch((e) => {
          if (active) setStatus(String(e));
        });
    }
    return () => {
      active = false;
    };
  }, [eligible, model, provider, search.native]);
  return (
    <>
      <div className="set-row">
        <div className="agent-field">
          {tr("search.enableNative")}
          <small>
            {!search.native
              ? tr("search.off")
              : !model
                ? tr("search.noChat")
                : eligible
                  ? typeof status === "string" ? status ? tr("errors.connectionAction") + " " + status : tr("search.loading") : manageMessage(status)
                  : tr("search.unavailable")}
          </small>
        </div>
        <Switch
          aria-label={tr("search.enableNative")}
          checked={search.native}
          disabled={busy}
          onChange={(native) => change({ ...search, native })}
        />
      </div>
      <div className="set-row">
        <div className="agent-field">
          {tr("search.external")}
          <small>{tr("search.externalHint")}</small>
        </div>
        <Switch
          aria-label={tr("search.external")}
          checked={search.external}
          disabled={busy}
          onChange={(external) => change({ ...search, external })}
        />
      </div>
      {search.external && (
        <div className="set-grid-2">
          {(["search", "fetch"] as const).map((cap) => {
            const key = cap === "search" ? "defaultSearch" : "defaultFetch";
            const available = search.providers.filter((p) => p[cap]);
            const title = cap === "search" ? tr("search.default") : tr("search.fetch");
            return (
              <div className="agent-field" key={key}>
                {title}
                <Select
                  label={title}
                  width="100%"
                  disabled={busy || !available.length}
                  value={search[key] ?? ""}
                  options={[
                    {
                      value: "",
                      label: cap === "fetch" ? tr("search.local") : available.length ? tr("search.explicit") : tr("search.none"),
                    },
                    ...available.map((p) => ({ value: p.id, label: p.name })),
                  ]}
                  onChange={(id) => change({ ...search, [key]: id || null })}
                />
              </div>
            );
          })}
        </div>
      )}
    </>
  );
}

export function SearchPreferences({
  view,
  busy,
  save,
}: {
  view: SettingsView;
  busy: boolean;
  save: (s: SearchSettings, keys: Record<string, string>) => Promise<void>;
}) {
  const search = view.settings.search ?? defaultSearchSettings;
  const [draft, setDraft] = useState<SearchProvider>();
  const [secret, setSecret] = useState<string>();
  const [testing, setTesting] = useState(false);
  const [notice, setNotice] = useState<ManageResult | "">("");
  const [error, setError] = useState("");
  const session = useAgentStore((s) => s.sessions.find((v) => v.id === s.activeId));
  const locked = busy || testing;
  const accounts = view.settings.providers.filter((p) => p.source === "deepseek");
  const original = search.providers.find((p) => p.id === draft?.id);
  const stored =
    original &&
    original.baseUrl === draft?.baseUrl &&
    original.kind === draft?.kind &&
    !original.credentialId &&
    view.credentials[original.id];
  function edit(value?: SearchProvider) {
    setDraft(value);
    setSecret(undefined);
    setNotice("");
    setError("");
  }
  function patch(changes: Partial<SearchProvider>) {
    if (draft) setDraft({ ...draft, ...changes });
    setNotice("");
    setError("");
  }
  async function test(action: "search_test" | "fetch_test") {
    setTesting(true);
    setNotice("");
    setError("");
    try {
      const result = await invoke<ManageResult>("agent_draft", { draft: { action, search: draft, key: secret } });
      setNotice(result);
    } catch (e) {
      setError(String(e));
    } finally {
      setTesting(false);
    }
  }
  async function update(p: SearchProvider, remove = false) {
    const providers = search.providers.filter((item) => item.id !== p.id);
    if (
      remove &&
      !(await confirmAction(() => ({
        title: tr("search.deleteTitle"),
        message: tr("search.removeHint", { name: p.name }),
        confirmLabel: tr("common.delete"),
        danger: true,
      })))
    )
      return;
    if (!remove) providers.splice(original ? search.providers.indexOf(original) : providers.length, 0, p);
    const next = { ...search, providers };
    if (next.defaultSearch === p.id && (remove || !p.search)) next.defaultSearch = null;
    if (next.defaultFetch === p.id && (remove || !p.fetch)) next.defaultFetch = null;
    try {
      await save(next, remove || p.credentialId || secret === undefined ? {} : { [p.id]: secret });
      edit();
    } catch (e) {
      setError(String(e));
    }
  }
  return (
    <>
      <section className="set-group">
        <div className="agent-bar">
          <h3>{tr("search.title")}</h3>
          <button
            className="pill-btn active"
            disabled={locked || !!draft}
            onClick={() => edit(preset("deepseek", crypto.randomUUID()))}
          >
            <Plus size={13} />
            {tr("search.add")}
          </button>
        </div>
        <small>
          {search.external
            ? tr("search.hint")
            : tr("search.disabled")}
        </small>
        {search.providers.map((p) => {
          const results =
            session?.turns
              .flatMap((t) => t.trace)
              .map((t) => t.result as { backend?: string; error?: string; cached?: boolean } | undefined)
              .filter((r) => r?.backend === p.id) ?? [];
          const lastError = results.filter((r) => r?.error).at(-1)?.error;
          return (
            <div className="set-row" key={p.id}
              onContextMenu={event => openMenu(event, [
                [
                  item(Pencil, tr("search.edit"), () => edit(p), { disabled: locked || !!draft }),
                  item(Copy, tr("context.copyName"), () => copyText(p.name)),
                ],
                [item(Trash2, tr("common.delete"), () => update(p, true), { disabled: locked || !!draft, danger: true })],
              ])}>
              <div className="agent-field">
                <strong>{p.name}</strong>
                <small>
                  {[
                    presets[p.kind][0],
                    p.search ? tr("common.search") : "",
                    p.fetch ? tr("common.fetch") : "",
                    view.credentials[p.id] ? tr("search.configured") : p.kind !== "searxng" ? tr("search.missing") : "",
                    !p.search && !p.fetch ? tr("search.disabledProvider") : "",
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </small>
                {results.length > 0 && (
                  <small>
                    {tr("search.stats", { requests: results.filter((r) => !r?.cached).length, cached: results.filter((r) => r?.cached).length })}{" "}
                    {tr("search.cache", { error: lastError ? tr("search.lastError") + lastError : "" })}
                  </small>
                )}
              </div>
              <div className="agent-actions">
                <button className="pill-btn" disabled={locked || !!draft} onClick={() => edit(p)}>
                  {tr("search.edit")}
                </button>
                <button className="pill-btn ghost danger" disabled={locked || !!draft} onClick={() => void update(p, true)}>
                  {tr("common.delete")}
                </button>
              </div>
            </div>
          );
        })}
        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            <Diagnostics summary="errors.operation" detail={error} />
          </div>
        )}
        {draft && (
          <div className="set-stack">
            <div className="set-grid-2">
              <div className="agent-field">
                {tr("search.provider")}
                <Select
                  label={tr("search.provider")}
                  width="100%"
                  value={draft.kind}
                  disabled={locked}
                  options={(Object.keys(presets) as SearchKind[]).map((value) => ({ value, label: presets[value][0] }))}
                  onChange={(kind) => edit(preset(kind, draft.id))}
                />
              </div>
              <label className="agent-field">
                {tr("search.name")}
                <input
                  className="input-box"
                  disabled={locked}
                  value={draft.name}
                  onChange={(e) => patch({ name: e.target.value })}
                />
              </label>
            </div>
            <label className="agent-field">
              {tr("search.url")}
              <input
                className="input-box mono"
                value={draft.baseUrl}
                placeholder={tr("search.scheme")}
                disabled={locked || !!draft.credentialId}
                onChange={(e) => {
                  patch({ baseUrl: e.target.value });
                  setSecret(undefined);
                }}
              />
            </label>
            {draft.kind === "deepseek" && accounts.length > 0 && (
              <div className="agent-field">
                {tr("search.credentials")}
                <Select
                  label={tr("search.credentials")}
                  width="100%"
                  disabled={locked}
                  value={draft.credentialId ?? ""}
                  options={[
                    { value: "", label: tr("search.dedicated") },
                    ...accounts.map((p) => ({ value: p.id, label: tr("search.reuse") + p.name })),
                  ]}
                  onChange={(id) => {
                    patch({ credentialId: id || null, ...(id && { baseUrl: presets.deepseek[1] }) });
                    setSecret(undefined);
                  }}
                />
              </div>
            )}
            {!draft.credentialId && (
              <label className="agent-field">
                {tr("common.apiKey")}
                <input
                  className="input-box mono"
                  type="password"
                  autoComplete="new-password"
                  disabled={locked}
                  value={secret ?? ""}
                  placeholder={stored ? tr("search.replace") : draft.kind === "searxng" ? tr("common.optional") : tr("search.enterKey")}
                  onChange={(e) => {
                    setSecret(e.target.value);
                    setNotice("");
                  }}
                />
              </label>
            )}
            <div className="set-grid-2">
              <label className="agent-field">
                {tr("search.timeout")}
                <input
                  className="input-box"
                  type="number"
                  min={1}
                  max={120}
                  disabled={locked}
                  value={draft.timeoutMs / 1000}
                  onChange={(e) => patch({ timeoutMs: Number(e.target.value) * 1000 })}
                />
              </label>
              <label className="agent-field">
                {tr("search.parallel")}
                <input
                  className="input-box"
                  type="number"
                  min={1}
                  max={32}
                  disabled={locked}
                  value={draft.concurrency}
                  onChange={(e) => patch({ concurrency: Number(e.target.value) })}
                />
              </label>
            </div>
            <div className="set-row">
              {tr("search.enable")}
              <Switch
                aria-label={tr("search.enable")}
                checked={draft.search}
                disabled={locked}
                onChange={(search) => patch({ search })}
              />
            </div>
            {draft.kind !== "searxng" && (
              <div className="set-row">
                {tr("search.enableFetch")}
                <Switch
                  aria-label={tr("search.enableFetch")}
                  checked={draft.fetch}
                  disabled={locked}
                  onChange={(fetch) => patch({ fetch })}
                />
              </div>
            )}
            <small>{tr("search.testHint")}</small>
            <div className="agent-bar">
              <div className="agent-actions">
                <button className="pill-btn" disabled={locked || !draft.search} onClick={() => void test("search_test")}>
                  {tr("search.testSearch")}
                </button>
                {draft.kind !== "searxng" && (
                  <button className="pill-btn" disabled={locked || !draft.fetch} onClick={() => void test("fetch_test")}>
                    {tr("search.testFetch")}
                  </button>
                )}
              </div>
              <div className="agent-actions">
                <button className="pill-btn" disabled={locked} onClick={() => edit()}>
                  {tr("common.cancel")}
                </button>
                <button
                  className="pill-btn cta"
                  disabled={locked || !draft.name.trim() || !draft.baseUrl}
                  onClick={() => void update(draft)}
                >
                  <Check size={13} />
                  {tr("connection.save")}
                </button>
              </div>
            </div>
            {(testing || notice) && <small role="status">{testing ? tr("search.testing") : notice && manageMessage(notice)}</small>}
          </div>
        )}
      </section>
      <section className="set-group">
        <h3>{tr("search.builtIn")}</h3>
        <div className="set-row">
          {tr("search.http")}<small>{tr("search.original")}</small>
        </div>
      </section>
    </>
  );
}
