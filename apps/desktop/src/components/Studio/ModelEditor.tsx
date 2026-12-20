import { currentLocale, tr } from "../../i18n/index.ts";
import { useState } from "react";
import { SlidersHorizontal } from "lucide-react";
import { builtInFacts, createSpec, levels, modelKey, protocolStyle, requestBudget, styleOf, supportedLevels, supports,
  type AgentConfig, type CatalogItem, type EnabledModel, type ModelSpec, type Protocol, type ProviderConnection, type Reasoning, type Role } from "../../../agent/modelCatalog.ts";
import { Select } from "./Select";
import { Switch } from "./Switch";
import { roleKeys, roles } from "./connections";
import { DialogSurface } from "./DialogSurface";

const protocols: Record<Protocol,string> = { deepseek:"DeepSeek Chat", anthropic:"Anthropic Messages", gemini:"Gemini GenerateContent", gemini_tts:"Gemini TTS", lyria:"Lyria Interactions", gemini_decisions:"Gemini Decisions", responses:"OpenAI Responses", chat:"OpenAI Chat Completions", openai_speech:"OpenAI Speech" };
const fields = { get contextWindow() { return tr("models.context"); }, get maxInput() { return tr("models.input"); }, get maxOutput() { return tr("models.output"); }, get outputReserve() { return tr("models.reserve"); } } as const;
const capabilities = { get streaming() { return tr("models.stream"); }, get tools() { return tr("models.toolCalls"); }, get images() { return tr("models.image"); }, get audioInput() { return tr("models.listening"); }, get nativeSearch() { return tr("models.nativeSearch"); } };
const budgets = [{value:"max",get label() { return tr("models.maximum"); }}, ...[128,256,512].map(v=>({value:String(v*1024),label:v+"K"})), {value:"custom",get label() { return tr("models.customLimit"); }}];

interface EditorProps {
  config: AgentConfig; provider: ProviderConnection; model: EnabledModel; catalog?: CatalogItem;
  update(model: EnabledModel): void; test(role:Role):void; busy:boolean;
}

export function ModelEditor(props: EditorProps) {
  const { model, update, provider, busy, test } = props;
  const [editing, setEditing] = useState(false);
  const [custom,setCustom]=useState(false);
  const spec = model.spec;
  const context = spec.context;
  const patch = (changes:Partial<ModelSpec>) => update({...model,spec:{...spec,...changes}});
  const adjust = (changes:Partial<NonNullable<ModelSpec["context"]>>) => context && patch({context:{...context,...changes}});
  const activeBudget = context?.budget == null ? "max" : custom || !budgets.some(b=>b.value===String(context.budget)) ? "custom" : String(context.budget);
  let limit: number | undefined;
  if (context) { try { limit=requestBudget(model).input; } catch { /* Incomplete drafts are editable. */ } }
  return <div className="model-editor set-stack">
    {context && <>
      <div className="set-grid-2">
        <div className="agent-field">{tr("models.budget")}<Select label={tr("models.budget")} width="100%" value={activeBudget} options={budgets} onChange={value=>{
          setCustom(value==="custom");
          adjust({budget:value==="max"?null:value==="custom"?limit??1:Number(value)});
        }}/></div>
        {activeBudget==="custom" && <label className="agent-field">{tr("models.tokens")}<input type="number" min={1} className="input-box" value={context.budget??""} onChange={e=>adjust({budget:Number(e.target.value)})}/></label>}
        <div className="agent-field">{tr("models.effort")}<Select label={tr("models.effort")} width="100%" value={spec.reasoning} options={supportedLevels(spec).map(value=>({value,label:tr(`models.${value}`)}))} onChange={reasoning=>patch({reasoning})}/></div>
      </div>
      <small className="ui-text-3">{tr("models.effortHint", { limit: limit ? tr("models.available") + limit.toLocaleString(currentLocale()) + " tokens" : tr("models.checkLimits") })}</small>
    </>}
    <Prices {...props}/>
    <div className="agent-actions">
      <button className="pill-btn active" disabled={busy} onClick={()=>setEditing(true)}><SlidersHorizontal size={13}/>{tr("models.specs")}</button>
      {roleKeys.filter(role=>supports(spec,provider.source,role)).map(role=>
        <button key={role} className="pill-btn" disabled={busy} onClick={()=>test(role)}>{tr("models.test", { role: roles[role] })}</button>)}
    </div>
    {editing && <Specification {...props} close={()=>setEditing(false)}/>}
  </div>;
}

