import { valueGroups } from "./valueMenus";
import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { ArrowDown, ArrowUp, AudioLines, Check, GitMerge, Mic, Music, Play, Scissors, Square, Trash2 } from "lucide-react";
import { item, openMenu, submenu } from "./menuActions";
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import { midiToNoteName, newUuid, PRESET_DEFAULTS, type ProjectVersion } from "../../types/schema";
import { tempoAt } from "../../types/tempo";
import { useAgentStore } from "../Agent/agentStore";

interface Note {
  start_sec: number;
  end_sec: number;
  pitch: number;
  confidence: number;
  velocity: number;
}
const rate = 22050;

function encodePcm(data: Float32Array) {
  const bytes = new Uint8Array(data.length * 2);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < data.length; i++)
    view.setInt16(i * 2, Math.round(Math.min(1, Math.max(-1, data[i])) * 32767), true);
  const chunks = [];
  for (let i = 0; i < bytes.length; i += 0x4000)
    chunks.push(String.fromCharCode(...bytes.subarray(i, i + 0x4000)));
  return btoa(chunks.join(""));
}

const EMPTY_TEMPO_MAP: NonNullable<ProjectVersion extends never ? never : { beat: number; bpm: number }[]> = [];

function formatSec(sec: number) {
  const s = Math.max(0, Math.floor(sec));
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

export function HummingEditor() {
  const studio = useProjectStore(
    useShallow((s) => {
      const tId = s.selectedTrackId;
      const cId = s.selectedClipId;
      return {
        clip: tId && cId && Boolean(s.clipsByTrackId[tId]?.includes(cId)) ? s.clipById[cId] : undefined,
        tempoMap: s.globalContext?.tempo_map,
        projectVersion: s.projectVersion,
        selectedTrackId: s.selectedTrackId,
        selectedClipId: s.selectedClipId,
        timelineFocus: s.timelineFocus,
        isPlaying: s.isPlaying,
        executeCommand: s.executeCommand,
        selectClip: s.selectClip,
      };
    })
  );
  const selectedRange = useAgentStore((s) => s.focused.range);
  const clip = studio.clip;
  const context = useRef<AudioContext | null>(null);
  const recorder = useRef<MediaRecorder | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const playEndTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const playheadRaf = useRef<number | undefined>(undefined);
  const job = useRef<string | null>(null);
  const voices = useRef<AudioScheduledSourceNode[]>([]);
  const [phase, setPhase] = useState<"ready" | "record" | "analyze">("ready");
  const [recordSec, setRecordSec] = useState(0);
  const [playingMode, setPlayingMode] = useState<"original" | "notes" | null>(null);
  const [playTime, setPlayTime] = useState<number>();
  const [notes, setNotes] = useState<Note[]>([]);
  const [index, setIndex] = useState(0);
  const [pitchText, setPitchText] = useState("60");
  const [status, setStatus] = useMessage();
  const [isError, setIsError] = useState(false);
  const [snap, setSnap] = useState(0);
  const [pending, setPending] = useState(false);
  const [source, setSource] = useState<{ buffer: AudioBuffer; version: ProjectVersion; beat: number }>();
  const tempo = studio.tempoMap ?? EMPTY_TEMPO_MAP;
  const active = studio.projectVersion;
  const sameVersion =
    !!source &&
    source.version.session_id === active?.session_id &&
    source.version.branch === active.branch &&
    source.version.sequence === active.sequence;
  const canInsert = Boolean(source && notes.length && active && source.version.session_id === active.session_id);

  const current = notes[index];
  useEffect(() => {
    if (current) setPitchText(String(current.pitch));
  }, [current?.pitch, index]);

  function stopAudio() {
    clearTimeout(playEndTimer.current);
    if (playheadRaf.current) cancelAnimationFrame(playheadRaf.current);
    playheadRaf.current = undefined;
    for (const voice of voices.current) {
      try {
        voice.stop();
        voice.disconnect();
      } catch {
        /* already stopped */
      }
    }
    voices.current = [];
    setPlayingMode(null);
    setPlayTime(undefined);
  }

  function cancel() {
    const id = job.current;
    job.current = null;
    if (id) void invoke("cancel_humming", { job: id }).catch(() => {});
    clearTimeout(timer.current);
    const rec = recorder.current;
    if (rec) {
      if (rec.state !== "inactive") rec.stop();
      rec.stream.getTracks().forEach((t) => t.stop());
      recorder.current = null;
    }
  }

  useEffect(
    () => () => {
      cancel();
      stopAudio();
      if (context.current) void context.current.close();
    },
    []
  );

  useEffect(() => {
    if (studio.isPlaying) stopAudio();
  }, [studio.isPlaying]);

  useEffect(() => {
    if (phase !== "record") {
      setRecordSec(0);
      return;
    }
    const started = Date.now();
    const id = window.setInterval(() => setRecordSec((Date.now() - started) / 1000), 250);
    return () => clearInterval(id);
  }, [phase]);

  function audio() {
    return context.current ?? (context.current = new AudioContext());
  }

  async function analyze(
    id: string,
    bytes: ArrayBuffer,
    version: ProjectVersion,
    beat: number,
    offset = 0,
    duration?: number
  ) {
    const decoded = await audio().decodeAudioData(bytes);
    const len = Math.min(duration ?? decoded.duration, decoded.duration - offset);
    if (!(len > 0) || len > 120.01) throw Error(tr("humming.length"));
    const offline = new OfflineAudioContext(1, Math.max(1, Math.round(len * rate)), rate);
    const input = offline.createBufferSource();
    input.buffer = decoded;
    input.connect(offline.destination);
    input.start(0, offset, len);
    const buffer = await offline.startRendering();
    if (job.current !== id) return;
    setSource({ buffer, version, beat });
    const result = await invoke<Note[]>("transcribe_humming", {
      job: id,
      pcm: encodePcm(buffer.getChannelData(0)),
    });
    if (job.current !== id) return;
    setNotes(result);
    setIndex(0);
    setIsError(false);
    setStatus(() => result.length ? tr("humming.detected", { count: result.length }) : tr("humming.unclear"));
  }

  async function start(mic: boolean) {
    if (!active || (!mic && clip?.content.type !== "audio")) return;
    stopAudio();
    cancel();
    setSource(undefined);
    setNotes([]);
    setStatus("");
    setIsError(false);
    const id = newUuid();
    job.current = id;
    const origin = mic ? studio.timelineFocus?.beat ?? 0 : clip!.start_beat;

    async function finish(work: () => Promise<void>) {
      try {
        await work();
      } catch (e) {
        if (job.current === id) {
          setIsError(true);
          setStatus(String(e));
        }
      } finally {
        if (job.current === id) {
          job.current = null;
          setPhase("ready");
        }
      }
    }

    setPhase("analyze");
    if (!mic) {
      await finish(async () => {
        const lo = Math.max(origin, selectedRange?.start_beat ?? origin);
        const hi = Math.min(origin + clip!.duration_beats, selectedRange?.end_beat ?? Infinity);
        if (!(hi > lo)) throw Error(tr("humming.outside"));
        const sec = tempoAt(tempo, lo, false);
        const length = tempoAt(tempo, hi, false) - sec;
        if (length > 120.01) throw Error(tr("humming.length"));
        const buf = await invoke<ArrayBuffer>("humming_source", {
          clipId: clip!.id,
          range: { start_beat: lo, end_beat: hi },
          expectedVersion: active,
        });
        if (job.current !== id) return;
        await analyze(id, buf, active, lo, 0, length);
      });
      return;
    }

    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false },
      });
      if (job.current !== id) {
        stream.getTracks().forEach((t) => t.stop());
        return;
      }
      const rec = new MediaRecorder(stream);
      recorder.current = rec;
      const chunks: Blob[] = [];
      rec.ondataavailable = (e) => {
        if (e.data.size) chunks.push(e.data);
      };
      rec.onstop = () => {
        stream.getTracks().forEach((t) => t.stop());
        if (recorder.current === rec) {
          clearTimeout(timer.current);
          recorder.current = null;
        }
        if (job.current !== id) return;
        setPhase("analyze");
        void finish(async () => analyze(id, await new Blob(chunks, { type: rec.mimeType }).arrayBuffer(), active, origin));
      };
      rec.start();
      setPhase("record");
      timer.current = setTimeout(() => {
        if (rec.state === "recording") rec.stop();
      }, 119000);
    } catch (e) {
      await finish(async () => {
        throw e;
      });
    }
  }

  async function auditionSinglePitch(pitch: number) {
    if (studio.isPlaying || playingMode) return;
    try {
      const ctx = audio();
      await ctx.resume();
      const t = ctx.currentTime + 0.01;
      const osc = ctx.createOscillator();
      const env = ctx.createGain();
      osc.type = "triangle";
      osc.frequency.value = 440 * 2 ** ((pitch - 69) / 12);
      env.gain.setValueAtTime(0, t);
      env.gain.linearRampToValueAtTime(0.16, t + 0.01);
      env.gain.exponentialRampToValueAtTime(0.001, t + 0.24);
      osc.connect(env).connect(ctx.destination);
      osc.start(t);
      osc.stop(t + 0.25);
    } catch {
      /* ignore brief audition errors */
    }
  }

  async function listen(original: boolean) {
    if (!source) return;
    try {
      stopAudio();
      const ctx = audio();
      await ctx.resume();
      const t = ctx.currentTime + 0.02;
      let totalMs = 0;
      if (original) {
        const s = ctx.createBufferSource();
        s.buffer = source.buffer;
        s.connect(ctx.destination);
        s.start(t);
        voices.current.push(s);
        totalMs = source.buffer.duration * 1000;
      } else {
        for (const n of notes) {
          const osc = ctx.createOscillator();
          const env = ctx.createGain();
          osc.type = "triangle";
          osc.frequency.value = 440 * 2 ** ((n.pitch - 69) / 12);
          const a = t + n.start_sec;
          const b = t + n.end_sec;
          env.gain.setValueAtTime(0, a);
          env.gain.linearRampToValueAtTime(n.velocity * 0.2, Math.min(b, a + 0.008));
          env.gain.exponentialRampToValueAtTime(0.001, b);
          osc.connect(env).connect(ctx.destination);
          osc.start(a);
          osc.stop(b + 0.002);
          voices.current.push(osc);
          totalMs = Math.max(totalMs, n.end_sec * 1000);
        }
      }
      setPlayingMode(original ? "original" : "notes");
      const startWall = performance.now();
      const tick = () => {
        setPlayTime((performance.now() - startWall) / 1000);
        playheadRaf.current = requestAnimationFrame(tick);
      };
      playheadRaf.current = requestAnimationFrame(tick);
      playEndTimer.current = setTimeout(() => stopAudio(), Math.max(100, totalMs + 60));
    } catch (e) {
      setIsError(true);
      setStatus(String(e));
    }
  }

  function updatePitch(nextPitch: number, target = index) {
    const clamped = Math.max(0, Math.min(127, Math.round(nextPitch)));
    setNotes(notes.map((n, i) => (i === target ? { ...n, pitch: clamped } : n)));
    setIndex(target);
    void auditionSinglePitch(clamped);
  }

  function splitAt(target: number) {
    const note = notes[target];
    const mid = (note.start_sec + note.end_sec) / 2;
    setNotes([
      ...notes.slice(0, target),
      { ...note, end_sec: mid },
      { ...note, start_sec: mid },
      ...notes.slice(target + 1),
    ]);
    setIndex(target);
  }

  function mergeAt(target: number) {
    setNotes([
      ...notes.slice(0, target),
      { ...notes[target], end_sec: notes[target + 1].end_sec },
      ...notes.slice(target + 2),
    ]);
    setIndex(target);
  }

  function removeAt(target: number) {
    setNotes(notes.filter((_, i) => i !== target));
    setIndex(Math.max(0, target - 1));
  }

  async function insert() {
    if (!source || !canInsert || !active || !notes.length || pending) return;
    setPending(true);
    stopAudio();
    const track_id = newUuid();
    const clip_id = newUuid();
    const origin = tempoAt(tempo, source.beat, false);
    const toBeat = (s: number) => {
      const b = tempoAt(tempo, origin + s, true) - source.beat;
      return b + (Math.round(b * 4) / 4 - b) * snap;
    };
    const converted = notes.map((n) => ({
      id: newUuid(),
      pitch: n.pitch,
      velocity: n.velocity,
      start_beat: toBeat(n.start_sec),
      duration_beats: Math.max(1 / 96, toBeat(n.end_sec) - toBeat(n.start_sec)),
      articulation: "normal" as const,
      humanize_offset_ms: 0,
    }));
    try {
      if (
        await studio.executeCommand(
          {
            type: "batch",
            commands: [
              {
                type: "add_track",
                track_id,
                name: tr("humming.melody"),
                kind: "instrument",
                source: { type: "native_synth", ...PRESET_DEFAULTS.acoustic_piano },
                color: null,
                profile_id: null,
              },
              {
                type: "add_clip",
                track_id,
                clip: {
                  id: clip_id,
                  name: tr("humming.melody"),
                  start_beat: source.beat,
                  duration_beats: Math.max(...converted.map((n) => n.start_beat + n.duration_beats)),
                  content: { type: "symbolic", notes: converted, expression_lanes: [] },
                },
              },
            ],
          },
          active
        )
      ) {
        studio.selectClip(track_id, clip_id, true);
        setIsError(false);
        setStatus(() => tr("humming.inserted"));
      }
    } finally {
      setPending(false);
    }
  }

  const minPitch = notes.length ? Math.max(0, Math.min(...notes.map((n) => n.pitch)) - 3) : 48;
  const maxPitch = notes.length ? Math.min(127, Math.max(...notes.map((n) => n.pitch)) + 3) : 72;
  const pitchSpan = Math.max(12, maxPitch - minPitch);
  const rollMinWidth = source ? Math.max(480, Math.round(source.buffer.duration * 64)) : 480;
  const micOriginBeat = studio.timelineFocus?.beat ?? 0;

  return (
    <div className="creation-panel">
      <div className="set-group">
        <div className="creation-controls-row creation-controls-between">
          <div className="creation-controls-row">
            <button
              type="button"
              className="pill-btn cta"
              disabled={!active || phase !== "ready"}
              title={!active ? tr("common.projectRequired") : tr("humming.recordAt", { beat: Number(micOriginBeat.toFixed(2)) })}
              onClick={() => void start(true)}
            >
              <Mic size={13} />
              <span>{tr("humming.record")}</span>
            </button>
            <button
              type="button"
              className="pill-btn"
              disabled={!active || clip?.content.type !== "audio" || phase !== "ready"}
              title={clip?.content.type === "audio" ? tr("humming.transcribeClip", { name: clip.name }) : tr("humming.select")}
              onClick={() => void start(false)}
            >
              <AudioLines size={13} />
              <span>{tr("humming.transcribe")}</span>
            </button>
            {phase === "record" && (
              <button type="button" className="pill-btn cta" onClick={() => recorder.current?.stop()}>
                <Square size={12} fill="currentColor" />
                <span>{tr("humming.stop")}</span>
              </button>
            )}
            {phase !== "ready" && (
              <button
                type="button"
                className="pill-btn danger"
                onClick={() => {
                  cancel();
                  setPhase("ready");
                  setIsError(false);
                  setStatus(() => tr("common.cancelled"));
                }}
              >
                {tr("common.cancel")}
              </button>
            )}
          </div>

          <div className="creation-controls-row">
            {phase === "record" && (
              <span className="badge badge-danger mono" role="status">
                {tr("humming.recording", { time: formatSec(recordSec) })}
              </span>
            )}
            {phase === "analyze" && (
              <span className="badge badge-accent" role="status">
                {tr("humming.analyzing")}
              </span>
            )}
            {phase === "ready" && status && !isError && (
              <span className="badge badge-sec" role="status">
                {status}
              </span>
            )}
            {source && (
              <>
                <button
                  type="button"
                  className={`pill-btn compact ${playingMode === "original" ? "active" : ""}`}
                  disabled={studio.isPlaying}
                  title={studio.isPlaying ? tr("variants.stopFirst") : tr("humming.previewSource")}
                  onClick={() => void listen(true)}
                >
                  <Play size={11} />
                  <span>{tr("humming.source")}</span>
                </button>
                <button
                  type="button"
                  className={`pill-btn compact ${playingMode === "notes" ? "active" : ""}`}
                  disabled={!notes.length || studio.isPlaying}
                  title={studio.isPlaying ? tr("variants.stopFirst") : tr("humming.previewNotes")}
                  onClick={() => void listen(false)}
                >
                  <Play size={11} />
                  <span>{tr("humming.notes")}</span>
                </button>
                <button type="button" className="pill-btn compact" disabled={!playingMode} onClick={stopAudio}>
                  <Square size={10} fill="currentColor" />
                  <span>{tr("common.stop")}</span>
                </button>
              </>
            )}
          </div>
        </div>

        {phase === "record" && <div className="shimmer-bar creation-progress-bar" aria-hidden="true" />}
        {!source && phase === "ready" && (
          <div className="ui-fs-xs ui-text-3">
            {tr("humming.instructions", { beat: Number(micOriginBeat.toFixed(2)), selection: clip?.content.type === "audio" ? tr("humming.selected", { name: clip.name }) : tr("humming.empty") })}
          </div>
        )}
      </div>

      {status && isError && (
        <div className="studio-notice" data-tone="danger" role="alert">
          {status}
        </div>
      )}

      {!!notes.length && (
        <div className="set-group">
          <div className="hum-roll-wrap">
            <div className="ui-row-between ui-fs-2xs ui-text-2">
              <span>{tr("humming.draft")}</span>
              <span className="creation-inline-meta">
                <span>
                  {tr("humming.range", { low: midiToNoteName(minPitch), high: midiToNoteName(maxPitch) })}
                </span>
                <span className="badge badge-warn">{tr("humming.low")}</span>
              </span>
            </div>
            <div className="hum-roll-scroller">
              <div className="hum-roll hum-roll-compact" aria-label={tr("humming.roll")} style={{ minWidth: rollMinWidth }}>
                {notes.map((n, i) => (
                  <button
                    key={i}
                    type="button"
                    title={tr("humming.note", { note: midiToNoteName(n.pitch), midi: n.pitch, seconds: n.start_sec.toFixed(2), confidence: Math.round(n.confidence * 100) })}
                    data-uncertain={n.confidence < 0.55}
                    aria-pressed={i === index}
                    onContextMenu={event => openMenu(event, [
                      [
                        item(Play, tr("context.auditionNote"), () => { setIndex(i); return auditionSinglePitch(n.pitch); }),
                        submenu(Music, tr("context.transpose"), [[
                          item(ArrowUp, tr("context.upOne"), () => updatePitch(n.pitch + 1, i), { disabled: n.pitch >= 127 }),
                          item(ArrowDown, tr("context.downOne"), () => updatePitch(n.pitch - 1, i), { disabled: n.pitch <= 0 }),
                          item(ArrowUp, tr("context.upOctave"), () => updatePitch(n.pitch + 12, i), { disabled: n.pitch > 115 }),
                          item(ArrowDown, tr("context.downOctave"), () => updatePitch(n.pitch - 12, i), { disabled: n.pitch < 12 }),
                        ]]),
                      ],
                      [
                        item(Scissors, tr("humming.split"), () => splitAt(i), { disabled: n.end_sec - n.start_sec < 0.06 }),
                        item(GitMerge, tr("humming.merge"), () => mergeAt(i), { disabled: i + 1 >= notes.length }),
                      ],
                      [item(Trash2, tr("humming.delete"), () => removeAt(i), { danger: true })],
                    ])}
                    onClick={() => {
                      setIndex(i);
                      void auditionSinglePitch(n.pitch);
                    }}
                    style={{
                      left: `${(100 * n.start_sec) / source!.buffer.duration}%`,
                      width: `${Math.max(1.2, (100 * (n.end_sec - n.start_sec)) / source!.buffer.duration)}%`,
                      bottom: `${Math.max(4, Math.min(84, ((n.pitch - minPitch) / pitchSpan) * 80 + 4))}%`,
                    }}
                  >
                    {midiToNoteName(n.pitch)}
                  </button>
                ))}
                {playingMode && playTime !== undefined && source && (
                  <div
                    className="playhead-needle"
                    style={{ left: `${Math.min(100, (100 * playTime) / source.buffer.duration)}%` }}
                  />
                )}
              </div>
            </div>
          </div>

          {current && (
            <div className="creation-controls-row creation-controls-between">
              <div className="creation-controls-row">
                <label className="studio-field">
                  <span>{tr("common.pitch")}</span>
                  <input
                    className="input-box mono studio-field-num no-spin"
                    type="number"
                    min={0}
                    max={127}
                    value={pitchText}
                    onChange={(e) => {
                      setPitchText(e.target.value);
                      const num = Number(e.target.value);
                      if (e.target.value.trim() !== "" && Number.isFinite(num)) {
                        updatePitch(num);
                      }
                    }}
                    onBlur={() => setPitchText(String(current.pitch))}
                  />
                  <span className="badge badge-accent mono">{midiToNoteName(current.pitch)}</span>
                </label>
                <span className={`badge ${current.confidence < 0.55 ? "badge-warn" : ""}`}>
                  {tr("humming.confidence", { review: current.confidence < 0.55 ? tr("humming.review") : "", confidence: Math.round(current.confidence * 100) })}
                </span>
              </div>

              <div className="creation-controls-row">
                {([-12, -1, 1, 12] as const).map((d) => (
                  <button
                    key={d}
                    type="button"
                    className="pill-btn compact"
                    onClick={() => updatePitch(current.pitch + d)}
                  >
                    {Math.abs(d) === 12 && (d < 0 ? <ArrowDown size={11} /> : <ArrowUp size={11} />)}
                    <span>{d === -12 ? tr("humming.down") : d === 12 ? tr("humming.up") : d > 0 ? "+1" : "-1"}</span>
                  </button>
                ))}
                <button
                  type="button"
                  className="pill-btn compact"
                  disabled={current.end_sec - current.start_sec < 0.06}
                  onClick={() => splitAt(index)}
                >
                  <Scissors size={11} />
                  <span>{tr("humming.split")}</span>
                </button>
                <button
                  type="button"
                  className="pill-btn compact"
                  disabled={index + 1 >= notes.length}
                  onClick={() => mergeAt(index)}
                >
                  <GitMerge size={11} />
                  <span>{tr("humming.merge")}</span>
                </button>
                <button
                  type="button"
                  className="pill-btn compact danger"
                  onClick={() => removeAt(index)}
                >
                  <Trash2 size={11} />
                  <span>{tr("humming.delete")}</span>
                </button>
              </div>
            </div>
          )}

          <div className="creation-controls-row creation-controls-between creation-footer-divider">
            <label className="studio-field">
              <span>{tr("humming.snap")}</span>
              <input className="sleek-range" type="range" min={0} max={1} step={0.05} value={snap}
                onContextMenu={event => openMenu(event, valueGroups({
                  label: tr("humming.snap"), min: 0, max: 1, step: 0.05, value: snap, defaultValue: 0, apply: setSnap,
                }))}
                onChange={(e) => setSnap(+e.target.value)} />
              <span className="mono creation-snap-val">
                {Math.round(snap * 100)}%
              </span>
            </label>

            <div className="creation-controls-row">
              {source && (
                <span className="mono ui-fs-2xs ui-text-3">
                  {tr("humming.insertAt", { beat: Number(source.beat.toFixed(2)) })}
                </span>
              )}
              <button type="button" className="pill-btn cta" disabled={!canInsert || pending} onClick={() => void insert()}>
                <Check size={13} />
                <span>{tr("humming.insert")}</span>
              </button>
            </div>
          </div>

          {!sameVersion && canInsert && (
            <div className="studio-notice" data-tone="info">
              {tr("humming.changed")}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
