import { Archive, ArchiveRestore, Copy, FolderOpen, Trash2, X } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { fileActions } from "./fileMenus";
import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { confirmAction } from "../../services/dialogs";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { bridge } from "../../services/bridge";
import { flushUiSettings, replaceUiSettings, type Snapshot } from "../../services/uiSettings";
import { useProjectStore } from "../../store/projectStore";
import type { AppSettings, AppSettingsSnapshot, ActiveProject, ResourcePaths } from "../../types/schema";
import { Select } from "./Select";
import { Switch } from "./Switch";

const areaLabels = {
  entry: "storage.usageEntry",
  project: "storage.usageProject",
  trackFiles: "storage.usageTrackFiles",
  clips: "storage.usageClips",
  blobs: "storage.usageBlobs",
  media: "storage.usageMedia",
  history: "storage.usageHistory",
  proposals: "storage.usageProposals",
  sessions: "storage.usageSessions",
  exports: "storage.usageExports",
  recovery: "storage.usageRecovery",
  cache: "storage.usageCache",
  temp: "storage.usageTemp",
  config: "storage.usageConfig",
  paths: "storage.usagePaths",
  ui: "storage.usageUi",
  agent: "storage.usageAgent",
  voices: "storage.usageVoices",
  plugins: "storage.usagePlugins",
  singers: "storage.usageSingers",
  adaptersIndex: "storage.usageAdaptersIndex",
  models: "storage.usageModels",
  webview: "storage.usageWebview",
  logs: "storage.usageLogs",
  runtime: "storage.usageRuntime",
} as const;
interface Report {entries:{area:keyof typeof areaLabels;path:string;bytes:number}[];scheduled:boolean;webview:boolean}
const size=(bytes:number)=>bytes<1024?bytes+" B":bytes<1048576?(bytes/1024).toFixed(1)+" KiB":bytes<1073741824?(bytes/1048576).toFixed(1)+" MiB":(bytes/1073741824).toFixed(2)+" GiB";
export function StorageUsage({instanceId}:{instanceId?:string}){
  const [report,setReport]=useState<Report>();
  const [error,setError]=useState("");
  const [busy,setBusy]=useState(false);
  useEffect(()=>{
    let active=true;
    void invoke<Report>("storage_report",{instanceId}).then(r=>{if(active)setReport(r);}).catch(e=>{if(active)setError(String(e));});
    return ()=>{active=false;};
  },[instanceId]);
  async function clear(enable:boolean,webview=false){
    setBusy(true);setError("");
    try{
      const scope=webview?"webview":instanceId?"project":"application";
      setReport(await invoke<Report>("schedule_cache_cleanup",{scope,instanceId,enable}));
    }catch(e){setError(String(e));}finally{setBusy(false);}
  }
  return <div className="set-group">
    <div className="set-row"><h3>{instanceId?tr("storage.projectCache"):tr("storage.appCache")}</h3>
      {report&&<span>{size(report.entries.reduce((n,row)=>n+row.bytes,0))}</span>}</div>
    {error&&<span className="ui-text-danger" role="alert">{error}</span>}
    {!report&&!error&&<small>{tr("storage.calculating")}</small>}
    {report?.entries.map(row=><div key={row.path} className="storage-entry">
      <span>{tr(areaLabels[row.area])}</span><span className="mono" title={row.path}>{row.path}</span><span>{size(row.bytes)}</span>
    </div>)}
    <small>{tr("storage.restart", { detail: instanceId?tr("storage.projectCleanup"):tr("storage.appCleanup") })}</small>
    {report&&<div className="agent-actions">
      <button className="pill-btn" disabled={busy} onClick={()=>void clear(!report.scheduled)}>{report.scheduled?tr("storage.cancelCleanup"):instanceId?tr("storage.clearProject"):tr("storage.clearApp")}</button>
      {!instanceId&&<button className="pill-btn" disabled={busy} onClick={()=>void clear(!report.webview,true)}>{report.webview?tr("storage.cancelWebView"):tr("storage.clearWebView")}</button>}
    </div>}
  </div>;
}

