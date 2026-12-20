import { tr } from "../../i18n/index.ts";
import { useState } from "react";
import { BrainCircuit, Check, ChevronDown, ChevronRight, Copy, Mic, Music2, Pencil, Plus, Trash2, AudioLines } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { candidates, supports, type AgentConfig, type EnabledModel, type ProviderConnection } from "../../../agent/modelCatalog.ts";
import { ProviderLogo } from "../ProviderLogo";
import { accountFor, connectionType, roleKeys, roles, type Account } from "./connections";
import { SearchDefaults } from "./SearchPreferences";
import { Select } from "./Select";
import { Switch } from "./Switch";

const icons = { chat: BrainCircuit, listen: AudioLines, speech: Mic, music: Music2, decision: AudioLines };
const requirements = { get chat() { return tr("models.required"); }, listen:"Gemini Audio / Responses Audio", speech:"Gemini TTS / OpenAI Speech", music:"Lyria Interactions", decision:"Gemini Decisions" };

export function Capabilities({ provider, models }: { provider: ProviderConnection; models: EnabledModel[] }) {
  return <span className="connection-roles">{roleKeys.filter(role => models.some(m => supports(m.spec,provider.source,role)))
    .map(role => <span key={role} data-role={role}>{roles[role]}</span>)}</span>;
}

