import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, MapPin, EyeOff, Pause, Play, Repeat, Volume2 } from "lucide-react";
import { item, openMenu } from "../Studio/menuActions";
import { valueGroups } from "../Studio/valueMenus";
import { useCallback, useEffect, useRef, useState } from "react";
import { useProjectStore } from "../../store/projectStore";
import type { BeatRange, ProjectVersion } from "../../types/schema";
import { Switch } from "../Studio/Switch";
import { useAgentStore, type AuditionSide, type ProposalComparison, type ProposalExcerpt, type Trace } from "./agentStore";
import { BlindAudition } from "./BlindAudition";
import { ApprovalChanges } from "./ApprovalChanges";
import { approvalTitle } from "./approvalTitle";

type ComparisonBuffers = [AudioBuffer | undefined, AudioBuffer | undefined];
type Sound = { buffers: ComparisonBuffers; silent: boolean[]; context: AudioContext };
type Playback = { voices: { side: number; source: AudioBufferSourceNode; gain: GainNode }[]; frame: number };
const auditionSides = ["a", "b"] as const;

function hasSignal(buffer: AudioBuffer) {
  for (let channel = 0; channel < buffer.numberOfChannels; channel += 1) {
    if (buffer.getChannelData(channel).some((sample) => sample !== 0)) return true;
  }
  return false;
}

function ComparisonWaveforms({ buffers, position, duration, activeSide, independentSide, onSeek }: {
  buffers: ComparisonBuffers; position: number; duration: number; activeSide: number; independentSide?: number; onSeek?: (time: number) => void;
}) {
  const wrap = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const dragging = useRef(false);
  const [size, setSize] = useState({ width: 384, height: 56 });
  const [themeTick, setThemeTick] = useState(0);

  useEffect(() => {
    const observer = new MutationObserver(() => setThemeTick((n) => n + 1));
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const target = wrap.current;
    if (!target || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect && rect.width > 40) {
        setSize({ width: Math.round(rect.width), height: 56 });
      }
    });
    ro.observe(target);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const element = canvas.current;
    const drawing = element?.getContext("2d");
    if (!element || !drawing) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const cssWidth = size.width;
    const cssHeight = size.height;
    element.width = Math.max(192, Math.round(cssWidth * dpr));
    element.height = Math.round(cssHeight * dpr);
    drawing.setTransform(dpr, 0, 0, dpr, 0, 0);
    const columns = Math.max(48, Math.floor(cssWidth / 2));
    const rowHeight = cssHeight / 2;
    drawing.clearRect(0, 0, cssWidth, cssHeight);
    const computed = getComputedStyle(element);
    const accentColor = computed.getPropertyValue("--accent").trim() || computed.color;
    const mutedColor = computed.getPropertyValue("--text-3").trim() || computed.color;
    const peaks = buffers.map((buffer) => {
      if (!buffer) return [];
      const frames = buffer.length;
      const channels = Array.from({ length: buffer.numberOfChannels }, (_, index) => buffer.getChannelData(index));
      return Array.from({ length: columns }, (_, x) => {
        const first = Math.floor(x * frames / columns);
        const last = Math.min(frames, Math.max(first + 1, Math.floor((x + 1) * frames / columns)));
        let highest = 0;
        for (const channel of channels) {
          for (let frame = first; frame < last; frame += 1) highest = Math.max(highest, Math.abs(channel[frame]));
        }
        return highest;
      });
    });
    const tallest = Math.max(0.001, ...peaks[0], ...peaks[1]);
    peaks.forEach((row, index) => {
      const center = rowHeight * (index + 0.5);
      const isActive = index === activeSide;
      drawing.fillStyle = isActive ? accentColor : mutedColor;
      drawing.globalAlpha = isActive ? 1 : 0.42;
      row.forEach((peak, x) => {
        const half = peak / tallest * (rowHeight / 2 - 3);
        drawing.fillRect(x * 2, center - half, 1.5, Math.max(1, half * 2));
      });
    });
  }, [buffers, activeSide, size.width, size.height, themeTick]);

  function seekAt(clientX: number) {
    const host = wrap.current;
    if (!host || !onSeek || duration <= 0) return;
    const rect = host.getBoundingClientRect();
    const ratio = rect.width > 0 ? Math.max(0, Math.min(1, (clientX - rect.left) / rect.width)) : 0;
    onSeek(ratio * duration);
  }

  return <div className="agent-proposal-waveforms" aria-label={independentSide == null ? tr("proposals.shared") : tr("proposals.independent")} role="img">
    <div aria-hidden="true"><span>A</span><span>B</span></div>
    <div
      ref={wrap}
      className={`agent-proposal-waveplot${onSeek ? " is-seekable" : ""}`}
      aria-hidden="true"
      onPointerDown={(e) => {
        if (e.button !== 0 || !onSeek || duration <= 0) return;
        dragging.current = true;
        e.currentTarget.setPointerCapture(e.pointerId);
        seekAt(e.clientX);
      }}
      onPointerMove={(e) => {
        if (dragging.current) seekAt(e.clientX);
      }}
      onPointerUp={(e) => {
        if (!dragging.current) return;
        dragging.current = false;
        if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
      }}
      onPointerCancel={() => { dragging.current = false; }}
    >
      <canvas ref={canvas} />
      <i
        data-side={independentSide}
        style={{ left: `${duration > 0 ? 100 * position / duration : 0}%` }}
      />
    </div>
  </div>;
}