function DirectoryField({label,value,placeholder,update}:{label:string;value:string;placeholder?:string;update(value:string):void}){
  const browse = async () => {
    const path = await open({ directory: true, title: label });
    if (path) update(path);
  };
  return <div className="agent-field" onContextMenu={event => openMenu(event, [
    [item(FolderOpen, tr("common.browse"), browse)],
    value ? fileActions(value) : [],
    [!!value && item(X, tr("common.clear"), () => update(""))],
  ])}>{label}
    <div className="agent-actions">
      <input className="input-box mono flex-1" aria-label={label} value={value} placeholder={placeholder} onChange={e=>update(e.target.value)}/>
      <button className="pill-btn" onClick={() => void browse()}>{tr("common.browse")}</button>
      <button className="pill-btn" disabled={!value} onClick={()=>update("")}>{tr("common.clear")}</button>
    </div>
  </div>;
}

const jsonFilter=[{name:"JSON",extensions:["json"]}];
export function ResourcePreferences({snapshot}:{snapshot:AppSettingsSnapshot}){
  const [paths,setPaths]=useState(snapshot.settings.paths);
  const [status,setStatus]=useMessage();
  const [busy,setBusy]=useState(false);
  useEffect(()=>setPaths(snapshot.settings.paths),[snapshot.settings.preferences.revision]);
  const patch=(delta:Partial<ResourcePaths>)=>{setPaths({...paths,...delta});setStatus("");};
  async function apply(action:"save"|"import"|"export"|"reset"){
    setBusy(true);
    try{
      await flushUiSettings();
      const exporting=action==="export";
      const path=exporting?await save({defaultPath:"humhum-settings.json",filters:jsonFilter}):action==="import"?await open({filters:jsonFilter}):null;
      if((exporting||action==="import")&&!path)return;
      const pkg=action==="save"?null:await invoke<{settings:AppSettings;ui:Snapshot}>("application_file",{path,export:exporting});
      if(exporting){setStatus(() => tr("storage.exported"));return;}
      if (pkg && !await confirmAction(() => ({
        title: action === "reset" ? tr("storage.resetTitle") : tr("storage.importTitle"),
        message: tr("storage.replaceHint"),
        confirmLabel: action === "reset" ? tr("storage.defaults") : tr("storage.replace"),
        danger: true,
      }))) return;
      const next=pkg?.settings??{...snapshot.settings,paths};
      const settingsSnapshot=await bridge.updateSettings({...next,preferences:{...next.preferences,revision:snapshot.settings.preferences.revision}});
      useProjectStore.setState({settingsSnapshot});setPaths(settingsSnapshot.settings.paths);
      if(pkg)await replaceUiSettings(pkg.ui);
      setStatus(() => tr("storage.saved"));
    }catch(e){setStatus(String(e));}finally{setBusy(false);}
  }
  return <div className="set-group">
    <h3>{tr("storage.resources")}</h3>
    <DirectoryField label={tr("storage.projects")} value={paths.project_directory??""} placeholder={snapshot.default_projects_dir} update={v=>patch({project_directory:v||null})}/>
    <DirectoryField label={tr("storage.imports")} value={paths.import_directory??""} placeholder={tr("storage.unset")} update={v=>patch({import_directory:v||null})}/>
    <DirectoryField label={tr("storage.profiles")} value={paths.profiles_directory??""} placeholder={tr("storage.builtIn")} update={v=>patch({profiles_directory:v||null})}/>
    {(["adapter_search_paths","vst3_preset_search_paths"] as const).map(k=><div className="set-stack" key={k}>
      <div className="set-row"><strong>{k==="adapter_search_paths"?tr("storage.adapters"):tr("storage.presets")}</strong>
        <button className="pill-btn" onClick={()=>void open({directory:true}).then(path=>{if(path)patch({[k]:[...new Set([...paths[k],path])]});})}>{tr("storage.addFolder")}</button></div>
      {paths[k].map((path,i)=><div className="set-row" key={path}
          onContextMenu={event => openMenu(event, [
            fileActions(path),
            [item(X, tr("common.remove"), () => patch({ [k]: paths[k].filter((_, j) => j !== i) }), { danger: true })],
          ])}><span className="mono truncate" title={path}>{path}</span>
        <button className="pill-btn" onClick={()=>patch({[k]:paths[k].filter((_,j)=>j!==i)})}>{tr("common.remove")}</button></div>)}
    </div>)}
    <small>{tr("storage.resourceHint")}</small>
    <div className="agent-actions"><button className="pill-btn cta" disabled={busy} onClick={()=>void apply("save")}>{tr("storage.savePaths")}</button>
      <button className="pill-btn" disabled={busy} onClick={()=>void apply("export")}>{tr("storage.export")}</button>
      <button className="pill-btn" disabled={busy} onClick={()=>void apply("import")}>{tr("storage.import")}</button>
      <button className="pill-btn" disabled={busy} onClick={()=>void apply("reset")}>{tr("storage.reset")}</button></div>
    {status&&<small role="status">{status}</small>}
  </div>;
}

