import { tr } from "../../i18n/index.ts";
import { useStudioFocus } from "../../store/studioLink";
import { scheduleProjectView } from "../../store/projectStore";
import {
  ArrowDown, ArrowRightToLine, ArrowUp, AudioLines, Brush, Copy, Eraser, Flag, ListChecks, Magnet,
  MousePointer2, Music, Piano, Plus, Repeat, RotateCcw, Scissors, Sliders, SquareDashed, Trash2, Volume2, X,
} from "lucide-react";
import { useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type PointerEvent } from "react";
import { commandItem, copyText, item, openMenu, openMenuForm, submenu, toolSteps } from "../Studio/menuActions";
import { colorSubmenu } from "../Studio/TrackColors";
import { setCycle } from "../Studio/cycle";
import { valueGroups } from "../Studio/valueMenus";
import { noteGroups, pasteNotes, velocityAction, velocitySteps } from "./noteMenus";
import { useShallow } from "zustand/react/shallow";
import { useAppearance } from "../Studio/Appearance";
import { deriveNoteColorForVelocity } from "../../design/trackPalette";
import { scheduleTransportSeek, useProjectStore } from "../../store/projectStore";
import { allocatePendingToken, usePendingStore } from "../../store/pendingStore";
import { telemetryBus } from "../../store/telemetryBus";
import { useTimelinePrefsStore } from "../../store/timelinePrefsStore";
import { buildMeterMap, meterAt } from "../../types/meter";
import {
  computeRulerTicks,
  divisionsForUnit,
  formatRangeLabel,
  formatSpanDuration,
  minimumSpanBeats,
  snapBeatValue,
  type SnapConfig,
  type TimelineContext,
} from "../../types/timelineRuler";
import { isDrumPreset, GM_DRUM_NAMES, midiToNoteName, newUuid, type Articulation, type BeatRange, type ExpressionKind, type ScaleMode, type SemanticNote } from "../../types/schema";
import { useAgentStore } from "../Agent/agentStore";
import { noteActions } from "./keyboard";
import { action, useCommandScope, toolActions, hintCommand, useKeymap, withActionHints, withHint, type Actions } from "../../shortcuts/commands";
import { platform } from "../../shortcuts/keymap";
import { addBeats } from "../../shortcuts/edits";
import { WindowToolbar, WindowToolbarTarget } from "../Studio/WindowToolbar";
import { Select } from "../Studio/Select";
import { TimelineControlGroup } from "../Timeline/TimelineControlGroup";
import { VocalLane } from "./VocalLane";
import type { VocalPhrase } from "../../types/schema";
import { VocalControls } from "./VocalControls";

const KEY = 88;
const CYCLE_BAND = 14;
const ROW = 15;
const LANE = 58;

function svgPoint(svg: SVGSVGElement, clientX: number, clientY: number) {
  const matrix = svg.getScreenCTM();
  if (matrix) return new DOMPoint(clientX, clientY).matrixTransform(matrix.inverse());
  const box = svg.getBoundingClientRect();
  const view = svg.viewBox.baseVal;
  return { x: (clientX - box.left) * view.width / Math.max(1, box.width),
    y: (clientY - box.top) * view.height / Math.max(1, box.height) };
}

const TOOLS = [
  { id: "select", get label() { return tr("piano.select"); }, icon: MousePointer2 },
  { id: "range", get label() { return tr("piano.marquee"); }, icon: SquareDashed },
  { id: "draw", get label() { return tr("shortcuts.pencil"); }, icon: Brush },
  { id: "erase", get label() { return tr("shortcuts.erase"); }, icon: Eraser },
  { id: "split", get label() { return tr("piano.split"); }, icon: Scissors },
] as const;

const ART: Record<Articulation, { name: string; color: string }> = {
  normal: { get name() { return tr("piano.normal"); }, color: "#2563eb" },
  legato: { get name() { return tr("piano.legato"); }, color: "#0d9488" },
  staccato: { get name() { return tr("piano.staccato"); }, color: "#d97706" },
  spiccato: { get name() { return tr("piano.spiccato"); }, color: "#ea580c" },
  pizzicato: { get name() { return tr("piano.pizzicato"); }, color: "#7c3aed" },
  accent: { get name() { return tr("piano.accent"); }, color: "#e11d48" },
  hammer_on: { get name() { return tr("piano.hammer"); }, color: "#16806e" },
  pull_off: { get name() { return tr("piano.pull"); }, color: "#344ab8" },
  slide: { get name() { return tr("piano.slide"); }, color: "#98641c" },
  attack_mute: { get name() { return tr("piano.muted"); }, color: "#ad491f" },
  palm_mute: { get name() { return tr("piano.palm"); }, color: "#825331" },
  natural_harmonic: { get name() { return tr("piano.harmonic"); }, color: "#168fbc" },
  artificial_harmonic: { get name() { return tr("piano.artificial"); }, color: "#14729d" },
  body_hit: { get name() { return tr("piano.tap"); }, color: "#a6324c" },
  string_slap: { get name() { return tr("piano.slap"); }, color: "#b74765" },
  left_hand_tap: { get name() { return tr("piano.leftTap"); }, color: "#55713b" },
};
const NOTE_ARTICULATIONS = Object.keys(ART) as Articulation[];

type Lane = "velocity" | "sustain" | ExpressionKind;
const LANES: { value: Lane; label: string }[] = [
  { value: "velocity", get label() { return tr("common.velocity"); } },
  { value: "sustain", get label() { return tr("piano.sustain"); } },
  { value: "dynamics", get label() { return tr("common.dynamics"); } },
  { value: "expression", get label() { return tr("piano.expression"); } },
  { value: "brightness", get label() { return tr("piano.brightness"); } },
  { value: "vibrato", get label() { return tr("piano.vibrato"); } },
  { value: "pitch_bend", get label() { return tr("piano.bend"); } },
];

const SCALE: Record<ScaleMode, number[]> = {
  major: [0, 2, 4, 5, 7, 9, 11],
  minor: [0, 2, 3, 5, 7, 8, 10],
  dorian: [0, 2, 3, 5, 7, 9, 10],
  phrygian: [0, 1, 3, 5, 7, 8, 10],
  lydian: [0, 2, 4, 6, 7, 9, 11],
  mixolydian: [0, 2, 4, 5, 7, 9, 10],
};

function svgBoxMetrics(svg: SVGSVGElement) {
  const box = svg.getBoundingClientRect();
  const view = svg.viewBox.baseVal;
  return {
    left: box.left,
    top: box.top,
    scaleX: view.width / Math.max(1, box.width),
    scaleY: view.height / Math.max(1, box.height),
  };
}

interface Gesture {
  x: number;
  y: number;
  box: { left: number; top: number; scaleX: number; scaleY: number };
  mode: "move" | "resize" | "draw" | "range";
  notes: SemanticNote[];
  next: SemanticNote[];
  moved: boolean;
}

const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));
const EMPTY_CLIP_IDS: string[] = [];
const EMPTY_NOTES: SemanticNote[] = [];

