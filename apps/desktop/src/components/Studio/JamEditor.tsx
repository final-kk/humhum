import { overlayOpen, protectInput } from "../../shortcuts/commands";
import { useMessage } from "../../i18n/useMessage.ts";
import { failureMessage } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { ArrowDown, ArrowUp, Cable, Copy, Check, Loader2, Play, Square, Trash2 } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { valueGroups } from "./valueMenus";
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import {
  midiToNoteName,
  newUuid,
  PRESET_DEFAULTS,
  type Command,
  type ProjectVersion,
  type SemanticNote,
  type TempoPoint,
} from "../../types/schema";
import { tempoAt } from "../../types/tempo";
import { Select } from "./Select";

type Action =
  | { type: "start"; start_beat: number }
  | { type: "key"; pitch: number; velocity: number }
  | { type: "prepare" | "stop" | "read" };
interface Event {
  frame: number;
  lane: number;
  pitch: number;
  velocity: number;
}
interface Report {
  active: boolean;
  bar: number;
  repeated_bars: number;
  frame: number;
  sample_rate: number;
  full: boolean;
  events?: Event[];
}
interface Session {
  id: number;
  version: ProjectVersion;
  start: number;
  tempo: TempoPoint[];
}

const keys = ["a", "w", "s", "e", "d", "f", "t", "g", "y", "h", "u", "j", "k"];
const KEYBOARD_LAYOUT: {
  semitone: number;
  cap: string;
  sharp: boolean;
  leftPx?: number;
}[] = [
  { semitone: 0, cap: "A", sharp: false },
  { semitone: 1, cap: "W", sharp: true, leftPx: 30 },
  { semitone: 2, cap: "S", sharp: false },
  { semitone: 3, cap: "E", sharp: true, leftPx: 76 },
  { semitone: 4, cap: "D", sharp: false },
  { semitone: 5, cap: "F", sharp: false },
  { semitone: 6, cap: "T", sharp: true, leftPx: 168 },
  { semitone: 7, cap: "G", sharp: false },
  { semitone: 8, cap: "Y", sharp: true, leftPx: 214 },
  { semitone: 9, cap: "H", sharp: false },
  { semitone: 10, cap: "U", sharp: true, leftPx: 260 },
  { semitone: 11, cap: "J", sharp: false },
  { semitone: 12, cap: "K", sharp: false },
];

const lanes = [
  { get name() { return tr("jam.melody"); }, preset: PRESET_DEFAULTS.acoustic_piano },
  { get name() { return tr("jam.bass"); }, preset: PRESET_DEFAULTS.upright_bass },
  { get name() { return tr("jam.drums"); }, preset: PRESET_DEFAULTS.drum_kit },
];

function send(s: Session, action: Action) {
  return invoke<Report>("control_jam", { request: { id: s.id, action }, expectedVersion: s.version });
}

export function jamClips(session: Session, report: Report) {
  const origin = tempoAt(session.tempo, session.start, false);
  const beat = (frame: number) =>
    Math.max(0, tempoAt(session.tempo, origin + frame / report.sample_rate, true) - session.start);
  const tracks: SemanticNote[][] = lanes.map(() => []);
  const held = new Map<number, Event>();
  function release(e: Event, end: number) {
    const start = beat(e.frame);
    const duration = beat(end) - start;
    if (duration <= 0 || !tracks[e.lane]) return;
    tracks[e.lane].push({
      id: newUuid(),
      pitch: e.pitch,
      channel: e.lane === 2 ? 10 : 1,
      start_beat: start,
      duration_beats: duration,
      velocity: e.velocity / 127,
      articulation: "normal",
      humanize_offset_ms: 0,
    });
  }
  for (const event of report.events ?? []) {
    const key = event.lane * 128 + event.pitch;
    const previous = held.get(key);
    if (previous) release(previous, event.frame);
    if (event.velocity > 0) held.set(key, event);
    else held.delete(key);
  }
  for (const note of held.values()) release(note, report.frame);
  return { tracks, duration: beat(report.frame) };
}