import {Organization} from "../Lab/Create";
export const projectTabs=["project","organization","render","transfer","sessions","project-storage"] as const;
export type ProjectTab=typeof projectTabs[number];

export function ProjectPreferences({active,tab}:{active:ActiveProject;tab:ProjectTab}){
  const project=useProjectStore(s=>s.project);
  const update=useProjectStore(s=>s.updateProjectSettings);
  const [draft,setDraft]=useState(active.settings.export);
  const [status,setStatus]=useMessage();
  const saved=active.settings.export;
  useEffect(()=>setDraft(saved),[saved.format,saved.sample_rate,saved.stems]);
  async function apply(){
    try{
      if(useProjectStore.getState().activeProject?.instance_id!==active.instance_id)throw new Error(tr("storage.changed"));
      await update({export:draft});setStatus(() => tr("storage.savedProject"));
    }catch(e){setStatus(String(e));}
  }
  if(tab==="organization")return <Organization/>;
  if(tab==="project-storage")return <StorageUsage instanceId={active.instance_id}/>;
  if(tab==="sessions")return <SessionPreferences active={active}/>;
  if(tab==="project")return <section className="set-group"
    onContextMenu={event => openMenu(event, [
      [item(Copy, tr("context.copyName"), () => copyText(active.name))], fileActions(active.root),
    ])}>
    <div className="set-row"><h3>{active.name}</h3><button className="pill-btn" onClick={()=>void invoke("reveal_storage",{path:active.root}).catch(e=>setStatus(String(e)))}>{tr("shell.projectFolder")}</button></div>
    <span className="mono break-all">{active.root}</span>
    <div className="set-row">{tr("storage.id")}<span className="mono">{project?.id}</span></div>
    <div className="set-row">{tr("storage.tracks")}<span>{project?.tracks.length}</span></div>
    <div className="set-row">{tr("storage.collapsed")}<span>{active.settings.view.collapsed_tracks.length}</span></div>
    <small>{tr("storage.projectHint")}</small>
    {status&&<small>{status}</small>}
  </section>;
  return <section className="set-group">
    {tab==="render"?<>
      <h3>{tr("settings.render")}</h3>
      <div className="set-row">{tr("storage.sampleRate")}<span>{project?.global.sample_rate} Hz</span></div>
      <div className="set-row">{tr("storage.exportFormat")}<Select label={tr("audio.exportFormat")} value={draft.format}
        options={[{value:"wav24",label:tr("exportMix.pcm")},{value:"wav32_float",label:tr("exportMix.wav")},{value:"flac",label:"FLAC"}]} onChange={format=>setDraft({...draft,format})}/></div>
      <div className="set-row">{tr("audio.exportRate")}<Select label={tr("audio.exportRate")} value={String(draft.sample_rate)}
        options={[44100,48000,96000].map(v=>({value:String(v),label:v+" Hz"}))} onChange={v=>setDraft({...draft,sample_rate:Number(v)})}/></div>
      <div className="set-row">{tr("storage.stems")}<Switch aria-label={tr("storage.stems")} checked={draft.stems} onChange={stems=>setDraft({...draft,stems})}/></div>
    </>:<>
      <h3>{tr("settings.transfer")}</h3>
      <small>{tr("storage.mediaHint")}</small>
      <button className="pill-btn" onClick={async()=>{
        try{
          const source=await open({directory:true,title:tr("storage.batch"),defaultPath:active.root});
          if(!source)return;
          const destination=await open({directory:true,title:tr("storage.destination")});
          if(!destination)return;
          const target=await invoke<string>("copy_export_batch",{instanceId:active.instance_id,source,destination});
          setStatus(() => tr("storage.copied")+target);
        }catch(e){setStatus(String(e));}
      }}>{tr("storage.copyBatch")}</button>
    </>}
    <div className="agent-actions"><button className="pill-btn cta" onClick={()=>void apply()}>{tr("storage.saveProject")}</button><small role="status">{status}</small></div>
  </section>;
}