function Specification({ config, provider, model: initial, catalog, update: apply, close }: EditorProps & {close():void}) {
  const [model, update] = useState(initial);
  const [from,setFrom] = useState("");
  const [selected,setSelected] = useState("");
  const spec = model.spec;
  const context = spec.context;
  const subscription = provider.source === "chatgpt";
  const style = styleOf(provider);
  const options = (Object.keys(protocols) as Protocol[]).filter(p=> subscription ? p==="responses" : style===protocolStyle(p));
  const groups = [
    ...config.providers.map(p => ({id:p.id, name:p.name,
      items:config.models.filter(m => m.id.providerId === p.id && modelKey(m.id) !== modelKey(model.id))})),
    { id:"imported", name:tr("models.importedSpec"), items:config.facts },
    { id:"builtin", name:tr("models.builtIn"), items:builtInFacts },
  ].map(g=>({...g,items:g.items.filter(m=>options.includes(m.spec.protocol))})).filter(g=>g.items.length);
  const templates = groups.find(g=>g.id===from)?.items ?? [];
  function copySpec() {
    const next = structuredClone(templates[Number(selected)].spec);
    if (subscription) {
      next.audioInput=false; next.images=spec.images;
      next.reasoningMap={...spec.reasoningMap}; next.reasoning=spec.reasoning;
    }
    if (provider.source==="custom") next.nativeSearch=false;
    update({...model,spec:next});
    setFrom(""); setSelected("");
  }
  const patch = (changes:Partial<ModelSpec>) => update({...model,spec:{...spec,...changes}});
  const adjust = (changes:Partial<NonNullable<ModelSpec["context"]>>) => context && patch({context:{...context,...changes}});
  const level = (key:Exclude<Reasoning,"default">,text:string) => {
    const map={...spec.reasoningMap};
    if (text==="") delete map[key];
    else map[key]=text==="-"?null:/^\d+$/.test(text)?Number(text):text;
    patch({reasoningMap:map, reasoning:spec.reasoning===key&&!Object.hasOwn(map,key)?"default":spec.reasoning});
  };
  const music=spec.music??{maxSeconds:180,wavOutput:false,continuation:false};
  const ref=music.referenceAudio;
  const fact=[...config.facts,...builtInFacts].find(f=>f.slug===model.id.slug && protocolStyle(f.spec.protocol)===style);
  return <DialogSurface title={tr("models.specs")} description={provider.name+" / "+model.id.slug} close={close}
    footer={<><small>{tr("models.localOnly")}</small><div className="agent-actions">
      <button className="pill-btn" onClick={close}>{tr("common.cancel")}</button>
      <button className="pill-btn cta" onClick={()=>{apply(model);close();}}>{tr("models.apply")}</button>
    </div></>}>
    <div className="agent-field">{tr("models.copyFrom")}
      <div className="model-copy">
        <Select label={tr("models.sourceConnection")} value={from} width="100%" menuWidth={210}
          options={[{value:"",label:tr("models.selectConnection")},...groups.map(g=>({value:g.id,label:g.name}))]}
          onChange={id=>{setFrom(id);setSelected("");}}/>
        <Select label={tr("models.sourceModel")} value={selected} width="100%" menuWidth={270} disabled={!templates.length}
          options={[{value:"",label:tr("models.selectModel")},...templates.map((m,i)=>({value:String(i),label:m.label,description:protocols[m.spec.protocol]}))]}
          onChange={setSelected}/>
        <button className="pill-btn" disabled={!selected} onClick={copySpec}>{tr("models.copy")}</button>
      </div>
    </div>
    <div className="set-grid-2">
      <label className="agent-field">{tr("connection.displayName")}<input className="input-box" value={model.label} onChange={e=>update({...model,label:e.target.value})}/></label>
      <div className="agent-field">{tr("models.protocol")}<Select label={tr("models.protocol")} value={spec.protocol} width="100%" menuWidth={250} options={options.map(value=>({value,label:protocols[value]}))} disabled={options.length===1}
        onChange={value=>{if(value!==spec.protocol) update({...model,spec:createSpec(value)});}}/></div>
    </div>
    {fact && <small className="ui-text-3" title={fact.sourceUrl}>{tr("models.reference", { date: fact.verifiedOn, url: fact.sourceUrl })}</small>}
    {context && <>
      <div className="agent-checks">{(Object.keys(capabilities) as (keyof typeof capabilities)[]).filter(k=>
        (k!=="audioInput" || (!subscription && ["responses","gemini"].includes(spec.protocol))) &&
        (k!=="nativeSearch" || (provider.source==="openai" || provider.source==="google"))
      ).map(k=><label key={k}><input type="checkbox" checked={spec[k]} onChange={e=>patch({[k]:e.target.checked})}/>{capabilities[k]}</label>)}</div>
      <div className="model-limits">{(Object.keys(fields) as (keyof typeof fields)[]).map(key=>
        <label key={key} className="agent-field">{fields[key]}<input className="input-box mono" type="number" min={1} value={context[key]||""}
          placeholder={tr("models.requiredValue")} onChange={e=>adjust({[key]:Number(e.target.value)})}/></label>)}</div>
      <details><summary>{tr("models.mapping")}</summary>
        <div className="model-limits">{levels.map(k=>k==="default" ? null :
          <label className="agent-field" key={k}>{tr(`models.${k}`)}
            <input className="input-box mono" disabled={subscription && !!catalog?.efforts} placeholder={tr("models.unsupported")} value={spec.reasoningMap[k]===null?"-":spec.reasoningMap[k]??""}
              onChange={e=>level(k,e.target.value)}/></label>)}</div>
        <small className="ui-text-3">{tr("models.mappingHint")}{style==="google" && tr("models.numeric")}</small>
      </details>
    </>}
    {spec.protocol==="lyria" && <>
      <div className="agent-checks">
        <label><input type="checkbox" checked={music.continuation} onChange={e=>patch({music:{...music,continuation:e.target.checked}})}/>{tr("models.continuation")}</label>
        <label><input type="checkbox" checked={music.wavOutput} onChange={e=>patch({music:{...music,wavOutput:e.target.checked}})}/>{tr("models.wav")}</label>
        <label><input type="checkbox" checked={!!ref} onChange={e=>patch({music:{...music,referenceAudio:e.target.checked?{minSeconds:3,maxSeconds:307,instrumentalOnly:true}:undefined}})}/>{tr("models.referenceAudio")}</label>
        {ref&&<label><input type="checkbox" checked={ref.instrumentalOnly} onChange={e=>patch({music:{...music,referenceAudio:{...ref,instrumentalOnly:e.target.checked}}})}/>{tr("models.instrumental")}</label>}
      </div>
      <div className="model-limits">
        <label className="agent-field">{tr("models.maxDuration")}<input type="number" className="input-box" min={1} max={600} value={music.maxSeconds} onChange={e=>patch({music:{...music,maxSeconds:Number(e.target.value)}})}/></label>
        {ref&&(["minSeconds","maxSeconds"] as const).map(k=><label key={k} className="agent-field">{tr("models.duration", { bound: k==="minSeconds"?tr("models.min"):tr("models.upperBound") })}<input type="number" className="input-box" min={1} max={600} value={ref[k]} onChange={e=>patch({music:{...music,referenceAudio:{...ref,[k]:Number(e.target.value)}}})}/></label>)}
      </div>
    </>}
    {supports(spec,provider.source,"speech") && <div className="set-grid-2">
      <label className="agent-field">{tr("common.sound")}<input className="input-box" value={spec.voice} onChange={e=>patch({voice:e.target.value})}/></label>
      <div className="set-row">{tr("models.tone")}<Switch aria-label={tr("models.tone")} checked={spec.directions} onChange={directions=>patch({directions})}/></div>
    </div>}
  </DialogSurface>;
}