export function PianoRollEditor() {
  const derived = useAppearance((s) => s.derived);
  const {
    track,
    trackClipMetaKey,
    clip,
    settingsSnapshot,
    signatures,
    tempoMap,
    sampleRate,
    keySignature,
    chordTrack,
    loopRegion,
    loopEnabled,
    isRecording,
    timelineFocus,
    executeCommand,
    controlTransport,
    auditionNote,
    focusTimelineBeat,
    selectClip,
    playheadFollowEnabled,
    playheadFollowSuspended,
    playheadFollowNonce,
    suspendPlayheadFollow,
  } = useProjectStore(
    useShallow((s) => {
      const tId = s.selectedTrackId;
      const tMeta = tId ? s.trackMetaById[tId] : undefined;
      const ids = tId ? s.clipsByTrackId[tId] ?? EMPTY_CLIP_IDS : EMPTY_CLIP_IDS;
      const activeCid =
        s.selectedClipId && ids.includes(s.selectedClipId) ? s.selectedClipId : ids[0];
      return {
        track: tMeta,
        trackClipMetaKey: ids.map((id) => `${id}\t${s.clipById[id]?.name ?? ""}`).join("\n"),
        clip: activeCid ? s.clipById[activeCid] : undefined,
        settingsSnapshot: s.settingsSnapshot,
        signatures: s.globalContext?.time_signatures,
        tempoMap: s.globalContext?.tempo_map,
        sampleRate: s.globalContext?.sample_rate || s.daemonStatus.sample_rate || 48000,
        keySignature: s.globalContext?.key_signature,
        chordTrack: s.globalContext?.chord_track,
        loopRegion: s.globalContext?.loop_region ?? null,
        loopEnabled: s.loopEnabled,
        isRecording: s.recording.recording,
        timelineFocus: s.timelineFocus,
        executeCommand: s.executeCommand,
        controlTransport: s.controlTransport,
        auditionNote: s.auditionNote,
        focusTimelineBeat: s.focusTimelineBeat,
        selectClip: s.selectClip,
        playheadFollowEnabled: s.playheadFollowEnabled,
        playheadFollowSuspended: s.playheadFollowSuspended,
        playheadFollowNonce: s.playheadFollowNonce,
        suspendPlayheadFollow: s.suspendPlayheadFollow,
      };
    })
  );
  const {
    rulerUnit,
    pianoFollowsMainRuler,
    pianoLocalRulerUnit,
    timecodeFps,
    dualRuler,
    pianoDivisionByUnit,
    pianoSnapEnabled,
    pianoSnapMode,
    pianoSnapReference,
    togglePianoSnap,
  } = useTimelinePrefsStore(
    useShallow((s) => ({
      rulerUnit: s.rulerUnit,
      pianoFollowsMainRuler: s.pianoFollowsMainRuler,
      pianoLocalRulerUnit: s.pianoLocalRulerUnit,
      timecodeFps: s.timecodeFps,
      dualRuler: s.dualRuler,
      pianoDivisionByUnit: s.pianoDivisionByUnit,
      pianoSnapEnabled: s.pianoSnapEnabled,
      pianoSnapMode: s.pianoSnapMode,
      pianoSnapReference: s.pianoSnapReference,
      togglePianoSnap: s.togglePianoSnap,
    }))
  );
  const activeUnit = pianoFollowsMainRuler ? rulerUnit : pianoLocalRulerUnit;
  const pianoDivision = pianoDivisionByUnit[activeUnit];
  const hasChords = Boolean(chordTrack?.length);
  const RULER = CYCLE_BAND + 20 + (dualRuler ? 12 : 0) + (hasChords ? 10 : 0);
  const trackClipOptions = useMemo(
    () =>
      trackClipMetaKey
        ? trackClipMetaKey.split("\n").map((entry) => {
            const sep = entry.indexOf("\t");
            return { value: entry.slice(0, sep), label: entry.slice(sep + 1) };
          })
        : [],
    [trackClipMetaKey]
  );
  const pendingNotes = usePendingStore((s) =>
    clip?.id ? s.notes[clip.id]?.notes : undefined
  );
  const setFocus = useAgentStore((state) => state.setFocus);
  const symbolic = clip?.content.type === "symbolic" ? clip.content : null;
  const baseNotes = symbolic?.notes ?? EMPTY_NOTES;
  const notes = useMemo(() => {
    if (!pendingNotes?.length) return baseNotes;
    const replaced = new Set(pendingNotes.map((n) => n.id));
    return [...baseNotes.filter((n) => !replaced.has(n.id)), ...pendingNotes];
  }, [baseNotes, pendingNotes]);
  const rollId = useId().replaceAll(":", "");

  const host = useRef<HTMLDivElement>(null);
  const vTrackRef = useRef<HTMLDivElement>(null);
  const hTrackRef = useRef<HTMLDivElement>(null);
  const editor = useRef<HTMLDivElement>(null);
  const detached = useContext(WindowToolbarTarget) !== undefined;
  const playheadGroup = useRef<SVGGElement>(null);
  const lastPlayheadBeat = useRef<number | undefined>(undefined);
  const lanePlayhead = useRef<SVGLineElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const rulerGesture = useRef<
    | { kind: "scrub"; box: { left: number; top: number; scaleX: number; scaleY: number }; lastBeat: number }
    | {
        kind: "cycle";
        mode: "create" | "move" | "resize-start" | "resize-end";
        startX: number;
        origStart: number;
        origEnd: number;
        moved: boolean;
        box: { left: number; top: number; scaleX: number; scaleY: number };
        preview: BeatRange;
      }
    | null
  >(null);
  const moveRafRef = useRef<number | null>(null);
  const vScrollDrag = useRef<{
    startY: number;
    startTop: number;
    trackSpan: number;
    latestTop: number;
    rafId: number | null;
  } | null>(null);
  const hScrollDrag = useRef<{
    startX: number;
    startLeft: number;
    trackSpan: number;
    latestLeft: number;
    rafId: number | null;
  } | null>(null);
  const lastClip = useRef("");
  const instance = useProjectStore((state) => state.activeProject?.instance_id);

  const [size, setSize] = useState({ width: 800, height: 180 });
  const [zoom, setZoom] = useState(() => useProjectStore.getState().activeProject?.settings.view.piano_roll_zoom ?? settingsSnapshot?.settings.preferences.default_piano_roll_zoom ?? 56);
  const [left, setLeft] = useState(0);
  const leftRef = useRef(left);
  leftRef.current = left;
  const [top, setTop] = useState(76);
  const [cyclePreview, setCyclePreview] = useState<BeatRange | null>(null);
  const [cycleDragActive, setCycleDragActive] = useState(false);
  const [instrumentLane, setLane] = useState<Lane>("velocity");
  const [pedalChannel, setPedalChannel] = useState(1);
  const [art, setArt] = useState<Articulation>("normal");
  const [tool, setTool] = useState<(typeof TOOLS)[number]["id"]>("select");
  const [vDragging, setVDragging] = useState(false);
  const [hDragging, setHDragging] = useState(false);

  const keymap = useKeymap();
  const [selection, setSelection] = useState<string[]>([]);
  const jump=useStudioFocus(s=>s.target);
  const [preview, setPreview] = useState<SemanticNote[]>([]);
  const [range, setRange] = useState<{ x: number; y: number; right: number; bottom: number }>();
  const [highlight, setHighlight] = useState(true);
  const [pressed, setPressed] = useState<number>();

  const isDrum = track?.source.type === "native_synth" && isDrumPreset(track.source.preset);
  const bounds = clip?.duration_beats ?? 4;
  const clipStartOffset = clip?.start_beat ?? 0;
  const minPitch = notes.reduce((lowest, note) => Math.min(lowest, note.pitch), 24);
  const maxPitch = notes.reduce((highest, note) => Math.max(highest, note.pitch), 108);
  const meterMap = useMemo(() => buildMeterMap(signatures ?? []), [signatures]);
  const timelineCtx = useMemo<TimelineContext>(
    () => ({
      meterMap,
      tempoMap: tempoMap ?? [],
      sampleRate,
      timecodeFps,
    }),
    [meterMap, tempoMap, sampleRate, timecodeFps]
  );
  const snapConfig = useMemo<SnapConfig>(
    () => ({
      enabled: pianoSnapEnabled,
      mode: pianoSnapMode,
      reference: pianoSnapReference,
      unit: activeUnit,
      division: pianoDivision,
      pxPerBeat: zoom,
    }),
    [pianoSnapEnabled, pianoSnapMode, pianoSnapReference, activeUnit, pianoDivision, zoom]
  );
  const visibleBeats = Math.max(0.5, (size.width - KEY) / zoom);
  const visibleRows = Math.max(1, Math.floor((size.height - RULER) / ROW));
  const minTop = Math.min(maxPitch, minPitch + Math.max(4, visibleRows - 1));
  const maxLeft = Math.max(0, bounds - visibleBeats);
  const xOf = (beat: number) => KEY + (beat - left) * zoom;
  const yOf = (pitch: number) => RULER + (top - pitch) * ROW;
  const step = Math.max(0.0625, minimumSpanBeats(snapConfig, timelineCtx, clipStartOffset));
  const absEventBeatsFor = (excludeIds?: readonly string[]) => {
    const out: number[] = [];
    for (const n of notes) {
      if (excludeIds?.includes(n.id)) continue;
      out.push(clipStartOffset + n.start_beat, clipStartOffset + n.start_beat + n.duration_beats);
    }
    if (loopRegion) {
      out.push(loopRegion.start_beat, loopRegion.end_beat);
    }
    return out;
  };
  const snapBeat = (beat: number, freely = false, relativeOriginLocal?: number, excludeIds?: readonly string[]) => {
    const absRaw = clipStartOffset + Math.max(0, beat);
    const absOrigin = relativeOriginLocal !== undefined ? clipStartOffset + relativeOriginLocal : undefined;
    const absSnapped = snapBeatValue(
      absRaw,
      freely ? { ...snapConfig, bypass: true } : snapConfig,
      timelineCtx,
      { eventBeats: absEventBeatsFor(excludeIds), playheadBeat: telemetryBus.getLatest().playhead_beat },
      absOrigin
    );
    return Math.max(0, absSnapped - clipStartOffset);
  };
  const positioned=useRef<typeof jump>(undefined);
  useEffect(()=>{
    if(!jump?.note||jump.clip!==clip?.id||positioned.current===jump)return;
    const note=notes.find(n=>n.id===jump.note);if(!note)return;
    positioned.current=jump;setSelection([note.id]);setTop(clamp(note.pitch+4,0,127));setLeft(Math.max(0,note.start_beat-1));
  },[jump,clip?.id,notes]);
  const selectedIds = useMemo(() => new Set(selection), [selection]);
  const selected = useMemo(() => notes.filter(note => selectedIds.has(note.id)), [notes, selectedIds]);
  const presentNotes = useMemo(
    () => [...notes.filter((note) => !preview.some((item) => item.id === note.id)), ...preview],
    [notes, preview]
  );
  const lane = track?.source.type === "vocal" ? "velocity" : instrumentLane;
  const breakpoints = symbolic?.expression_lanes.find((entry) => entry.kind === lane)?.points ?? [];
  const pedal = (symbolic?.midi_events ?? []).flatMap((event, index) =>
    event.type === "control_change" && event.cc === 64 && event.channel === pedalChannel ? [{ ...event, index }] : []);
  const pedalY = (value: number) => 4 + (1 - value / 127) * (LANE - 8);

  useEffect(() => {
    const state = useProjectStore.getState();
    setZoom(state.activeProject?.settings.view.piano_roll_zoom ?? state.settingsSnapshot?.settings.preferences.default_piano_roll_zoom ?? 56);
  }, [instance]);
  useEffect(() => {
    if (instance) scheduleProjectView(instance, { piano_roll_zoom: zoom });
  }, [instance, zoom]);

  useEffect(() => {
    return () => {
      if (moveRafRef.current !== null) cancelAnimationFrame(moveRafRef.current);
      if (vScrollDrag.current?.rafId != null) cancelAnimationFrame(vScrollDrag.current.rafId);
      if (hScrollDrag.current?.rafId != null) cancelAnimationFrame(hScrollDrag.current.rafId);
    };
  }, []);

  useLayoutEffect(() => {
    const el = host.current;
    if (!el) return;
    const resize = () => {
      const width = Math.max(1, Math.round(el.clientWidth));
      const height = Math.max(1, Math.round(el.clientHeight));
      setSize((current) => (current.width === width && current.height === height ? current : { width, height }));
    };
    const observer = new ResizeObserver(resize);
    observer.observe(el);
    resize();
    return () => observer.disconnect();
  }, [!!symbolic]);

  useEffect(() => {
    if (!clip || clip.id === lastClip.current) return;
    lastClip.current = clip.id;
    const center = notes.length ? notes.reduce((sum, note) => sum + note.pitch, 0) / notes.length : 60;
    setTop(clamp(Math.round(center + visibleRows / 2), minTop, maxPitch));
    setLeft(0);
    setSelection([]);
    setFocus(undefined, "note");
    setFocus(undefined, "expression");
  }, [clip, notes, visibleRows, minTop, maxPitch, setFocus]);

  useEffect(() => {
    const focused = useAgentStore.getState().focused.note;
    if (!clip || !focused || focused.clip_id !== clip.id) return;
    const note = notes.find((item) => item.id === focused.id);
    if (!note) {
      setSelection((current) => current.filter((id) => notes.some((item) => item.id === id)));
      setFocus(undefined, "note");
      return;
    }
    const start = clip.start_beat + note.start_beat;
    const end = start + note.duration_beats;
    const label = midiToNoteName(note.pitch);
    if (focused.start_beat !== start || focused.end_beat !== end || focused.label !== label) {
      setFocus({ ...focused, label, start_beat: start, end_beat: end });
    }
  }, [clip, notes, setFocus]);

  useEffect(() => {
    setLeft((value) => clamp(value, 0, maxLeft));
  }, [maxLeft]);
  useEffect(() => {
    setTop((value) => clamp(value, minTop, maxPitch));
  }, [minTop, maxPitch]);

  const followActive = playheadFollowEnabled && !playheadFollowSuspended;

  useEffect(() => {
    if (playheadFollowNonce === 0 || !followActive || !clip) return;
    const currentLeft = leftRef.current;
    const relative = telemetryBus.getLatest().playhead_beat - clip.start_beat;
    if (relative >= 0 && relative <= bounds && (relative < currentLeft || relative > currentLeft + visibleBeats * 0.98)) {
      setLeft(clamp(relative - visibleBeats * 0.15, 0, maxLeft));
    }
  }, [playheadFollowNonce, followActive, clip, bounds, visibleBeats, maxLeft]);

  useLayoutEffect(() => {
    if (!clip) return;
    const apply = (playheadBeat: number, isPlaying: boolean, trackMoved: boolean) => {
      const relative = playheadBeat - clip.start_beat;
      const moved = trackMoved && lastPlayheadBeat.current !== undefined && playheadBeat !== lastPlayheadBeat.current;
      lastPlayheadBeat.current = playheadBeat;
      const x = KEY + (relative - left) * zoom;
      const visible = relative >= 0 && relative <= bounds && x >= KEY && x <= size.width;
      if (playheadGroup.current) {
        playheadGroup.current.setAttribute("visibility", visible ? "visible" : "hidden");
        playheadGroup.current.setAttribute("transform", `translate(${x} 0)`);
      }
      if (lanePlayhead.current) {
        lanePlayhead.current.setAttribute("visibility", visible ? "visible" : "hidden");
        lanePlayhead.current.setAttribute("x1", String(x));
        lanePlayhead.current.setAttribute("x2", String(x));
      }
      if (
        (isPlaying || moved) &&
        followActive &&
        relative >= 0 &&
        relative <= bounds &&
        (relative < left || relative > left + visibleBeats * 0.98)
      ) {
        setLeft(clamp(relative - visibleBeats * 0.15, 0, maxLeft));
      }
    };
    const latest = telemetryBus.getLatest();
    apply(latest.playhead_beat, latest.is_playing, false);
    return telemetryBus.subscribe((frame) => {
      apply(frame.playhead_beat, frame.is_playing, true);
    });
  }, [clip, left, zoom, bounds, size.width, visibleBeats, maxLeft, followActive]);

  useEffect(() => {
    const focus = timelineFocus;
    if (focus?.source !== "arrangement" || !clip) return;
    const beat = focus.beat - clip.start_beat;
    if (beat >= 0 && beat <= bounds) {
      setLeft((current) => (beat < current || beat > current + visibleBeats * 0.98 ? clamp(beat - visibleBeats * 0.3, 0, maxLeft) : current));
    }
  }, [timelineFocus, clip, bounds, visibleBeats, maxLeft]);

  useCommandScope(editor, keyboard);
  const version = useProjectStore(s=>s.projectVersion);
  const singers = useProjectStore(s => s.vocalVoices);
  const [phrases, setPhrases] = useState<VocalPhrase[]>([]);
  const [overlay, setOverlay] = useState<SVGGElement | null>(null);
  const [velocity, setVelocity] = useState(false);
  if (!clip || !track || !symbolic) {
    return <div className="studio-empty">{tr("piano.empty")}</div>;
  }

  const trackId = track.id;
  const clipId = clip.id;
  const clipStart = clip.start_beat;
  const trackTokens = derived.trackTokensFor(track.color, 0, !!track.color_mode);
  const vocalVoice = track.source.type === "vocal" ? track.source : null;
  const singer = vocalVoice && singers.find(s => s.parameters.length > 0 && s.capabilities &&
    s.voice.voice_id === vocalVoice.voice_id && s.voice.backend === vocalVoice.backend) || undefined;
  const lanes = vocalVoice ? LANES.filter(opt => singer && opt.value === "velocity") : LANES;
  const vocalLabels = new Map(symbolic.vocal?.syllables?.flatMap((syllable) =>
    syllable.note_ids.map((id, index) => [id, index === 0 ? syllable.text : "–"] as const)) ?? []);
  const activeArt = selected.length === 1 ? selected[0].articulation ?? "normal" : art;
  const noteHint = withActionHints(keymap, "", "piano.shorten", "piano.lengthen", "piano.audition");
  const velocityHint = withActionHints(keymap, tr("common.velocity"), "piano.velocityUp", "piano.velocityDown");
  function chooseArticulation(id: Articulation) {
    setArt(id);
    if (selected.length) patch(selected.map((note) => ({ ...note, articulation: id })));
  }
  const canvasCursor = tool === "draw" ? "crosshair" : tool === "erase" ? "not-allowed" : tool === "split" ? "col-resize" : "default";

  // Proportional Scrollbar Thumb Math
  const totalPitchSpan = Math.max(1, maxPitch - minPitch + 1);
  const pitchRange = Math.max(1, maxPitch - minTop);
  const vTrackH = vTrackRef.current?.clientHeight || Math.max(120, size.height);
  const vThumbH = Math.max(24, Math.min(vTrackH - 4, Math.round(vTrackH * Math.min(1, visibleRows / totalPitchSpan))));
  const vRatio = clamp((maxPitch - top) / pitchRange, 0, 1);
  const vThumbTop = Math.round(vRatio * Math.max(0, vTrackH - vThumbH));

  const hTrackW = hTrackRef.current?.clientWidth || Math.max(200, size.width - KEY - 12);
  const hThumbW = Math.max(28, Math.min(hTrackW - 4, Math.round(hTrackW * Math.min(1, visibleBeats / Math.max(bounds, visibleBeats)))));
  const hRatio = maxLeft > 0 ? clamp(left / maxLeft, 0, 1) : 0;
  const hThumbLeft = Math.round(hRatio * Math.max(0, hTrackW - hThumbW));

  function patch(data: SemanticNote[]) {
    if (!data.length) return;
    const token = allocatePendingToken();
    usePendingStore.getState().setPendingNotes(clipId, data, token);
    void executeCommand({ type: "upsert_notes", track_id: trackId, clip_id: clipId, notes: data }, version ?? undefined).finally(
      () => usePendingStore.getState().clearPendingNotes(clipId, token)
    );
  }
  function snappedStart(start: number) {
    const qCfg: SnapConfig = {
      ...snapConfig, enabled:true,
      mode:snapConfig.mode === "events" || snapConfig.mode === "playhead" ? "grid" : snapConfig.mode,
    };
    return clamp(addBeats(snapBeatValue(addBeats(clipStart, start), qCfg, timelineCtx), -clipStart), 0, bounds);
  }
  function quantizeSettings() {
    const options=divisionsForUnit(activeUnit);
    openMenuForm({
      title:tr("shortcuts.grid"),
      content:<label>{tr("shortcuts.grid")}
        <select className="input-box" data-initial-focus name="division" defaultValue={pianoDivision}>
          {options.map(o=><option key={o.value} value={o.value}>{o.label}</option>)}
        </select>
      </label>,
      submit:data=>{
        const value=options.find(o=>o.value===data.get("division"))?.value;
        const prefs=useTimelinePrefsStore.getState();
        if(value) {
          prefs.setPianoDivision(activeUnit,value);
          prefs.setPianoSnapMode(value==="auto"?"smart":"grid");
        }
      },
    });
  }
  function erase(ids: string[]) {
    if (!ids.length) return;
    void executeCommand({ type: "delete_notes", track_id: trackId, clip_id: clipId, note_ids: ids }, version ?? undefined);
    setSelection((current) => current.filter((id) => !ids.includes(id)));
    setFocus(undefined, "note");
  }
  function audition(pitch: number, velocity = 0.82) {
    setPressed(pitch);
    void auditionNote(trackId, pitch, velocity);
    window.setTimeout(() => setPressed((value) => (value === pitch ? undefined : value)), 250);
  }
  function focusNote(note?: SemanticNote) {
    if (!note) {
      setFocus(undefined, "note");
      return;
    }
    setFocus({
      kind: "note",
      id: note.id,
      label: midiToNoteName(note.pitch),
      clip_id: clipId,
      track_id: trackId,
      start_beat: clipStart + note.start_beat,
      end_beat: clipStart + note.start_beat + note.duration_beats,
    });
  }
  function createNote(beat: number, pitch: number) {
    const start = clamp(snapBeat(beat), 0, Math.max(0, bounds - Math.min(0.25, step)));
    return {
      id: newUuid(),
      pitch,
      start_beat: start,
      duration_beats: Math.min(bounds - start, Math.max(0.25, step)),
      velocity: 0.82,
      articulation: art,
      humanize_offset_ms: 0,
    };
  }
  function splitNote(hit: SemanticNote, split: number) {
    const duration = split - hit.start_beat;
    if (duration > 0.01 && duration < hit.duration_beats - 0.01) {
      patch([
        { ...hit, duration_beats: duration },
        { ...hit, id: newUuid(), start_beat: split, duration_beats: hit.duration_beats - duration },
      ]);
    }
  }
  function humanize(targets: SemanticNote[]) {
    patch(targets.map(note => ({
      ...note, velocity: clamp(note.velocity + (Math.random() - 0.5) * 0.07, 0, 1),
      humanize_offset_ms: Math.round((Math.random() - 0.5) * 20),
    })));
  }
  function selectNotes(targets: SemanticNote[]) {
    setSelection(targets.map(n => n.id));
    focusNote(targets.at(-1));
  }
  function insertNotes(targets: SemanticNote[]) {
    patch(targets);
    selectNotes(targets);
  }
  function chooseLane(value: Lane) {
    if (vocalVoice) setVelocity(true);
    setLane(value);
    setFocus({ kind: "expression", id: value, label: LANES.find(item => item.value === value)?.label ?? value,
      clip_id: clipId, track_id: trackId });
  }
  const laneMenu = () => submenu(Sliders, tr("piano.lane"), [
    lanes.map(opt => item(AudioLines, opt.label, () => chooseLane(opt.value), { checked: opt.value === lane })),
  ]);
  const pianoTools = () => submenu(MousePointer2, tr("context.tools"), [
    TOOLS.map(t => item(t.icon, t.label, () => setTool(t.id), { command: `tool.${t.id}`, checked: tool === t.id })),
    toolSteps(toolActions(TOOLS, tool, setTool, togglePianoSnap)),
    [
      item(Magnet, tr("ruler.snap"), togglePianoSnap, { command: "tool.snap", checked: pianoSnapEnabled }),
      item(Piano, tr("piano.highlight"), () => setHighlight(!highlight), { checked: highlight }),
    ],
  ]);
  function gridMenu(event: MouseEvent<SVGSVGElement>) {
    const { x, y } = svgPoint(event.currentTarget, event.clientX, event.clientY);
    const beat = left + (x - KEY) / zoom;
    const snapped = clamp(snapBeat(beat), 0, bounds);
    const absolute = clipStart + snapped;
    const pitch = top - Math.floor((y - RULER) / ROW);
    const allPitch = notes.filter(n => n.pitch === pitch);
    const pitchAll = () => selectNotes(allPitch);
    const validPitch = pitch >= minPitch && pitch <= maxPitch;
    const locked = { disabled: isRecording };
    if (y < RULER) {
      openMenu(event, [
        [
          x >= KEY && item(ArrowRightToLine, tr("context.seekHere"), () => {
            scheduleTransportSeek(absolute, true);
            focusTimelineBeat(absolute, "piano-roll");
          }, locked),
          item(Repeat, tr(loopEnabled ? "arrangement.loopOff" : "arrangement.loopOn"),
            () => controlTransport({ type: "set_loop", enabled: !loopEnabled, range: null }),
            { command: "transport.loop", disabled: !loopRegion || isRecording }),
          item(Music, tr("loop.clip"), () => setCycle({ start_beat: clipStart, end_beat: clipStart + bounds }), locked),
          x >= KEY && item(ArrowRightToLine, tr("context.loopStart"), () => setCycle({ start_beat: absolute,
            end_beat: loopRegion && loopRegion.end_beat > absolute ? loopRegion.end_beat : clipStart + bounds }),
            { disabled: isRecording || snapped >= bounds }),
          x >= KEY && item(Flag, tr("context.loopEnd"), () => setCycle({ start_beat:
            loopRegion && loopRegion.start_beat < absolute ? loopRegion.start_beat : clipStart, end_beat: absolute }),
            { disabled: isRecording || snapped <= 0 }),
        ],
        [pianoTools(), laneMenu()],
        [item(Trash2, tr("loop.clear"), () => setCycle(null), { danger: true, disabled: !loopRegion || isRecording })],
      ]);
      return;
    }
    if (x < KEY && validPitch) {
      openMenu(event, [
        [
          item(Volume2, tr("context.audition") + " · " + midiToNoteName(pitch), () => audition(pitch)),
          item(Piano, tr("context.pitchAll"), pitchAll, { disabled: !allPitch.length }),
        ],
        [item(Copy, tr("context.copyName"), () => copyText(midiToNoteName(pitch)))],
      ]);
      return;
    }
    const hit = beat >= 0 && beat < bounds && validPitch
      ? allPitch.find(n => beat >= n.start_beat && beat <= n.start_beat + n.duration_beats) : undefined;
    if (hit) {
      const targets = selectedIds.has(hit.id) ? selected : [hit];
      if (targets !== selected) selectNotes(targets);
      openMenu(event, noteGroups(hit, targets, {
        trackId, clipId, clipStart, minPitch, maxPitch, patch, pitchAll, splitBeat: snapped,
        split: () => splitNote(hit, snapped), audition: () => audition(hit.pitch, hit.velocity),
        commands: keyboard(targets).actions,
        articulations: vocalVoice ? undefined : submenu(Music, tr("piano.articulation"), [
          NOTE_ARTICULATIONS.map(id => item(Music, ART[id].name, () => {
            setArt(id);
            patch(targets.map(n => ({ ...n, articulation: id })));
          }, { checked: targets.every(n => (n.articulation ?? "normal") === id) })),
        ], locked),
      }));
      return;
    }
    const commands = keyboard(selected, snapped).actions;
    openMenu(event, [
      [
        validPitch && beat >= 0 && beat < bounds && item(Plus, tr("context.insertNote"), () => insertNotes([createNote(beat, pitch)]), locked),
        beat >= 0 && beat < bounds && pasteNotes(commands),
        commandItem(ListChecks, tr("context.noteSelect"), commands, "selection.all"),
        commandItem(SquareDashed, tr("shortcuts.invert"), commands, "selection.invert"),
        !!selected.length && commandItem(X, tr("arrangement.clearSelection"), commands, "selection.clear"),
      ],
      [pianoTools(), laneMenu(), colorSubmenu([trackId])],
    ]);
  }
  function pointerDown(event: PointerEvent<SVGSVGElement>) {
    if (event.button !== 0) return;
    editor.current?.focus({ preventScroll: true });
    const box = svgBoxMetrics(event.currentTarget);
    const x = (event.clientX - box.left) * box.scaleX;
    const y = (event.clientY - box.top) * box.scaleY;
    const beat = left + (x - KEY) / zoom;
    const pitch = top - Math.floor((y - RULER) / ROW);
    if (x < KEY) {
      if (y >= RULER && pitch >= minPitch && event.button === 0) audition(pitch);
      return;
    }
    if (y < CYCLE_BAND) {
      const currentLoop = cyclePreview ?? loopRegion;
      if (isRecording) return;
      event.currentTarget.setPointerCapture(event.pointerId);
      const lx = currentLoop ? xOf(currentLoop.start_beat - clipStart) : -Infinity;
      const rx = currentLoop ? xOf(currentLoop.end_beat - clipStart) : -Infinity;
      const absEventBeats = absEventBeatsFor();
      const playheadBeat = telemetryBus.getLatest().playhead_beat;
      const snapAbs = (rawAbs: number, bypass: boolean, relOrigin?: number) =>
        Math.max(
          0,
          snapBeatValue(
            rawAbs,
            bypass ? { ...snapConfig, bypass: true } : snapConfig,
            timelineCtx,
            { eventBeats: absEventBeats, playheadBeat },
            relOrigin
          )
        );
      if (currentLoop && Math.abs(x - lx) <= 6) {
        rulerGesture.current = {
          kind: "cycle",
          mode: "resize-start",
          startX: x,
          origStart: currentLoop.start_beat,
          origEnd: currentLoop.end_beat,
          moved: true,
          box,
          preview: currentLoop,
        };
        setCyclePreview(currentLoop);
        setCycleDragActive(true);
      } else if (currentLoop && Math.abs(x - rx) <= 6) {
        rulerGesture.current = {
          kind: "cycle",
          mode: "resize-end",
          startX: x,
          origStart: currentLoop.start_beat,
          origEnd: currentLoop.end_beat,
          moved: true,
          box,
          preview: currentLoop,
        };
        setCyclePreview(currentLoop);
        setCycleDragActive(true);
      } else if (currentLoop && x > lx && x < rx) {
        rulerGesture.current = {
          kind: "cycle",
          mode: "move",
          startX: x,
          origStart: currentLoop.start_beat,
          origEnd: currentLoop.end_beat,
          moved: false,
          box,
          preview: currentLoop,
        };
        setCyclePreview(currentLoop);
        setCycleDragActive(true);
      } else {
        const minSpan = Math.max(0.25, minimumSpanBeats(snapConfig, timelineCtx, clipStart + beat));
        const anchor = snapAbs(clipStart + Math.max(0, beat), event.altKey);
        const initialPreview = { start_beat: anchor, end_beat: anchor + minSpan };
        rulerGesture.current = {
          kind: "cycle",
          mode: "create",
          startX: x,
          origStart: anchor,
          origEnd: anchor + minSpan,
          moved: false,
          box,
          preview: initialPreview,
        };
        setCyclePreview(initialPreview);
        setCycleDragActive(true);
      }
      return;
    }
    if (y < RULER && event.button === 0) {
      event.currentTarget.setPointerCapture(event.pointerId);
      const snappedLocal = clamp(snapBeat(beat, event.altKey), 0, bounds);
      const absolute = clipStart + snappedLocal;
      rulerGesture.current = { kind: "scrub", box, lastBeat: absolute };
      scheduleTransportSeek(absolute, true);
      focusTimelineBeat(absolute, "piano-roll");
      return;
    }
    if (pitch < minPitch || beat < 0 || beat >= bounds || y < RULER) return;
    const hit = notes.find((note) => note.pitch === pitch && beat >= note.start_beat && beat <= note.start_beat + note.duration_beats);
    if (tool === "erase") {
      if (hit) erase([hit.id]);
      return;
    }
    if ((tool === "split" || event.altKey) && hit) {
      splitNote(hit, snapBeat(beat, event.altKey));
      return;
    }
    if (tool === "split") return;
    event.currentTarget.setPointerCapture(event.pointerId);
    if (tool === "draw" && !hit) {
      const note = createNote(beat, pitch);
      if (note.duration_beats <= 0) return;
      setPreview([note]);
      setSelection([note.id]);
      audition(pitch);
      focusNote(note);
      gesture.current = { x, y, box, mode: "draw", notes: [note], next: [note], moved: true };
      return;
    }
    if (!hit || tool === "range") {
      if (!event.shiftKey) setSelection([]);
      setFocus(undefined, "note");
      gesture.current = { x, y, box, mode: "range", notes: [], next: [], moved: false };
      return;
    }
    const toggleNote = event.shiftKey || (platform === "macos" ? event.metaKey : event.ctrlKey);
    const group = toggleNote
      ? selectedIds.has(hit.id)
        ? selected.filter((note) => note.id !== hit.id)
        : [...selected, hit]
      : selectedIds.has(hit.id)
        ? selected
        : [hit];
    setSelection(group.map((note) => note.id));
    focusNote(group.includes(hit) ? hit : group.at(-1));
    if (toggleNote) return;
    const end = xOf(hit.start_beat + hit.duration_beats);
    const mode = Math.abs(end - x) <= Math.min(9, (hit.duration_beats * zoom) / 3) ? "resize" : "move";
    focusTimelineBeat(clipStart + hit.start_beat, "piano-roll");
    audition(hit.pitch, hit.velocity);
    gesture.current = { x, y, box, mode, notes: group, next: group, moved: false };
  }
  function pointerMove(event: PointerEvent<SVGSVGElement>) {
    const rDrag = rulerGesture.current;
    if (rDrag) {
      const x = (event.clientX - rDrag.box.left) * rDrag.box.scaleX;
      const beat = left + (x - KEY) / zoom;
      if (rDrag.kind === "scrub") {
        const absolute = clipStart + clamp(snapBeat(beat, event.altKey), 0, bounds);
        if (absolute === rDrag.lastBeat) return;
        rDrag.lastBeat = absolute;
        scheduleTransportSeek(absolute, false);
        focusTimelineBeat(absolute, "piano-roll");
        return;
      }
      if (Math.abs(x - rDrag.startX) >= 3) rDrag.moved = true;
      const minSpan = Math.max(0.25, minimumSpanBeats(snapConfig, timelineCtx, rDrag.origStart));
      const absEventBeats = absEventBeatsFor();
      const playheadBeat = telemetryBus.getLatest().playhead_beat;
      const snapAbs = (rawAbs: number, relOrigin?: number) =>
        Math.max(
          0,
          snapBeatValue(
            rawAbs,
            event.altKey ? { ...snapConfig, bypass: true } : snapConfig,
            timelineCtx,
            { eventBeats: absEventBeats, playheadBeat },
            relOrigin
          )
        );
      if (rDrag.mode === "create") {
        const b = snapAbs(clipStart + Math.max(0, beat));
        const s = Math.min(rDrag.origStart, b);
        const e = Math.max(rDrag.origStart, b);
        rDrag.preview = { start_beat: s, end_beat: Math.max(s + minSpan, e) };
      } else if (rDrag.mode === "move") {
        const len = rDrag.origEnd - rDrag.origStart;
        const dxBeats = (x - rDrag.startX) / zoom;
        const s = snapAbs(rDrag.origStart + dxBeats, rDrag.origStart);
        rDrag.preview = { start_beat: s, end_beat: s + len };
      } else if (rDrag.mode === "resize-start") {
        const b = snapAbs(clipStart + Math.max(0, beat), rDrag.origStart);
        rDrag.preview = { start_beat: Math.min(b, rDrag.origEnd - minSpan), end_beat: rDrag.origEnd };
      } else {
        const b = snapAbs(clipStart + Math.max(0, beat), rDrag.origEnd);
        rDrag.preview = { start_beat: rDrag.origStart, end_beat: Math.max(b, rDrag.origStart + minSpan) };
      }
      setCyclePreview(rDrag.preview);
      return;
    }

    const drag = gesture.current;
    if (!drag) return;
    const x = (event.clientX - drag.box.left) * drag.box.scaleX;
    const y = (event.clientY - drag.box.top) * drag.box.scaleY;
    const dx = x - drag.x;
    const dy = y - drag.y;
    if (!drag.moved && Math.hypot(dx, dy) < 3) return;
    drag.moved = true;
    if (drag.mode === "range") {
      const nextRange = {
        x: Math.max(KEY, Math.min(x, drag.x)),
        y: Math.max(RULER, Math.min(y, drag.y)),
        right: Math.max(x, drag.x),
        bottom: Math.max(y, drag.y),
      };
      if (moveRafRef.current !== null) cancelAnimationFrame(moveRafRef.current);
      moveRafRef.current = requestAnimationFrame(() => {
        moveRafRef.current = null;
        setRange(nextRange);
      });
      return;
    }
    const dragIds = drag.notes.map((n) => n.id);
    const anchor = drag.notes[0];
    const earliest = Math.min(...drag.notes.map((note) => note.start_beat));
    const latest = Math.max(...drag.notes.map((note) => note.start_beat + note.duration_beats));
    const lowest = Math.min(...drag.notes.map((note) => note.pitch));
    const highest = Math.max(...drag.notes.map((note) => note.pitch));
    const vertical = clamp(Math.round(-dy / ROW), minPitch - lowest, maxPitch - highest);
    const rawDxBeats = dx / zoom;
    const delta =
      drag.mode === "move"
        ? snapBeat(anchor.start_beat + rawDxBeats, event.altKey, anchor.start_beat, dragIds) - anchor.start_beat
        : drag.mode === "draw"
          ? Math.max(
              Math.min(step, bounds - anchor.start_beat),
              snapBeat(anchor.start_beat + rawDxBeats, event.altKey, anchor.start_beat, dragIds) - anchor.start_beat
            )
          : snapBeat(anchor.start_beat + anchor.duration_beats + rawDxBeats, event.altKey, anchor.start_beat + anchor.duration_beats, dragIds) -
            (anchor.start_beat + anchor.duration_beats);
    const horizontal = clamp(delta, -earliest, Math.max(0, bounds - latest));
    drag.next = drag.notes.map((note) =>
      drag.mode === "move"
        ? { ...note, start_beat: note.start_beat + horizontal, pitch: note.pitch + vertical }
        : {
            ...note,
            duration_beats: clamp(drag.mode === "draw" ? delta : note.duration_beats + delta, Math.min(step, bounds - note.start_beat), bounds - note.start_beat),
          }
    );
    if (moveRafRef.current === null) {
      moveRafRef.current = requestAnimationFrame(() => {
        moveRafRef.current = null;
        if (gesture.current) setPreview(gesture.current.next);
      });
    }
  }
  function pointerUp() {
    const rDrag = rulerGesture.current;
    if (rDrag) {
      rulerGesture.current = null;
      if (rDrag.kind === "cycle") {
        setCycleDragActive(false);
        setCyclePreview(null);
        if (rDrag.mode !== "create" && !rDrag.moved) {
          void controlTransport({ type: "set_loop", enabled: !loopEnabled, range: null });
        } else if (rDrag.moved && rDrag.preview.end_beat > rDrag.preview.start_beat) {
          void executeCommand({ type: "set_loop_region", loop_region: rDrag.preview }).then((ok) => {
            if (ok && !loopEnabled) {
              void controlTransport({ type: "set_loop", enabled: true, range: null });
            }
          });
        }
      }
      return;
    }
    if (moveRafRef.current !== null) {
      cancelAnimationFrame(moveRafRef.current);
      moveRafRef.current = null;
    }
    const drag = gesture.current;
    gesture.current = null;
    if (drag?.moved) {
      if (drag.mode === "range") {
        setPreview([]);
        if (range) {
          const ids = notes
            .filter(
              (note) =>
                xOf(note.start_beat) <= range.right &&
                xOf(note.start_beat + note.duration_beats) >= range.x &&
                yOf(note.pitch) <= range.bottom &&
                yOf(note.pitch) + ROW >= range.y
            )
            .map((note) => note.id);
          setSelection(ids);
          focusNote(notes.find((note) => note.id === ids[0]));
        }
        setRange(undefined);
        return;
      }
      patch(drag.next);
      focusNote(drag.next[0]);
    }
    setPreview([]);
    setRange(undefined);
  }
  function keyboard(targets = selected, at?: number) {
    const pan=(dir:number,page=false)=>{
      if (useProjectStore.getState().isPlaying) suspendPlayheadFollow();
      setLeft(value=>clamp(value+dir*(page?visibleBeats:meterAt(meterMap,clipStart+value).barLength),0,maxLeft));
    };
    const other: Actions = {
      ...toolActions(TOOLS,tool,setTool,togglePianoSnap),
      "selection.clear":action(()=>{
        gesture.current=null;
        rulerGesture.current=null;
        setPreview([]);setRange(undefined);setCyclePreview(null);setCycleDragActive(false);
        selectNotes([]);
      }),
      "navigation.zoomIn":action(()=>setZoom(v=>Math.min(160,v+10))),
      "navigation.zoomOut":action(()=>setZoom(v=>Math.max(24,v-10))),
      "navigation.pageLeft":action(()=>pan(-1,true)),
      "navigation.pageRight":action(()=>pan(1,true)),
      "piano.grid":action(quantizeSettings),
      "piano.humanize":action(()=>humanize(targets),!targets.length && tr("shortcuts.needNotes")),
      "piano.audition":action(()=>audition(targets[0].pitch,targets[0].velocity),!targets.length && tr("shortcuts.needNotes")),
    };
    if(!targets.length) {
      other["piano.left"]=action(()=>pan(-1));
      other["piano.right"]=action(()=>pan(1));
      other["piano.up"]=action(()=>setTop(v=>clamp(v+1,minTop,maxPitch)));
      other["piano.down"]=action(()=>setTop(v=>clamp(v-1,minTop,maxPitch)));
    }
    const cursor=timelineFocus ? timelineFocus.beat-clipStart : left;
    return noteActions({
      trackId,clipId,clipStart,notes,selected:targets,preview:setPreview,select:selectNotes,other,
      grid:{bounds,step,minPitch,maxPitch,quantize:snappedStart},
      cursor:at ?? (cursor>=0 && cursor<bounds?cursor:left),
      busy:!!(gesture.current||rulerGesture.current||pendingNotes),
    });
  }
  function lanePoint(e: MouseEvent<SVGSVGElement>, context = false) {
    if (!context && e.button !== 0) return;
    const { x, y } = svgPoint(e.currentTarget, e.clientX, e.clientY);
    if (x < KEY) {
      if (context) openMenu(e, [[laneMenu()]]);
      return;
    }
    const beat = clamp(snapBeat(left + (x - KEY) / zoom), 0, bounds);
    const value = clamp(1 - y / LANE, 0, 1);
    const projectVersion = useProjectStore.getState().projectVersion;
    const locked = { disabled: isRecording };
    if (lane === "sustain") {
      if (!symbolic || !projectVersion) return;
      const nearby = pedal.filter(p => Math.abs(xOf(p.beat) - x) <= 6)
        .sort((a, b) => Math.abs(pedalY(a.value) - y) - Math.abs(pedalY(b.value) - y))[0];
      const at = nearby?.beat ?? beat;
      const pedalValue = Math.round(clamp((LANE - 4 - y) / (LANE - 8), 0, 1) * 127);
      const change = (next?: number) => {
        const end = at + Math.max(1e-7, Math.abs(at) * Number.EPSILON * 2);
        const events = (symbolic.midi_events ?? []).filter((old, index) =>
          old.beat >= at && old.beat < end && index !== nearby?.index);
        if (next !== undefined) events.push({
          type: "control_change", cc: 64, channel: pedalChannel, beat: at, value: Math.round(next),
        });
        return executeCommand({ type: "edit_midi_events", track_id: trackId, clip_id: clipId,
          action: "replace_range", range: { start_beat: at, end_beat: end }, events }, projectVersion);
      };
      if (!context) return void change(pedalValue);
      openMenu(e, [
        [
          item(ArrowDown, tr("context.pedalOn"), () => change(127), locked),
          item(ArrowUp, tr("context.pedalOff"), () => change(0), locked),
        ],
        ...isRecording ? [] : valueGroups({
          label: tr("context.pedalValue"), value: nearby?.value ?? pedalValue, min: 0, max: 127, step: 1, apply: change,
        }),
        [laneMenu()],
        [!!nearby && item(Trash2, tr("context.deletePoint"), () => change(), { danger: true, ...locked })],
      ]);
    } else if (lane === "velocity") {
      const note = context
        ? notes.filter(n => Math.abs(xOf(n.start_beat) + 2 - x) < 7)
          .sort((a, b) => Math.abs(pedalY(a.velocity * 127) - y) - Math.abs(pedalY(b.velocity * 127) - y))[0]
        : [...notes].sort((a, b) => Math.abs(a.start_beat - beat) - Math.abs(b.start_beat - beat))[0];
      if (!context) {
        if (note && Math.abs(note.start_beat - beat) < 0.65) patch([{ ...note, velocity: value }]);
        return;
      }
      const targets = note && !selectedIds.has(note.id) ? [note] : selected;
      if (targets !== selected) selectNotes(targets);
      openMenu(e, [
        [
          !!targets.length && velocityAction(targets, patch),
          !!targets.length && item(RotateCcw, tr("context.velocityReset"),
            () => patch(targets.map(n => ({ ...n, velocity: 0.82 }))), locked),
          !!note && item(Volume2, tr("context.auditionNote"), () => audition(note.pitch, note.velocity),
            { command: targets[0]?.id === note.id ? "piano.audition" : undefined }),
        ],
        targets.length ? velocitySteps(keyboard(targets).actions) : [],
        [laneMenu()],
      ]);
    } else {
      const nearby = breakpoints.find(point => context
        ? Math.abs(xOf(point.beat) - x) < 7
        : Math.abs(point.beat - beat) < Math.max(0.05, 6 / zoom));
      const rest = breakpoints.filter(point => point !== nearby);
      const update = (points: typeof breakpoints) => executeCommand({
        type: "set_expression_lane", track_id: trackId, clip_id: clipId,
        lane: { kind: lane, points: points.sort((a, b) => a.beat - b.beat) },
      }, projectVersion ?? undefined);
      const change = (value: number, at = nearby?.beat ?? beat) =>
        update([...rest.filter(p => p.beat !== at), { beat: at, value }]);
      if (!context) return void change(value, beat);
      openMenu(e, [
        [!nearby && item(Plus, tr("context.insertPoint"), () => change(value), locked)],
        ...isRecording ? [] : valueGroups({
          min: 0, max: 1, value: nearby?.value ?? value, apply: change,
        }),
        [laneMenu()],
        [
          !!nearby && item(Trash2, tr("context.deletePoint"), () => update(rest), { danger: true, ...locked }),
          !!breakpoints.length && item(Trash2, tr("context.laneClear"), () => update([]), { danger: true, ...locked }),
        ],
      ]);
    }
  }

  const rulerData = computeRulerTicks(
    clipStart + left,
    clipStart + left + visibleBeats,
    zoom,
    activeUnit,
    pianoDivision,
    timelineCtx
  );
  const secondaryRulerData = dualRuler
    ? computeRulerTicks(
        clipStart + left,
        clipStart + left + visibleBeats,
        zoom,
        activeUnit === "bars" ? "time" : "bars",
        "auto",
        timelineCtx
      )
    : null;
  const displayedLoop = cyclePreview ?? loopRegion;
  const rows = Array.from({ length: visibleRows + 1 }, (_, index) => top - index).filter((pitch) => pitch >= minPitch);

  return (
    <div
      className="piano-roll"
      ref={editor}
      tabIndex={0}
      data-command-scope="piano"
    >
      <WindowToolbar>
        <div className="pr-toolbar-group">
          <strong className="pr-track-title" title={track.name}>
            {track.name}
          </strong>

          {trackClipOptions.length > 1 ? (
            <Select
              label={tr("piano.clip")}
              variant="compact"
              searchable={false}
              width="126px"
              value={clipId}
              options={trackClipOptions}
              onChange={(id) => selectClip(trackId, id, true)}
            />
          ) : (
            <span className="badge pr-clip-name" title={clip.name}>{clip.name}</span>
          )}

          <div className="piano-tools tb-segment">
            {TOOLS.map(({ id, label, icon: Icon }) => {
              const command = hintCommand(keymap, `tool.${id}`);
              return (
                <button
                  key={id}
                  type="button"
                  className={`tb-seg-btn icon-only ${tool === id ? "active" : ""}`}
                  aria-label={label}
                  title={withHint(keymap, command, label)}
                  aria-pressed={tool === id}
                  data-active={tool === id}
                  onClick={(event) => {
                    setTool(id);
                    if (event.detail > 0) editor.current?.focus({ preventScroll: true });
                  }}
                >
                  <Icon size={14} />
                </button>
              );
            })}
          </div>

          <TimelineControlGroup
            scope="piano-roll"
            zoom={zoom}
            minZoom={24}
            maxZoom={160}
            onZoomChange={setZoom}
            zoomAriaLabel={tr("piano.zoom")}
          />

          <button
            type="button"
            className={`tb-btn ${highlight ? "accent" : ""}`}
            title={tr("piano.highlight")}
            onClick={() => setHighlight(!highlight)}
          >
            <Sliders size={14} />
            <span>{tr("piano.scale")}</span>
          </button>

          <button type="button" className="tb-btn" title={withActionHints(keymap, withHint(keymap, "piano.quantize", tr("piano.quantize")), "piano.grid")} disabled={!selected.length || isRecording || !!pendingNotes} onClick={() => keyboard().actions["piano.quantize"]?.run(1)}>
            {tr("piano.quantize")}
          </button>
          <button
            type="button"
            className="tb-btn"
            disabled={!selection.length}
            title={withHint(keymap, "piano.humanize", tr("piano.humanize"))}
            onClick={() => humanize(selected)}
          >
            {tr("piano.humanize")}
          </button>
        </div>

        <div className="ui-row-tight">
          {vocalVoice ? (
            <span className="badge badge-ai">{tr("piano.singer", { language: vocalVoice.language.toUpperCase() })}</span>
          ) : detached ? (
            <Select
              label={tr("piano.articulation")}
              variant="compact"
              width="88px"
              value={activeArt}
              searchable={false}
              options={NOTE_ARTICULATIONS.map((id) => ({
                value: id,
                label: ART[id].name,
                dot: id === "normal" ? track.color : ART[id].color,
              }))}
              onChange={chooseArticulation}
            />
          ) : (
            NOTE_ARTICULATIONS.map((id) => {
              const active = activeArt === id;
              const artTokens = id === "normal" ? trackTokens : derived.trackTokensFor(ART[id].color);
              return (
                <button
                  key={id}
                  type="button"
                  className={`pill-btn compact pr-art-btn ${active ? "active" : ""}`}
                  style={
                    {
                      "--art-border": artTokens.glassBorder,
                      "--art-bg": artTokens.glassBg,
                      "--art-fg": artTokens.titleFg,
                    } as CSSProperties
                  }
                  onClick={() => chooseArticulation(id)}
                >
                  {ART[id].name}
                </button>
              );
            })
          )}

          {selection.length > 0 && (
            <button
              type="button"
              className="pill-btn compact danger"
              title={withHint(keymap, "piano.delete", tr("piano.delete"))}
              onClick={() => erase(selection)}
            >
              <Trash2 size={11} />
              <span>{tr("common.delete")}</span>
            </button>
          )}
        </div>
      </WindowToolbar>

      {/* Pitch Grid + Vertical Scrollbar */}
      {vocalVoice && <VocalControls key={`vocal-controls:${clipId}:${vocalVoice.backend}:${vocalVoice.voice_id}:${vocalVoice.language}`} tempo={timelineCtx.tempoMap} info={singer} phrases={phrases} setPhrases={setPhrases}
        trackId={trackId} clipId={clipId} voiceId={vocalVoice.voice_id} notes={notes} selected={selected}
        score={symbolic.vocal} execute={cmd=>executeCommand(cmd,version??undefined)} />}
      <div className="pr-grid-shell">
        <div
          ref={host}
          className="pr-canvas-wrap"
          onWheel={(event) => {
            if (event.ctrlKey || (platform === "macos" && event.metaKey)) setZoom((value) => clamp(value + (event.deltaY > 0 ? -8 : 8), 24, 160));
            else if (event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) {
              if (useProjectStore.getState().isPlaying) suspendPlayheadFollow();
              setLeft((value) => clamp(value + (event.deltaX || event.deltaY) / zoom, 0, maxLeft));
            } else {
              setTop((value) => clamp(value + (event.deltaY > 0 ? -2 : 2), minTop, maxPitch));
            }
          }}
        >
          <svg
            viewBox={`0 0 ${size.width} ${size.height}`}
            preserveAspectRatio="none"
            style={{ cursor: canvasCursor }}
            onPointerDown={pointerDown}
            onPointerMove={pointerMove}
            onPointerUp={pointerUp}
            onPointerCancel={() => {
              gesture.current = null;
              rulerGesture.current = null;
              setCycleDragActive(false);
              setCyclePreview(null);
              setPreview([]);
              setRange(undefined);
            }}
            onContextMenu={gridMenu}
            onDoubleClick={(event) => {
              if (tool !== "select") return;
              const { x, y } = svgPoint(event.currentTarget, event.clientX, event.clientY);
              if (x < KEY || y < RULER) return;
              const beat = left + (x - KEY) / zoom;
              const pitch = top - Math.floor((y - RULER) / ROW);
              if (
                beat < bounds &&
                pitch >= minPitch &&
                !notes.some((note) => note.pitch === pitch && beat >= note.start_beat && beat < note.start_beat + note.duration_beats)
              ) {
                const note = createNote(beat, pitch);
                patch([note]);
                setSelection([note.id]);
                audition(pitch);
                focusNote(note);
              }
            }}
          >
            <defs>
              <clipPath id={rollId}>
                <rect x={KEY} y={0} width={Math.max(0, size.width - KEY)} height={size.height} />
              </clipPath>
            </defs>

            <rect width="100%" height="100%" fill="var(--pianoroll-surface)" />

            {rows.map((pitch) => {
              const black = [1, 3, 6, 8, 10].includes(((pitch % 12) + 12) % 12);
              const inScale = keySignature && SCALE[keySignature.mode].includes((pitch - keySignature.root_pitch_class + 12) % 12);
              const showLabel = isDrum ? Boolean(GM_DRUM_NAMES[pitch]) : pitch % 12 === 0 || pitch === 60 || pressed === pitch;
              return (
                <g key={pitch} transform={`translate(0 ${yOf(pitch)})`}>
                  <rect
                    x={KEY}
                    width={Math.max(0, size.width - KEY)}
                    height={ROW}
                    fill={highlight && !isDrum && inScale ? "var(--piano-scale-highlight)" : black ? "var(--piano-black-row)" : "var(--piano-white-row)"}
                  />
                  <rect
                    width={KEY - 1}
                    height={ROW - 1}
                    fill={pressed === pitch ? "var(--accent-tint-2)" : isDrum ? "var(--inner-card-bg)" : black ? "var(--piano-black-key)" : "var(--piano-white-key)"}
                  />
                  <line x1={KEY} x2={size.width} y1={ROW} y2={ROW} stroke="var(--grid-sub)" />
                  {showLabel && (
                    <text
                      x={6}
                      y={11}
                      className={`piano-legend ${isDrum ? "piano-legend-primary" : black ? "piano-legend-on-black" : "piano-legend-on-white"}`}
                    >
                      {isDrum ? GM_DRUM_NAMES[pitch] ?? midiToNoteName(pitch) : midiToNoteName(pitch)}
                    </text>
                  )}
                </g>
              );
            })}

            <g clipPath={`url(#${rollId})`}>
              <rect x={KEY} width={Math.max(0, size.width - KEY)} height={RULER} fill="var(--inner-card-bg)" />
              {/* Upper Cycle Strip */}
              <rect
                x={KEY}
                y={0}
                width={Math.max(0, size.width - KEY)}
                height={CYCLE_BAND}
                fill="var(--surface-well)"
              />
              <line x1={KEY} x2={size.width} y1={CYCLE_BAND} y2={CYCLE_BAND} stroke="var(--inner-card-border)" />
              {displayedLoop && (() => {
                const rx = xOf(displayedLoop.start_beat - clipStart);
                const rxEnd = xOf(displayedLoop.end_beat - clipStart);
                const rw = Math.max(4, rxEnd - rx);
                return (
                  <g>
                    <rect
                      x={rx}
                      y={1}
                      width={rw}
                      height={CYCLE_BAND - 2}
                      rx={3}
                      fill={loopEnabled ? "var(--sig-warn)" : "var(--soft-bg)"}
                      stroke={loopEnabled ? "var(--sig-warn-border)" : "var(--panel-border-strong)"}
                      strokeDasharray={loopEnabled ? undefined : "3 2"}
                      opacity={loopEnabled ? 0.92 : 0.85}
                    />
                    {rw >= 52 && (
                      <text
                        x={rx + rw * 0.5}
                        y={10}
                        textAnchor="middle"
                        className={`piano-legend piano-cycle-label ${loopEnabled ? "active" : ""}`}
                      >
                        {formatRangeLabel(displayedLoop.start_beat, displayedLoop.end_beat, activeUnit, timelineCtx)}
                      </text>
                    )}
                    {cycleDragActive && cyclePreview && (
                      <text
                        x={Math.max(KEY + 4, rx + rw * 0.5)}
                        y={CYCLE_BAND + 12}
                        textAnchor="middle"
                        className="piano-legend piano-legend-primary"
                      >
                        {formatRangeLabel(cyclePreview.start_beat, cyclePreview.end_beat, activeUnit, timelineCtx)} ·{" "}
                        {formatSpanDuration(cyclePreview.start_beat, cyclePreview.end_beat, activeUnit, timelineCtx)}
                      </text>
                    )}
                  </g>
                );
              })()}
              <line x1={KEY} x2={size.width} y1={RULER} y2={RULER} stroke="var(--panel-border)" />
              {rulerData.ticks.map((tick, i) => {
                const localBeat = tick.beat - clipStart;
                const x = xOf(localBeat);
                return (
                  <g key={`pr:${tick.tier}:${tick.beat}:${i}`}>
                    <line
                      x1={x}
                      x2={x}
                      y1={tick.tier === "major" ? CYCLE_BAND : tick.tier === "minor" ? CYCLE_BAND + 5 : CYCLE_BAND + 9}
                      y2={size.height}
                      stroke={
                        tick.tier === "major"
                          ? "var(--grid-bar)"
                          : tick.tier === "minor"
                            ? "var(--grid-beat)"
                            : "var(--grid-sub)"
                      }
                    />
                    {tick.label && (
                      <text
                        x={x + 4}
                        y={CYCLE_BAND + 12}
                        className={`piano-legend ${tick.tier === "major" ? "piano-legend-primary" : "piano-legend-sub"}`}
                      >
                        {tick.label}
                      </text>
                    )}
                  </g>
                );
              })}
              {secondaryRulerData &&
                secondaryRulerData.ticks
                  .filter((t) => t.label)
                  .map((tick, i) => (
                    <text
                      key={`pr-sec:${tick.beat}:${i}`}
                      x={xOf(tick.beat - clipStart) + 4}
                      y={CYCLE_BAND + 24}
                      className="piano-legend piano-legend-sub"
                    >
                      {tick.label}
                    </text>
                  ))}
              {chordTrack
                ?.filter(
                  (ch) =>
                    ch.start_beat + ch.duration_beats > clipStart + left &&
                    ch.start_beat < clipStart + left + visibleBeats
                )
                .map((ch) => (
                  <text
                    key={`pr-ch:${ch.id}`}
                    x={xOf(ch.start_beat - clipStart) + 4}
                    y={RULER - 3}
                    className="piano-legend piano-legend-chord"
                  >
                    {ch.label}
                  </text>
                ))}
              {presentNotes
                .filter(
                  (note) =>
                    note.pitch <= top &&
                    note.pitch > top - visibleRows - 1 &&
                    note.start_beat < left + visibleBeats &&
                    note.start_beat + note.duration_beats > left &&
                    note.start_beat < bounds
                )
                .map((note) => {
                  const nx = xOf(note.start_beat);
                  const nw = Math.max(4, Math.min(note.duration_beats, bounds - note.start_beat) * zoom - 1);
                  const ny = yOf(note.pitch) + 1;
                  const noteArtId = note.articulation ?? "normal";
                  const noteTokens = vocalVoice || noteArtId === "normal"
                    ? trackTokens
                    : derived.trackTokensFor(ART[noteArtId].color);
                  const noteStyle = deriveNoteColorForVelocity(noteTokens, note.velocity, derived.polarity);
                  const isSel = selectedIds.has(note.id);
                  const hasVibrato = Boolean(vocalVoice && symbolic.vocal?.vibrato?.[note.id]);
                  const rawLabel = vocalVoice
                    ? vocalLabels.get(note.id) ?? tr("piano.defaultSyllable")
                    : isDrum
                      ? GM_DRUM_NAMES[note.pitch] ?? midiToNoteName(note.pitch)
                      : midiToNoteName(note.pitch);
                  const maxVocalChars = Math.max(1, Math.floor((nw - (hasVibrato ? 11 : 6)) / 9));
                  const displayLabel =
                    vocalVoice && rawLabel.length > maxVocalChars
                      ? maxVocalChars > 1
                        ? `${rawLabel.slice(0, maxVocalChars - 1)}…`
                        : rawLabel.slice(0, 1)
                      : rawLabel;
                  return (
                    <g key={note.id}>
                      <title>{vocalVoice ? midiToNoteName(note.pitch) + " · " + rawLabel : rawLabel}{isSel && noteHint}</title>
                      <rect
                        x={nx}
                        y={ny}
                        height={ROW - 2}
                        width={nw}
                        rx={4}
                        fill={noteStyle.fill}
                        fillOpacity={isSel ? 0.98 : noteStyle.opacity}
                        stroke={isSel ? noteTokens.selectedBorder : noteTokens.noteBorder}
                        strokeWidth={isSel ? 1.8 : 0.9}
                      />
                      {hasVibrato && nw > 12 && (
                        <circle
                          cx={nx + nw - 4.5}
                          cy={ny + (ROW - 2) / 2}
                          r={1.7}
                          fill={noteTokens.noteLabelFg}
                          fillOpacity={0.9}
                          pointerEvents="none"
                        />
                      )}
                      {nw > (vocalVoice ? 13 : 30) && (
                        <text
                          x={nx + 5}
                          y={ny + ROW - 5.5}
                          fill={noteTokens.noteLabelFg}
                          className="piano-note-label"
                        >
                          {displayLabel}
                        </text>
                      )}
                    </g>
                  );
                })}
              {vocalVoice&&<g ref={setOverlay}/>}
              {range && <rect x={range.x} y={range.y} width={range.right - range.x} height={range.bottom - range.y} fill="var(--accent-tint-2)" stroke="var(--accent-border)" />}
              <g ref={playheadGroup} pointerEvents="none">
                <line x1={0} x2={0} y1={0} y2={size.height} stroke="var(--playhead-resolved)" strokeWidth={1.6} vectorEffect="non-scaling-stroke" />
                <polygon points="-4,14 4,14 0,20" fill="var(--playhead-resolved)" />
              </g>
            </g>

            <rect x={0} y={0} width={KEY} height={RULER} fill="var(--inner-card-bg)" />
            <line x1={0} x2={KEY} y1={RULER} y2={RULER} stroke="var(--panel-border)" />
            <line x1={KEY} x2={KEY} y1={0} y2={size.height} stroke="var(--grid-bar)" />
            <text x={10} y={22} className="piano-legend piano-legend-corner">
              {isDrum ? tr("piano.drum") : tr("common.pitch")}
            </text>
          </svg>
        </div>

        {/* Custom Proportional Vertical Pitch Scrollbar */}
        <div
          ref={vTrackRef}
          className="pr-vscroll-track"
          title={tr("piano.scrollPitch")}
          onPointerDown={(event) => {
            if (event.button !== 0 || visibleRows >= totalPitchSpan) return;
            event.preventDefault();
            const target = event.target as HTMLElement;
            const tr = event.currentTarget.getBoundingClientRect();
            const trackSpan = Math.max(1, tr.height - vThumbH);
            const isThumb = target.classList.contains("pr-vscroll-thumb");
            let baseTop = top;
            if (!isThumb) {
              const r = clamp((event.clientY - tr.top - vThumbH / 2) / trackSpan, 0, 1);
              baseTop = Math.round(maxPitch - r * pitchRange);
              setTop(clamp(baseTop, minTop, maxPitch));
            }
            vScrollDrag.current = {
              startY: event.clientY,
              startTop: baseTop,
              trackSpan,
              latestTop: baseTop,
              rafId: null,
            };
            setVDragging(true);
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerMove={(event) => {
            const drag = vScrollDrag.current;
            if (!drag) return;
            const deltaRatio = (event.clientY - drag.startY) / drag.trackSpan;
            const nextTop = clamp(Math.round(drag.startTop - deltaRatio * pitchRange), minTop, maxPitch);
            if (nextTop === drag.latestTop) return;
            drag.latestTop = nextTop;
            if (drag.rafId === null) {
              drag.rafId = requestAnimationFrame(() => {
                if (vScrollDrag.current) {
                  vScrollDrag.current.rafId = null;
                  setTop(vScrollDrag.current.latestTop);
                }
              });
            }
          }}
          onPointerUp={(event) => {
            const drag = vScrollDrag.current;
            if (drag?.rafId != null) cancelAnimationFrame(drag.rafId);
            vScrollDrag.current = null;
            if (drag) setTop(drag.latestTop);
            setVDragging(false);
            if (event.currentTarget.hasPointerCapture(event.pointerId)) {
              event.currentTarget.releasePointerCapture(event.pointerId);
            }
          }}
          onPointerCancel={() => {
            if (vScrollDrag.current?.rafId != null) cancelAnimationFrame(vScrollDrag.current.rafId);
            vScrollDrag.current = null;
            setVDragging(false);
          }}
          onLostPointerCapture={() => {
            if (vScrollDrag.current?.rafId != null) cancelAnimationFrame(vScrollDrag.current.rafId);
            vScrollDrag.current = null;
            setVDragging(false);
          }}
        >
          {visibleRows < totalPitchSpan && (
            <div className={`pr-vscroll-thumb ${vDragging ? "dragging" : ""}`} style={{ height: vThumbH, top: vThumbTop }} />
          )}
        </div>
      </div>

      {/* Custom Proportional Horizontal Timeline Scrollbar */}
      <div className="pr-hscroll-row">
        <div className="pr-hscroll-corner" />
        <div
          ref={hTrackRef}
          className="pr-hscroll-track"
          title={withActionHints(keymap, tr("piano.scrollTimeline"), "navigation.pageLeft", "navigation.pageRight")}
          onPointerDown={(event) => {
            if (event.button !== 0 || maxLeft <= 1e-4) return;
            event.preventDefault();
            if (useProjectStore.getState().isPlaying) suspendPlayheadFollow();
            const target = event.target as HTMLElement;
            const tr = event.currentTarget.getBoundingClientRect();
            const trackSpan = Math.max(1, tr.width - hThumbW);
            const isThumb = target.classList.contains("pr-hscroll-thumb");
            let baseLeft = left;
            if (!isThumb) {
              const r = clamp((event.clientX - tr.left - hThumbW / 2) / trackSpan, 0, 1);
              baseLeft = r * maxLeft;
              setLeft(baseLeft);
            }
            hScrollDrag.current = {
              startX: event.clientX,
              startLeft: baseLeft,
              trackSpan,
              latestLeft: baseLeft,
              rafId: null,
            };
            setHDragging(true);
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerMove={(event) => {
            const drag = hScrollDrag.current;
            if (!drag || maxLeft <= 0) return;
            if (useProjectStore.getState().isPlaying) suspendPlayheadFollow();
            const deltaB = ((event.clientX - drag.startX) / drag.trackSpan) * maxLeft;
            const nextLeft = clamp(drag.startLeft + deltaB, 0, maxLeft);
            if (Math.abs(nextLeft - drag.latestLeft) < 1e-4) return;
            drag.latestLeft = nextLeft;
            if (drag.rafId === null) {
              drag.rafId = requestAnimationFrame(() => {
                if (hScrollDrag.current) {
                  hScrollDrag.current.rafId = null;
                  setLeft(hScrollDrag.current.latestLeft);
                }
              });
            }
          }}
          onPointerUp={(event) => {
            const drag = hScrollDrag.current;
            if (drag?.rafId != null) cancelAnimationFrame(drag.rafId);
            hScrollDrag.current = null;
            if (drag) setLeft(drag.latestLeft);
            setHDragging(false);
            if (event.currentTarget.hasPointerCapture(event.pointerId)) {
              event.currentTarget.releasePointerCapture(event.pointerId);
            }
          }}
          onPointerCancel={() => {
            if (hScrollDrag.current?.rafId != null) cancelAnimationFrame(hScrollDrag.current.rafId);
            hScrollDrag.current = null;
            setHDragging(false);
          }}
          onLostPointerCapture={() => {
            if (hScrollDrag.current?.rafId != null) cancelAnimationFrame(hScrollDrag.current.rafId);
            hScrollDrag.current = null;
            setHDragging(false);
          }}
        >
          {maxLeft > 1e-4 && (
            <div className={`pr-hscroll-thumb ${hDragging ? "dragging" : ""}`} style={{ width: hThumbW, left: hThumbLeft }} />
          )}
        </div>
      </div>

      {/* Expression / Velocity Lane */}
      {singer?.capabilities&&<VocalLane key={`vocal-lane:${clipId}:${singer.voice.backend}:${singer.voice.voice_id}:${vocalVoice?.language ?? ""}`} info={singer} selected={selected} notes={notes} trackId={trackId} clipId={clipId} phrases={phrases} score={symbolic.vocal}
          overlay={overlay} width={size.width} height={size.height} keyWidth={KEY} row={ROW} zoom={zoom} top={top} ruler={RULER} left={left} start={clipStart} bounds={bounds} tempo={timelineCtx.tempoMap} velocity={velocity} onVelocity={setVelocity}/>}
      <div className="piano-expression" style={vocalVoice&&(!singer?.capabilities||!velocity)?{display:"none"}:undefined}>
        <div className="piano-lane-select">
          <Select
            label={tr("piano.lane")}
            variant="compact"
            searchable={false}
            width="76px"
            value={lane}
            options={lanes}
            onChange={chooseLane}
          />
        </div>
        {lane === "sustain" && (
          <div className="piano-pedal-channel">
            <span>MIDI</span>
            <Select
              label={tr("piano.midiChannel")}
              variant="compact"
              searchable={false}
              width="52px"
              value={String(pedalChannel)}
              options={Array.from({ length: 16 }, (_, i) => ({ value: String(i + 1), label: `Ch ${i + 1}` }))}
              onChange={(value) => setPedalChannel(Number(value))}
            />
          </div>
        )}
        <svg aria-label={lane === "sustain" ? tr("piano.events") : undefined} viewBox={`0 0 ${size.width} ${LANE}`}
          className="pr-lane-svg"
          style={{ width: size.width }} preserveAspectRatio="none" onPointerDown={lanePoint} onContextMenu={event => lanePoint(event, true)}>
          <defs>
            <clipPath id={`${rollId}-lane`}>
              <rect x={KEY} y={0} width={Math.max(0, size.width - KEY)} height={LANE} />
            </clipPath>
          </defs>
          <g clipPath={`url(#${rollId}-lane)`}>
            <rect x={KEY} width={Math.max(0, size.width - KEY)} height={LANE} fill="var(--inner-card-bg)" />
            {rulerData.ticks.map((tick, i) => (
              <line
                key={`lane:${tick.tier}:${tick.beat}:${i}`}
                x1={xOf(tick.beat - clipStart)}
                x2={xOf(tick.beat - clipStart)}
                y1={0}
                y2={LANE}
                stroke={
                  tick.tier === "major"
                    ? "var(--grid-bar)"
                    : tick.tier === "minor"
                      ? "var(--grid-beat)"
                      : "var(--grid-sub)"
                }
              />
            ))}
            {lane === "sustain" ? <>
              <path fill="none" stroke="var(--secondary)" strokeWidth={2}
                d={`M ${xOf(0)} ${pedalY(0)} ` + pedal.map(p => `H ${xOf(p.beat)} V ${pedalY(p.value)}`).join(" ") + ` H ${xOf(bounds)}`} />
              {pedal.map(p => <circle key={p.index} cx={xOf(p.beat)} cy={pedalY(p.value)} r={3.5} fill="var(--secondary)">
                <title>{tr("piano.event", { beat: p.beat, value: p.value, channel: p.channel })}</title>
              </circle>)}
            </> : lane === "velocity" ? (
              presentNotes
                .filter((note) => note.start_beat >= left && note.start_beat <= left + visibleBeats)
                .map((note) => {
                  const velArtId = note.articulation ?? "normal";
                  const velColor = vocalVoice || velArtId === "normal"
                    ? trackTokens.dot
                    : derived.trackTokensFor(ART[velArtId].color).dot;
                  return (
                    <rect
                      key={note.id}
                      x={xOf(note.start_beat)}
                      y={(1 - note.velocity) * (LANE - 8) + 4}
                      width={4.5}
                      height={Math.max(3, note.velocity * (LANE - 8))}
                      rx={1.5}
                      fill={velColor}
                    ><title>{velocityHint}</title></rect>
                  );
                })
            ) : (
              <>
                <polyline
                  points={breakpoints.map((point) => `${xOf(point.beat)},${4 + (1 - point.value) * (LANE - 8)}`).join(" ")}
                  stroke="var(--secondary)"
                  strokeWidth={2}
                  vectorEffect="non-scaling-stroke"
                  fill="none"
                />
                {breakpoints.map((point) => (
                  <circle key={point.beat} cx={xOf(point.beat)} cy={4 + (1 - point.value) * (LANE - 8)} r={3.5} fill="var(--secondary)" />
                ))}
              </>
            )}
            <line ref={lanePlayhead} y1={0} y2={LANE} stroke="var(--playhead-resolved)" vectorEffect="non-scaling-stroke" pointerEvents="none" />
          </g>
          <line x1={KEY} x2={KEY} y1={0} y2={LANE} stroke="var(--grid-bar)" />
        </svg>
      </div>
    </div>
  );
}
