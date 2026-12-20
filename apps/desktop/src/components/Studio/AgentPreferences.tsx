import { Diagnostics } from "./ProjectNotice";
import { useMessage } from "../../i18n/useMessage.ts";
import type { ManageResult } from "../../../agent/manage.ts";
import { manageMessage } from "./manageResult.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { confirmAction } from "../../services/dialogs";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Check, Download, Upload } from "lucide-react";
import { useEffect, useState } from "react";
import type { AgentConfig, ModelFact, ProviderConnection } from "../../../agent/modelCatalog.ts";
import type { Network } from "../../../agent/protocol.ts";
import { useAgentStore, type SettingsView } from "../Agent/agentStore";
import { defaultExecution, executionModes } from "../Agent/executionMode";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import { ConnectionEditor } from "./ConnectionEditor";
import { Memory, Usage } from "../Agent/PersonalTools";
import { SearchPreferences } from "./SearchPreferences";
import { ModelConnections, type EditRoute } from "./ModelConnections";
import { preferenceChanges, replaceAccount, roleKeys, roles, type Account } from "./connections";
import { Select } from "./Select";
import { Switch } from "./Switch";
import "../../styles/agent-preferences.css";

const jsonFilter = [{name:"JSON",extensions:["json"]}];
interface Preview { settings:AgentConfig; conflicts:string[]; credentialCount:number; hasScript:boolean; digest:string }
const options = <T extends string>(map:Record<T,string>) => (Object.keys(map) as T[]).map(value=>({value,label:map[value]}));

export function AgentPreferences() {
  const view=useAgentStore(s=>s.settings);
  const error=useAgentStore(s=>s.settingsError);
  if (!view) return <div className="studio-empty">{error ? <Diagnostics summary="errors.operation" detail={error} /> : tr("models.loading")}</div>;
  return <AgentForm view={view}/>;
}

