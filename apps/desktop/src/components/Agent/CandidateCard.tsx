import { invoke } from "@tauri-apps/api/core";
import { Check, Ellipsis, Headphones, Pause, Play, RotateCcw, Shuffle } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { currentLocale, tr, useLocale } from "../../i18n/index.ts";
import { useMessage } from "../../i18n/useMessage.ts";
import { useProjectStore } from "../../store/projectStore";
import { buildMeterMap, meterAt } from "../../types/meter.ts";
import type { ProjectVersion } from "../../types/schema.ts";
import { item, openMenu } from "../Studio/menuActions";
import { canUseSession, useAgentStore } from "./agentStore";
import { shuffledOrder } from "./BlindAudition";
import { adoptionParts, candidateReadOnly, isPlayable, type CandidateAdoption, type CandidateGroup } from "./candidateState.ts";
import { CandidateOpinion, type OpinionDraft } from "./CandidateOpinion";
import { useCandidatePlayer } from "./useCandidatePlayer";
import "../../styles/candidate-card.css";

type CardProps = { candidateId: string; turnId?: string; onDraft?: () => void; hideContinue?: boolean };

// A conversation can mount many historical turns together. Read their references in one host call.
const pendingGroups = new Map<string, { ids: Set<string>; result: Promise<CandidateGroup[]> }>();
export function fetchGroup(version: ProjectVersion, id: string) {
  const key = JSON.stringify([version.session_id, version.branch, version.sequence, version.head_commit]);
  let batch = pendingGroups.get(key);
  if (!batch) {
    const ids = new Set<string>();
    const result = Promise.resolve().then(() => {
      pendingGroups.delete(key);
      return invoke<CandidateGroup[]>("agent_candidates", { version, ids: [...ids] });
    });
    batch = { ids, result };
    pendingGroups.set(key, batch);
  }
  batch.ids.add(id);
  return batch.result.then(groups => groups.filter(g => g.id === id || g.rebuilt_from === id));
}

export function CandidateCard(props: CardProps) {
  useLocale();
  const version = useProjectStore(s => s.projectVersion);
  const session = useAgentStore(s => s.activeId);
  // A first message from the note editor creates its chat before the host acknowledges it.
  const startedOutsideChat = useRef(!!props.onDraft && session == null);
  if (!version) return null;
  const owner = startedOutsideChat.current ? null : session;
  return <Comparison {...props} key={JSON.stringify([version.session_id, version.branch, owner, props.candidateId])}
    version={version} />;
}

function Comparison({ candidateId, turnId, version, ...props }: CardProps & { version: ProjectVersion }) {
  const drafts = useRef(new Map<string, OpinionDraft>());
  const [groups, setGroups] = useState<CandidateGroup[]>();
  const [chosen, choose] = useState<string>();
  const [source, setSource] = useState(candidateId);
  const [refresh, reload] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, fail] = useState("");
  const readOnly = useAgentStore(s => {
    if (!turnId) return false; // The note editor has its own independent preview.
    const session = s.sessions.find(item => item.id === s.activeId);
    if (!session || !groups) return true;
    return candidateReadOnly(turnId, session.turns, groups, s.run?.ready ? undefined : s.run?.id);
  });
  useEffect(() => {
    let live = true;
    fail("");
    fetchGroup(version, source).then(
      list => { if (live) setGroups(list); },
      error => { if (live) fail(String(error)); }
    );
    return () => { live = false; };
  }, [source, refresh]);
  const group = groups?.find(g => g.id === chosen) ?? groups?.[0];
  return (
    <section className="candidate-card" aria-label={tr("audition.versions")}>
      {error && <div role="alert">{tr("audition.loadError")} · {error}</div>}
      {groups && !groups.length && <p>{tr("audition.missingGroup")}</p>}
      {error || (groups && !groups.length)
        ? <button type="button" onClick={() => reload(refresh + 1)}>{tr("common.retry")}</button>
        : !group && <span role="status">{tr("common.processing")}</span>}
      {group && groups && (
        <>
          {groups.length > 1 && (
            <select aria-label={tr("audition.pastVersions")} value={group.id} disabled={busy}
              onChange={e => choose(e.target.value)}>
              {groups.map(g => (
                <option key={g.id} value={g.id}>
                  {tr(g.rebuilt_from ? "audition.refreshed" : "audition.initial")} · {new Date(g.created).toLocaleString(currentLocale())}
                </option>
              ))}
            </select>
          )}
          <Takes {...props} key={group.id} group={group} version={version} drafts={drafts.current}
            busy={busy} setBusy={setBusy} readOnly={readOnly}
            adopted={adoption => setGroups(previous => previous?.map(g => g.id !== group.id ? g :
              { ...g, adoptions: [...g.adoptions, adoption] }))}
            rebuilt={id => {
              setSource(group.rebuilt_from ?? group.id);
              choose(id);
              reload(refresh + 1);
            }} />
        </>
      )}
    </section>
  );
}

