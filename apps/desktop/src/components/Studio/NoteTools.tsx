import { invoke } from "@tauri-apps/api/core";
import { AudioLines, ArrowLeftRight, History, Music2, Shield, Timer } from "lucide-react";
import { useEffect, useState } from "react";
import { tr, useLocale } from "../../i18n/index.ts";
import { useProjectStore } from "../../store/projectStore";
import { buildMeterMap, formatBarBeat } from "../../types/meter";
import type { ProjectVersion } from "../../types/schema";
import { CandidateCard } from "../Agent/CandidateCard";
import type { CandidateGroup } from "../Agent/candidateState";
import { DialogSurface } from "./DialogSurface";
import { StudioDialog } from "./StudioDialogs";
import { item, submenu, type MenuGroup } from "./menuActions";
import {
  hasProtection, noteFields, noteRegion, variationInput, type NoteField, type NoteRegion, type NoteScope, type NoteTarget, type Variation,
} from "./noteSelection";

type Audition = { id: string; skipped?: number };
type Preview = Audition | { error: string };
type Request = { version: ProjectVersion; target?: NoteTarget; audition?: Promise<Preview> };
const eventName = "humhum:note-tools";
function show(request: Request) {
  window.dispatchEvent(new CustomEvent(eventName, { detail: request }));
}

function scopeFor(version: ProjectVersion) {
  return invoke<NoteScope>("agent_edit_scope", { version });
}

async function generate(version: ProjectVersion, target: NoteTarget, variation: Variation): Promise<Audition> {
  const args = variationInput(target, await scopeFor(version), variation);
  const result = await invoke<{ candidate_id: string }>("agent_create_candidates", { version, args });
  return { id: result.candidate_id, skipped: target.notes.length - args.note_ids.length };
}

async function latest(version: ProjectVersion, target: NoteTarget): Promise<Audition> {
  const groups = await invoke<CandidateGroup[]>("agent_candidates", { version });
  const group = groups.find(({ selection }) =>
    selection.track_id === target.track_id && selection.clip_id === target.clip_id);
  if (!group) throw Error(tr("precision.noHistory"));
  return { id: group.rebuilt_from ?? group.id };
}

export function protectionItem(target?: NoteTarget) {
  const { projectVersion: version, recording } = useProjectStore.getState();
  return item(Shield, tr("precision.protection"), () => version && show({ version, target }),
    { disabled: !version || recording.recording });
}

export function noteTools(target: NoteTarget): MenuGroup {
  const { projectVersion: version, recording } = useProjectStore.getState();
  const preview = (variation?: Variation) => () => {
    if (!version) return;
    const result = variation ? generate(version, target, variation) : latest(version, target);
    show({ version, audition: result.catch(e => ({ error: String(e) })) });
  };
  return [
    !!target.notes.length && submenu(AudioLines, tr("precision.listen"), [
      [
        item(Music2, tr("precision.melody"), preview("motif")),
        item(Music2, tr("precision.downbeats"), preview("downbeats")),
      ], [
        item(Music2, tr("common.transpose"), preview("transpose")),
        item(Music2, tr("precision.invert"), preview("invert")),
        item(ArrowLeftRight, tr("precision.retrograde"), preview("retrograde")),
        item(Timer, tr("precision.stretch"), preview("stretch")),
      ], [
        item(History, tr("precision.latest"), preview()),
      ],
    ], { disabled: !version || recording.recording }),
    protectionItem(target.notes.length ? target : undefined),
  ];
}

export function NoteToolsHost({ detached }: { detached: boolean }) {
  useLocale();
  const [request, set] = useState<Request>();
  const current = useProjectStore(s => s.projectVersion);
  const valid = !!current && !!request && current.session_id === request.version.session_id &&
    current.branch === request.version.branch && (!!request.audition || (
      current.sequence === request.version.sequence && current.head_commit === request.version.head_commit &&
      current.revision === request.version.revision
    ));
  useEffect(() => {
    const open = (event: Event) => set((event as CustomEvent<Request>).detail);
    window.addEventListener(eventName, open);
    return () => window.removeEventListener(eventName, open);
  }, []);
  useEffect(() => { if (request && !valid) set(undefined); }, [valid, request]);
  if (!request || !valid) return null;
  const close = () => set(undefined);
  return request.audition
    ? <VariationPreview result={request.audition} close={close} detached={detached}/>
    : <Protection version={request.version} target={request.target} close={close}/>;
}