function AgentForm({view}:{view:SettingsView}) {
  const [tab,setTab]=useState<"behavior"|"models"|"search"|"memory"|"usage">("models");
  const [config,setConfig]=useState(view.settings);
  const [route,setRoute]=useState<EditRoute>();
  const [status,setStatus]=useMessage();
  const [failure,setFailure]=useState<string | { linked: string[] }>("");
  const [busy,setBusy]=useState(false);
  const [includeKey,setIncludeKey]=useState(false);
  const [includeScript,setIncludeScript]=useState(false);
  const [preview,setPreview]=useState<(Preview & {path:string})>();
  const behavior=config.behavior;
  const changes=preferenceChanges(view.settings,config);
  const dirty=changes.conversationDirty||changes.defaultsDirty;
  const stale=view.settings.revision!==config.revision;
  const patch=(changes:Partial<AgentConfig>)=>{setConfig(c=>({...c,...changes}));setStatus("");};
  const edit=(changes:Partial<AgentConfig["behavior"]>)=>patch({behavior:{...behavior,...changes}});

  async function run(action:()=>Promise<void>) {
    if(busy)return;
    setFailure(""); setStatus(""); setBusy(true);
    try { await action(); } catch (e) {setFailure(String(e));} finally {setBusy(false);}
  }
  function adopt(next:SettingsView) {
    useAgentStore.setState({settings:next,settingsError:null});
    setConfig(next.settings);
    setPreview(undefined);
  }
  async function persist(settings:AgentConfig, keys:Record<string,string>={}, pending?:AgentConfig) {
    const next=await invoke<SettingsView>("agent_update_settings",{settings,keys});
    adopt(next);
    if(pending)setConfig({...next.settings,bindings:pending.bindings,behavior:pending.behavior,search:pending.search});
    setStatus(() => tr("models.saved"));
  }
  async function changeConnection(provider:ProviderConnection, account?:Account, key?:string) {
    const id=provider.id;
    const linked=view.settings.search?.providers.filter(p=>p.credentialId===id)??[];
    if (linked.length && account?.provider.source!=="deepseek") {
      setFailure({ linked: linked.map(p => p.name) });
      if(account)throw new Error(tr("models.unlink"));
      return;
    }
    const saved=replaceAccount(view.settings,id,account);
    const pending=replaceAccount(config,id,account);
    const affected=[...new Set([...saved.cleared,...pending.cleared])];
    if (!account || affected.length) {
      const confirmed = await confirmAction(() => ({
        title: account ? tr("models.saveTitle") : tr("models.deleteTitle"),
        message: account
          ? tr("models.saveWarning", { name: provider.name })
          : tr("models.deleteWarning", { name: provider.name }),
        detail: affected.length ? tr("models.cleared") + affected.map(role => roles[role]).join(tr("common.listSeparator")) : undefined,
        confirmLabel: account ? tr("models.saveClear") : tr("models.delete"),
        danger: true,
      }));
      if (!confirmed) return;
    }
    if (!account) {
      await run(async () => {
        if (provider.source === "chatgpt" && view.credentials[id]) {
          await invoke("agent_draft", {draft:{action:"logout",provider}});
        }
        await persist(saved.next, {}, pending.next);
        setStatus(() => tr("models.deleted"));
      });
      return;
    }
    await persist(saved.next,key===undefined?{}:{[id]:key},pending.next);
    setRoute(undefined);
    setStatus(() => tr("models.savedConnection", { name: provider.name }));
  }
  async function transfer(confirm?:Preview & {path:string}){
    const path=confirm?.path??await open({filters:jsonFilter});
    if(!path)return;
    const next=await invoke<Preview>("import_agent_config",{path,revision:config.revision,confirm:confirm?.digest});
    if(!confirm){setPreview({...next,path});return;}
    adopt(await invoke<SettingsView>("agent_settings"));setStatus(() => tr("models.imported"));
  }
  async function exportConfig(){
    const path=await save({defaultPath:"humhum-agent.json",filters:jsonFilter});
    if(path){await invoke("export_agent_config",{path,credentials:includeKey,script:includeScript});setStatus(() => tr("models.exported"));}
  }
  async function specs(write:boolean){
    const path=write?await save({defaultPath:"humhum-models.json",filters:jsonFilter}):await open({filters:jsonFilter});
    if(!path)return;
    const facts=await invoke<ModelFact[]>("model_facts",{path,exportFacts:write?config.facts:null});
    if(write)setStatus(() => tr("models.specsExported"));
    else if (await confirmAction(() => ({
      title: tr("models.specsTitle"),
      message: tr("models.specWarning", { count: facts.length }),
      confirmLabel: tr("models.replaceSpecs"),
      danger: true,
    }))) await persist({...view.settings,facts},{},config);
  }
  if(route)return <ConnectionEditor config={config} stale={stale} route={route} credential={view.credentials[route.account.provider.id]}
    back={()=>setRoute(undefined)} save={(account,key)=>changeConnection(account.provider,account,key)}
    authorize={(id,value)=>useAgentStore.setState({settings:{...view,credentials:{...view.credentials,[id]:value}}})}/>;
  return <div className="set-stack agent-preferences">
    <div className="agent-preferences-header"><div className="agent-bar">
      <div className="agent-actions">
        <button className={"pill-btn"+(tab==="behavior"?" cta":"")} aria-pressed={tab==="behavior"} onClick={()=>setTab("behavior")}>{tr("models.agentSettings")}</button>
        <button className={"pill-btn"+(tab==="models"?" cta":"")} aria-pressed={tab==="models"} onClick={()=>setTab("models")}>{tr("models.connections")}</button>
        <button className={"pill-btn"+(tab==="search"?" cta":"")} aria-pressed={tab==="search"} onClick={()=>setTab("search")}>{tr("models.search")}</button>
        <button className={"pill-btn"+(tab==="memory"?" cta":"")} onClick={()=>setTab("memory")}>{tr("models.memory")}</button>
        <button className={"pill-btn"+(tab==="usage"?" cta":"")} onClick={()=>setTab("usage")}>{tr("common.usage")}</button>
      </div>
      <div className="agent-actions">
        {(dirty||stale)&&<button className="pill-btn" disabled={busy} onClick={()=>adopt(view)}>{tr("models.reload")}</button>}
        {tab==="behavior"&&<button className="pill-btn cta" disabled={!changes.conversationDirty||busy||stale}
          onClick={()=>void run(()=>persist(changes.conversation,{},config))}><Check size={13}/>{tr("models.save")}</button>}
      </div>
    </div>
    {(failure||status||busy||stale)&&<div role="status" className="studio-notice" data-tone={failure||stale?"danger":"info"}>
      {stale ? tr("models.conflict")
        : typeof failure === "object" ? tr("models.unlinkHint") + failure.linked.join(tr("common.listSeparator"))
        : failure ? <Diagnostics summary="errors.operation" detail={failure} />
        : status || tr("common.processing")}
    </div>}
    </div>
    {tab==="memory"?<Memory/>:tab==="usage"?<Usage global/>:tab==="search"?<SearchPreferences key={view.settings.revision} view={view} busy={busy||stale}
      save={async(search,keys)=>{
        setBusy(true);setStatus("");setFailure("");
        const pending=config.search;
        const next={...search,native:pending?.native??search.native,external:pending?.external??search.external,
          defaultSearch:search.providers.some(p=>p.search&&p.id===pending?.defaultSearch)?pending!.defaultSearch:null,
          defaultFetch:search.providers.some(p=>p.fetch&&p.id===pending?.defaultFetch)?pending!.defaultFetch:null};
        try{await persist({...view.settings,search},keys,{...config,search:next});}finally{setBusy(false);}
      }}/> :tab==="behavior"?<section className="set-group">
      <h3>{tr("models.behavior")}</h3>
      <div className="set-row">
        <div className="agent-field">{tr("models.defaultExecution")}<small>{tr("models.defaultExecutionHint")}</small></div>
        <Select label={tr("models.defaultExecution")} value={defaultExecution(behavior)} options={executionModes()}
          width="144px" searchable={false} disabled={busy || stale} onChange={mode=>edit({scriptMode:mode==="script"})}/>
      </div>
      <div className="set-row">{tr("models.autoSelection")}<Switch aria-label={tr("models.autoSelection")} checked={behavior.autoAttachSelection} onChange={autoAttachSelection=>edit({autoAttachSelection})}/></div>
      <div className="set-row">{tr("models.toolsScript")}<Switch aria-label={tr("models.toolsScript")} checked={behavior.scriptEnabled} disabled={!behavior.promptScript} onChange={scriptEnabled=>edit({scriptEnabled})}/></div>
      <div className="agent-actions">
        <input className="input-box mono flex-1" aria-label={tr("models.path")} placeholder={tr("models.localJs")} value={behavior.promptScript} readOnly/>
        <button className="pill-btn" onClick={()=>void run(async()=>{const file=await open({filters:[{name:"JavaScript",extensions:["js","mjs","cjs"]}]});if(file)edit({promptScript:file,scriptEnabled:false});})}>{tr("models.chooseFile")}</button>
        <button className="pill-btn" disabled={!behavior.promptScript||busy} onClick={()=>void run(async()=>{
          const result=await invoke<ManageResult>("agent_draft",{draft:{action:"script",script:behavior.promptScript}});
          setStatus(() => manageMessage(result));
        })}>{tr("models.validate")}</button>
        <button className="pill-btn" disabled={!behavior.promptScript} onClick={()=>void run(()=>invoke("reveal_storage",{path:behavior.promptScript}))}>{tr("models.locate")}</button>
        <button className="pill-btn" onClick={()=>edit({scriptEnabled:false,promptScript:""})}>{tr("models.reset")}</button>
      </div>
      <small>{tr("models.scriptHint")}</small>
    </section>:<ModelConnections config={config} busy={busy||stale} dirty={changes.defaultsDirty}
      edit={next=>{setFailure("");setStatus("");setRoute(next);}} remove={p=>void changeConnection(p)}
      changeNativeAudio={preferNativeAudio=>edit({preferNativeAudio})}
      change={bindings=>patch({bindings})} changeSearch={search=>patch({search})}
      save={()=>void run(()=>persist(changes.defaults,{},config))}/>}
    <details className="set-group"><summary>{tr("settings.transfer")}</summary>
      <div className="set-stack">
        <small>{tr("models.exportHint")}</small>
        <div className="agent-checks"><label><input type="checkbox" checked={includeKey} onChange={e=>setIncludeKey(e.target.checked)}/>{tr("models.includeKey")}</label>
          <label><input type="checkbox" checked={includeScript} onChange={e=>setIncludeScript(e.target.checked)}/>{tr("models.includeScripts")}</label></div>
        <div className="agent-actions">
          <button className="pill-btn" disabled={busy||dirty} onClick={()=>void run(exportConfig)}><Download size={12}/>{tr("models.export")}</button>
          <button className="pill-btn" disabled={busy||dirty} onClick={()=>void run(()=>transfer())}><Upload size={12}/>{tr("models.import")}</button>
          <button className="pill-btn" disabled={busy} onClick={()=>void run(()=>specs(true))}>{tr("models.exportSpecs")}</button>
          <button className="pill-btn" disabled={busy} onClick={()=>void run(()=>specs(false))}>{tr("models.importSpecs")}</button>
        </div>
        {preview&&<section className="set-group">
          <strong>{tr("models.replace")}</strong>
          <div>{tr("models.importStats", { providers: config.providers.length, nextProviders: preview.settings.providers.length, models: config.models.length, nextModels: preview.settings.models.length, search: preview.settings.search?.providers.length??0, keys: preview.credentialCount })}</div>
          <div>{tr("models.conflicts", { providers: preview.conflicts.join(tr("common.listSeparator"))||tr("common.none"), script: preview.hasScript?tr("models.scriptDisabled"):"" })}</div>
          {roleKeys.map(role=><small key={role}>{roles[role]} · {preview.settings.bindings[role]?.slug||tr("models.unassigned")}</small>)}
          <small>{tr("models.preferNativeAudio")} · {preview.settings.behavior.preferNativeAudio ? tr("common.on") : tr("common.off")}</small>
          <div className="agent-actions"><button className="pill-btn cta" disabled={busy||dirty} onClick={()=>void run(()=>transfer(preview))}>{tr("models.confirmReplace")}</button><button className="pill-btn" onClick={()=>setPreview(undefined)}>{tr("common.cancel")}</button></div>
        </section>}
      </div>
    </details>
  </div>;
}