interface SessionRow { id:string; title:string; archived?:boolean }
function SessionPreferences({active}:{active:ActiveProject}){
  const [sessions,setSessions]=useState<SessionRow[]>([]);
  const [error,setError]=useState("");
  const instanceId=active.instance_id;
  useEffect(()=>{
    let active=true;
    const refresh=()=>void invoke<SessionRow[]>("read_agent_sessions",{instanceId}).then(rows=>{if(active)setSessions(rows);}).catch(e=>{if(active)setError(String(e));});
    const stop=listen<{instanceId:string;error?:string}>("humhum://session-result",({payload})=>{
      if(payload.instanceId===instanceId){setError(payload.error||"");refresh();}
    });
    refresh();
    return ()=>{active=false;void stop.then(fn=>fn());};
  },[instanceId]);
  async function act(session:SessionRow,action:"archive"|"delete"){
    if (action === "delete" && !await confirmAction(() => ({
      title: tr("storage.deleteTitle"),
      message: tr("storage.deleteSessionHint", { title: session.title }),
      detail: tr("storage.keepMedia"),
      confirmLabel: tr("storage.deleteSession"),
      danger: true,
    }))) return;
    await emitTo("main","humhum://session-command",{instanceId,id:session.id,action});
  }
  return <section className="set-group"><h3>{tr("settings.sessions")}</h3>
    <small>{tr("storage.sessionsHint")}</small>
    {error&&<span role="alert">{error}</span>}
    {!sessions.length&&!error&&<span>{tr("storage.noSessions")}</span>}
    {sessions.map(s=><div className="set-row" key={s.id}
      onContextMenu={event => openMenu(event, [
        [item(s.archived ? ArchiveRestore : Archive, tr(s.archived ? "common.restore" : "storage.archive"), () => act(s, "archive"))],
        [
          item(Copy, tr("context.copyTitle"), () => copyText(s.title)),
          item(Copy, tr("context.copyId"), () => copyText(s.id)),
        ],
        [item(Trash2, tr("storage.deleteSession"), () => act(s, "delete"), { danger: true })],
      ])}>
      <span className="truncate">{s.title}</span>
      <div className="agent-actions"><button className="pill-btn" onClick={()=>void act(s,"archive")}>{s.archived?tr("common.restore"):tr("storage.archive")}</button>
        <button className="pill-btn" onClick={()=>void act(s,"delete")}>{tr("common.delete")}</button></div>
    </div>)}
  </section>;
}