export interface EditRoute { account: Account; mode: "add" | "copy" | "edit"; slug?: string }
export function ModelConnections({ config, edit, remove, change, changeSearch, changeNativeAudio, save, busy, dirty }: {
  config: AgentConfig; edit(route: EditRoute): void; remove(p: ProviderConnection): void;
  changeSearch(settings:NonNullable<AgentConfig["search"]>):void;
  changeNativeAudio(enabled: boolean): void;
  change(bindings: AgentConfig["bindings"]): void; save(): void; busy: boolean; dirty: boolean;
}) {
  const [expanded,setExpanded] = useState(new Set<string>());
  const incomplete = roleKeys.some(role => config.bindings[role]?.slug === "");
  return <>
    <section className="set-group">
      <div className="agent-bar"><h3><span className="connection-step">1</span>{tr("models.configured")}<small>· {config.providers.length}</small></h3>
        <button className="pill-btn active" disabled={busy} onClick={() => edit({ mode: "add",
          account: { provider: { id: crypto.randomUUID(), name: "", source: "google" }, models: [], inactive: [] } })}>
          <Plus size={14}/>{tr("connection.add")}</button></div>
      {!config.providers.length && <div className="studio-empty">{tr("models.addHint")}</div>}
      <div>{config.providers.map(p => {
        const models = config.models.filter(m => m.id.providerId === p.id);
        const open = (slug?: string) => edit({ mode: "edit", account: accountFor(config,p), slug });
        const showAll = expanded.has(p.id);
        const copyConnection = () => edit({ mode: "copy", account: accountFor(config, p, true) });
        return <div className="connection-row" key={p.id} onContextMenu={event => openMenu(event, [
          [
            item(Pencil, tr("common.edit"), () => open(), { disabled: busy }),
            item(Copy, tr("context.duplicateConnection"), copyConnection, { disabled: busy }),
          ],
          [item(Copy, tr("context.copyName"), () => copyText(p.name))],
          [item(Trash2, tr("common.delete"), () => remove(p), { danger: true, disabled: busy })],
        ])}>
          <button className="connection-title" disabled={busy} onClick={() => open()} title={p.name}>
            <ProviderLogo provider={p} framed/><span className="agent-field"><strong>{p.name}</strong><small>{connectionType(p)}</small></span>
          </button>
          <div className="connection-summary">
            <div className="agent-actions">
              {models.slice(0,showAll ? undefined : 2).map(m =>
                <button className="connection-model" key={m.id.slug} title={m.id.slug} disabled={busy}
                  onContextMenu={event => openMenu(event, [
                    [item(Pencil, tr("common.edit"), () => open(m.id.slug), { disabled: busy })],
                    [
                      item(Copy, tr("context.copyName"), () => copyText(m.label)),
                      item(Copy, tr("context.copyId"), () => copyText(m.id.slug)),
                    ],
                  ])}
                  onClick={() => open(m.id.slug)}>{m.label}</button>)}
              {models.length > 2 && <button className="connection-count" aria-expanded={showAll} onClick={() => {
                const next = new Set(expanded);
                if (showAll) next.delete(p.id); else next.add(p.id);
                setExpanded(next);
              }}>{showAll ? tr("common.collapse") : tr("models.totalModels", { count: models.length })}{showAll ? <ChevronDown size={12}/> : <ChevronRight size={12}/>}</button>}
              {!models.length && <small>{tr("models.noneEnabled")}</small>}
            </div>
            <Capabilities provider={p} models={models}/>
          </div>
          <div className="agent-actions connection-actions">
            <button className="pill-btn compact ghost" disabled={busy} onClick={copyConnection}><Copy size={12}/>{tr("common.copy")}</button>
            <button className="pill-btn compact ghost" disabled={busy} onClick={() => open()}><Pencil size={12}/>{tr("common.edit")}</button>
            <button className="pill-btn compact ghost danger" disabled={busy} onClick={() => remove(p)}><Trash2 size={12}/>{tr("common.delete")}</button>
          </div>
        </div>;
      })}</div>
    </section>
    <section className="set-group">
      <div className="agent-bar"><h3><span className="connection-step">2</span>{tr("models.defaults")}</h3>
        <div className="agent-actions">
          {incomplete && <small>{tr("models.selectFirst")}</small>}
          <button className="pill-btn cta" disabled={busy || !dirty || incomplete} onClick={save}><Check size={13}/>{tr("models.saveDefaults")}</button>
        </div>
      </div>
      <small>{tr("models.defaultHint")}</small>
      {roleKeys.map(role => {
        const available = candidates(config, role);
        const connections = config.providers.filter(p => available.some(m => m.id.providerId === p.id));
        const current = config.bindings[role];
        const provider = connections.find(p => p.id === current?.providerId);
        const models = available.filter(m => m.id.providerId === current?.providerId);
        const Icon = icons[role];
        return <div key={role} className="connection-binding">
          <div className="agent-actions" title={requirements[role]}><Icon size={16}/>{roles[role]}</div>
          <Select label={tr("models.roleProvider", { role: roles[role] })} value={current?.providerId ?? ""} width="100%" menuWidth={230}
            options={[{value:"",label:role==="music"||role==="decision"?tr("models.none"):tr("models.unassigned")},...connections.map(p => ({value:p.id,label:p.name,description:connectionType(p),icon:<ProviderLogo provider={p}/>}))]}
            onChange={id => { if (id !== current?.providerId) change({...config.bindings,[role]:id ? {providerId:id,slug:""} : null}); }}/>
          <Select label={tr("models.roleModel", { role: roles[role] })} value={current?.slug ?? ""} width="100%" menuWidth={290} disabled={!models.length}
            options={[{value:"",label:available.length ? tr("models.choose") : tr("models.noneCompatible")},...models.map(m => ({value:m.id.slug,label:m.label,description:m.id.slug,icon:<ProviderLogo provider={provider} slug={m.id.slug}/>}))]}
            onChange={slug => { if (current) change({...config.bindings,[role]:{...current,slug}}); }}/>
          {role === "listen" && <div className="connection-native-audio">
            <div className="agent-field">
              {tr("models.preferNativeAudio")}
              <small>{tr("models.preferNativeAudioHint")}</small>
            </div>
            <Switch aria-label={tr("models.preferNativeAudio")} checked={config.behavior.preferNativeAudio}
              disabled={busy} onChange={changeNativeAudio}/>
          </div>}
        </div>;
      })}
      <SearchDefaults config={config} change={changeSearch} busy={busy}/>
    </section>
  </>;
}