export function NetworkPreferences(){
  const network=useProjectStore(s=>s.settingsSnapshot?.settings.preferences.network);
  const [draft,setDraft]=useState<Network>();
  const [status,setStatus]=useMessage();
  useEffect(()=>setDraft(network),[network]);
  async function apply(){
    const settings=useProjectStore.getState().settingsSnapshot?.settings;
    if(!draft||!settings)return;
    try{
      const settingsSnapshot=await bridge.updateSettings({...settings,preferences:{...settings.preferences,network:draft}});
      useProjectStore.setState({settingsSnapshot});setStatus(() => tr("network.saved"));
    }catch(e){setStatus(String(e));}
  }
  if(!draft)return null;
  return <div className="set-stack"><section className="set-group">
    <h3>{tr("network.title")}</h3>
    <div className="set-row">{tr("network.appliesTo")}<Select label={tr("network.mode")} value={draft.proxyMode} options={options({system:tr("network.system"),direct:tr("network.direct"),http:"HTTP",socks5:"SOCKS5"})}
      onChange={proxyMode=>setDraft({...draft,proxyMode})}/></div>
    {["http","socks5"].includes(draft.proxyMode)&&<label className="agent-field">{tr("network.address")}<input className="input-box" value={draft.proxyUrl} onChange={e=>setDraft({...draft,proxyUrl:e.target.value})}/></label>}
    <label className="agent-field">{tr("network.bypass")}<input className="input-box" value={draft.noProxy} onChange={e=>setDraft({...draft,noProxy:e.target.value})}/></label>
    <div className="agent-actions"><button className="pill-btn cta" onClick={()=>void apply()}>{tr("network.save")}</button>{status}</div>
  </section></div>;
}