export function JamEditor({ active = true }: { active?: boolean }) {
  const studio = useProjectStore(
    useShallow((s) => ({
      hasProject: Boolean(s.project),
      instance: s.activeProject?.instance_id,
      tempoMap: s.globalContext?.tempo_map,
      projectVersion: s.projectVersion,
      timelineFocus: s.timelineFocus,
      isPlaying: s.isPlaying,
      executeCommand: s.executeCommand,
      selectClip: s.selectClip,
    }))
  );
  const session = useRef<Session | null>(null);
  const alive = useRef(true);
  const previewCtx = useRef<AudioContext | null>(null);
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const down = useRef(new Set<number>());
  const [activeNotes, setActiveNotes] = useState<Set<number>>(() => new Set());
  const [phase, setPhase] = useState<"idle" | "starting" | "playing" | "stopping" | "recorded">("idle");
  const [report, setReport] = useState<Report>();
  const [status, setStatus] = useMessage();
  const [isError, setIsError] = useState(false);
  const [access, setAccess] = useState<MIDIAccess>();
  const [devices, setDevices] = useState<MIDIInput[]>([]);
  const [port, setPort] = useState("");
  const [octave, setOctave] = useState(0);
  const [velocity, setVelocity] = useState(94);

  const baseMidi = 60 + octave * 12;

  function enqueue(s: Session, action: Action) {
    const result = queue.current.then(() => send(s, action));
    queue.current = result.catch(() => {});
    return result;
  }

  function auditionIdleNote(pitch: number) {
    try {
      const ctx = previewCtx.current ?? (previewCtx.current = new AudioContext());
      void ctx.resume();
      const t = ctx.currentTime + 0.005;
      const osc = ctx.createOscillator();
      const env = ctx.createGain();
      osc.type = "triangle";
      osc.frequency.value = 440 * 2 ** ((pitch - 69) / 12);
      env.gain.setValueAtTime(0, t);
      env.gain.linearRampToValueAtTime((velocity / 127) * 0.18, t + 0.01);
      env.gain.exponentialRampToValueAtTime(0.001, t + 0.25);
      osc.connect(env).connect(ctx.destination);
      osc.start(t);
      osc.stop(t + 0.26);
    } catch {
      /* ignore brief preview error */
    }
  }

  function key(pitch: number, vel: number) {
    if (phase === "idle") {
      if (vel > 0) {
        setActiveNotes(new Set([pitch]));
        auditionIdleNote(pitch);
      } else {
        setActiveNotes(new Set());
      }
      return;
    }
    const s = session.current;
    if (!s || phase !== "playing") return;
    if (vel > 0) down.current.add(pitch);
    else down.current.delete(pitch);
    setActiveNotes(new Set(down.current));
    void enqueue(s, { type: "key", pitch, velocity: vel }).catch((e) => {
      if (alive.current) {
        setIsError(true);
        setStatus(String(e));
      }
    });
  }

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      const s = session.current;
      if (s) void enqueue(s, { type: "stop" }).catch(() => {});
      if (previewCtx.current) void previewCtx.current.close();
    };
  }, []);

  useEffect(() => {
    if (!active || phase !== "playing") {
      down.current.clear();
      setActiveNotes(new Set());
      return;
    }
    const s = session.current;
    if (!s) return;
    let pending = false;
    let live = true;
    const interval = window.setInterval(async () => {
      if (pending || document.visibilityState !== "visible") return;
      pending = true;
      try {
        const latest = await enqueue(s, { type: "prepare" });
        if (live) {
          setReport(latest);
          if (!latest.active) setPhase("recorded");
        }
      } catch (e) {
        if (live) {
          setIsError(true);
          setStatus(String(e));
          try {
            const stopped = await enqueue(s, { type: "stop" });
            if (live) {
              setReport(stopped);
              setPhase("recorded");
            }
          } catch {
            /* Retry on the next clock tick. */
          }
        }
      } finally {
        pending = false;
      }
    }, 240);

    const keyboard = new Map<string, number>();
    function releaseKeyboard() {
      for (const pitch of keyboard.values()) key(pitch, 0);
      keyboard.clear();
    }
    function release() {
      keyboard.clear();
      for (const pitch of [...down.current]) key(pitch, 0);
    }
    function input(e: KeyboardEvent) {
      const lower = e.key.toLowerCase();
      const code = e.code || lower;
      if (e.type === "keyup") {
        const pitch = keyboard.get(code);
        if (pitch === undefined) return;
        keyboard.delete(code);
        key(pitch, 0);
      } else {
        const state = useProjectStore.getState();
        if (!state.project || state.projectLoading || state.daemonStatus.starting ||
            state.activeProject?.instance_id !== studio.instance ||
            state.projectVersion?.session_id !== s!.version.session_id || state.projectVersion?.branch !== s!.version.branch ||
            e.ctrlKey || e.metaKey || e.altKey || protectInput(e) || overlayOpen()) return;
        const index = keys.indexOf(lower);
        if (index < 0 && lower !== "z" && lower !== "x") return;
        if (!e.repeat && index < 0) {
          releaseKeyboard();
          setOctave(o => Math.max(-2, Math.min(2, o + (lower === "x" ? 1 : -1))));
        } else if (!e.repeat && !keyboard.has(code)) {
          keyboard.set(code, baseMidi + index);
          key(baseMidi + index, velocity);
        }
      }
      e.preventDefault();
      e.stopImmediatePropagation();
    }

    window.addEventListener("keydown", input, true);
    window.addEventListener("keyup", input, true);
    window.addEventListener("blur", release);
    window.addEventListener("focusin", releaseKeyboard);
    window.addEventListener("compositionstart", releaseKeyboard);
    return () => {
      live = false;
      clearInterval(interval);
      window.removeEventListener("keydown", input, true);
      window.removeEventListener("keyup", input, true);
      window.removeEventListener("blur", release);
      window.removeEventListener("focusin", releaseKeyboard);
      window.removeEventListener("compositionstart", releaseKeyboard);
      if (alive.current && session.current === s) releaseKeyboard();
    };
  }, [active, phase, baseMidi, velocity, studio.instance, studio.projectVersion?.session_id, studio.projectVersion?.branch]);

  useEffect(() => {
    if (!access) return;
    const refresh = () => {
      const list = Array.from(access.inputs.values());
      setDevices(list);
      setPort((current) => (current && !list.some((d) => d.id === current) ? "" : current));
    };
    refresh();
    access.addEventListener("statechange", refresh);
    return () => access.removeEventListener("statechange", refresh);
  }, [access]);

  useEffect(() => {
    const input = access?.inputs.get(port);
    if (!input || phase !== "playing") return;
    const receive = (e: MIDIMessageEvent) => {
      const d = e.data;
      if (!d || d.length < 3) return;
      const cmd = d[0] & 240;
      if (cmd === 144 || cmd === 128) key(d[1], cmd === 144 ? d[2] : 0);
      if (cmd === 176 && (d[1] === 123 || d[1] === 120)) for (const pitch of [...down.current]) key(pitch, 0);
    };
    input.addEventListener("midimessage", receive);
    return () => {
      input.removeEventListener("midimessage", receive);
      for (const pitch of [...down.current]) key(pitch, 0);
      void input.close();
    };
  }, [access, port, phase]);

  async function start() {
    if (!studio.projectVersion || !studio.hasProject || !studio.tempoMap || studio.isPlaying) return;
    const s = {
      id: crypto.getRandomValues(new Uint32Array(1))[0] || 1,
      version: studio.projectVersion,
      start: studio.timelineFocus?.beat ?? 0,
      tempo: studio.tempoMap,
    };
    session.current = s;
    setPhase("starting");
    setStatus("");
    setIsError(false);
    down.current.clear();
    setActiveNotes(new Set());
    try {
      const r = await enqueue(s, { type: "start", start_beat: s.start });
      if (alive.current) {
        setReport(r);
        setPhase("playing");
      }
    } catch (e) {
      if (alive.current) {
        setIsError(true);
        setStatus(String(e));
        setPhase("idle");
        session.current = null;
      }
    }
  }

  async function stop() {
    const s = session.current;
    if (!s) return;
    setPhase("stopping");
    try {
      const r = await enqueue(s, { type: "stop" });
      setReport(r);
      setPhase("recorded");
      down.current.clear();
      setActiveNotes(new Set());
    } catch (e) {
      setIsError(true);
      setStatus(String(e));
      setPhase("playing");
    }
  }

  async function save() {
    const s = session.current;
    if (!s || !report) return;
    const { tracks, duration } = jamClips(s, report);
    const commands: Command[] = [];
    let first: [string, string] | undefined;
    tracks.forEach((notes, index) => {
      if (!notes.length) return;
      const track_id = newUuid();
      const id = newUuid();
      const { name, preset } = lanes[index];
      first ??= [track_id, id];
      commands.push(
        {
          type: "add_track",
          track_id,
          name,
          color: null,
          kind: "instrument",
          source: { type: "native_synth", ...preset },
          profile_id: null,
        },
        {
          type: "add_clip",
          track_id,
          clip: {
            id,
            name,
            start_beat: s.start,
            duration_beats: duration,
            content: { type: "symbolic", notes, expression_lanes: [] },
          },
        }
      );
    });
    if (!commands.length) {
      setIsError(false);
      setStatus(() => tr("jam.empty"));
      return;
    }
    setPhase("stopping");
    if (await studio.executeCommand({ type: "batch", commands }, s.version)) {
      if (first) studio.selectClip(...first, false);
      session.current = null;
      setPhase("idle");
      setIsError(false);
      setStatus(() => tr("jam.saved"));
    } else {
      setIsError(true);
      setStatus(failureMessage(useProjectStore.getState().errorMessage, "jam.failed"));
      setPhase("recorded");
    }
  }

  const startBeat = studio.timelineFocus?.beat ?? 0;
  const recordedSummary =
    phase === "recorded" && session.current && report ? jamClips(session.current, report) : undefined;
  const recordedCount = recordedSummary?.tracks.reduce((acc, list) => acc + list.length, 0) ?? 0;

  return (
    <div className="creation-panel">
      <div className="set-group">
        <div className="creation-controls-row creation-controls-between">
          <div className="creation-controls-row">
            <button
              type="button"
              className="pill-btn compact"
              onClick={async () => {
                try {
                  const acc = await navigator.requestMIDIAccess();
                  setAccess(acc);
                  if (acc.inputs.size === 0) {
                    setIsError(false);
                    setStatus(() => tr("jam.noMidi"));
                  }
                } catch (e) {
                  setIsError(true);
                  setStatus(String(e));
                }
              }}
            >
              <Cable size={12} />
              <span>{tr("jam.connect")}</span>
            </button>
            {access && (
              <Select
                label={tr("jam.input")}
                variant="compact"
                searchable={false}
                width="160px"
                value={port}
                options={[{ value: "", label: tr("jam.computer") }, ...devices.map((d) => ({ value: d.id, label: d.name || d.id }))]}
                onChange={setPort}
              />
            )}
            <div className="creation-controls-row creation-controls-tight">
              <button
                type="button"
                className="pill-btn compact"
                disabled={octave <= -2}
                title={tr("jam.down")}
                onClick={() => setOctave((o) => Math.max(-2, o - 1))}
              >
                {tr("jam.lower")}
              </button>
              <span className="badge mono">{midiToNoteName(baseMidi)}</span>
              <button
                type="button"
                className="pill-btn compact"
                disabled={octave >= 2}
                title={tr("jam.up")}
                onClick={() => setOctave((o) => Math.min(2, o + 1))}
              >
                {tr("jam.higher")}
              </button>
            </div>
            <label className="studio-field">
              <span>{tr("common.velocity")}</span>
              <input
                type="range"
                className="sleek-range jam-vel-slider"
                min={30}
                max={127}
                value={velocity}
                onContextMenu={event => openMenu(event, valueGroups({
                  label: tr("common.velocity"), min: 30, max: 127, step: 1, value: velocity, defaultValue: 94, apply: setVelocity,
                }))}
                onChange={(e) => setVelocity(+e.target.value)}
              />
              <span className="mono jam-vel-val">
                {velocity}
              </span>
            </label>
          </div>

          <div className="creation-controls-row">
            {phase === "playing" && (
              <span className="badge badge-accent mono">{tr("jam.live", { bar: (report?.bar ?? 0) + 1 })}</span>
            )}
            {report && phase !== "idle" && (
              <span
                className="badge mono"
                title={tr("jam.loopHint")}
              >
                {tr("jam.stats", { seconds: ((report.frame ?? 0) / (report.sample_rate || 48000)).toFixed(1), repeats: report.repeated_bars })}
              </span>
            )}
            {report?.full && phase !== "idle" && <span className="badge badge-warn">{tr("jam.full")}</span>}
            {phase === "idle" && (
              <button
                type="button"
                className="pill-btn cta"
                disabled={!studio.projectVersion || studio.isPlaying}
                title={
                  !studio.projectVersion
                    ? tr("common.projectRequired")
                    : studio.isPlaying
                      ? tr("jam.stopFirst")
                      : tr("jam.startAt", { beat: Number(startBeat.toFixed(2)) })
                }
                onClick={() => void start()}
              >
                <Play size={12} />
                <span>{tr("jam.start")}</span>
              </button>
            )}
            {phase === "starting" && (
              <button type="button" className="pill-btn" disabled>
                <Loader2 size={12} className="vocal-spin" />
                <span>{tr("jam.starting")}</span>
              </button>
            )}
            {phase === "playing" && (
              <button type="button" className="pill-btn danger" onClick={() => void stop()}>
                <Square size={11} fill="currentColor" />
                <span>{tr("jam.stop")}</span>
              </button>
            )}
            {phase === "stopping" && (
              <button type="button" className="pill-btn" disabled>
                <Loader2 size={12} className="vocal-spin" />
                <span>{tr("jam.finishing")}</span>
              </button>
            )}
            {phase === "recorded" && (
              <>
                {recordedSummary && (
                  <span className="badge badge-sec mono">
                    {tr("jam.recorded", { notes: recordedCount, beats: recordedSummary.duration.toFixed(1) })}
                  </span>
                )}
                <button
                  type="button"
                  className="pill-btn danger"
                  onClick={() => {
                    session.current = null;
                    setReport(undefined);
                    setPhase("idle");
                  }}
                >
                  <Trash2 size={12} />
                  <span>{tr("jam.discard")}</span>
                </button>
                <button type="button" className="pill-btn cta" onClick={() => void save()}>
                  <Check size={13} />
                  <span>{tr("jam.save")}</span>
                </button>
              </>
            )}
          </div>
        </div>

        <div className="jam-keyboard-wrap">
          <div className="jam-keys" role="group" aria-label={tr("jam.keyboard")}>
            {KEYBOARD_LAYOUT.map((k) => {
              const pitch = baseMidi + k.semitone;
              const pressed = activeNotes.has(pitch);
              return (
                <button
                  key={k.semitone}
                  type="button"
                  className={`${k.sharp ? "jam-key-black" : "jam-key-white"} ${pressed ? "active" : ""}`}
                  style={k.sharp ? { left: k.leftPx } : undefined}
                  disabled={phase === "starting" || phase === "stopping"}
                  aria-label={`Jam MIDI ${pitch}`}
                  aria-pressed={pressed}
                  onContextMenu={event => openMenu(event, [
                    [
                      phase === "idle" && item(Play, tr("context.auditionNote"), () => auditionIdleNote(pitch)),
                      item(Copy, tr("context.copyName"), () => copyText(midiToNoteName(pitch))),
                    ],
                    [
                      item(ArrowDown, tr("jam.down"), () => setOctave(o => Math.max(-2, o - 1)), { disabled: octave <= -2 }),
                      item(ArrowUp, tr("jam.up"), () => setOctave(o => Math.min(2, o + 1)), { disabled: octave >= 2 }),
                    ],
                  ])}
                  onPointerDown={(e) => {
                    if (e.button !== 0) return;
                    e.currentTarget.setPointerCapture(e.pointerId);
                    key(pitch, velocity);
                  }}
                  onPointerUp={e => { if (e.button === 0) key(pitch, 0); }}
                  onPointerCancel={() => key(pitch, 0)}
                >
                  <span className="jam-key-cap">{k.cap}</span>
                  <span>{midiToNoteName(pitch)}</span>
                </button>
              );
            })}
          </div>
        </div>

        <div className="ui-fs-xs ui-text-3">
          {phase === "playing"
            ? tr("jam.play")
            : phase === "recorded"
              ? tr("jam.saveHint", { value: Number((session.current?.start ?? 0).toFixed(2)) })
              : tr("jam.ready", { beat: Number(startBeat.toFixed(2)) })}
        </div>
      </div>

      {status && (
        <div className="studio-notice" data-tone={isError ? "danger" : "info"} role="status">
          {status}
        </div>
      )}
    </div>
  );
}