function clock(sec: number) {
  return Math.floor(sec / 60) + ":" + String(Math.floor(sec % 60)).padStart(2, "0");
}

export function useCaption(group: CandidateGroup) {
  const track = useProjectStore(s => s.project?.tracks.find(t => t.id === group.selection.track_id));
  const meter = useProjectStore(s => s.globalContext?.time_signatures);
  const map = useMemo(() => buildMeterMap(meter ?? []), [meter]);
  const bar = (beat: number) => {
    const part = meterAt(map, beat);
    return part.bar + Math.floor((beat - part.beat) / part.barLength);
  };
  const { start_beat, end_beat } = group.selection.range;
  const first = group.bar_start ?? bar(start_beat);
  const last = group.bar_end ?? bar(Math.max(start_beat, end_beat - 1e-6));
  const span = first === last ? tr("audition.oneBar", { first }) : tr("audition.span", { first, last });
  return {
    title: group.track_name || track?.name || tr("audition.versions"),
    span,
    removed: !track?.clips.some(clip => clip.id === group.selection.clip_id),
  };
}

type Applied = { version: ProjectVersion; warnings: string[] };
type Props = Omit<CardProps, "candidateId" | "turnId"> & {
  version: ProjectVersion;
  group: CandidateGroup;
  drafts: Map<string, OpinionDraft>;
  busy: boolean;
  readOnly: boolean;
  adopted(adoption: CandidateAdoption): void;
  setBusy(value: boolean): void;
  rebuilt(id: string): void;
};

