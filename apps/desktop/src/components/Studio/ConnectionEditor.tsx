import { Diagnostics } from "./ProjectNotice";
import type { ManageResult } from "../../../agent/manage.ts";
import { manageMessage } from "./manageResult.ts";
import { currentLocale, tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { confirmAction } from "../../services/dialogs";
import { ArrowDown, ArrowLeft, ArrowUp, Check, ChevronDown, ChevronRight, ListChecks, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { endpoints, styleOf, type AgentConfig, type CatalogItem, type EnabledModel, type Provider, type ProviderConnection, type Role, type Source } from "../../../agent/modelCatalog.ts";
import { replaceAccount, roles, sdkNames, sourceNames, selectModels, type Account } from "./connections";
import { Capabilities, type EditRoute } from "./ModelConnections";
import { ProviderLogo } from "../ProviderLogo";
import { ModelEditor } from "./ModelEditor";
import { ModelPicker } from "./ModelPicker";
import { Select } from "./Select";
import { Switch } from "./Switch";

const sdkOptions = (Object.keys(sdkNames) as Provider[]).map(value => ({value,label:sdkNames[value]}));
function methods(sdk: Provider): Source[] {
  if (sdk === "openai-compatible") return ["custom"];
  if (sdk === "openai") return ["openai","chatgpt","custom"];
  return [sdk,"custom"];
}
function contextSize(model: EnabledModel) {
  const size = model.spec.context?.contextWindow;
  if (size == null) return "—";
  if (!size) return tr("connection.pending");
  return size >= 1000000 ? (size / 1048576).toFixed(1).replace(/\.0$/,"") + "M" : Math.round(size / 1024) + "K";
}
export function ConnectionEditor({ config, route, credential, save, back, stale, authorize }: {
  config: AgentConfig; route: EditRoute; credential?: string; save(account: Account, key?: string): Promise<void>;
  back(): void; stale: boolean; authorize(id: string, value: string): void;
}) {
  const [account,setAccount] = useState(route.account);
  const [catalog,setCatalog] = useState<CatalogItem[]>([]);
  const [slug,setSlug] = useState(route.slug);
  const [picker,setPicker] = useState(false);
  const [key,setKey] = useState<string>();
  const [visible,setVisible] = useState(false);
  const [busy,setBusy] = useState(false);
  const [status,setStatus] = useState<ManageResult | "login" | "">("");
  const [failure,setFailure] = useState("");
  const [signedIn,setSignedIn] = useState(!!credential && route.account.provider.source === "chatgpt");
  const {provider,models} = account;
  const {id,source,custom} = provider;
  const sdk = styleOf(provider);
  const first = route.account.provider;
  const subscription = source === "chatgpt";
  const original = source === first.source && sdk === styleOf(first) && first.custom?.baseUrl === custom?.baseUrl;
  const mask = original ? credential : undefined;
  const dirty = key !== undefined || JSON.stringify(account) !== JSON.stringify(route.account);
  const preview = replaceAccount(config,id,account).next;
  const top = useRef<HTMLDivElement>(null);
  const initialRow = useRef<HTMLDivElement>(null);
  const generation = useRef(0);

  useEffect(() => {
    top.current?.scrollIntoView({block:"start"});
    initialRow.current?.scrollIntoView({block:"center"});
  }, []);
  useEffect(() => {
    const sequence = ++generation.current;
    if (route.mode === "edit") {
      void invoke<{models?: CatalogItem[]}>("agent_draft",{draft:{action:"cached",provider:first}}).then(reply => {
        if (sequence === generation.current) setCatalog(reply.models ?? []);
      }).catch(e => { if (sequence === generation.current) setFailure(String(e)); });
    }
    return () => { generation.current++; };
  }, [first,route.mode]);

  async function run(operation: () => Promise<void>) {
    if (busy) return;
    setStatus(""); setFailure(""); setBusy(true);
    try { await operation(); } catch (e) { setFailure(String(e)); } finally { setBusy(false); }
  }
  async function access(action: "login" | "logout" | "usage" | "catalog" | "test", model?: EnabledModel, role?: Role) {
    if (action === "test") {
      if (!model || !role) throw new Error(tr("connection.missingRole"));
      const request = role === "decision" ? tr("connection.decision") : role === "listen" ? tr("connection.listen") : role === "chat" ? tr("connection.chat") : tr("connection.generate");
      if (!await confirmAction(() => ({
        title: tr("connection.testTitle", { role: roles[role] }),
        message: tr("connection.testCost", { request }),
        detail: provider.name + " / " + model.label,
        confirmLabel: tr("connection.startTest"),
      }))) return;
    }
    if (action === "login") setStatus("login");
    generation.current++;
    const reply = await invoke<ManageResult>("agent_draft",{draft:{action,provider,key,model,role}});
    if (reply.models) setCatalog(reply.models);
    if (action === "login" || action === "logout") {
      setSignedIn(action === "login");
      setCatalog([]);
      if (route.mode === "edit" && first.source === "chatgpt") authorize(id,action === "login" ? tr("connection.authorized") : "");
    }
    setStatus(reply);
  }
  async function cancel() {
    if (dirty && !await confirmAction(() => ({
      title: tr("connection.discardTitle"),
      message: tr("connection.discardHint"),
      cancelLabel: tr("common.keepEditing"),
      confirmLabel: tr("connection.discard"),
      danger: true,
    }))) return;
    if (signedIn && (route.mode !== "edit" || first.source !== "chatgpt")) await access("logout");
    back();
  }
  function resetAccess(next: ProviderConnection, clear: boolean) {
    generation.current++;
    setCatalog([]); setKey(undefined); setVisible(false); setFailure(""); setStatus("");
    if (clear) setSlug(undefined);
    setAccount({ ...account, provider:next, ...(clear && {models:[],inactive:[]}) });
  }
  async function switchType(style: Provider, method: Source) {
    if (style === sdk && source === method) return;
    const clear = style !== sdk || method === "chatgpt" || subscription;
    if (clear && (models.length || account.inactive.length) && !await confirmAction(() => ({
      title: tr("connection.switchTitle"),
      message: tr("connection.clearWarning", { name: provider.name }),
      confirmLabel: tr("connection.switchClear"),
      danger: true,
    }))) return;
    const next: ProviderConnection = {id,name:provider.name,source:method};
    if (method === "custom") next.custom = {apiStyle:style,baseUrl:"",requiresKey:true};
    resetAccess(next, clear);
    if (!clear && method === "custom") {
      const local = (m: EnabledModel) => ({...m,spec:{...m.spec,nativeSearch:false}});
      setAccount({provider:next,models:models.map(local),inactive:account.inactive.map(local)});
    }
  }
  function move(i: number, delta: number) {
    const next = [...models];
    next.splice(i + delta,0,...next.splice(i,1));
    setAccount({...account,models:next});
  }
  const leave = () => void run(cancel);
  return <div className="set-stack agent-preferences" ref={top}>
    <div className="agent-preferences-header">
      <div className="agent-bar">
        <div className="agent-actions"><button className="pill-btn ghost" disabled={busy} onClick={leave}><ArrowLeft size={14}/>{tr("models.connections")}</button>
          <ChevronRight size={14}/><strong>{tr(`connection.${route.mode}`)}</strong></div>
        <div className="agent-actions"><button className="pill-btn" disabled={busy} onClick={leave}>{tr("common.cancel")}</button>
          <button className="pill-btn cta" disabled={stale || busy || !provider.name.trim()} onClick={() => void run(() =>
            save({...account,provider:{...provider,name:provider.name.trim()}},key))}><Check size={13}/>{tr("connection.save")}</button></div>
      </div>
      {(failure || status || busy || stale) && <div role="status" className="studio-notice" data-tone={failure || stale ? "danger" : "info"}>
        {stale ? tr("connection.conflict") : failure ? <Diagnostics summary="errors.connectionAction" detail={failure} /> : (status === "login" ? tr("connection.authorize") : status ? manageMessage(status) : tr("common.processing"))}</div>}
    </div>
    <section className="set-group" inert={busy}>
      <div className="agent-bar"><h3><span className="connection-step">1</span>{tr("connection.info")}</h3><ProviderLogo provider={provider} framed/></div>
      <div className="set-grid-2">
        <label className="agent-field">{tr("connection.displayName")}<input className="input-box" value={provider.name} placeholder={tr("connection.example")}
          onChange={e => setAccount({...account,provider:{...provider,name:e.target.value}})}/></label>
        <div className="agent-field">{tr("connection.sdk")}<Select label={tr("connection.sdk")} value={sdk} options={sdkOptions} width="100%" menuWidth={238} disabled={signedIn}
          onChange={style => { if (style !== sdk) void run(() => switchType(style,methods(style)[0])); }}/></div>
        <div className="agent-field">{tr("connection.type")}<Select label={tr("connection.type")} value={source} width="100%" disabled={signedIn || sdk === "openai-compatible"}
          options={methods(sdk).map(value => ({value,label:value === "custom" ? tr("connection.custom") : sourceNames[value]}))}
          onChange={method => void run(() => switchType(sdk,method))}/></div>
        {source === "custom" && custom ? <label className="agent-field">{tr("connection.endpoint")}<input className="input-box mono" value={custom.baseUrl}
          placeholder="https://example.com/v1" onChange={e => resetAccess({...provider,custom:{...custom,baseUrl:e.target.value}},false)}/></label>
          : source !== "custom" && <label className="agent-field">{tr("connection.endpoint")}<input className="input-box mono" readOnly value={endpoints[source]}/></label>}
      </div>
      {custom && <div className="agent-actions">{tr("connection.requiresKey")}<Switch aria-label={tr("connection.requiresKey")} checked={custom.requiresKey}
        onChange={requiresKey => resetAccess({...provider,custom:{...custom,requiresKey}},false)}/></div>}
      {subscription ? <div className="agent-actions">
        <span className="badge badge-accent">{signedIn ? tr("connection.authorized") : tr("common.unauthorized")}</span>
        <button className="pill-btn" onClick={() => void run(() => access("login"))}>{signedIn ? tr("connection.reauthorize") : tr("connection.browser")}</button>
        <button className="pill-btn" disabled={!signedIn} onClick={() => void run(() => access("logout"))}>{tr("connection.logout")}</button>
        <button className="pill-btn" onClick={() => void run(() => access("usage"))}>{tr("connection.usage")}</button>
        <small>{tr("connection.immediate")}</small>
      </div> : custom?.requiresKey !== false && <div className="agent-actions">
        <span>{tr("common.apiKey")}</span><input className="input-box mono flex-1" autoComplete="off" type={visible ? "text" : "password"} aria-label={tr("common.apiKey")}
          placeholder={key === "" ? tr("connection.clearOnSave") : mask || tr("connection.enterKey")} value={key ?? ""} onChange={e => setKey(e.target.value || undefined)}/>
        <button className="pill-btn" disabled={!key} onClick={() => setVisible(!visible)}>{visible ? tr("common.hide") : tr("common.show")}</button>
        <button className="pill-btn" disabled={!mask && !key} onClick={() => setKey(mask && key === undefined ? "" : undefined)}>
          {key === "" ? tr("connection.undoClear") : key && mask ? tr("common.restore") : tr("common.clear")}</button>
      </div>}
      {route.mode === "copy" && <small>{tr("connection.copyHint")}</small>}
    </section>
    <section className="set-group" inert={busy}>
      <div className="agent-bar"><h3><span className="connection-step">2</span>{tr("connection.enabled")}<small>· {models.length}</small></h3>
        <div className="agent-actions">
          <button className="pill-btn ghost" onClick={() => void run(() => access("catalog"))}><RefreshCw size={13}/>{tr("connection.sync")}</button>
          <button className="pill-btn active" onClick={() => setPicker(true)}><ListChecks size={14}/>{tr("connection.configure")}</button>
        </div>
      </div>
      {!models.length && <div className="studio-empty">{tr("connection.empty")}</div>}
      <div>{models.map((model,index) => {
        const active = model.id.slug === slug;
        const entry = catalog.find(item => item.slug === model.id.slug);
        return <div key={model.id.slug} className="enabled-model" ref={model.id.slug === route.slug ? initialRow : null}>
          <button className="enabled-model-row" aria-expanded={active} onClick={() => setSlug(active ? undefined : model.id.slug)}>
            <ProviderLogo provider={provider} slug={model.id.slug} framed/><span className="agent-field"><strong>{model.label}</strong><small className="mono">{model.id.slug}</small></span>
            <Capabilities provider={provider} models={[model]}/><small className="mono" title={model.spec.context?.contextWindow.toLocaleString(currentLocale())}>{contextSize(model)}</small>
            {active ? <ChevronDown size={14}/> : <ChevronRight size={14}/>}
          </button>
          {active && <>
            <ModelEditor model={model} provider={provider} config={preview} catalog={entry} busy={busy}
              update={next => setAccount({...account,models:models.map(m => m === model ? next : m)})}
              test={role => void run(() => access("test",model,role))}/>
            <div className="agent-actions model-order">
              <button className="pill-btn compact ghost" disabled={!index} onClick={() => move(index,-1)}><ArrowUp size={12}/>{tr("common.up")}</button>
              <button className="pill-btn compact ghost" disabled={index === models.length-1} onClick={() => move(index,1)}><ArrowDown size={12}/>{tr("common.down")}</button>
            </div>
          </>}
        </div>;
      })}</div>
    </section>
    {picker && <ModelPicker account={account} catalog={catalog} close={() => setPicker(false)} apply={items => {
      const next = selectModels(account,items,config);
      setAccount(next); setPicker(false);
      if (!next.models.some(m => m.id.slug === slug)) setSlug(undefined);
    }}/>}
  </div>;
}