function ComparisonPlayer({ sessionId, savedId, comparison, retry, retrying }: {
  sessionId?: string; savedId?: string; comparison: ProposalComparison;
  retry?: (side: AuditionSide) => void; retrying?: boolean;
}) {
  const auditionLabels = [tr("proposals.a"), tr("proposals.b")];
  const [sound, setSound] = useState<Sound>();
  const [error, setError] = useState("");
  const [decodeErrors, setDecodeErrors] = useState<(string | undefined)[]>([]);
  const [loadAttempt, setLoadAttempt] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(0);
  const [dragPos, setDragPos] = useState<number | null>(null);
  const [preferredSide, setSide] = useState(0);
  const [loop, setLoop] = useState(true);
  const [matched, setMatched] = useState(true);
  const [blind, setBlind] = useState(false);
  const transportPlaying = useProjectStore((state) => state.isPlaying);
  const playback = useRef<Playback | null>(null);
  const [original, candidate] = sound?.buffers ?? [];
  const hasBoth = !!original && !!candidate;
  const side = !original && candidate ? 1 : original && !candidate ? 0 : preferredSide;
  const independent = comparison.b?.tempo_changed === true ||
    (!!comparison.a && !!comparison.b && Math.abs(comparison.a.seconds - comparison.b.seconds) > 0.01);
  const durationFor = (index: number) => comparison[auditionSides[index]]?.seconds ?? 0;
  const duration = durationFor(side);

  function stop() {
    const active = playback.current;
    if (!active) return;
    playback.current = null;
    cancelAnimationFrame(active.frame);
    for (const { source, gain } of active.voices) { source.stop(); source.disconnect(); gain.disconnect(); }
  }

  useEffect(() => {
    const ids = [comparison.a?.id, comparison.b?.id];
    if (ids.every((id) => !id)) return;
    const context = new AudioContext();
    let mounted = true;
    const decode = async (id: string | undefined, index: number) => id ? context.decodeAudioData(await (savedId
      ? invoke<ArrayBuffer>("read_saved_proposal_audio", { id: savedId, candidate: index === 1 })
      : invoke<ArrayBuffer>("read_agent_proposal_audio", { sessionId, id }))) : undefined;
    void Promise.allSettled(ids.map(decode)).then((results) => {
      if (!mounted) return;
      const buffers = results.map((result) => result.status === "fulfilled" ? result.value : undefined);
      setSound({ buffers: [buffers[0], buffers[1]], silent: buffers.map((buffer) => !!buffer && !hasSignal(buffer)), context });
      setDecodeErrors(results.map((result) => result.status === "rejected" ? String(result.reason) : undefined));
    });
    return () => { mounted = false; stop(); void context.close(); };
  }, [comparison.a?.id, comparison.b?.id, sessionId, savedId, loadAttempt]);

  useEffect(() => {
    if (transportPlaying) { stop(); setPlaying(false); setBlind(false); }
  }, [transportPlaying]);

  function level(index: number, activeSide = side, normalize = matched) {
    if (index !== activeSide) return 0;
    const loudness = [comparison.a?.lufs ?? -70, comparison.b?.lufs ?? -70];
    const quiet = Math.min(...loudness);
    return normalize && quiet > -69.9 ? Math.pow(10, (quiet - loudness[index]) / 20) : 1;
  }

  function updateGains(activeSide: number, normalize: boolean) {
    if (!sound) return;
    playback.current?.voices.forEach(({ gain, side: voiceSide }) => {
      gain.gain.setTargetAtTime(level(voiceSide, activeSide, normalize), sound.context.currentTime, 0.002);
    });
  }

  function start(at: number, looping = loop, activeSide = side) {
    const end = durationFor(activeSide);
    if (!sound?.buffers[activeSide] || end <= 0 || transportPlaying) return;
    stop();
    const offset = at < end ? at : 0;
    const startAt = sound.context.currentTime + 0.01;
    const voices = (independent || !hasBoth ? [activeSide] : [0, 1]).map((index) => {
      const gain = sound.context.createGain();
      gain.gain.value = level(index, activeSide);
      gain.connect(sound.context.destination);
      const source = sound.context.createBufferSource();
      source.buffer = sound.buffers[index] ?? null;
      source.loop = looping;
      source.loopEnd = end;
      source.connect(gain);
      source.start(startAt, offset);
      return { side: index, source, gain };
    });
    const current = { voices, frame: 0 };
    playback.current = current;
    setPosition(offset);
    setPlaying(true);
    const tick = () => {
      if (playback.current !== current) return;
      const elapsed = offset + Math.max(0, sound.context.currentTime - startAt);
      if (!looping && elapsed >= end) {
        stop(); setPlaying(false); setPosition(end);
        return;
      }
      setPosition(looping ? elapsed % end : elapsed);
      current.frame = requestAnimationFrame(tick);
    };
    current.frame = requestAnimationFrame(tick);
  }

  async function togglePlay() {
    if (playing) { stop(); setPlaying(false); return; }
    try { await sound?.context.resume(); start(position); }
    catch (error) { setError(String(error)); }
  }

  function selectSide(index: number) {
    if (index === side) return;
    setSide(index);
    if (independent) {
      setPosition(0);
      if (playing) start(0, loop, index);
    } else {
      updateGains(index, matched);
    }
  }

  function seek(target: number) {
    setDragPos(null);
    setPosition(target);
    if (playing) start(target);
  }

  function startBlind() {
    stop();
    setPlaying(false);
    setBlind(true);
  }

  function toggleLoop() {
    const next = !loop;
    setLoop(next);
    if (playing) start(position, next);
  }

  function toggleMatched() {
    const next = !matched;
    setMatched(next);
    updateGains(side, next);
  }

  return <div className="agent-proposal-player" onContextMenu={event => {
    const rect = (event.target as Element).closest(".agent-proposal-waveplot")?.getBoundingClientRect();
    const at = rect?.width ? Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width)) * duration : undefined;
    openMenu(event, [
      [
        item(playing ? Pause : Play, tr(playing ? "common.pause" : "common.play"), togglePlay,
          { disabled: !sound?.buffers[side] || transportPlaying }),
        at !== undefined && item(MapPin, tr("context.seekHere"), () => seek(at), { disabled: !sound?.buffers[side] }),
        item(Repeat, tr("common.loop"), toggleLoop, { checked: loop }),
      ],
      auditionLabels.map((label, i) => item(Volume2, label, () => selectSide(i),
        { checked: i === side, disabled: !sound?.buffers[i] })),
      [
        item(Volume2, tr("audition.match"), toggleMatched, { disabled: !hasBoth, checked: matched }),
        item(EyeOff, tr("proposals.blind"), startBlind, { disabled: !hasBoth || transportPlaying }),
      ],
    ]);
  }}>
    {error && <div className="studio-notice" data-tone="danger" role="alert">{error}</div>}
    {auditionSides.map((key, index) => {
      const renderError = comparison[`${key}_error`];
      const loadError = decodeErrors[index];
      const silent = sound?.silent[index];
      if (!renderError && !loadError && !silent) return null;
      return <div className="agent-proposal-actions" key={key}>
        <span className="agent-tool-note" role="status" title={renderError ?? loadError}>
          {auditionLabels[index]}{renderError ? tr("proposals.renderFailed") : loadError ? tr("proposals.readFailed") : tr("proposals.silent")}
        </span>
        {retry ? <button type="button" className="pill-btn compact" disabled={retrying} onClick={() => retry(key)}>
          {tr("proposals.regenerate", { version: key.toUpperCase() })}
        </button> : loadError && <button type="button" className="pill-btn compact" onClick={() => {
          stop(); setPlaying(false); setBlind(false); setSound(undefined); setDecodeErrors([]); setLoadAttempt((attempt) => attempt + 1);
        }}>{tr("proposals.reread")}</button>}
      </div>;
    })}
    <div className="agent-proposal-actions">
      <button type="button" className="pill-btn compact" disabled={!sound?.buffers[side] || transportPlaying} onClick={() => void togglePlay()}>
        {playing ? <Pause size={11} /> : <Play size={11} />}
        <span>{playing ? tr("common.pause") : tr("common.play")}</span>
      </button>
      {auditionLabels.map((label, index) => <button key={label} type="button" className={`pill-btn compact${side === index ? " cta" : ""}`}
        aria-pressed={side === index} disabled={!sound?.buffers[index]} onClick={() => selectSide(index)}>{label}</button>)}
      <button type="button" className="pill-btn compact" disabled={!hasBoth || transportPlaying}
        onClick={startBlind}>
        <EyeOff size={11} />
        <span>{tr("proposals.blind")}</span>
      </button>
      <button type="button" className={`pill-btn compact ${loop ? "active" : ""}`} aria-pressed={loop}
        onClick={toggleLoop}>
        <Repeat size={11} />
        <span>{tr("common.loop")}</span>
      </button>
      <button type="button" className={`pill-btn compact ${matched ? "active" : ""}`} aria-pressed={matched}
        disabled={!hasBoth}
        onClick={toggleMatched}>
        <Volume2 size={11} />
        <span>{tr("audition.match")}</span>
      </button>
      {comparison.a && comparison.b && comparison.a.lufs > -69.9 && comparison.b.lufs > -69.9 && (
        <span className="badge mono">A {comparison.a.lufs.toFixed(1)} · B {comparison.b.lufs.toFixed(1)} LUFS</span>
      )}
    </div>
    {blind && sound && original && candidate && comparison.a && comparison.b && <BlindAudition context={sound.context} synchronized={!independent}
      onSelectOriginal={(idx) => { selectSide(idx); setBlind(false); }}
      close={() => setBlind(false)}
      entries={[{ name: tr("proposals.original"), buffer: original, lufs: comparison.a.lufs },
        { name: tr("proposals.candidate"), buffer: candidate, lufs: comparison.b.lufs }]} />}
    {hasBoth && independent && <span className="agent-tool-note">{tr("proposals.tempoChanged")}</span>}
    {sound && (original || candidate) && <ComparisonWaveforms buffers={sound.buffers} position={dragPos ?? position} duration={duration} activeSide={side}
      independentSide={independent ? side : undefined}
      onSeek={seek} />}
    <label className="agent-proposal-position">
      <input type="range" className="sleek-range" aria-label={tr("proposals.position")} disabled={!sound?.buffers[side]} min={0} max={duration} step={0.01} value={dragPos ?? position}
        onContextMenu={event => openMenu(event, valueGroups({
          label: tr("proposals.position"), min: 0, max: duration, value: dragPos ?? position, defaultValue: 0, apply: seek,
        }))}
        onChange={event => setDragPos(event.target.valueAsNumber)}
        onPointerUp={event => { if (event.button === 0) seek(event.currentTarget.valueAsNumber); }}
        onKeyUp={event => seek(event.currentTarget.valueAsNumber)}
        onBlur={() => { if (dragPos != null) seek(dragPos); }} />
      <span className="mono">{tr("proposals.progress", { position: (dragPos ?? position).toFixed(1), duration: duration.toFixed(1) })}</span>
    </label>
  </div>;
}