function Takes({ group, version, drafts, onDraft, hideContinue, rebuilt, busy, setBusy, readOnly, adopted }: Props) {
  useLocale();
  const { span, title, removed } = useCaption(group);
  const player = useCandidatePlayer(group, version.session_id);
  const [blind, setBlind] = useState<number[]>();
  const [error, fail] = useMessage();
  const [warnings, setWarnings] = useState<string[]>([]);
  const [opinion, setOpinion] = useState<OpinionDraft>();
  const [drag, seek] = useState<number>();
  const order = blind ?? group.entries.map((_, i) => i);
  const { selected, playing, duration, position } = player;
  const entry = group.entries[selected];
  const parts = adoptionParts(group, selected);
  const oldInstance = group.base.session_id !== version.session_id;
  const changed = version.head_commit !== group.base.head_commit;
  const missing = group.entries.some(e => !isPlayable(e));
  const isApplied = (index: number) => !!version.head_commit && (
    group.adoptions.some(a => a.version.head_commit === version.head_commit && a.parts.some(([j, ids]) =>
      j === index && (index > 0 || !!group.parent) && group.entries[index].patches.every(p => ids.includes(p.note_id))))
  );
  const showRebuild = !removed && (oldInstance || missing || !!error || !!player.error);
  const canDraft = useAgentStore(s => s.activeProjectSessionId === version.session_id && (!s.activeId ||
    canUseSession(s.sessions.find(item => item.id === s.activeId), s.activeProjectId ?? undefined)));
  const names = group.entries.map((take, index) => index > 0 ? take.name :
    group.parent ? group.parent_name || take.name : tr("agent.renderBaseline"));
  const saved = drafts.get(group.id);
  // The context menu can outlive the interactive card that opened it.
  const allowRebuild = useRef(false);
  useLayoutEffect(() => {
    allowRebuild.current = !readOnly && !busy && !removed;
    return () => { allowRebuild.current = false; };
  }, [readOnly, busy, removed]);

  async function rebuild() {
    if (!allowRebuild.current) return;
    player.close();
    setBusy(true);
    fail();
    try {
      const out = await invoke<{ candidate_id: string }>("agent_rebuild_candidates", { version, id: group.id });
      rebuilt(out.candidate_id);
    } catch (e) {
      fail(() => tr("audition.rebuildError") + " · " + String(e));
    } finally {
      setBusy(false);
    }
  }

  async function adopt() {
    if (readOnly || !parts.length || oldInstance || removed || busy || player.loading != null) return;
    player.pause();
    setBusy(true);
    fail();
    try {
      const result = await invoke<Applied>("agent_adopt_candidate", { version, id: group.id, parts, lock: false });
      adopted({ version: result.version, parts });
      setWarnings(result.warnings);
    } catch (e) {
      fail(() => tr("audition.adoptError") + " · " + String(e));
    } finally {
      setBusy(false);
    }
  }

  function writeOpinion() {
    if (readOnly || (!entry && !saved) || !canDraft || oldInstance || busy || player.loading != null) return;
    player.pause();
    setOpinion(saved ?? { candidate_id: group.id, index: selected, marks: [], text: "" });
  }

  function closeOpinion(discard: boolean) {
    if (discard || (!opinion?.text && !opinion?.marks.length)) drafts.delete(group.id);
    setOpinion(undefined);
  }

  function toggleBlind() {
    if (blind) return setBlind(undefined);
    player.reset();
    setBlind(shuffledOrder(group.entries.length));
    fail();
  }

  const time = drag ?? position;
  return (
    <>
      <div className="candidate-heading">
        <div>
          <strong>{title}</strong>
          <small>{span} · {tr(group.solo ? "audition.solo" : "audition.backing")}
            {group.shared_mix && " · " + tr("audition.sharedMix")}</small>
        </div>
        <button type="button" aria-label={tr("audition.more")} title={tr("audition.more")} disabled={busy}
          onClick={e => openMenu(e, [[
            item(Shuffle, tr("audition.blind"), toggleBlind, { checked: !!blind }),
            !readOnly && !removed && item(RotateCcw, tr("audition.rebuild"), rebuild),
          ]])}><Ellipsis size={17} /></button>
      </div>
      <div className="candidate-versions">
        {order.map((index, i) => {
          const take = group.entries[index];
          const active = selected === index;
          const label = blind ? tr("audition.sample", { index: i + 1 }) : names[index];
          const loaded = isPlayable(take);
          const Icon = active && playing ? Pause : Play;
          return (
            <button type="button" key={index} aria-pressed={active}
              aria-label={tr(active && playing ? "audio.pause" : "audio.play", { label })}
              title={!loaded && !blind ? take.error ?? tr("audio.failed") : label}
              disabled={busy || !loaded} onClick={() => player.listen(index)}>
              <Icon size={13} fill="currentColor" />
              <span>{label}</span>
              {!blind && index === 0 && group.parent && <small>{tr("audition.previous")}</small>}
              {!loaded && <small>{tr("audio.failed")}</small>}
              {player.loading === index && <small>{tr("common.processing")}</small>}
              {!blind && isApplied(index) && <small><Check size={12} />{tr("audition.applied")}</small>}
            </button>
          );
        })}
      </div>
      {duration > 0 && (
        <div className="candidate-playback">
          <Headphones size={14} aria-hidden />
          <input type="range" className="sleek-range" min={0} step={0.01} max={duration}
            value={Math.min(time, duration)} aria-label={tr("audition.progress")} disabled={busy || player.loading != null}
            onChange={e => seek(Number(e.currentTarget.value))}
            onPointerUp={e => { player.seek(Number(e.currentTarget.value)); seek(undefined); }}
            onPointerCancel={() => seek(undefined)} onBlur={() => seek(undefined)}
            onKeyUp={e => { player.seek(Number(e.currentTarget.value)); seek(undefined); }} />
          <span>{clock(time)} / {clock(duration)}</span>
        </div>
      )}
      {!blind && !opinion && !readOnly && (
        <div className="candidate-hints">
          {removed ? <p>{tr("audition.removed")}</p>
            : oldInstance ? <p>{tr("audition.oldProject")}</p>
            : changed && !isApplied(selected) && <p>{tr("audition.changedProject")}</p>}
          {entry && (selected > 0 || group.parent) && (group.shared_mix || !!entry.trial?.mix?.length) &&
            <p>{tr(parts.length ? "audition.onlyNotes" : "audition.onlyAudio")}</p>}
        </div>
      )}
      {!!warnings.length && !blind && <p role="alert">{warnings.join(" ")}</p>}
      {(error || player.error) && <div role="alert">{error || player.error}</div>}
      {opinion && !blind && (!readOnly || busy)
        ? <CandidateOpinion draft={opinion} names={names} player={player} busy={busy} setBusy={setBusy}
            save={next => {
              drafts.set(group.id, next);
              setOpinion(next);
            }}
            close={closeOpinion}
            sent={() => { closeOpinion(true); onDraft?.(); }} />
        : <div className="candidate-actions">
        {busy ? <span role="status">{tr("common.processing")}</span>
          : blind ? <button type="button" onClick={toggleBlind}>{tr("audition.revealNames")}</button>
          : !readOnly && <>
            {parts.length > 0 && !oldInstance && !removed && !isApplied(selected) && (
              <button type="button" className="candidate-use" disabled={player.loading != null}
                onClick={() => void adopt()}>{tr("audition.useNotes")}</button>
            )}
            {(entry || saved) && canDraft && !hideContinue && !oldInstance && !removed && (
              <button type="button" onClick={writeOpinion} disabled={player.loading != null}>
                {tr(saved ? "audition.resumeFeedback" : "audition.continueTake")}
              </button>
            )}
            {showRebuild && <button type="button" onClick={() => void rebuild()}>{tr("audition.rebuild")}</button>}
          </>}
      </div>}
    </>
  );
}
