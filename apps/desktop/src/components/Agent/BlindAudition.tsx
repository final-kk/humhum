import { protectInput } from "../../shortcuts/commands";
import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { Check, Pause, Play, RotateCcw, Volume2 } from "lucide-react";
import { item, openMenu } from "../Studio/menuActions";
import { valueGroups } from "../Studio/valueMenus";
import { useEffect, useRef, useState } from "react";
import { StudioDialog } from "../Studio/StudioDialogs";
import { Switch } from "../Studio/Switch";

export interface AuditionEntry {
  name: string;
  buffer: AudioBuffer;
  lufs: number;
}

export function shuffledOrder(count: number) {
  const order = Array.from({ length: count }, (_, i) => i);
  for (let i = count - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [order[i], order[j]] = [order[j], order[i]];
  }
  return order;
}

function formatTime(sec: number) {
  const safe = Number.isFinite(sec) && sec > 0 ? sec : 0;
  const mins = Math.floor(safe / 60);
  const rem = Math.floor(safe % 60);
  return `${mins}:${rem.toString().padStart(2, "0")}`;
}

/** Uses StudioDialog with an opaque backdrop so underlying labels stay hidden until voted. */
export function BlindAudition({
  entries,
  context,
  synchronized,
  onSelectOriginal,
  anonymous = true,
  rate=false,
  recordVote,
  close,
}: {
  entries: AuditionEntry[];
  context: AudioContext;
  synchronized: boolean;
  onSelectOriginal?: (originalIndex: number) => void;
  anonymous?:boolean;
  rate?:boolean;
  recordVote?:(vote:{choice:string;order:number[];matched:boolean;anonymous:boolean;heard:number[];reason:string;ratings:Record<string,string>})=>Promise<void>;
  close(): void;
}) {
  const initialOrder=()=>anonymous?shuffledOrder(entries.length):entries.map((_,i)=>i);
  const [order, setOrder] = useState(initialOrder);
  const player = useRef<HTMLDivElement>(null);
  const heard=useRef(new Set<number>());
  const [reason,setReason]=useState("");
  const [ratings,rateSample]=useState<Record<string,string>>({});
  const [saving,setSaving]=useState(false);
  async function choose(index:number){
    if(rate&&heard.current.size!==entries.length){setError(() => tr("audition.listenFirst"));return}
    pause();
    setSaving(true);
    try {
      await recordVote?.({choice:index===-2?"reject":index===-1?"same":String(order[index]),order,matched,anonymous,heard:[...heard.current],reason,ratings});
      setVote(index);
    } catch(e){setError(String(e))}finally{setSaving(false)}
  }
  const [choice, setChoice] = useState(0);
  const [vote, setVote] = useState<number>();
  const [playing, setPlaying] = useState(false);
  const [matched, setMatched] = useState(true);
  const [error, setError] = useMessage();
  const [position, setPosition] = useState(0);
  const [dragPos, setDragPos] = useState<number | null>(null);
  const source = useRef<AudioBufferSourceNode | null>(null);
  const gain = useRef<GainNode | null>(null);
  const offset = useRef(0);
  const started = useRef(0);
  const generation = useRef(0);

  const activeEntry = entries[order[choice]];
  const duration = activeEntry?.buffer.duration ?? 0;

  function stop() {
    generation.current++;
    if (source.current) {
      try {
        source.current.stop();
        source.current.disconnect();
      } catch {
        /* already stopped */
      }
      source.current = null;
    }
    gain.current?.disconnect();
    gain.current = null;
  }

  useEffect(() => () => stop(), []);

  useEffect(() => {
    if (!playing || duration <= 0) return;
    let raf = 0;
    const tick = () => {
      const elapsed = offset.current + Math.max(0, context.currentTime - started.current);
      setPosition(elapsed % duration);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, duration, context]);

  const level = (entry: AuditionEntry, match: boolean) => {
    const quiet = Math.min(...entries.map((item) => item.lufs));
    return match && quiet > -69.9 ? 10 ** ((quiet - entry.lufs) / 20) : 1;
  };
  async function play(index: number, at: number) {
    stop();
    const id = generation.current;
    const entry = entries[order[index]];
    const dur = entry?.buffer.duration ?? 0;
    if (!entry || dur <= 0) {
      setPlaying(false);
      setError(() => tr("audition.zero"));
      return;
    }
    setError("");
    try {
      await context.resume();
      if (id !== generation.current) return;
      const voice = context.createBufferSource();
      const volume = context.createGain();
      voice.buffer = entry.buffer;
      voice.loop = true;
      volume.gain.value = level(entry, matched);
      voice.connect(volume).connect(context.destination);
      const start = context.currentTime;
      const wrapped = ((at % dur) + dur) % dur;
      offset.current = wrapped;
      voice.start(start, wrapped);
      heard.current.add(order[index]);
      started.current = start;
      source.current = voice;
      gain.current = volume;
      setPosition(wrapped);
      setPlaying(true);
    } catch (reason) {
      stop();
      setPlaying(false);
      setError(String(reason));
    }
  }
  function listen(index: number) {
    if (choice === index && playing) {
      pause();
      return;
    }
    const at = playing && synchronized ? offset.current + context.currentTime - started.current : 0;
    setChoice(index);
    void play(index, at);
  }
  function pause() {
    if (playing) {
      const dur = entries[order[choice]]?.buffer.duration ?? 0;
      const next = offset.current + Math.max(0, context.currentTime - started.current);
      offset.current = dur > 0 ? next % dur : 0;
      setPosition(offset.current);
    }
    stop();
    setPlaying(false);
  }
  function commitSeek(target: number) {
    const dur = entries[order[choice]]?.buffer.duration ?? 0;
    const clamped = dur > 0 ? Math.max(0, Math.min(dur, target)) : 0;
    offset.current = clamped;
    setPosition(clamped);
    setDragPos(null);
    if (playing) void play(choice, clamped);
  }
  function resetBlind() {
    stop();
    setPlaying(false);
    setOrder(initialOrder());
    heard.current.clear();
    setReason("");
    setVote(undefined);
    setChoice(0);
    offset.current = 0;
    setPosition(0);
    setDragPos(null);
    setError("");
  }

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.repeat || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || protectInput(e)) return;
      const top = [...document.querySelectorAll('[aria-modal="true"],dialog[open]')].at(-1);
      if (!top?.contains(player.current) || document.querySelector('[role="menu"], [role="listbox"]')) return;
      if (e.code === "Space" || e.key === " ") {
        e.preventDefault();
        e.stopPropagation();
        if (playing) pause();
        else void play(choice, offset.current);
        return;
      }
      if (/^[1-9]$/.test(e.key)) {
        const idx = Number(e.key) - 1;
        if (idx >= 0 && idx < order.length) {
          e.preventDefault();
          e.stopPropagation();
          listen(idx);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  });

  const shownPos = dragPos ?? position;

  return (
    <StudioDialog
      title={vote === undefined ? tr("audition.compare") : tr("audition.results")}
      size="compact"
      opaqueBackdrop
      dismissibleBackdrop={false}
      close={close}
    >
      <div ref={player} className="dialog-body">
        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {error}
          </div>
        )}

        <div className="set-group">
          <div className="set-row blind-ctrl-row">
            <div className="ui-row">
              <strong className="ui-fs-xs">{tr("audition.controls")}</strong>
              <span className="badge badge-sec">{synchronized ? tr("audition.sync") : tr("audition.restart")}</span>
            </div>
            <div className="studio-field">
              <span>{tr("audition.match")}</span>
              <Switch
                aria-label={tr("audition.match")}
                checked={matched}
                onChange={(checked) => {
                  setMatched(checked);
                  gain.current?.gain.setTargetAtTime(
                    level(entries[order[choice]], checked),
                    context.currentTime,
                    0.005,
                  );
                }}
              />
            </div>
          </div>

          <div className="blind-sample-grid" onContextMenu={event => openMenu(event, [
            [item(playing ? Pause : Play, tr(playing ? "common.pause" : "common.play"),
              () => playing ? pause() : play(choice, offset.current))],
            order.map((_, i) => item(Volume2, tr("audition.sample", { index: i + 1 }), () => listen(i), { checked: choice === i })),
          ])}>
            {order.map((original, i) => {
              const isSelected = choice === i;
              const isPlaying = isSelected && playing;
              return (
                <button
                  type="button"
                  className={`pill-btn ${isPlaying ? "cta" : isSelected ? "active" : ""}`}
                  key={i}
                  aria-pressed={isPlaying}
                  title={tr("audition.switch", { key: i + 1 })}
                  onClick={() => listen(i)}
                >
                  {isPlaying ? <Volume2 size={12} /> : <Play size={11} />}
                  <span>
                    {tr("audition.sample", { index: i + 1 })}
                    {(vote !== undefined || !anonymous) && ` · ${entries[original].name}`}
                  </span>
                </button>
              );
            })}
            <button
              type="button"
              className="pill-btn"
              title={tr("audition.space")}
              onClick={() => (playing ? pause() : void play(choice, offset.current))}
            >
              {playing ? <Pause size={12} /> : <Play size={12} />}
              <span>{playing ? tr("common.pause") : tr("common.play")}</span>
            </button>
          </div>

          <div className="set-row ui-row">
            <input
              type="range"
              className="sleek-range"
              aria-label={tr("audition.progress")}
              min={0}
              max={duration > 0 ? duration : 1}
              step={0.05}
              disabled={duration <= 0}
              value={duration > 0 ? Math.min(duration, shownPos) : 0}
              onContextMenu={event => openMenu(event, valueGroups({
                label: tr("audition.progress"), min: 0, max: duration, value: Math.min(duration, shownPos), defaultValue: 0, apply: commitSeek,
              }))}
              onChange={(e) => setDragPos(Number(e.target.value))}
              onPointerUp={e => { if (e.button === 0) commitSeek(Number(e.currentTarget.value)); }}
              onKeyUp={(e) => commitSeek(Number(e.currentTarget.value))}
            />
            <span className="mono ui-fs-2xs ui-text-3 ui-shrink-0">
              {formatTime(shownPos)} / {formatTime(duration)}
            </span>
          </div>
        </div>

        {vote === undefined ? (
          <div className="set-group">
            <strong className="ui-fs-xs">{tr("audition.choice")}</strong>
            <div className="ui-fs-xs ui-text-2">
              {tr("audition.instructions", { total: order.length })}
            </div>
            {rate&&<div className="personal-row"><b>{tr("audition.sample", { index: choice+1 })}</b>{[tr("audition.melody"),tr("audition.groove"),tr("audition.orchestration"),tr("audition.intent")].map(d=><label key={d}>{d} <input className="input-box" type="number" aria-label={d} min={1} max={5} placeholder="1–5" value={ratings[order[choice]+d]??""} onChange={e=>{if(/^[1-5]?$/.test(e.target.value))rateSample({...ratings,[order[choice]+d]:e.target.value})}}/></label>)}</div>}
            {recordVote&&<input className="input-box" placeholder={tr("audition.whyHint")} aria-label={tr("audition.why")} value={reason} maxLength={1000} onChange={e=>setReason(e.target.value)}/>}
            <div className="blind-vote-grid">
              {order.map((_, i) => (
                <button
                  type="button"
                  className="pill-btn"
                  key={i}
                  disabled={saving}
                  onClick={()=>void choose(i)}
                >
                  {tr("audition.prefer", { index: i + 1 })}
                </button>
              ))}
              <button
                type="button"
                className="pill-btn"
                disabled={saving}
                onClick={()=>void choose(-1)}
              >
                {tr("audition.none")}
              </button>
              {recordVote&&<button type="button" className="pill-btn" disabled={saving} onClick={()=>void choose(-2)}>{tr("audition.reject")}</button>}
            </div>
          </div>
        ) : (
          <div className="set-group">
            <div className="studio-notice" data-tone="info" role="status">
              <strong>{vote === -2 ? tr("audition.reject") : vote < 0 ? tr("audition.none") : tr("audition.selected", { name: entries[order[vote]].name })}</strong>
            </div>
            <div className="blind-reveal-list">
              {order.map((original, i) => (
                <div key={i} className={`blind-reveal-item ${vote === i ? "chosen" : ""}`}>
                  <span>
                    {tr("audition.reveal", { index: i + 1 })}<strong>{entries[original].name}</strong>
                  </span>
                  <span className="mono ui-text-3">
                    {entries[original].lufs.toFixed(1)} LUFS
                  </span>
                </div>
              ))}
            </div>
          </div>
        )}

        <div className="dialog-footer">
          <button type="button" className="pill-btn" onClick={close}>
            {tr("common.close")}
          </button>
          {vote !== undefined && (
            <button type="button" className="pill-btn" onClick={resetBlind}>
              <RotateCcw size={12} />
              <span>{tr("audition.again")}</span>
            </button>
          )}
          {vote !== undefined && vote >= 0 && onSelectOriginal && (
            <button
              type="button"
              className="pill-btn cta"
              onClick={() => onSelectOriginal(order[vote])}
            >
              <Check size={13} />
              <span>{tr("audition.accept", { name: entries[order[vote]].name })}</span>
            </button>
          )}
        </div>
      </div>
    </StudioDialog>
  );
}