interface SavedProposalView {
  id: string;
  summary: string;
  branch: string;
  range: BeatRange;
  groups: string[];
  selection: number[];
  a_lufs: number;
  b_lufs: number;
  seconds: number;
  independent_candidate_seconds?: number | null;
}

interface RefreshedReview {
  token: string; version: ProjectVersion; comparison: ProposalComparison;
  review: NonNullable<Trace["review"]>; diffs: Trace["diffs"];
}

function SavedReview({ proposal, version, onApplied }: { proposal: SavedProposalView; version: ProjectVersion | null; onApplied: (message: string) => void }) {
  const [selection, setSelection] = useState(proposal.selection);
  const [refreshed, setRefreshed] = useState<RefreshedReview>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const requestSeq = useRef(0);
  const selectionKey = selection.join(",");
  const versionKey = version ? `${version.session_id}:${version.sequence}:${version.branch}` : "";
  const canApply = Boolean(
    refreshed &&
      refreshed.comparison.a &&
      refreshed.comparison.b &&
      version?.session_id === refreshed.version.session_id &&
      version.sequence === refreshed.version.sequence &&
      version.branch === refreshed.version.branch
  );
  const priorComparison = { a: { id: "a", lufs: proposal.a_lufs, seconds: proposal.seconds },
    b: { id: "b", lufs: proposal.b_lufs, seconds: proposal.independent_candidate_seconds ?? proposal.seconds,
      tempo_changed: proposal.independent_candidate_seconds != null } };

  const refresh = useCallback(async (regenerate?: AuditionSide) => {
    if (!version || !selection.length) return;
    const seq = ++requestSeq.current;
    setBusy(true);
    setError("");
    if (!regenerate) setRefreshed(undefined);
    try {
      const result = await invoke<RefreshedReview>("refresh_saved_proposal", {
        id: proposal.id,
        selection,
        targetBranch: version.branch,
        regenerate: regenerate ?? null,
      });
      if (requestSeq.current === seq) setRefreshed(result);
    } catch (err) {
      if (requestSeq.current === seq) setError(String(err));
    } finally {
      if (requestSeq.current === seq) setBusy(false);
    }
  }, [proposal.id, selectionKey, versionKey]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    void refresh();
    return () => { requestSeq.current += 1; };
  }, [refresh]);

  async function apply() {
    if (!canApply || !refreshed) return;
    setBusy(true); setError("");
    try {
      const warning = await invoke<string | null>("apply_saved_proposal", { id: proposal.id, token: refreshed.token });
      onApplied(warning ?? tr("proposals.applied"));
    } catch (error) { setError(String(error)); }
    finally { setBusy(false); }
  }

  return <section className="agent-proposal-review" aria-label={tr("proposals.resume")}>
    <span className="badge mono agent-proposal-range">{tr("proposals.source", { start: proposal.range.start_beat, end: proposal.range.end_beat, branch: proposal.branch })}</span>
    <div className="proposal-groups">
      {proposal.groups.map((label, index) => <div className="studio-check-row" key={index}>
        <span>{label}</span>
        <Switch aria-label={label} checked={selection.includes(index)} disabled={busy} onChange={(checked) => {
          setRefreshed(undefined);
          setSelection(checked ? [...selection, index].sort((a, b) => a - b) : selection.filter((item) => item !== index));
        }} />
      </div>)}
    </div>
    {refreshed && <ApprovalChanges tool={{ name: "apply_project_edits", review: refreshed.review, diffs: refreshed.diffs }} />}
    {busy && <span className="agent-tool-note" role="status">{tr("proposals.generating")}</span>}
    {error && <div className="studio-notice" data-tone="danger" role="alert">{error}</div>}
    <span className="agent-tool-note">{refreshed ? (canApply ? tr("proposals.current") : tr("proposals.both")) : tr("proposals.saved")}</span>
    {refreshed ? <ComparisonPlayer key={`${refreshed.token}:${refreshed.comparison.a?.id}:${refreshed.comparison.b?.id}`} sessionId={proposal.id} comparison={refreshed.comparison} retry={(side) => void refresh(side)} retrying={busy} />
      : <ComparisonPlayer key={proposal.id} savedId={proposal.id} comparison={priorComparison} />}
    <div className="agent-proposal-actions">
      {(error || (!canApply && !busy)) && <button type="button" className="pill-btn compact" disabled={busy || !version || !selection.length}
        onClick={() => void refresh()}>{tr("proposals.retry")}</button>}
      <button type="button" className="pill-btn compact cta" disabled={busy || !canApply} onClick={() => void apply()}>{tr("proposals.accept")}</button>
    </div>
  </section>;
}

