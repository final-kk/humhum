import { eventStroke, keyLabel, primary } from "../../shortcuts/keymap";
import { useMessage } from "../../i18n/useMessage.ts";
import { currentLocale, tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { Loader2, Sparkles } from "lucide-react";
import { useEffect, useState } from "react";
import { candidates, modelKey } from "../../../agent/modelCatalog.ts";
import { modelOption } from "../ProviderLogo";
import { continuationIssue, type MusicSource } from "./musicSource";
import type { AudioArtifact, AudioGeneration } from "../../../agent/protocol.ts";
import { currentMusicTarget, GeneratedAudioCard } from "../Agent/GeneratedMedia";
import { useAgentStore } from "../Agent/agentStore";
import { useProjectStore } from "../../store/projectStore";
import { Select, type SelectOption } from "./Select";
import { StudioDialog } from "./StudioDialogs";
import { TextArea } from "./TextArea";

export function MusicGeneration({ open, source, close }: { source?:MusicSource;open: boolean; close(): void }) {
  const config = useAgentStore(state => state.settings?.settings);
  const available = config?.bindings.music ? candidates(config, "music") : [];
  const choices: SelectOption<string>[] = available.map(m => modelOption(config!, m));
  const selectedTrack = useProjectStore((state) =>
    state.selectedTrackId ? state.trackMetaById[state.selectedTrackId] : undefined
  );
  const sessionId = useProjectStore((state) => state.projectVersion?.session_id);
  const branch=useProjectStore(s=>s.projectVersion?.branch);
  const tracks=useProjectStore(s=>s.project?.tracks);
  const clips=tracks?.flatMap(t=>t.clips.filter(c=>c.content.type==="audio").map(c=>({track:t,clip:c})))??[];
  const ready=!!sessionId;
  const [assets,setAssets]=useState<AudioArtifact[]>([]);
  const [mode,setMode]=useState<"new"|"continue"|"info">("new");
  const [base,setBase]=useState<AudioGeneration>();
  const [origin,setOrigin]=useState<string>();
  const [ref,setRef]=useState<AudioArtifact>();
  const [instrumental,setInstrumental]=useState(false);
  const [store,setStore]=useState(false);
  const [wav,setWav]=useState(false);
  const [busy,setBusy]=useState(false);
  const [place,setPlace]=useState<"preview"|"cursor"|"track"|"replace">("cursor");
  const [receipt,setReceipt]=useState<{plan?:string;prompt?:string}>();
  const [choice, setChoice] = useState<string>();
  const [prompt, setPrompt] = useState("");
  const [job, setJob] = useState<string>();
  const [cancelPending, setCancelPending] = useState(false);
  const [status, setStatus] = useMessage();
  const [audio, setAudio] = useState<AudioArtifact>();
  const model = choice ?? modelKey(config?.bindings.music);
  const active = available.find(m => modelKey(m.id) === model);
  if (!active) choices.unshift({value:model,label:available.length?tr("common.reselect"):tr("music.noModel")});

  const cap=active?.spec.music;
  const limits=cap?.referenceAudio;
  const original=clips.find(c=>c.clip.id===origin);
  const parents=assets.filter(a=>a.generation?.continuation_id);
  const locked=!!job||busy;
  const conflict=mode==="continue"? continuationIssue(active,base) || (!store?tr("music.confirmStorage"):undefined)
    : ref&&!limits?tr("music.noReference")
    : ref&&limits&&(ref.seconds<limits.minSeconds||ref.seconds>limits.maxSeconds)?tr("music.invalidLength", { min: limits.minSeconds, max: limits.maxSeconds })
    : ref&&limits?.instrumentalOnly&&!instrumental?tr("music.confirmInstrumental")
    : store&&!cap?.continuation?tr("music.turnOffCloud")
    : wav&&!cap?.wavOutput?tr("music.disableWav"):undefined;
  function current(){
    const v=useProjectStore.getState().projectVersion;
    return v&&v.session_id===sessionId&&v.branch===branch;
  }
  async function stage(clipId?:string){
    const version=useProjectStore.getState().projectVersion;
    if(!version||!current())return;
    setBusy(true);setStatus(undefined);
    try{
      const item=await invoke<AudioArtifact|null>("stage_music_reference",{version,clipId});
      if(!item||!current())return;
      setAssets(old=>[item,...old.filter(a=>a.id!==item.id)]);
      setRef(item);setInstrumental(false);setOrigin(clipId);
    }catch(e){if(current())setStatus(String(e));}
    finally{setBusy(false);}
  }
  useEffect(()=>{
    setAudio(undefined);setStatus(undefined);setBase(undefined);setRef(undefined);setAssets([]);
    setPrompt("");setOrigin(undefined);setStore(false);setInstrumental(false);setWav(false);setMode("new");
  },[sessionId,branch]);
  useEffect(()=>{
    if(!open||!sessionId||locked)return;
    let keep=true;
    void invoke<AudioArtifact[]>("music_assets",{instanceId:sessionId}).then(list=>{
      if(keep)setAssets(old=>[...list,...old.filter(a=>!list.some(b=>a.id===b.id))]);
    }).catch(e=>{if(keep)setStatus(String(e));});
    setStatus(undefined);setStore(false);setInstrumental(false);setWav(false);
    setOrigin(source?.clipId);setBase(source?.generation);setRef(undefined);
    setMode(source?.action==="reference"||!source?"new":source.action);
    setPlace(source?"preview":"cursor");
    if(source){
      setAudio(undefined);setPrompt("");
      if(source.action==="reference"&&source.clipId)void stage(source.clipId);
    }
    return ()=>{keep=false;};
  },[open,source,sessionId,branch]);
  useEffect(()=>{
    setReceipt(undefined);
    if(!open||!base||!sessionId||mode==="new")return;
    let keep=true;
    void invoke<{plan?:string;prompt?:string}>("music_receipt",{instanceId:sessionId,id:base.artifact_id})
      .then(v=>{if(keep)setReceipt(v);}).catch(e=>{if(keep)setStatus(String(e));});
    return ()=>{keep=false;};
  },[open,base,sessionId,mode]);

  const target = open ? currentMusicTarget() : null;
  const targetTrack = selectedTrack?.kind === "audio" ? selectedTrack : undefined;

  async function generate() {
    const resolved = currentMusicTarget();
    if (!active || !resolved || locked || !prompt.trim()||conflict||!current()||mode==="info") return;
    if(place==="replace"){
      if(!original)return;
      resolved.trackId=original.track.id;
      resolved.beat=original.clip.start_beat;
    }else if(place==="track")resolved.trackId=undefined;
    const id = crypto.randomUUID();
    setJob(id);
    setStatus(undefined);
    try {
      const item=await invoke<AudioArtifact>("generate_music_ui", { jobId: id, prompt: prompt.trim(), model: active.id,
        options:{target:resolved,preview:place==="preview",replaceClipId:place==="replace"?origin:undefined,
          music:{reference_id:mode==="new"?ref?.id:undefined,continue_from:mode==="continue"?base?.artifact_id:undefined,instrumental,store,wav}}});
      if(current()){
        setAudio(item);setAssets(old=>[item,...old]);
        if(store&&!item.generation?.continuation_id)setStatus(() => tr("music.noId"));
      }
    } catch (error) {
      if(current())setStatus(String(error));
    } finally {
      setJob(undefined);
      setCancelPending(false);
    }
  }

  async function cancel() {
    setCancelPending(true);
    try {
      await invoke("cancel_music_ui", { jobId: job });
    } catch (error) {
      if(current())setStatus(String(error));
      setCancelPending(false);
    }
  }

  function handleClose() {
    if (locked) {
      setStatus(() => tr("music.busy"));
      return;
    }
    close();
  }

  if (!open) return null;

  return (
    <StudioDialog title={mode==="info"?tr("common.generationDetails"):tr("commands.generate")} close={handleClose} floating>
      <div className="dialog-body">
        {mode!=="info"&&<>
        <div className="set-row">
          <span>{tr("music.model")}</span>
          <Select label={tr("music.currentModel")} width="220px" value={model} options={choices} disabled={locked || !available.length} onChange={setChoice} />
        </div>

        <div className="set-row">
          <div className="agent-actions">
            <button className={"pill-btn "+(mode==="new"?"active":"")} disabled={locked} onClick={()=>{setMode("new");setStore(false);setPlace("preview")}}>{tr("common.new")}</button>
            {(cap?.continuation||mode==="continue")&&<button className={"pill-btn "+(mode==="continue"?"active":"")} disabled={locked} onClick={()=>{setMode("continue");setPlace("preview");setStore(false);}}>{tr("music.continue")}</button>}
          </div>
          {cap&&<small>{tr("music.max", { seconds: cap.maxSeconds })}</small>}
        </div>
        {mode==="new"&&(limits||ref)&&<div className="set-stack">
          <div className="set-row">
            <span>{tr("music.reference")}</span>
            {limits&&<small>{tr("music.limits", { min: limits.minSeconds, max: limits.maxSeconds, type: limits.instrumentalOnly?tr("music.instrumental"):tr("music.single") })}</small>}
          </div>
          {limits&&<div className="agent-actions">
            <Select label={tr("music.fromProject")} width="240px" menuWidth={360} searchable disabled={locked} value=""
              options={[{value:"",label:tr("music.chooseProject")},...clips.map(({track,clip})=>({value:"clip:"+clip.id,label:clip.name,description:track.name+tr("music.currentEdit")})),
                ...assets.map(a=>({value:a.id,label:a.title,description:a.model+" · "+a.seconds.toFixed(1)+tr("music.seconds")+a.id.slice(0,8)}))]}
              onChange={(id:string)=>{if(id.startsWith("clip:"))void stage(id.slice(5));else if(id){setRef(assets.find(a=>a.id===id));setOrigin(undefined);setInstrumental(false);}}}/>
            <button className="pill-btn" disabled={locked} onClick={()=>void stage()}>{tr("music.local")}</button>
          </div>}
          <small className="ui-text-3">{tr("music.localHint")}</small>
          {busy&&<small>{tr("music.preparing")}</small>}
          {ref&&<>
            <GeneratedAudioCard key={ref.id} audio={{...ref,kind:"reference"}} referenceOnly/>
            <div className="set-row">
              {limits?.instrumentalOnly&&<label><input type="checkbox" disabled={locked} checked={instrumental} onChange={e=>setInstrumental(e.target.checked)}/>{tr("music.noVocals")}</label>}
              <button className="pill-btn" disabled={locked} onClick={()=>{setRef(undefined);setOrigin(undefined);setInstrumental(false);setPlace("preview");}}>{tr("music.remove")}</button>
            </div>
          </>}
        </div>}
        {mode==="continue"&&<>
          <Select label={tr("music.original")} disabled={locked} width="100%" menuWidth={390} value={base?.artifact_id??""}
            options={[{value:"",label:tr("music.chooseOriginal")},...parents.map(a=>({value:a.id,label:a.model+" · "+new Date(a.generation!.generated_at_unix*1000).toLocaleString(currentLocale()),description:a.id.slice(0,8)+" · "+a.seconds.toFixed(1)+tr("common.seconds")}))]}
            onChange={(id:string)=>{setBase(assets.find(a=>a.id===id)?.generation);setOrigin(undefined);setPlace("preview");}}/>
          <small>{tr("music.cloudHint")}</small>
        </>}
        </>}
        {mode!=="new"&&base&&<details open={mode==="info"}>
          <summary>{tr("music.info", { model: base.model, date: new Date(base.generated_at_unix*1000).toLocaleString(currentLocale()) })}</summary>
          <div className="set-stack music-generation-receipt">
            <small>{tr("music.id", { id: base.continuation_id??tr("music.missing") })}</small>
            {base.parent_continuation_id&&<small>{tr("music.parent", { id: base.parent_continuation_id })}</small>}
            {receipt?.prompt&&<span>{receipt.prompt}</span>}
            {receipt?.plan&&<small>{tr("music.plan")}{"\n"}{receipt.plan}</small>}
          </div>
        </details>}
        {mode!=="info"&&<>
        <label className="generated-music-prompt">
          <div className="ui-row-between ui-fs-xs">
            <span>{tr("music.describe")}</span>
            <span className="mono ui-fs-2xs ui-text-3">
              {tr("music.shortcut", { length: prompt.length, key: keyLabel(primary + "+Enter") })}
            </span>
          </div>
          <TextArea
            data-initial-focus
            variant="boxed"
            autoGrow
            maxRowsHeight={180}
            rows={4}
            maxLength={8000}
            value={prompt}
            disabled={locked}
            onChange={(event) => setPrompt(event.target.value)}
            onKeyDown={(event) => {
              if (eventStroke(event.nativeEvent) === primary + "+Enter") {
                event.preventDefault();
                if (!event.repeat) void generate();
              }
            }}
            placeholder={mode==="continue"?tr("music.continueExample"):tr("music.example")}
          />
        </label>

        <div className="agent-checks">
          {(cap?.wavOutput||wav)&&<label><input type="checkbox" disabled={locked} checked={wav} onChange={e=>setWav(e.target.checked)}/>{tr("models.wav")}</label>}
          {(cap?.continuation||store||mode==="continue")&&<label><input type="checkbox" disabled={locked} checked={store} onChange={e=>setStore(e.target.checked)}/>{tr("music.allowCloud")}</label>}
        </div>
        <div className="set-row">
          <span>{tr("music.after")}</span>
          <Select label={tr("music.after")} width="240px" disabled={locked} value={place} onChange={setPlace}
            options={[{value:"preview",label:tr("music.preview")},{value:"cursor",label:targetTrack?tr("music.insertInto", { name: targetTrack.name }):tr("music.newTrack")},
              ...(targetTrack?[{value:"track" as const,label:tr("music.newTrack")}]:[]),
              ...(original?[{value:"replace" as const,label:tr("music.replaceClip", { name: original.clip.name })}]:[])]}/>
        </div>
        <div className="studio-notice" data-tone="info">
          <span>{active ? <>{tr("music.billing")} {place === "replace" ? tr("music.replaceHint")
            : place !== "preview" && tr("music.insertAt", { beat: Number((target?.beat ?? 0).toFixed(2)) })}</> : tr("music.assign")}</span>
          {conflict&&<span>{conflict}</span>}
        </div>
        </>}
        {job && <div className="shimmer-bar music-gen-progress" aria-hidden="true" />}

        {status && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {status}
          </div>
        )}

        {audio && <GeneratedAudioCard key={audio.id} audio={audio} />}
      </div>

      <div className="dialog-footer">
        {job && (
          <button type="button" className="pill-btn danger" disabled={cancelPending} onClick={() => void cancel()}>
            {cancelPending ? tr("music.cancelling") : tr("music.cancel")}
          </button>
        )}
        {mode==="info"?<button className="pill-btn" onClick={handleClose}>{tr("common.close")}</button>:<button
          type="button"
          className="pill-btn cta"
          onClick={() => void generate()}
          disabled={!active || !ready || locked || !!conflict || !prompt.trim() || (place==="replace"&&!original)}
          title={!ready ? tr("common.projectRequired") : !prompt.trim() ? tr("music.enter") : undefined}
        >
          {job ? <Loader2 size={13} className="vocal-spin" /> : <Sparkles size={13} />}
          <span>{job ? tr("common.generating") : place==="preview"?tr("music.generatePreview"):place==="replace"?tr("music.replace"):tr("music.insert")}</span>
        </button>}
      </div>
    </StudioDialog>
  );
}