function Prices({config,model,provider,update}:EditorProps){
  const rates=model.rates;
  const references=provider.source==="chatgpt"?config.models.filter(m=>m.id.slug===model.id.slug&&m.rates&&
    config.providers.some(p=>p.id===m.id.providerId&&p.source!=="chatgpt")):[];
  return <details>
    <summary className="ui-text-2">{tr("models.estimate", { pricing: rates?rates.currency:model.priceFrom?tr("models.apiRate"):tr("models.unpriced") })}</summary>
    <div className="set-stack">
      <Select label={tr("models.pricing")} width="100%" options={[{value:"off",label:tr("models.noPrice")},{value:"manual",label:tr("models.manualPrice")},
        ...references.map(m=>({value:modelKey(m.id),label:tr("models.priceFrom", { name: config.providers.find(p=>p.id===m.id.providerId)?.name ?? m.id.providerId })}))]}
        value={rates?"manual":model.priceFrom?modelKey(model.priceFrom):"off"}
        onChange={v=>update({...model,priceFrom:references.find(m=>modelKey(m.id)===v)?.id,
          rates:v==="manual"?{currency:"CNY",input:0,cached:0,output:0,call:0}:undefined})}/>
      {rates&&<>
        <Select label={tr("models.currency")} width="100%" value={rates.currency} options={["CNY","USD","EUR"].map(value=>({value,label:value}))}
          onChange={currency=>update({...model,rates:{...rates,currency:currency as typeof rates.currency}})}/>
        <div className="set-grid-2">{([["input",tr("models.inputPrice")],["cached",tr("models.cachedPrice")],["output",tr("models.outputPrice")],["call",tr("models.perRequest")]] as const).map(([k,label])=>
          <label key={k} className="agent-field">{label}<input className="input-box" type="number" min={0} step="any" value={rates[k]} onChange={e=>update({...model,rates:{...rates,[k]:Number(e.target.value)}})}/></label>)}</div>
      </>}
      <small className="ui-text-3">{tr("models.costHint")}</small>
    </div>
  </details>;
}