export function SavedProposals({ version, proposalId }: { version: ProjectVersion | null; proposalId?: string }) {
  const [proposals, setProposals] = useState<SavedProposalView[]>([]);
  const [selected, setSelected] = useState("");
  const [status, setStatus] = useState("");
  const proposal = proposals.find((item) => item.id === selected);

  async function list() {
    try {
      const all = await invoke<SavedProposalView[]>("list_saved_proposals");
      setProposals(proposalId ? all.filter((item) => item.id === proposalId) : all);
      if (proposalId) setSelected(proposalId);
    }
    catch (error) { setStatus(String(error)); }
  }

  return <details className="chat-proposals-box" onToggle={(event) => {
    if (event.currentTarget.open) { setStatus(""); void list(); }
    else setSelected("");
  }}>
    <summary className="chat-proposals-head">
      <span className="agent-tool-description">
        <ChevronRight size={13} className="chat-chev" />
        <span>{proposalId ? tr("proposals.related") : tr("proposals.pending")}</span>
      </span>
    </summary>
    <div className="chat-proposals-body">
      {status && <div className="studio-notice" data-tone="info" role="status">{status}</div>}
      {!proposals.length && !status && <p className="agent-tool-note">{tr("proposals.empty")}</p>}
      <div className="agent-proposal-actions">
        {proposals.map((item) => <button key={item.id} type="button" className={`pill-btn compact ${selected === item.id ? "active" : ""}`} onClick={() => setSelected(selected === item.id ? "" : item.id)}>{item.summary}</button>)}
      </div>
    </div>
    {proposal && <SavedReview key={proposal.id} proposal={proposal} version={version} onApplied={(message) => {
      setStatus(message); setSelected(""); setProposals((previous) => previous.filter((item) => item.id !== proposal.id));
    }} />}
  </details>;
}