function VariationPreview({ result, close, detached }: { result: Promise<Preview>; close(): void; detached: boolean }) {
  const [group, set] = useState<Preview>();
  useEffect(() => {
    let live = true;
    void result.then(value => { if (live) set(value); });
    return () => { live = false; };
  }, [result]);
  function showDraft() {
    close();
    window.dispatchEvent(new CustomEvent("humhum:agent-focus"));
  }
  return <StudioDialog title={tr("precision.listen")} close={close} size="compact">
    <div className="dialog-body">
      {!group ? <p role="status">{tr("precision.rendering")}</p> :
        "error" in group ? <p role="alert">{group.error}</p> : <>
        {!!group.skipped && <p>{tr("precision.skipped", { count: group.skipped })}</p>}
        <CandidateCard candidateId={group.id} onDraft={showDraft} hideContinue={detached}/>
      </>}
    </div>
  </StudioDialog>;
}

function Protection({ version, target, close }: { version: ProjectVersion; target?: NoteTarget; close(): void }) {
  const project = useProjectStore(s => s.project);
  const [scope, set] = useState<NoteScope>();
  const [busy, wait] = useState(false);
  const [error, fail] = useState("");
  const [fields, choose] = useState<NoteField[]>([...noteFields]);
  const [only, restrict] = useState(false);
  useEffect(() => {
    let live = true;
    scopeFor(version).then(value => { if (live) set(value); }, e => { if (live) fail(String(e)); });
    return () => { live = false; };
  }, [version]);
  async function update(next: NoteScope) {
    wait(true);
    fail("");
    try {
      set(await invoke<NoteScope>("agent_edit_scope", { version, previous: scope, update: next }));
    } catch (error) { fail(String(error)); }
    finally { wait(false); }
  }

  const labels: Record<NoteField, string> = {
    pitch: tr("common.pitch"), timing: tr("precision.timing"), velocity: tr("common.velocity"),
    performance: tr("precision.performance"), channel: tr("common.channel"),
  };
  const map = buildMeterMap(project?.global.time_signatures ?? []);
  const describe = (r: NoteRegion) => {
    const track = project?.tracks.find(t => t.id === r.track_id);
    const clip = track?.clips.find(c => c.id === r.clip_id);
    return [clip ? track?.name : tr("precision.removed"), formatBarBeat(map, r.range.start_beat, true),
      tr("effects.notes", { count: r.note_ids.length })].join(" · ");
  };
  const region = target && fields.length ? noteRegion(target, fields) : undefined;
  const count = scope ? scope.locked.length + Number(!!scope.editable) : 0;
  const rule = (r: NoteRegion, index?: number) => {
    if (!scope) return null;
    return <div className="set-row" key={index ?? "editable"}>
      <span>
        <strong>{tr(index == null ? "precision.allowed" : "precision.locked")}</strong>
        {" "}{r.fields.map(f => labels[f]).join(tr("common.listSeparator"))}
        <br/>{describe(r)}
      </span>
      <button className="pill-btn" disabled={busy} onClick={() => void update(index == null
        ? { ...scope, editable: null }
        : { ...scope, locked: scope.locked.filter((_, i) => i !== index) })}>
        {tr(index == null ? "precision.clear" : "precision.unlock")}
      </button>
    </div>;
  };
  return <DialogSurface title={tr("precision.protection")} description={tr("precision.branch", { branch: version.branch })}
    close={close} footer={<>
      <button className="pill-btn" onClick={close}>{tr("common.done")}</button>
      {target && <button className="pill-btn cta" disabled={!region || !scope || busy || hasProtection(scope, region, only)}
        onClick={() => {
          if (scope && region) void update(only
            ? { ...scope, editable: region }
            : { ...scope, locked: [...scope.locked, region] });
        }}>
        {tr(only ? "precision.allow" : "precision.lock")}
      </button>}
    </>}>
    {!scope && !error && <p role="status">{tr("common.processing")}</p>}
    {scope && target && <div className="set-group">
      <strong>{describe(noteRegion(target, [...noteFields]))}</strong>
      <label className="ui-row">
        <input type="radio" name="mode" checked={!only} onChange={() => restrict(false)}/>
        {tr("precision.keep")}
      </label>
      <label className="ui-row">
        <input type="radio" name="mode" checked={only} onChange={() => restrict(true)}/>
        {tr("precision.only")}
      </label>
      {only && scope.editable && <small>{tr("precision.replace")}</small>}
      <div className="set-grid-2">
        {noteFields.map(field => <label key={field} className="ui-row">
          <input type="checkbox" checked={fields.includes(field)}
            onChange={e => choose(e.target.checked ? [...fields, field] : fields.filter(f => f !== field))}/>
          {labels[field]}
        </label>)}
      </div>
    </div>}
    {scope && (count ? <div className="set-group">
      <div className="set-row">
        <strong>{tr("precision.active")}</strong>
        {count > 1 && <button className="pill-btn" disabled={busy}
          onClick={() => void update({ editable: null, locked: [] })}>{tr("precision.clearAll")}</button>}
      </div>
      {scope.editable && rule(scope.editable)}
      {scope.locked.map(rule)}
    </div> : <p>{tr("precision.inactive")}</p>)}
    {error && <p role="alert">{error}</p>}
  </DialogSurface>;
}