export function ProposalReview({ tool, actionable, submitting }: { tool: Trace; actionable: boolean; submitting: boolean }) {
  const sessionId = useAgentStore((state) => state.activeId);
  const previewProposal = useAgentStore((state) => state.previewProposal);
  const updateProposalExcerpt = useAgentStore((state) => state.updateProposalExcerpt);
  const saveProposal = useAgentStore((state) => state.saveProposal);
  const decide = useAgentStore((state) => state.decide);
  const proposal = tool.proposal;
  const preview = tool.proposalPreview;
  const approvalId = tool.approvalId;
  const [selection, setSelection] = useState(() => preview?.selection ?? proposal?.groups.map((_, index) => index) ?? []);
  const [regenerated, setRegenerated] = useState<Partial<Record<AuditionSide, ProposalExcerpt>>>({});
  const [rerendering, setRerendering] = useState(false);
  const [rerenderError, setRerenderError] = useState("");
  const matches = preview?.selection.join(",") === selection.join(",");
  const loading = (actionable || tool.state === "running") && (!preview || !!preview.loading);

  useEffect(() => {
    if (actionable && !submitting && !loading && approvalId != null && selection.length && !matches) {
      void previewProposal(tool.callId, approvalId, selection);
    }
  }, [actionable, submitting, loading, approvalId, selection, matches, previewProposal, tool.callId]);

  if (!proposal || !sessionId) return null;
  const committed = (tool.result as { committed_version?: ProjectVersion } | undefined)?.committed_version?.head_commit;
  const base = tool.reviewedVersion?.head_commit;
  const canRerender = !!base && !!committed;
  const rendered = matches || !actionable ? preview?.comparison : undefined;
  const previewError = (matches || !actionable) ? preview?.error : undefined;
  const comparison = rendered ?? (canRerender && previewError ? { a_error: previewError, b_error: previewError } : undefined);
  const current = comparison && { ...comparison,
    a: regenerated.a ?? comparison.a, b: regenerated.b ?? comparison.b,
    a_error: regenerated.a ? undefined : comparison.a_error, b_error: regenerated.b ? undefined : comparison.b_error };
  const reviewed = !tool.review || tool.reviewSelection?.join(",") === selection.join(",");
  const canApply = reviewed && !!rendered?.a && !!rendered.b && !previewError && !loading && !submitting;
  const { description, warnings } = approvalTitle(tool);
  const singleSummary = proposal.groups.length === 1 && proposal.groups[0] === tool.summary;

  async function retry(side: AuditionSide) {
    if (actionable && approvalId != null) {
      await previewProposal(tool.callId, approvalId, selection, side);
      return;
    }
    if (!canRerender || !proposal || rerendering) return;
    setRerendering(true);
    setRerenderError("");
    try {
      const excerpt = await invoke<ProposalExcerpt>("rerender_committed_proposal_audio", {
        sessionId, commit: side === "a" ? base : committed, range: proposal.range,
      });
      const nextExcerpt = { ...excerpt, tempo_changed: comparison?.[side]?.tempo_changed };
      setRegenerated((previous) => ({ ...previous, [side]: nextExcerpt }));
      updateProposalExcerpt(tool.callId, side, nextExcerpt);
    } catch (error) { setRerenderError(String(error)); }
    finally { setRerendering(false); }
  }

  return <section className="agent-proposal-review" aria-label={tr("proposals.audition")}>
    <span className="badge mono agent-proposal-range">{tr("common.beatRange", { start: proposal.range.start_beat, end: proposal.range.end_beat })}</span>
    {!singleSummary && <div className="proposal-groups">
      {proposal.groups.map((label, index) => <div className="studio-check-row" key={index}>
        <span>{label}</span>
        <Switch aria-label={label} checked={selection.includes(index)} disabled={!actionable || submitting || loading || tool.savingProposal}
          onChange={(checked) => setSelection(checked ? [...selection, index].sort((a, b) => a - b) : selection.filter((item) => item !== index))} />
      </div>)}
    </div>}
    {!selection.length ? <span className="agent-tool-note">{tr("proposals.reviewSelect")}</span>
      : reviewed ? <ApprovalChanges key={selection.join(",")} tool={tool} description={description} warnings={warnings} />
      : !previewError && <span className="agent-tool-note" role="status">{tr("proposals.reviewPending")}</span>}
    {(loading || rerendering) && reviewed && <span className="agent-tool-note" role="status">{tr("proposals.generating")}</span>}
    {previewError && !canRerender && <div className="studio-notice" data-tone="danger" role="alert">{previewError}</div>}
    {rerenderError && <div className="studio-notice" data-tone="danger" role="alert">{rerenderError}</div>}
    {tool.proposalSaveError && <div className="studio-notice" data-tone="danger" role="alert">{tool.proposalSaveError}</div>}
    {current && <ComparisonPlayer key={`${current.a?.id}:${current.b?.id}`} sessionId={sessionId} comparison={current}
      retry={actionable || canRerender ? (side) => void retry(side) : undefined}
      retrying={loading || rerendering || submitting || tool.savingProposal} />}
    {actionable && approvalId != null && <div className="agent-proposal-actions">
      {previewError && <button type="button" className="pill-btn compact" disabled={submitting || loading || !selection.length}
        onClick={() => void previewProposal(tool.callId, approvalId, selection)}>{tr("proposals.retry")}</button>}
      <button type="button" className="pill-btn compact" disabled={!canApply || tool.savingProposal || !!tool.savedProposalId}
        onClick={() => void saveProposal(tool.callId, approvalId, selection)}>
        {tool.savedProposalId ? tr("proposals.kept") : tool.savingProposal ? tr("proposals.saving") : tr("proposals.keep")}
      </button>
      <button type="button" className="pill-btn compact danger" disabled={submitting} onClick={() => void decide(approvalId, false)}>{tr("proposals.reject")}</button>
      <button type="button" className="pill-btn compact cta" disabled={!canApply || tool.savingProposal}
        onClick={() => void decide(approvalId, true, selection)}>{tr("proposals.accept")}</button>
    </div>}
  </section>;
}
