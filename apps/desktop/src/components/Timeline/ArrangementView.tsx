import { importActions } from "../Studio/fileMenus";
import { tr, useLocale } from "../../i18n/index.ts";
import { commandItem, item, openMenu, submenu, toolSteps, type MenuGroup, type MenuGroups } from "../Studio/menuActions";
import { protectionItem } from "../Studio/NoteTools";
import { organizeColors, trackColorGroups } from "../Studio/TrackColors";
import { duplicationActions } from "../Studio/DuplicateTracks";
import { trackGroups } from "../Studio/trackMenus";
import { clipGroups, editSection, extent, markerGroups, pasteClip, setCycle } from "./arrangementMenus";
import { selectTrackHeader, type TrackSelection } from "./trackSelection";
import { scheduleProjectView } from "../../store/projectStore";
import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowRightToLine, ChevronsDownUp, ChevronsUpDown, Eye, Flag, FolderOpen, ListChecks,
  Maximize, Pencil, Pin, Repeat, RotateCcw, Trash2, Undo2, ZoomIn,
  AudioLines,
  AudioWaveform,
  Brush,
  Eraser,
  Layers,
  MousePointer2,
  Music,
  Plug,
  Plus,
  RefreshCw,
  Scissors,
  Search,
  Settings2,
  SquareDashed,
  VolumeX,
  X,
} from "lucide-react";
import { createPortal, flushSync } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import { useAgentStore } from "../Agent/agentStore";
import { useAppearance } from "../Studio/Appearance";
import { Select } from "../Studio/Select";
import { StereoMeter } from "../Studio/StereoMeter";
import { StudioDialog } from "../Studio/StudioDialogs";
import { TrackRouting } from "../Studio/TrackRouting";
import { TrackIssueIndicator } from "../Studio/TrackIssueIndicator";
import { AudioEventDialog, MediaPoolDialog, RangeEditDialog } from "./AudioEditing";
import { NotePreview, WaveformPreview } from "./ClipPreview";
import { notePreviewWindow, PREVIEW_MARGIN, PREVIEW_SCROLL_STEP, trackPitchLayout } from "./clipNotes";
import { TakeLanes } from "./TakeLanes";
import { ToolbarGroup } from "../Studio/ToolbarGroup";
import { fitScale, MAX_ZOOM } from "./viewport";
import { ArrangementFold, TimelineControlGroup } from "./TimelineControlGroup";
import { clipActions, arrangementScope } from "./keyboard";
import { action, toolActions, useCommandScope, hintCommand, useKeymap, withActionHints, withHint, versionKey } from "../../shortcuts/commands";
import { hint, optionKey, platform } from "../../shortcuts/keymap";
import { boundsOf } from "../../shortcuts/edits";
import { useStudio } from "../../store/studioLink";
import { addNativeTrack } from "../Studio/instrumentTrack";
import {
  getTrackPaletteHex,
  PRESET_TRACK_SLOTS,
} from "../../design/trackPalette";
import { scheduleTransportSeek, useProjectStore } from "../../store/projectStore";
import { allocatePendingToken, usePendingStore } from "../../store/pendingStore";
import { telemetryBus } from "../../store/telemetryBus";
import { useTimelinePrefsStore } from "../../store/timelinePrefsStore";
import { bridge } from "../../services/bridge";
import { autoPlaybackEndBeat, buildMeterMap, meterAt, snapBeatToBar } from "../../types/meter";
import {
  computeRulerTicks,
  formatPosition,
  formatRangeLabel,
  formatSpanDuration,
  minimumSpanBeats,
  RULER_UNIT_SHORT_LABELS,
  snapBeatValue,
  type SnapConfig,
  type TimelineContext,
} from "../../types/timelineRuler";
import {
  PITCH_CLASS_NAMES,
  isDrumPreset,
  PRESET_DEFAULTS,
  PRESET_LABELS,
  newUuid,
  type BeatRange,
  type ChordEvent,
  type ChordQuality,
  type Clip,
  type NativeSynthPreset,
  type Track,
  type TrackId,
  type VocalVoiceInfo,
  type VocalVoiceType,
  type Vst3PluginDescriptor,
} from "../../types/schema";

import { RenameTracks, resize, useArrangementNavigation } from "./arrangementNavigation";
import { Overview } from "./Overview";

const VOCAL_TYPE_SHORT: Record<VocalVoiceType, string> = {
  get female() { return tr("arrangement.female"); },
  get male() { return tr("arrangement.male"); },
  get androgynous() { return tr("voices.neutral"); },
  get variable() { return tr("arrangement.multi"); },
};
const VOCAL_TYPE_LABELS: Record<VocalVoiceType, string> = {
  get female() { return tr("voices.female"); },
  get male() { return tr("voices.male"); },
  get androgynous() { return tr("voices.neutral"); },
  get variable() { return tr("arrangement.multiVoice"); },
};
const VOCAL_TYPE_ORDER: readonly VocalVoiceType[] = ["female", "male", "androgynous", "variable"];
const VOCAL_LANG_ORDER = ["zh", "en", "ja", "zh-yue", "ko", "fr", "es", "de", "it", "pt", "ru"];

function formatVocalLangCode(code: string): string {
  return code === "zh-yue" ? "YUE" : code.toUpperCase();
}

function orderedVocalLanguages(singer: VocalVoiceInfo): string[] {
  const raw = singer.supported_languages.length
    ? singer.supported_languages
    : [singer.voice.language];
  return [...new Set(raw)].sort((a, b) => {
    if (a === singer.voice.language) return -1;
    if (b === singer.voice.language) return 1;
    const ia = VOCAL_LANG_ORDER.indexOf(a);
    const ib = VOCAL_LANG_ORDER.indexOf(b);
    if (ia !== -1 && ib !== -1) return ia - ib;
    if (ia !== -1) return -1;
    if (ib !== -1) return 1;
    return a.localeCompare(b);
  });
}

const arrangementTools = [
  { id: "select", get label() { return tr("piano.select"); }, icon: MousePointer2 },
  { id: "range", get label() { return tr("common.range"); }, icon: SquareDashed },
  { id: "draw", get label() { return tr("shortcuts.pencil"); }, icon: Brush },
  { id: "split", get label() { return tr("piano.split"); }, icon: Scissors },
  { id: "erase", get label() { return tr("shortcuts.erase"); }, icon: Eraser },
  { id: "mute", get label() { return tr("arrangement.clipMute"); }, icon: VolumeX },
] as const;

const ALL_PRESETS: NativeSynthPreset[] = [
  "acoustic_piano",
  "felt_piano",
  "electric_piano",
  "warm_pad",
  "orchestral_strings",
  "solo_cello",
  "solo_violin",
  "concert_flute",
  "upright_bass",
  "pluck_bass",
  "hammond_organ",
  "jazz_brass",
  "acoustic_guitar",
  "blues_guitar",
  "drum_kit",
  "soft_jazz_kit",
];

const TrackOutputBadge = React.memo(function TrackOutputBadge({
  trackId,
  kind,
  busNameLookup,
}: {
  trackId: TrackId;
  kind: Track["kind"];
  busNameLookup: Map<string, string>;
}) {
  useLocale();
  const { targetType, busId } = useProjectStore(
    useShallow((s) => {
      const target = s.mixerByTrackId[trackId]?.output_target;
      return {
        targetType: target?.type ?? "master",
        busId: target?.type === "bus" ? target.bus_id : undefined,
      };
    })
  );
  const label = targetType === "bus" && busId ? busNameLookup.get(busId) ?? tr("mixer.bus") : tr("common.master");
  return kind === "bus" ? (
    <span className="badge badge-sec">
      {tr("arrangement.bus", { label })}
    </span>
  ) : (
    <span className="badge badge-accent">
      {tr("arrangement.player", { label })}
    </span>
  );
});

const TrackHeaderMixerButtons = React.memo(function TrackHeaderMixerButtons({
  trackId,
  trackName,
  isBus,
  buses,
  onRequestDelete,
}: {
  trackId: TrackId;
  trackName: string;
  isBus: boolean;
  buses: { id: string; name: string }[];
  onRequestDelete: () => void;
}) {
  useLocale();
  const keys = useKeymap();
  const temporary=useProjectStore(s=>!!s.monitoring);
  const bus=useProjectStore(s=>s.trackMetaById[trackId]?.kind==="bus");
  const { mute, solo, isArmed, isMonitored, isRecording } = useProjectStore(
    useShallow((s) => ({
      mute: s.monitoring?s.monitoring.gates[trackId]==="mute":s.mixerByTrackId[trackId]?.mute ?? false,
      solo: s.monitoring?s.monitoring.gates[trackId]==="solo":s.mixerByTrackId[trackId]?.solo ?? false,
      isArmed: s.recording.armed_track_ids.includes(trackId),
      isMonitored: s.recording.monitored_track_ids?.includes(trackId) ?? false,
      isRecording: s.recording.recording,
    }))
  );
  const updateTrackMixer = useProjectStore((s) => s.updateTrackMixer);
  const controlRecording = useProjectStore((s) => s.controlRecording);

  return (
    <div className="track-head-actions">
      <button
        type="button"
        className={`trk-mini-btn ${mute ? "mute" : ""}`}
        aria-pressed={mute}
        title={withHint(keys, "track.mute", temporary ? tr("mixer.monitorMute") : tr("mixer.muteHint", { key: optionKey }))}
        onClick={(e) => {
          e.stopPropagation();
          void updateTrackMixer(trackId, { mute: !mute }, e.altKey);
        }}
      >
        M
      </button>
      <button
        type="button"
        className={`trk-mini-btn ${solo ? "solo" : ""}`}
        aria-pressed={solo}
        disabled={temporary&&bus}
        title={withHint(keys, "track.solo", temporary ? tr("mixer.monitorSolo") : tr("mixer.soloHint", { key: optionKey }))}
        onClick={(e) => {
          e.stopPropagation();
          if (e.altKey && bus) return;
          void updateTrackMixer(trackId, { solo: !solo }, e.altKey);
        }}
      >
        S
      </button>
      <div className="track-head-secondary">
        {!isBus && (
          <>
            <button
              type="button"
              className={`trk-mini-btn ${isArmed ? "rec" : ""}`}
              aria-pressed={isArmed}
              title={withHint(keys, "track.arm", tr("arrangement.arm"))}
              disabled={isRecording}
              onClick={(event) => {
                event.stopPropagation();
                void controlRecording({ type: "arm", track_id: trackId, armed: !isArmed });
              }}
            >
              R
            </button>
            <button
              type="button"
              className={`trk-mini-btn ${isMonitored ? "mon" : ""}`}
              aria-pressed={isMonitored}
              title={withHint(keys, "track.monitor", tr(isMonitored ? "arrangement.monitorOff" : "arrangement.monitorOn"))}
              onClick={(event) => {
                event.stopPropagation();
                void controlRecording({
                  type: "monitor",
                  track_id: trackId,
                  enabled: !isMonitored,
                });
              }}
            >
              I
            </button>
          </>
        )}
        <TrackRouting trackId={trackId} buses={buses} />
        {!isBus && (
          <button
            type="button"
            className="icon-btn xs danger"
            title={tr("common.deleteTrack")}
            aria-label={tr("arrangement.deleteTrack", { name: trackName })}
            onClick={(e) => {
              e.stopPropagation();
              onRequestDelete();
            }}
          >
            <X size={11} />
          </button>
        )}
      </div>
    </div>
  );
});

export const ArrangementView = React.memo(function ArrangementView({ onGenerateMusic, onOpenPreferences }: {
  onGenerateMusic?(): void;
  onOpenPreferences?(tab: "vst" | "vocal"): void;
}) {
  const locale = useLocale();
  const derived = useAppearance((s) => s.derived);
  const {
    projectId,
    trackIds,
    trackMetaById,
    dspByTrackId,
    clipsByTrackId,
    clipById,
    globalContext,
    takeGroups,
    scope,
    profiles,
    vst3Plugins,
    isScanningVst3,
    scanVst3Plugins,
    vocalVoices,
    isRefreshingVocalVoices,
    vocalVoicesError,
    refreshVocalVoices,
    selectedTrackId,
    selectedClipId,
    timelineFocus,
    settingsSnapshot,
    executeCommand,
    selectTrack,
    selectClip,
    focusTimelineBeat,
    openVst3Editor,
    syncVst3State,
    controlTransport,
    loopEnabled,
    isRecording,
    daemonSampleRate,
  } = useProjectStore(useShallow((state) => ({
    projectId: state.project?.id ?? null,
    trackIds: state.trackIds,
    trackMetaById: state.trackMetaById,
    dspByTrackId: state.dspByTrackId,
    clipsByTrackId: state.clipsByTrackId,
    clipById: state.clipById,
    globalContext: state.globalContext,
    takeGroups: state.project?.take_groups,
    scope: arrangementScope(state),
    profiles: state.profiles,
    vst3Plugins: state.vst3Plugins,
    isScanningVst3: state.isScanningVst3,
    scanVst3Plugins: state.scanVst3Plugins,
    vocalVoices: state.vocalVoices,
    isRefreshingVocalVoices: state.isRefreshingVocalVoices,
    vocalVoicesError: state.vocalVoicesError,
    refreshVocalVoices: state.refreshVocalVoices,
    selectedTrackId: state.selectedTrackId,
    selectedClipId: state.selectedClipId,
    timelineFocus: state.timelineFocus,
    settingsSnapshot: state.settingsSnapshot,
    executeCommand: state.executeCommand,
    selectTrack: state.selectTrack,
    selectClip: state.selectClip,
    focusTimelineBeat: state.focusTimelineBeat,
    openVst3Editor: state.openVst3Editor,
    syncVst3State: state.syncVst3State,
    controlTransport: state.controlTransport,
    loopEnabled: state.loopEnabled,
    isRecording: state.recording.recording,
    daemonSampleRate: state.daemonStatus.sample_rate || 48000,
  })));
  const pendingClips = usePendingStore((s) => s.clips);
  const {
    rulerUnit,
    timecodeFps,
    dualRuler,
    arrangementDivision,
    arrangementSnapEnabled,
    arrangementSnapMode,
    arrangementSnapReference,
    showSections,
    showChords,
    setShowSections,
    setShowChords,
    toggleArrangementSnap,
  } = useTimelinePrefsStore(
    useShallow((s) => ({
      rulerUnit: s.rulerUnit,
      timecodeFps: s.timecodeFps,
      dualRuler: s.dualRuler,
      arrangementDivision: s.arrangementDivisionByUnit[s.rulerUnit],
      arrangementSnapEnabled: s.arrangementSnapEnabled,
      arrangementSnapMode: s.arrangementSnapMode,
      arrangementSnapReference: s.arrangementSnapReference,
      showSections: s.showSections,
      showChords: s.showChords,
      setShowSections: s.setShowSections,
      setShowChords: s.setShowChords,
      toggleArrangementSnap: s.toggleArrangementSnap,
    }))
  );

  const instance = useProjectStore((state) => state.activeProject?.instance_id);
  const savedView = useProjectStore.getState().activeProject?.settings.view;
  const [pxPerBeat, setPxPerBeat] = useState(() => savedView?.arrangement_zoom ?? settingsSnapshot?.settings.preferences.default_arrangement_zoom ?? 24);
  const [folded, setFolded] = useState(() => savedView?.collapsed_tracks ?? []);
  const [tool, setTool] = useState<(typeof arrangementTools)[number]["id"]>("select");
  const keymap=useKeymap();
  const [chosen,setChosen]=useState<{scope:string; anchor:string|null; ids:string[]}>();
  const fitted=useRef<string | undefined>(undefined);
  const [range, setRange] = useState<{ start: number; end: number }>();
  const [isRangeDragging, setIsRangeDragging] = useState(false);
  const rangeDragRef = useRef<{
    startBeat: number;
    latestEnd: number;
    laneLeft: number;
    rafId: number | null;
  } | null>(null);
  useEffect(() => {
    return () => {
      if (rangeDragRef.current?.rafId != null) {
        cancelAnimationFrame(rangeDragRef.current.rafId);
      }
    };
  }, []);

  const [headers, setHeaders] = useState<TrackSelection>();
  const [batchTargets, setBatchTargets] = useState<TrackId[]>();
  const [editingChord, setEditingChord] = useState<ChordEvent>();
  useEffect(() => {
    setHeaders(undefined);
    setChosen(undefined);
    setRange(undefined);
    fitted.current=undefined;
    setBatchTargets(undefined);
    setChordPopoverPos(null);
  }, [scope]);
  useEffect(() => {
    setHeaders(old => old && old.primary === selectedTrackId && old.ids.every(id => trackIds.includes(id)) ? old : undefined);
  }, [selectedTrackId, trackIds]);
  const currentHeaders = headers?.primary === selectedTrackId ? headers : {
    primary: selectedTrackId, anchor: selectedTrackId, ids: selectedTrackId ? [selectedTrackId] : [],
  };
  const selectCopies = (ids: TrackId[]) => {
    setRange(undefined);
    setChosen(undefined);
    setAgentFocus(undefined, "range");
    setHeaders({ ids, primary: ids[0], anchor: ids[0] });
  };
  const changeSelection = (id: TrackId, modifiers: Parameters<typeof selectTrackHeader>[3]) => {
    const next = selectTrackHeader(trackIds, currentHeaders, id, modifiers);
    setChosen(undefined);
    setHeaders(next);
    selectTrack(next.primary);
    return next.ids;
  };
  const [audioEditor, setAudioEditor] = useState<{ trackId: string; clipId: string }>();
  const [confirmDeleteTrack, setConfirmDeleteTrack] = useState<{
    id: TrackId;
    name: string;
    clipCount: number;
    dspCount: number;
  }>();
  const [mediaPool, setMediaPool] = useState(false);
  const [editRange, setEditRange] = useState(false);
  const [waveforms, setWaveforms] = useState<Record<string, number[]>>({});
  const mediaSignature = useMemo(() => {
    const rows: [string, string, number, number, number][] = [];
    for (const tid of trackIds) {
      for (const cid of clipsByTrackId[tid] ?? []) {
        const clip = clipById[cid];
        if (clip?.content.type === "audio") {
          rows.push([
            clip.id,
            clip.content.file_path,
            clip.content.trim_start_sec,
            clip.start_beat,
            clip.duration_beats,
          ]);
        }
      }
    }
    return JSON.stringify(rows);
  }, [trackIds, clipsByTrackId, clipById]);
  const tempoSignature = useMemo(
    () => JSON.stringify(globalContext?.tempo_map ?? []),
    [globalContext?.tempo_map]
  );

  useEffect(() => {
    let current = true;
    const ids: string[] = (JSON.parse(mediaSignature) as [string, ...unknown[]][]).map(([id]) => id);
    const batches = Array.from({ length: Math.ceil(ids.length / 64) }, (_, index) => ids.slice(index * 64, index * 64 + 64));
    void Promise.all(batches.map((batch) => bridge.getClipWaveforms(batch, 192)))
      .then((results) => {
        if (current) setWaveforms(Object.fromEntries(results.flatMap(({ clips }) => clips.map(({ clip_id, peaks }) => [clip_id, peaks]))));
      })
      .catch(() => {
        if (current) setWaveforms({});
      });
    return () => {
      current = false;
    };
  }, [mediaSignature, tempoSignature]);

  const setAgentFocus = useAgentStore((state) => state.setFocus);
  const playheadFollowEnabled = useProjectStore((s) => s.playheadFollowEnabled);
  const playheadFollowSuspended = useProjectStore((s) => s.playheadFollowSuspended);
  const playheadFollowNonce = useProjectStore((s) => s.playheadFollowNonce);
  const suspendPlayheadFollow = useProjectStore((s) => s.suspendPlayheadFollow);
  const followPlayheadRef = useRef(true);
  const programmaticScrollUntilRef = useRef(0);
  followPlayheadRef.current = playheadFollowEnabled && !playheadFollowSuspended;

  const setProgrammaticScrollLeft = (el: HTMLDivElement, nextLeft: number) => {
    const clamped = Math.max(0, nextLeft);
    programmaticScrollUntilRef.current = performance.now() + 100;
    horizontalScroll.current = clamped;
    el.scrollLeft = clamped;
  };

  useEffect(() => {
    const el = scrollHostRef.current;
    const view = useProjectStore.getState().activeProject?.settings.view;
    if (!view || !el) return;
    const zoom = view.arrangement_zoom ?? useProjectStore.getState().settingsSnapshot?.settings.preferences.default_arrangement_zoom ?? 24;
    setPxPerBeat(zoom);
    setFolded(view.collapsed_tracks);
    setProgrammaticScrollLeft(el, view.scroll_beat * zoom);
    el.scrollTop = view.scroll_y;
  }, [instance]);

  useEffect(() => {
    if (instance) scheduleProjectView(instance, { arrangement_zoom: pxPerBeat, collapsed_tracks: folded });
  }, [instance, pxPerBeat, folded]);

  const [addMenuOpen, setAddMenuOpen] = useState(false);
  const [addMenuPos, setAddMenuPos] = useState<{ left: number; top: number } | null>(null);
  const [addCategory, setAddCategory] = useState<"vocal" | "synth" | "vst3">("synth");
  const [addQuery, setAddQuery] = useState("");
  const [addHighlight, setAddHighlight] = useState(0);
  const [vocalVoiceFilter, setVocalVoiceFilter] = useState<"" | VocalVoiceType>("");
  const [vocalLangFilter, setVocalLangFilter] = useState("");
  const addSearchRef = useRef<HTMLInputElement>(null);
  const addPortalRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!addMenuOpen) return;
    setAddQuery("");
    setAddHighlight(0);
    setVocalVoiceFilter("");
    setVocalLangFilter("");
    const frame = requestAnimationFrame(() => addSearchRef.current?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(frame);
  }, [addMenuOpen]);
  const [chordPopoverPos, setChordPopoverPos] = useState<{ left: number; top: number } | null>(null);
  const [chordStart, setChordStart] = useState(0);
  const [chordDur, setChordDur] = useState(4);
  const [chordRoot, setChordRoot] = useState(0);
  const [chordQuality, setChordQuality] = useState<ChordQuality>("maj7");

  const addMenuAnchorRef = useRef<HTMLDivElement>(null);
  const chordPopRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!addMenuOpen && !chordPopoverPos) return;
    const close = (event: PointerEvent) => {
      const target = event.target as Node;
      if (addMenuOpen && !addMenuAnchorRef.current?.contains(target) && !addPortalRef.current?.contains(target)) {
        setAddMenuOpen(false);
      }
      if (
        chordPopoverPos &&
        !chordPopRef.current?.contains(target) &&
        !(target instanceof Element && target.closest(".hh-select-menu"))
      ) {
        setChordPopoverPos(null);
      }
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      if (addMenuOpen) { setAddMenuOpen(false); event.preventDefault(); return; }
      if (chordPopoverPos) {
        setChordPopoverPos(null);
        event.preventDefault();
      }
    };
    window.addEventListener("pointerdown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [addMenuOpen, chordPopoverPos]);

  const rowRefs = useRef<Record<TrackId, HTMLDivElement | null>>({});
  const dragRef = useRef<{
    trackId: TrackId;
    clip: Clip;
    mode: "move" | "resize" | "trim-start";
    startX: number;
    origStart: number;
    origDur: number;
    previewStart: number;
    previewDur: number;
    previewTrack: TrackId;
    rowBounds: { id: TrackId; top: number; bottom: number }[];
  } | null>(null);
  const [isDragging, setIsDragging] = useState(false);
  const [dragOverlay, setDragOverlay] = useState<{
    clipId: string;
    trackId: TrackId;
    previewTrack: TrackId;
    clip: Clip;
    start: number;
    dur: number;
  } | null>(null);
  const dragRafRef = useRef<number | null>(null);

  const beginClipDrag = (params: {
    trackId: TrackId;
    clip: Clip;
    mode: "move" | "resize" | "trim-start";
    startX: number;
  }) => {
    const rowBounds: { id: TrackId; top: number; bottom: number }[] = [];
    for (const id of trackIds) {
      const el = rowRefs.current[id];
      if (!el) continue;
      const r = el.getBoundingClientRect();
      rowBounds.push({ id, top: r.top, bottom: r.bottom });
    }
    const next = {
      ...params,
      origStart: params.clip.start_beat,
      origDur: params.clip.duration_beats,
      previewStart: params.clip.start_beat,
      previewDur: params.clip.duration_beats,
      previewTrack: params.trackId,
      rowBounds,
    };
    dragRef.current = next;
    setDragOverlay({
      clipId: next.clip.id,
      trackId: next.trackId,
      previewTrack: next.previewTrack,
      clip: next.clip,
      start: next.previewStart,
      dur: next.previewDur,
    });
    setIsDragging(true);
  };

  const playheadRef = useRef<HTMLDivElement | null>(null);
  const stickyPlayheadRef = useRef<HTMLDivElement | null>(null);
  const stickyTimelineRef = useRef<HTMLDivElement | null>(null);
  const rulerScrubRef = useRef<{ active: boolean; rectLeft: number; lastBeat: number }>({
    active: false,
    rectLeft: 0,
    lastBeat: Number.NaN,
  });
  const playheadCapDragRef = useRef<{ active: boolean; rectLeft: number; lastBeat: number }>({
    active: false,
    rectLeft: 0,
    lastBeat: Number.NaN,
  });
  const lastPlayheadBeat = useRef<number | undefined>(undefined);
  const editorRef = useRef<HTMLElement | null>(null);
  const scrollHostRef = useRef<HTMLDivElement | null>(null);
  const horizontalScroll = useRef(0);
  const pendingZoomScroll = useRef<number | null>(null);
  const signatures = globalContext?.time_signatures;
  const meterMap = useMemo(() => buildMeterMap(signatures ?? []), [signatures]);
  const [paneWidth, setPaneWidth] = useState(0);
  const [windowX, setWindowX] = useState(0);
  const rulerOverscan = PREVIEW_SCROLL_STEP;
  const [playheadExtent, setPlayheadExtent] = useState<{ scope: string; endBeat: number }>();
  const isRecordingRef = useRef(isRecording);
  isRecordingRef.current = isRecording;

  const timelineCtx = useMemo<TimelineContext>(
    () => ({
      meterMap,
      tempoMap: globalContext?.tempo_map ?? [],
      sampleRate: globalContext?.sample_rate || daemonSampleRate,
      timecodeFps,
    }),
    [meterMap, globalContext?.tempo_map, globalContext?.sample_rate, daemonSampleRate, timecodeFps]
  );

  const snapConfig = useMemo<SnapConfig>(
    () => ({
      enabled: arrangementSnapEnabled,
      mode: arrangementSnapMode,
      reference: arrangementSnapReference,
      unit: rulerUnit,
      division: arrangementDivision,
      pxPerBeat,
    }),
    [
      arrangementSnapEnabled,
      arrangementSnapMode,
      arrangementSnapReference,
      rulerUnit,
      arrangementDivision,
      pxPerBeat,
    ]
  );

  const snapEventBeats = useMemo(() => {
    const set = new Set<number>();
    for (const tid of trackIds) {
      for (const cid of clipsByTrackId[tid] ?? []) {
        const c = clipById[cid];
        if (!c) continue;
        set.add(c.start_beat);
        set.add(c.start_beat + c.duration_beats);
      }
    }
    for (const sec of globalContext?.sections ?? []) {
      set.add(sec.start_beat);
      set.add(sec.start_beat + sec.duration_beats);
    }
    for (const ch of globalContext?.chord_track ?? []) {
      set.add(ch.start_beat);
      set.add(ch.start_beat + ch.duration_beats);
    }
    if (globalContext?.loop_region) {
      set.add(globalContext.loop_region.start_beat);
      set.add(globalContext.loop_region.end_beat);
    }
    return [...set];
  }, [
    trackIds,
    clipsByTrackId,
    clipById,
    globalContext?.sections,
    globalContext?.chord_track,
    globalContext?.loop_region,
  ]);

  const snapContextRef = useRef({ snapConfig, timelineCtx, snapEventBeats });
  snapContextRef.current = { snapConfig, timelineCtx, snapEventBeats };

  const snapBeat = (beat: number, bypass = false, relativeOriginBeat?: number) => {
    const { snapConfig: cfg, timelineCtx: ctx, snapEventBeats: events } = snapContextRef.current;
    return snapBeatValue(
      beat,
      bypass ? { ...cfg, bypass: true } : cfg,
      ctx,
      { eventBeats: events, playheadBeat: telemetryBus.getLatest().playhead_beat },
      relativeOriginBeat
    );
  };

  const cycleDragRef = useRef<{
    mode: "create" | "move" | "resize-start" | "resize-end";
    startX: number;
    origStart: number;
    origEnd: number;
    stripLeft: number;
    moved: boolean;
    preview: BeatRange;
  } | null>(null);
  const [cycleDragActive, setCycleDragActive] = useState(false);
  const [cyclePreview, setCyclePreview] = useState<BeatRange | null>(null);

  const projectEndDragRef = useRef<{
    startX: number;
    rulerLeft: number;
    previewBeat: number;
    moved: boolean;
  } | null>(null);
  const [projectEndDragActive, setProjectEndDragActive] = useState(false);
  const [projectEndPreview, setProjectEndPreview] = useState<number | null>(null);

  const contentEndBeat = useMemo(()=>Math.max(
    0,
    ...Object.values(clipById).map((c) => c.start_beat + c.duration_beats),
    ...(takeGroups?.flatMap((group) => group.takes.map((take) => take.start_beat + take.duration_beats)) ?? []),
    ...(globalContext?.sections.map((section) => section.start_beat + section.duration_beats) ?? []),
    ...(globalContext?.chord_track.map((chord) => chord.start_beat + chord.duration_beats) ?? []),
    globalContext?.loop_region?.end_beat ?? 0
  ),[clipById,takeGroups,globalContext]);
  const projectEndBeat =
    globalContext?.project_end_beat ?? autoPlaybackEndBeat(meterMap, contentEndBeat);
  const displayedProjectEndBeat = projectEndPreview ?? projectEndBeat;
  const temporaryLoop=useProjectStore(s=>s.monitoring?.range);
  const displayedLoop = cyclePreview ?? (temporaryLoop===undefined?globalContext?.loop_region:temporaryLoop) ?? null;
  const projectEndTail = meterAt(meterMap, displayedProjectEndBeat).barLength * 4;

  const rawMaxBeat = Math.max(
    32,
    contentEndBeat,
    displayedProjectEndBeat + projectEndTail,
    displayedLoop?.end_beat ?? 0,
    playheadExtent?.scope === scope ? playheadExtent.endBeat : 0,
    ...meterMap.map((meter) => meter.beat)
  );
  const endMeter = meterAt(meterMap, rawMaxBeat);
  const totalBeats = endMeter.beat + Math.ceil((rawMaxBeat - endMeter.beat) / endMeter.barLength) * endMeter.barLength;
  const nav=useArrangementNavigation(scrollHostRef,rowRefs,pxPerBeat,setPxPerBeat,totalBeats,folded,setFolded,waveforms,!!takeGroups?.length);
  const headerWidth=nav.width;
  const visibleWidth = Math.max(0, paneWidth - headerWidth);
  const timelineWidth = Math.max(visibleWidth, Math.round(totalBeats * pxPerBeat));
  const minZoom = fitScale(visibleWidth, totalBeats);
  const previewWindow = (start: number, width: number) =>
    notePreviewWindow(width, windowX - start * pxPerBeat, visibleWidth);
  const firstVisibleBeat = Math.max(0, (windowX - rulerOverscan) / pxPerBeat);
  const lastVisibleBeat = Math.min(totalBeats, (windowX + visibleWidth + 2*rulerOverscan) / pxPerBeat);
  const rulerData = useMemo(
    () =>
      computeRulerTicks(
        firstVisibleBeat,
        lastVisibleBeat,
        pxPerBeat,
        rulerUnit,
        arrangementDivision,
        timelineCtx
      ),
    [firstVisibleBeat, lastVisibleBeat, pxPerBeat, rulerUnit, arrangementDivision, timelineCtx]
  );
  const secondaryRulerData = useMemo(
    () =>
      dualRuler
        ? computeRulerTicks(
            firstVisibleBeat,
            lastVisibleBeat,
            pxPerBeat,
            rulerUnit === "bars" ? "time" : "bars",
            "auto",
            timelineCtx
          )
        : null,
    [dualRuler, firstVisibleBeat, lastVisibleBeat, pxPerBeat, rulerUnit, timelineCtx]
  );

  const zoomX=(scale:number,pointer?:number,reset=false)=>{
    const host=scrollHostRef.current;
    const next=Math.min(MAX_ZOOM,Math.max(minZoom,scale));
    if(!host || next===pxPerBeat)return;
    nav.remember(reset?"":"x");
    if(useProjectStore.getState().isPlaying)suspendPlayheadFollow();
    const viewportX=pointer??visibleWidth/2;
    const beat = (host.scrollLeft + viewportX) / pxPerBeat;
    const left = Math.max(0, Math.min(Math.round(totalBeats * next) - visibleWidth, beat * next - viewportX));
    // Commit the new scale and visible window together, before the browser sends its scroll event.
    pendingZoomScroll.current = left;
    setWindowX(Math.floor(left / rulerOverscan) * rulerOverscan);
    setPxPerBeat(next);
  };
  React.useLayoutEffect(()=>{
    if(visibleWidth>0 && projectId && (pxPerBeat<minZoom || pxPerBeat>MAX_ZOOM)) setPxPerBeat(Math.min(MAX_ZOOM,Math.max(minZoom,pxPerBeat)));
  },[minZoom,visibleWidth,projectId,pxPerBeat]);

  React.useLayoutEffect(() => {
    const host = scrollHostRef.current;
    if (!host) return;
    const left = pendingZoomScroll.current;
    if (left !== null) {
      pendingZoomScroll.current = null;
      setProgrammaticScrollLeft(host, left);
    }
  }, [pxPerBeat]);

  useEffect(() => {
    const host = scrollHostRef.current;
    if (!host) return;
    let frame=0, delta=0;
    const onWheel=(event:WheelEvent)=>{
      if (!(platform === "macos" ? event.metaKey || event.ctrlKey : event.ctrlKey)) return;
      event.preventDefault();
      delta+=Math.sign(event.deltaY);
      if(frame)cancelAnimationFrame(frame);
      frame=requestAnimationFrame(()=>{
        frame=0;
        const steps=Math.max(-5,Math.min(5,delta));
        delta=0;
        if(event.shiftKey)nav.zoomY(nav.height-steps*6,event.clientY);
        else zoomX(pxPerBeat*Math.pow(1.12,-steps),Math.max(0,event.clientX-host.getBoundingClientRect().left-headerWidth));
      });
    };
    host.addEventListener("wheel",onWheel,{passive:false});
    return ()=>{cancelAnimationFrame(frame);host.removeEventListener("wheel",onWheel)};
  }, [pxPerBeat, minZoom, totalBeats, visibleWidth, !!projectId, headerWidth, nav.height, folded, nav.sizes, trackIds]);

  useEffect(() => {
    const host = scrollHostRef.current;
    if (!host) return;
    let rafId: number | null = null;
    const update = () => {
      setPaneWidth(host.clientWidth);
    };
    const scheduleUpdate = () => {
      if (rafId !== null) return;
      rafId = requestAnimationFrame(() => {
        rafId = null;
        update();
      });
    };
    const observer = new ResizeObserver(scheduleUpdate);
    observer.observe(host);
    update();
    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      observer.disconnect();
    };
  }, [!!projectId]);

  useEffect(() => {
    const applyPlayhead = (beat: number, isPlaying: boolean, trackMoved: boolean) => {
      if (!Number.isFinite(beat)) return;
      const meter = meterAt(meterMap, beat);
      if (isRecordingRef.current && ((isPlaying && beat + meter.barLength >= totalBeats) || beat >= totalBeats)) {
        const bar = Math.floor((beat - meter.beat) / meter.barLength);
        setPlayheadExtent({ scope, endBeat: meter.beat + (bar + 4) * meter.barLength });
      }
      const playheadX = Math.max(0, Math.min(timelineWidth - 2, beat * pxPerBeat));
      const moved = trackMoved && lastPlayheadBeat.current !== undefined && beat !== lastPlayheadBeat.current;
      lastPlayheadBeat.current = beat;
      const tx = `translateX(${playheadX}px)`;
      if (playheadRef.current) playheadRef.current.style.transform = tx;
      if (stickyPlayheadRef.current) stickyPlayheadRef.current.style.transform = tx;
      if ((isPlaying || moved) && followPlayheadRef.current && scrollHostRef.current) {
        const el = scrollHostRef.current;
        const laneW = Math.max(120, visibleWidth);
        const left = horizontalScroll.current;
        if (playheadX > left + laneW - 24 || playheadX < left) {
          setProgrammaticScrollLeft(el, playheadX - laneW * 0.1);
        }
      }
    };

    const latest = telemetryBus.getLatest();
    applyPlayhead(latest.playhead_beat, latest.is_playing, false);
    return telemetryBus.subscribe((frame) => {
      applyPlayhead(frame.playhead_beat, frame.is_playing, true);
    });
  }, [meterMap, pxPerBeat, scope, timelineWidth, totalBeats, visibleWidth]);

  useEffect(() => {
    if (playheadFollowNonce === 0 || !playheadFollowEnabled || playheadFollowSuspended) return;
    const el = scrollHostRef.current;
    if (!el) return;
    const beat = telemetryBus.getLatest().playhead_beat;
    if (!Number.isFinite(beat)) return;
    const playheadX = Math.max(0, Math.min(timelineWidth - 2, beat * pxPerBeat));
    const laneW = Math.max(120, visibleWidth);
    if (playheadX > el.scrollLeft + laneW - 24 || playheadX < el.scrollLeft) {
      setProgrammaticScrollLeft(el, playheadX - laneW * 0.15);
    }
  }, [playheadFollowNonce, playheadFollowEnabled, playheadFollowSuspended, pxPerBeat, timelineWidth, visibleWidth]);

  useEffect(() => {
    if (timelineFocus?.source !== "piano-roll") return;
    const el = scrollHostRef.current;
    if (!el) return;
    const targetX = timelineFocus.beat * pxPerBeat;
    const laneViewportW = Math.max(120, el.clientWidth - headerWidth);
    if (targetX < el.scrollLeft + 40 || targetX > el.scrollLeft + laneViewportW - 40) {
      setProgrammaticScrollLeft(el, targetX - laneViewportW * 0.35);
    }
  }, [timelineFocus]);

  useEffect(() => {
    if (!isDragging) return;
    const onMove = (e: MouseEvent) => {
      const drag = dragRef.current;
      if (!drag) return;
      const dxBeats = (e.clientX - drag.startX) / pxPerBeat;
      const { snapConfig: cfg, timelineCtx: ctx, snapEventBeats: events } = snapContextRef.current;
      const playheadBeat = telemetryBus.getLatest().playhead_beat;
      const snapClipPoint = (raw: number, relativeOrigin?: number) =>
        snapBeatValue(
          raw,
          e.altKey ? { ...cfg, bypass: true } : cfg,
          ctx,
          { eventBeats: events, playheadBeat },
          relativeOrigin
        );
      if (drag.mode === "move") {
        const dropId = drag.rowBounds.find((b) => e.clientY >= b.top && e.clientY <= b.bottom)?.id;
        const dropTrack = dropId ? useProjectStore.getState().trackMetaById[dropId] : undefined;
        const kind = drag.clip.content.type === "audio" ? "audio" : "instrument";
        drag.previewTrack = dropTrack?.kind === kind ? dropTrack.id : drag.trackId;
        drag.previewStart = Math.max(0, snapClipPoint(drag.origStart + dxBeats, drag.origStart));
      } else if (drag.mode === "trim-start") {
        const end = drag.origStart + drag.origDur;
        const minimum = Math.max(1 / 960, minimumSpanBeats(e.altKey ? { ...cfg, bypass: true } : cfg, ctx, drag.origStart));
        const start = Math.max(0, Math.min(end - minimum, snapClipPoint(drag.origStart + dxBeats, drag.origStart)));
        drag.previewStart = start;
        drag.previewDur = end - start;
      } else {
        const minDur = Math.max(0.0625, minimumSpanBeats(e.altKey ? { ...cfg, bypass: true } : cfg, ctx, drag.origStart + drag.origDur));
        const snappedEnd = snapClipPoint(drag.origStart + drag.origDur + dxBeats, drag.origStart + drag.origDur);
        drag.previewDur = Math.max(minDur, snappedEnd - drag.origStart);
      }
      if (dragRafRef.current === null) {
        dragRafRef.current = requestAnimationFrame(() => {
          dragRafRef.current = null;
          const latest = dragRef.current;
          if (!latest) return;
          setDragOverlay((prev) =>
            prev &&
            prev.clipId === latest.clip.id &&
            prev.start === latest.previewStart &&
            prev.dur === latest.previewDur &&
            prev.previewTrack === latest.previewTrack
              ? prev
              : {
                  clipId: latest.clip.id,
                  trackId: latest.trackId,
                  previewTrack: latest.previewTrack,
                  clip: latest.clip,
                  start: latest.previewStart,
                  dur: latest.previewDur,
                }
          );
        });
      }
    };
    const onUp = () => {
      if (dragRafRef.current !== null) {
        cancelAnimationFrame(dragRafRef.current);
        dragRafRef.current = null;
      }
      const drag = dragRef.current;
      dragRef.current = null;
      setIsDragging(false);
      setDragOverlay(null);
      if (!drag) return;
      const changed =
        drag.previewTrack !== drag.trackId ||
        drag.previewStart !== drag.origStart ||
        drag.previewDur !== drag.origDur;
      if (!changed) return;

      const token = allocatePendingToken();
      usePendingStore.getState().setPendingClip(
        drag.clip.id,
        {
          ...drag.clip,
          start_beat: drag.previewStart,
          duration_beats: drag.previewDur,
        },
        drag.previewTrack,
        token
      );
      const clearPending = () =>
        usePendingStore.getState().clearPendingClip(drag.clip.id, token);

      if (drag.previewTrack !== drag.trackId) {
        void executeCommand({
          type: "transfer_clip",
          track_id: drag.trackId,
          clip_id: drag.clip.id,
          start_beat: drag.previewStart,
          target_track_id: drag.previewTrack,
        }).then((applied) => {
          clearPending();
          if (applied) selectClip(drag.previewTrack, drag.clip.id);
        }, clearPending);
      } else if (drag.mode !== "move" && drag.clip.content.type === "audio") {
        void executeCommand({
          type: "edit_audio_event",
          track_id: drag.trackId,
          clip_id: drag.clip.id,
          changes:
            drag.mode === "trim-start"
              ? { left_beat: drag.previewStart }
              : { right_beat: drag.previewStart + drag.previewDur },
        }).finally(clearPending);
      } else {
        void executeCommand({
          type: "move_resize_clip",
          track_id: drag.trackId,
          clip_id: drag.clip.id,
          start_beat: drag.previewStart,
          duration_beats: drag.previewDur,
        }).finally(clearPending);
      }
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      if (dragRafRef.current !== null) {
        cancelAnimationFrame(dragRafRef.current);
        dragRafRef.current = null;
      }
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [isDragging, pxPerBeat, executeCommand, selectClip]);

  useEffect(() => {
    if (!cycleDragActive) return;
    let rafId: number | null = null;
    const onMove = (event: PointerEvent) => {
      const drag = cycleDragRef.current;
      if (!drag) return;
      const { snapConfig: cfg, timelineCtx: ctx, snapEventBeats: events } = snapContextRef.current;
      const minSpan = Math.max(0.25, minimumSpanBeats(cfg, ctx, drag.origStart));
      const snapCycle = (beat: number, bypass: boolean, relOrigin?: number) =>
        Math.max(
          0,
          snapBeatValue(
            beat,
            bypass ? { ...cfg, bypass: true } : cfg,
            ctx,
            { eventBeats: events, playheadBeat: telemetryBus.getLatest().playhead_beat },
            relOrigin
          )
        );
      if (Math.abs(event.clientX - drag.startX) >= 3) {
        drag.moved = true;
      }
      let nextPreview: BeatRange;
      if (drag.mode === "create") {
        const beat = snapCycle((event.clientX - drag.stripLeft) / pxPerBeat, event.altKey);
        const start_beat = Math.min(drag.origStart, beat);
        const end_beat = Math.max(drag.origStart, beat);
        nextPreview = {
          start_beat,
          end_beat: Math.max(start_beat + minSpan, end_beat),
        };
      } else if (drag.mode === "move") {
        const len = drag.origEnd - drag.origStart;
        const dxBeats = (event.clientX - drag.startX) / pxPerBeat;
        const start_beat = Math.max(0, snapCycle(drag.origStart + dxBeats, event.altKey, drag.origStart));
        nextPreview = { start_beat, end_beat: start_beat + len };
      } else if (drag.mode === "resize-start") {
        const beat = snapCycle((event.clientX - drag.stripLeft) / pxPerBeat, event.altKey, drag.origStart);
        nextPreview = {
          start_beat: Math.min(beat, drag.origEnd - minSpan),
          end_beat: drag.origEnd,
        };
      } else {
        const beat = snapCycle((event.clientX - drag.stripLeft) / pxPerBeat, event.altKey, drag.origEnd);
        nextPreview = {
          start_beat: drag.origStart,
          end_beat: Math.max(beat, drag.origStart + minSpan),
        };
      }
      if (
        nextPreview.start_beat === drag.preview.start_beat &&
        nextPreview.end_beat === drag.preview.end_beat
      ) {
        return;
      }
      drag.preview = nextPreview;
      if (rafId === null) {
        rafId = requestAnimationFrame(() => {
          rafId = null;
          if (cycleDragRef.current) {
            setCyclePreview(cycleDragRef.current.preview);
          }
        });
      }
    };
    const onUp = () => {
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
      const drag = cycleDragRef.current;
      cycleDragRef.current = null;
      setCycleDragActive(false);
      setCyclePreview(null);
      if (!drag) return;
      if (drag.mode !== "create" && !drag.moved) {
        void controlTransport({ type: "set_loop", enabled: !loopEnabled, range: null });
        return;
      }
      if (drag.moved && drag.preview.end_beat > drag.preview.start_beat) {
        void executeCommand({
          type: "set_loop_region",
          loop_region: drag.preview,
        }).then((ok) => {
          if (ok && !loopEnabled) {
            void controlTransport({ type: "set_loop", enabled: true, range: null });
          }
        });
      }
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
  }, [cycleDragActive, pxPerBeat, loopEnabled, executeCommand, controlTransport]);

  useEffect(() => {
    if (!projectEndDragActive) return;
    const minBeat = meterAt(meterMap, 0).barLength;
    let rafId: number | null = null;
    const onMove = (event: PointerEvent) => {
      const drag = projectEndDragRef.current;
      if (!drag) return;
      if (Math.abs(event.clientX - drag.startX) >= 2) {
        drag.moved = true;
      }
      const rawBeat = Math.max(minBeat, (event.clientX - drag.rulerLeft) / pxPerBeat);
      const { snapConfig: cfg, timelineCtx: ctx, snapEventBeats: events } = snapContextRef.current;
      const snapped = Math.max(
        minBeat,
        snapBeatValue(
          rawBeat,
          event.altKey ? { ...cfg, bypass: true } : cfg,
          ctx,
          { eventBeats: events, playheadBeat: telemetryBus.getLatest().playhead_beat }
        )
      );
      if (snapped === drag.previewBeat) return;
      drag.previewBeat = snapped;
      if (rafId === null) {
        rafId = requestAnimationFrame(() => {
          rafId = null;
          if (projectEndDragRef.current) {
            setProjectEndPreview(projectEndDragRef.current.previewBeat);
          }
        });
      }
    };
    const onUp = () => {
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
      const drag = projectEndDragRef.current;
      projectEndDragRef.current = null;
      setProjectEndDragActive(false);
      setProjectEndPreview(null);
      if (drag?.moved) {
        void executeCommand({ type: "set_project_end", project_end_beat: drag.previewBeat });
      }
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
  }, [projectEndDragActive, meterMap, pxPerBeat, executeCommand]);

  const splitClipAt = (trackId: TrackId, clip: Clip, beat: number) => {
    if (beat > clip.start_beat && beat < clip.start_beat + clip.duration_beats) {
      void executeCommand({
        type: "split_clip",
        track_id: trackId,
        clip_id: clip.id,
        split_beat: beat,
        right_clip_id: newUuid(),
      });
    }
  };

  const hasRange = range && range.start !== range.end;
  const selectSpan = ({ start_beat: start, end_beat: end }: BeatRange) => {
    setRange({ start, end });
    setAgentFocus({ kind: "range", id: `${start}-${end}`, start_beat: start, end_beat: end,
      label: formatRangeLabel(start, end, rulerUnit, timelineCtx) });
  };
  const selectedRange = hasRange ? {
    start_beat: Math.min(range.start, range.end), end_beat: Math.max(range.start, range.end),
  } : undefined;
  // The store also picks a clip for the piano roll when a track is opened.
  // Only an explicit arrangement selection may be changed by editing keys.
  const selectedIds = useMemo(() => new Set(
    !hasRange && headers?.primary !== selectedTrackId && chosen?.scope === scope && chosen.anchor === selectedClipId
      ? chosen.ids.filter(id => !!clipById[id]) : []
  ), [hasRange, headers, selectedTrackId, chosen, scope, selectedClipId, clipById]);
  const selectIds = (ids: string[]) => {
    setRange(undefined);
    setAgentFocus(undefined, "range");
    setHeaders(undefined);
    const state = useProjectStore.getState();
    let anchor = state.selectedClipId;
    if (ids.length && (!anchor || !ids.includes(anchor))) {
      const id = ids[0];
      const track = state.trackIds.find(t => state.clipsByTrackId[t]?.includes(id));
      if (track) {
        selectClip(track, id);
        anchor = id;
      }
    }
    setChosen({ scope, anchor, ids });
  };
  useStudio("jumpRange",request=>{
    if(request.version!==useProjectStore.getState().projectVersion?.sequence)return;
    if (request.range) selectSpan(request.range);
    else if (request.track || request.clip) {
      selectIds(request.clip ? [request.clip] : []);
      if (request.track && !request.clip) setHeaders({ ids: [request.track], anchor: request.track, primary: request.track });
    }
    else { setRange(undefined); setAgentFocus(undefined, "range"); }
    editorRef.current?.focus({preventScroll:true});
  });
  useCommandScope(editorRef,keyboard);

  const { busNameLookup, buses } = React.useMemo(() => {
    const names = new Map<string, string>();
    const list: { id: string; name: string }[] = [];
    for (const id of trackIds) {
      const meta = trackMetaById[id];
      if (meta?.kind === "bus") {
        names.set(id, meta.name);
        list.push({ id: meta.id, name: meta.name });
      }
    }
    return { busNameLookup: names, buses: list };
  }, [trackIds, trackMetaById]);

  const vst3Instruments = useMemo(
    () => vst3Plugins.filter((plugin) => plugin.is_instrument),
    [vst3Plugins]
  );

  const nativePresetOptions = useMemo(
    () =>
      ALL_PRESETS.map((preset) => ({
        value: `native:${preset}`,
        label: PRESET_LABELS[preset],
        group: tr("arrangement.native"),
        dot: derived.trackTokensFor(PRESET_TRACK_SLOTS[preset]).dot,
      })),
    [derived, locale]
  );

  const vst3InstrumentOptions = useMemo(
    () =>
      vst3Instruments.map((plugin) => ({
        value: `vst3:${plugin.installation_id ?? plugin.plugin_id}`,
        label: plugin.name,
        group: tr("arrangement.vstInstrument"),
        description: plugin.vendor,
      })),
    [vst3Instruments, locale]
  );

  const profileOptions = useMemo(
    () => [{ value: "", label: tr("arrangement.mapping") }, ...profiles.map(({ id }) => ({ value: id, label: id }))],
    [profiles, locale]
  );

  const { availableVocalTypes, availableVocalLanguages, filteredVocalVoices } = useMemo(() => {
    const typeSet = new Set<VocalVoiceType>();
    const langSet = new Set<string>();
    for (const singer of vocalVoices) {
      if (singer.voice_type) typeSet.add(singer.voice_type);
      for (const code of orderedVocalLanguages(singer)) {
        langSet.add(code);
      }
    }
    const types = VOCAL_TYPE_ORDER.filter((t) => typeSet.has(t));
    const langs = [...langSet].sort((a, b) => {
      const ia = VOCAL_LANG_ORDER.indexOf(a);
      const ib = VOCAL_LANG_ORDER.indexOf(b);
      if (ia !== -1 && ib !== -1) return ia - ib;
      if (ia !== -1) return -1;
      if (ib !== -1) return 1;
      return a.localeCompare(b);
    });
    const filtered = vocalVoices.filter((singer) => {
      if (vocalVoiceFilter && singer.voice_type !== vocalVoiceFilter) return false;
      if (vocalLangFilter && !orderedVocalLanguages(singer).includes(vocalLangFilter)) return false;
      return true;
    });
    return { availableVocalTypes: types, availableVocalLanguages: langs, filteredVocalVoices: filtered };
  }, [vocalVoices, vocalVoiceFilter, vocalLangFilter]);

  if (!projectId || !globalContext) {
    return (
      <div className="arr-empty-connect">
        {tr("welcome.connecting")}
      </div>
    );
  }

  const handleAddTrack = (preset: NativeSynthPreset) => {
    void executeCommand(addNativeTrack(preset, trackIds.length + 1));
    setAddMenuOpen(false);
  };

  const handleAddVocalTrack = (singer: VocalVoiceInfo) => {
    const trackId = newUuid();
    const clipId = newUuid();
    setAddMenuOpen(false);
    void executeCommand({
      type: "batch",
      commands: [
        { type: "add_track", track_id: trackId, name: singer.name, color: null,
          kind: "instrument", source: { type: "vocal", ...singer.voice }, profile_id: null },
        { type: "add_clip", track_id: trackId, clip: {
          id: clipId, name: tr("arrangement.vocals"), start_beat: 0, duration_beats: 4,
          content: { type: "symbolic", notes: [], expression_lanes: [], vocal: {} },
        } },
      ],
    }).then((applied) => { if (applied) selectClip(trackId, clipId, true); });
  };

  const handleAddVst3Track = (plugin: Vst3PluginDescriptor) => {
    const trackId = newUuid();
    const clipId = newUuid();
    void executeCommand({
      type: "batch",
      commands: [
        {
          type: "add_track",
          track_id: trackId,
          name: `${plugin.name} ${trackIds.length + 1}`,
          color: null,
          kind: "instrument",
          source: {
            type: "external_vst3",
            instance_id: newUuid(),
            plugin_id: plugin.plugin_id,
            class_id: plugin.class_id,
            installation_id: plugin.installation_id ?? plugin.plugin_id,
            plugin_name: plugin.name,
            vendor: plugin.vendor,
            is_instrument: plugin.is_instrument,
            reported_latency_samples: 0,
            state_blob: null,
          },
          profile_id: null,
        },
        {
          type: "add_clip",
          track_id: trackId,
          clip: {
            id: clipId,
            name: tr("arrangement.clip"),
            start_beat: 0,
            duration_beats: 4,
            content: { type: "symbolic", notes: [], expression_lanes: [] },
          },
        },
      ],
    });
    setAddMenuOpen(false);
  };

  const handleCreateClipAt = (trackMeta: { id: TrackId; name: string; kind: Track["kind"]; source: Track["source"] }, beat: number) => {
    if (trackMeta.kind !== "instrument") return;
    const snapped = Math.max(0, snapBeat(beat));
    const clipId = newUuid();
    void executeCommand({
      type: "add_clip",
      track_id: trackMeta.id,
      clip: {
        id: clipId,
        name: tr("arrangement.namedClip", { name: trackMeta.name }),
        start_beat: snapped,
        duration_beats: 4,
        content: {
          type: "symbolic",
          notes: [],
          expression_lanes: [],
          ...(trackMeta.source.type === "vocal" ? { vocal: {} } : {}),
        },
      },
    }).then((applied) => {
      if (applied && arrangementScope() === scope) {
        selectClip(trackMeta.id, clipId, true);
        selectIds([clipId]);
      }
    });
  };

  const handleAddSimpleTrack = (kind: "audio" | "bus") => {
    const trackId = newUuid();
    setAddMenuOpen(false);
    void executeCommand({
      type: "add_track",
      track_id: trackId,
      name: `${kind === "audio" ? tr("common.audio") : tr("mixer.groupBus")} ${trackIds.length + 1}`,
      color: null,
      kind,
      source: { type: kind === "audio" ? "audio_player" : "none" },
      profile_id: null,
    }).then((applied) => {
      if (applied) selectTrack(trackId);
    });
  };

  const presetDot = (preset: NativeSynthPreset) => derived.trackTokensFor(PRESET_TRACK_SLOTS[preset]).dot;
  const audioDot = derived.trackTokensFor(3).dot;
  const busDot = derived.trackTokensFor(5).dot;
  const vocalDot = derived.trackTokensFor(9).dot;

  type SearchHit = {
    key: string;
    group: string;
    label: string;
    detail?: string;
    dot?: string;
    run: () => void;
  };
  const searchTerm = addQuery.trim().toLowerCase();
  const searchHits: SearchHit[] = searchTerm
    ? [
        ...(
          [
            {
              key: "quick:audio",
              group: tr("arrangement.quick"),
              label: tr("arrangement.newAudio"),
              detail: tr("arrangement.waveform"),
              dot: audioDot,
              terms: [tr("common.audio"), "audio", "wav", "flac"],
              run: () => handleAddSimpleTrack("audio"),
            },
            {
              key: "quick:bus",
              group: tr("arrangement.quick"),
              label: tr("arrangement.newBus"),
              detail: tr("arrangement.mixGroup"),
              dot: busDot,
              terms: [tr("arrangement.group"), tr("mixer.bus"), "bus", "group"],
              run: () => handleAddSimpleTrack("bus"),
            },
          ] as const
        )
          .filter((item) => item.label.toLowerCase().includes(searchTerm) || item.terms.some((t) => t.includes(searchTerm)))
          .map(({ terms: _terms, ...hit }) => hit),
        ...vocalVoices
          .filter((singer) => {
            const langs = orderedVocalLanguages(singer);
            const vt = singer.voice_type;
            return [
              singer.name,
              singer.voice.voice_id,
              ...langs,
              ...langs.map(formatVocalLangCode),
              ...(vt ? [vt, VOCAL_TYPE_LABELS[vt], VOCAL_TYPE_SHORT[vt]] : []),
            ].some((value) => value.toLowerCase().includes(searchTerm));
          })
          .map((singer) => {
            const langs = orderedVocalLanguages(singer);
            const detailParts = [
              singer.voice_type ? VOCAL_TYPE_SHORT[singer.voice_type] : null,
              langs.map(formatVocalLangCode).join(" / "),
            ].filter(Boolean);
            return {
              key: `vocal:${singer.voice.voice_id}`,
              group: tr("common.singer"),
              label: singer.name,
              detail: detailParts.join(" · "),
              dot: vocalDot,
              run: () => handleAddVocalTrack(singer),
            };
          }),
        ...ALL_PRESETS.filter(
          (preset) =>
            PRESET_LABELS[preset].toLowerCase().includes(searchTerm) || preset.toLowerCase().includes(searchTerm)
        ).map((preset) => ({
          key: `synth:${preset}`,
          group: tr("common.synth"),
          label: PRESET_LABELS[preset],
          detail: preset,
          dot: presetDot(preset),
          run: () => handleAddTrack(preset),
        })),
        ...vst3Instruments
          .filter((plugin) => [plugin.name, plugin.vendor].some((value) => value.toLowerCase().includes(searchTerm)))
          .map((plugin) => ({
            key: `vst3:${plugin.installation_id ?? plugin.plugin_id}`,
            group: tr("arrangement.external"),
            label: plugin.name,
            detail: plugin.vendor || "VST3",
            run: () => handleAddVst3Track(plugin),
          })),
      ]
    : [];

  const clipHints = {
    audio: withActionHints(keymap, tr("arrangement.audioHint"), "arrangement.open", "arrangement.splitAtCursor", "arrangement.splitAtPlayhead"),
    symbolic: withActionHints(keymap, tr("arrangement.noteHint"), "arrangement.open", "arrangement.splitAtCursor", "arrangement.splitAtPlayhead"),
  };
  const activeTool = arrangementTools.find((item) => item.id === tool) ?? arrangementTools[0];
  // Keep both range actions available while folding lower-priority controls.
  const toolbarWidth = paneWidth - (hasRange ? 64 : 0);
  const openTrackPicker = (x: number, y: number) => {
    const popW = Math.min(520, innerWidth - 24);
    setAddMenuPos({
      left: Math.max(12, Math.min(x, innerWidth - popW - 12)),
      top: Math.max(48, Math.min(y, innerHeight - 360)),
    });
    setAddMenuOpen(true);
  };
  const locked = { disabled: isRecording };
  const menuBeat = (e: React.MouseEvent<Element>) => Math.max(0, snapBeat(
    (e.clientX - (stickyTimelineRef.current ?? e.currentTarget).getBoundingClientRect().left) / pxPerBeat,
  ));
  const fitRange = selectedRange ?? boundsOf([...selectedIds].map(id => clipById[id]));
  const fitSignature = JSON.stringify([scope, fitRange]);
  const back = () => { fitted.current = undefined; nav.back(); };
  const fitAll = () => { fitted.current = undefined; nav.fit(false); };
  const fitSelection = () => {
    if (fitted.current === fitSignature && nav.past) return back();
    if (!fitRange) return;
    nav.fit(true, { start: fitRange.start_beat, end: fitRange.end_beat });
    fitted.current = fitSignature;
  };
  function keyboard(context?: { trackId: string; beat: number; clipId?: string }) {
    const pan=(dir:number,page=false)=>{
      const host=scrollHostRef.current;
      if(!host)return;
      if(useProjectStore.getState().isPlaying){
        followPlayheadRef.current=false;
        suspendPlayheadFollow();
      }
      const meter=meterAt(meterMap,host.scrollLeft/pxPerBeat);
      host.scrollBy({left:dir*(page?Math.max(0,host.clientWidth-headerWidth):pxPerBeat*meter.barLength)});
    };
    const panel = clipActions({
      selected: context ? new Set(context.clipId ? [context.clipId] : []) : selectedIds,
      headers: headers?.primary===selectedTrackId || selectedRange ? currentHeaders.ids : [],
      range: context ? undefined : selectedRange, context,
      select:selectIds,selectRange:selectSpan,editAudio:setAudioEditor,
      busy:!!(isDragging||isRangeDragging||projectEndDragActive||cycleDragActive||[...selectedIds].some(id=>pendingClips[id])),
      other:{
        ...toolActions(arrangementTools,tool,setTool,toggleArrangementSnap),
        "track.rename":action(()=>{ if(selectedTrackId)nav.setEdit(selectedTrackId); },!selectedTrackId && tr("shortcuts.needTrack")),
        "track.batchRename":action(()=>{
          setBatchTargets(currentHeaders.ids.length>1?currentHeaders.ids:undefined);
          nav.setBatch(true);
        },!trackIds.length),
        "navigation.zoomIn":action(()=>zoomX(pxPerBeat*1.25)),
        "navigation.zoomOut":action(()=>zoomX(pxPerBeat/1.25)),
        "navigation.panLeft":action(()=>pan(-1)),
        "navigation.panRight":action(()=>pan(1)),
        "navigation.pageLeft":action(()=>pan(-1,true)),
        "navigation.pageRight":action(()=>pan(1,true)),
        "navigation.fit":action(fitSelection,!fitRange && tr("shortcuts.needRange")),
        "navigation.song":action(fitAll),
        "navigation.back":action(back,!nav.past),
        "selection.clear":action(()=>{
          if(rangeDragRef.current?.rafId!=null)cancelAnimationFrame(rangeDragRef.current.rafId);
          rangeDragRef.current=null;setIsRangeDragging(false);
          dragRef.current=null;setIsDragging(false);setDragOverlay(null);
          selectIds([]);
        }),
      },
    });
    if (!context && !selectedRange && headers && headers.primary === selectedTrackId && headers.ids.length)
      Object.assign(panel.actions, duplicationActions(headers.ids, selectCopies));
    return panel;
  }
  const selectionActions = () => {
    const { actions } = keyboard();
    return submenu(SquareDashed, tr("context.rangeActions"), [
      [
        commandItem(ListChecks, tr("context.clipSelect"), actions, "selection.all"),
        commandItem(SquareDashed, tr("shortcuts.invert"), actions, "selection.invert"),
        commandItem(X, tr("arrangement.clearSelection"), actions, "selection.clear", {
          disabled: !selectedIds.size && !selectedRange,
        }),
      ],
      selectedRange ? [
        item(Pencil, tr("arrangement.editRange"), () => setEditRange(true), locked),
        item(Repeat, tr("context.loopRange"), () => setCycle(selectedRange), { ...locked, command: "transport.locators" }),
        commandItem(ZoomIn, tr("arrangement.fitSelection"), actions, "navigation.fit"),
        commandItem(Pin, tr("context.pin"), actions, "agent.pin"),
      ] : [],
    ]);
  };
  const cycleGroups = (beat: number): MenuGroups => {
    const clip = selectedTrackId && selectedClipId && clipsByTrackId[selectedTrackId]?.includes(selectedClipId)
      ? clipById[selectedClipId] : undefined;
    const bar = meterAt(meterMap, beat).barLength;
    const endBeat = contentEndBeat <= 1e-6 ? meterAt(meterMap, 0).barLength * 4
      : Math.max(meterAt(meterMap, 0).barLength, snapBeatToBar(meterMap, contentEndBeat, "ceil"));
    return [
      [
        item(Repeat, tr(loopEnabled ? "arrangement.loopOff" : "arrangement.loopOn"),
          () => controlTransport({ type: "set_loop", enabled: !loopEnabled, range: null }),
          { command: "transport.loop", disabled: isRecording || !displayedLoop }),
        item(ArrowRightToLine, tr("context.loopStart"), () => setCycle({ start_beat: beat,
          end_beat: displayedLoop && displayedLoop.end_beat > beat ? displayedLoop.end_beat : beat + bar }), locked),
        item(Flag, tr("context.loopEnd"), () => setCycle({ start_beat: displayedLoop && displayedLoop.start_beat < beat
          ? displayedLoop.start_beat : Math.max(0, beat - bar), end_beat: beat }), { disabled: isRecording || beat <= 0 }),
      ],
      [
        selectedRange && item(SquareDashed, tr("context.loopRange"), () => setCycle(selectedRange), { ...locked, command: "transport.locators" }),
        item(Music, tr("loop.clip"), () => clip && setCycle(extent(clip)), { disabled: isRecording || !clip }),
        item(AudioLines, tr("loop.project"), () => setCycle({ start_beat: 0, end_beat: endBeat }), locked),
      ],
      [item(Trash2, tr("loop.clear"), () => setCycle(null), { danger: true, disabled: isRecording || !displayedLoop })],
    ];
  };
  const viewActions = () => submenu(Eye, tr("arrangement.view"), [
    [
      item(Maximize, tr("arrangement.fitAll"), fitAll, { command: "navigation.song" }),
      item(ZoomIn, tr("arrangement.fitSelection"), fitSelection, { command: "navigation.fit", disabled: !fitRange }),
      item(Undo2, tr("arrangement.backViewport"), back, { command: "navigation.back", disabled: !nav.past }),
    ],
    [
      item(Layers, tr("context.toggleOverview"), () => nav.setOverview(nav.overview ? 0 : 104), { checked: !!nav.overview }),
      item(Flag, tr("arrangement.sectionMarkers"), () => setShowSections(!showSections), { checked: showSections }),
      item(Music, tr("arrangement.chordLane"), () => setShowChords(!showChords), { checked: showChords }),
    ],
    [
      item(ChevronsUpDown, tr("context.expandAll"), () => setFolded([]), { disabled: !folded.length }),
      item(ChevronsDownUp, tr("context.collapseAll"), () => setFolded(trackIds), { disabled: !trackIds.length }),
      item(RotateCcw, tr("context.height"), nav.resetHeight),
    ],
  ]);
  const selectAllTracks = () => {
    setRange(undefined);
    setAgentFocus(undefined, "range");
    const primary = selectedTrackId ?? trackIds[0];
    setChosen(undefined);
    setHeaders({ ids: trackIds, primary, anchor: primary });
    selectTrack(primary);
  };
  const hideBatch = () => { nav.setBatch(false); setBatchTargets(undefined); };
  const trackActions = (id: TrackId, ids: TrackId[], anchor: Element) => trackGroups(ids, {
    selectCopies,
    renameBatch: () => { setBatchTargets(ids.length > 1 ? ids : undefined); nav.setBatch(true); },
    routing: () => anchor.querySelector<HTMLButtonElement>("[data-routing-trigger]")?.click(),
    view: [
      item(ListChecks, tr("context.selectTracks"), selectAllTracks),
      item(folded.includes(id) ? ChevronsUpDown : ChevronsDownUp,
        tr(folded.includes(id) ? "arrangement.expandTrack" : "context.collapse"), () =>
          setFolded(old => folded.includes(id) ? old.filter(k => !ids.includes(k)) : [...new Set([...old, ...ids])])),
      item(RotateCcw, tr("context.height"), () => ids.forEach(k => nav.changeRow(k))),
    ],
    more: [ids.length === 1 && item(AudioLines, tr("context.editAutomation"), () => useProjectStore.getState().openBottomTab("automation"), { command: "automation.panel" })],
  });
  const openHeader = (e: React.MouseEvent<HTMLElement>, id: TrackId) => {
    const ids = changeSelection(id, { context: true });
    openMenu(e, trackActions(id, ids, e.currentTarget));
  };
  const openColors = (e: React.MouseEvent<HTMLElement>, id: TrackId) => {
    e.stopPropagation();
    e.preventDefault();
    if (!isRecording) openMenu(e, trackColorGroups(changeSelection(id, { context: true })));
  };
  const newTracks = (x: number, y: number): MenuGroup => [
    item(Plus, tr("context.newInstrument"), () => openTrackPicker(x, y), locked),
    item(AudioWaveform, tr("arrangement.newAudio"), () => handleAddSimpleTrack("audio"), locked),
    item(Layers, tr("arrangement.newBus"), () => handleAddSimpleTrack("bus"), locked),
  ];
  const blankMenu = (e: React.MouseEvent<HTMLElement>) => openMenu(e, [
    newTracks(e.clientX, e.clientY),
    [
      !!trackIds.length && item(ListChecks, tr("context.selectTracks"), selectAllTracks),
      !!trackIds.length && item(Pencil, tr("arrangement.batch"), () => nav.setBatch(true), { ...locked, command: "track.batchRename" }),
      organizeColors(),
    ],
    importActions(),
    [protectionItem()],
    [item(FolderOpen, tr("context.openPool"), () => setMediaPool(true)), selectionActions(), viewActions()],
  ]);
  const openChord = (x: number, y: number, beat: number, chord?: ChordEvent) => {
    setEditingChord(chord);
    setChordStart(beat);
    setChordDur(chord?.duration_beats ?? 4);
    if (chord) { setChordQuality(chord.quality); setChordRoot(chord.root_pitch_class); }
    setChordPopoverPos({ left: Math.max(12, Math.min(x, innerWidth - 260)), top: Math.max(12, Math.min(innerHeight - 230, y)) });
  };
  const markerActions = (beat: number, x: number, y: number): MenuGroup => [
    item(Flag, tr("context.sectionHere"), () => {
      setShowSections(true);
      editSection({ id: newUuid(), name: tr("arrangement.sectionName", { number: globalContext.sections.length + 1 }),
        start_beat: beat, duration_beats: 16, color: getTrackPaletteHex(globalContext.sections.length + 1, derived.polarity) }, true);
    }, locked),
    item(Music, tr("context.chordHere"), () => { setShowChords(true); openChord(x, y, beat); }, locked),
  ];
  const ends = (beat: number): MenuGroup => [
    item(Flag, tr("context.endHere"), () => executeCommand({ type: "set_project_end", project_end_beat: beat }),
      { disabled: isRecording || beat <= 0 }),
    item(RotateCcw, tr("context.autoEnd"), () => executeCommand({ type: "set_project_end", project_end_beat: null }),
      { disabled: isRecording || globalContext.project_end_beat == null }),
  ];
  const rulerMenu = (e: React.MouseEvent<HTMLElement>) => {
    const beat = menuBeat(e);
    openMenu(e, [
      [item(ArrowRightToLine, tr("context.seekHere"), () => scheduleTransportSeek(beat, true), locked),
        submenu(Repeat, tr("context.loop"), cycleGroups(beat)), selectionActions()],
      markerActions(beat, e.clientX, e.clientY), ends(beat), [viewActions()],
    ]);
  };

  return (
    <section
      ref={editorRef}
      tabIndex={0}
      className="arr-root"
      style={{"--arr-head":headerWidth+"px"} as React.CSSProperties}
      data-narrow={headerWidth<266||undefined}
      data-dragging={isDragging || isRangeDragging ? "true" : undefined}
      data-command-scope="arrangement"
    >
      <div className="arr-header tb-bar" aria-label={tr("arrangement.toolbar")}
        onContextMenu={e => openMenu(e, [
          [submenu(Plus, tr("arrangement.addTrack"), [newTracks(e.clientX, e.clientY)]), organizeColors()],
          [submenu(MousePointer2, tr("arrangement.tools"), [
            arrangementTools.map(t => item(t.icon, t.label, () => setTool(t.id), { command: `tool.${t.id}`, checked: t.id === tool })),
            toolSteps(toolActions(arrangementTools, tool, setTool, toggleArrangementSnap)),
          ]), selectionActions(), viewActions()],
        ])}>
        {/* Module 1: Track Creation & Global Lane Toggles */}
        <div className="tb-module" role="group" aria-label={tr("arrangement.tracks")}>
          <div className="popover-anchor" ref={addMenuAnchorRef}>
            <button
              type="button"
              className="tb-btn accent arr-add-track"
              title={tr("arrangement.addTrack")}
              onClick={(event) => {
                if (addMenuOpen) {
                  setAddMenuOpen(false);
                  return;
                }
                const rect = event.currentTarget.getBoundingClientRect();
                openTrackPicker(rect.left, rect.bottom + 6);
              }}
            >
              <Plus size={14} />
              <span>{tr("common.track")}</span>
            </button>

            {addMenuOpen &&
              addMenuPos &&
              createPortal(
                <div
                  data-shortcut-overlay ref={addPortalRef}
                  className="hh-select-menu glass-surface add-track-popover"
                  style={{ left: addMenuPos.left, top: addMenuPos.top }}
                  role="dialog"
                  aria-label={tr("arrangement.addTrack")}
                  onKeyDown={(event) => {
                    event.stopPropagation();
                    if (event.nativeEvent.isComposing) return;
                    if (event.key === "Escape") {
                      event.preventDefault();
                      if (addQuery) {
                        setAddQuery("");
                        setAddHighlight(0);
                      } else {
                        setAddMenuOpen(false);
                        editorRef.current?.focus({ preventScroll: true });
                      }
                      return;
                    }
                    if (!searchTerm || searchHits.length === 0) return;
                    if (event.key === "ArrowDown") {
                      event.preventDefault();
                      setAddHighlight((index) => Math.min(searchHits.length - 1, index + 1));
                    } else if (event.key === "ArrowUp") {
                      event.preventDefault();
                      setAddHighlight((index) => Math.max(0, index - 1));
                    } else if (event.key === "Enter") {
                      event.preventDefault();
                      searchHits[Math.min(addHighlight, searchHits.length - 1)]?.run();
                    }
                  }}
                >
                <div className="add-track-search">
                  <Search size={13} className="add-track-search-icon" aria-hidden />
                  <input
                    ref={addSearchRef}
                    className="add-track-search-input"
                    aria-label={tr("arrangement.search")}
                    placeholder={tr("arrangement.searchHint")}
                    value={addQuery}
                    onChange={(event) => {
                      setAddQuery(event.target.value);
                      setAddHighlight(0);
                    }}
                  />
                  {addQuery && (
                    <button
                      type="button"
                      className="icon-btn xs"
                      aria-label={tr("common.clearSearch")}
                      onClick={() => {
                        setAddQuery("");
                        setAddHighlight(0);
                        addSearchRef.current?.focus({ preventScroll: true });
                      }}
                    >
                      <X size={12} />
                    </button>
                  )}
                </div>

                {searchTerm ? (
                  <div className="add-track-search-results">
                    {searchHits.length > 0 ? (
                      searchHits.map((hit, index) => (
                        <React.Fragment key={hit.key}>
                          {hit.group !== searchHits[index - 1]?.group && (
                            <div className="hh-select-group-label">{hit.group}</div>
                          )}
                          <button
                            type="button"
                            className={`cmd-item ${index === addHighlight ? "highlighted" : ""}`}
                            onPointerMove={() => setAddHighlight(index)}
                            title={hit.key === "synth:acoustic_piano" ? withHint(keymap, "track.grandPiano", hit.label) : undefined}
                            onClick={hit.run}
                          >
                            <span className="ui-row ui-min-w-0">
                              {hit.dot && (
                                <span className="arr-dot-sm" style={{ "--dot-bg": hit.dot } as React.CSSProperties} />
                              )}
                              <span className="ui-truncate">
                                {hit.label}
                              </span>
                            </span>
                            {hit.detail && (
                              <span className="ui-fs-2xs ui-text-3 ui-shrink-0">
                                {hit.detail}
                              </span>
                            )}
                          </button>
                        </React.Fragment>
                      ))
                    ) : (
                      <div className="add-track-empty">{tr("arrangement.empty", { query: addQuery.trim() })}</div>
                    )}
                  </div>
                ) : (
                  <div className="add-track-split">
                    <nav className="add-track-nav" aria-label={tr("arrangement.type")}>
                      <button
                        type="button"
                        className="add-track-quick-btn"
                        onClick={() => handleAddSimpleTrack("audio")}
                      >
                        <span className="ui-row">
                          <AudioWaveform size={13} className="ui-text-run" />
                          <span>{tr("arrangement.newAudio")}</span>
                        </span>
                        <span className="add-track-quick-tag">{tr("arrangement.direct")}</span>
                      </button>
                      <button
                        type="button"
                        className="add-track-quick-btn"
                        onClick={() => handleAddSimpleTrack("bus")}
                      >
                        <span className="ui-row">
                          <Layers size={13} className="ui-text-ai" />
                          <span>{tr("arrangement.newBus")}</span>
                        </span>
                        <span className="add-track-quick-tag">{tr("arrangement.direct")}</span>
                      </button>
                      {onGenerateMusic && (
                        <button
                          type="button"
                          className="add-track-quick-btn"
                          title={withHint(keymap, "agent.generate", tr("arrangement.generate"))}
                          onClick={() => {
                            setAddMenuOpen(false);
                            onGenerateMusic();
                          }}
                        >
                          <span className="ui-row">
                            <AudioWaveform size={13} className="ui-text-accent" />
                            <span>{tr("arrangement.generate")}</span>
                          </span>
                          <span className="add-track-quick-tag">AI</span>
                        </button>
                      )}

                      <div className="arr-divider" />

                      <button
                        type="button"
                        className={`add-track-cat-btn ${addCategory === "vocal" ? "active" : ""}`}
                        onClick={() => setAddCategory("vocal")}
                      >
                        <span className="ui-row">
                          <AudioLines size={13} />
                          <span>{tr("common.singer")}</span>
                        </span>
                        <span className="badge mono">{vocalVoices.length}</span>
                      </button>
                      <button
                        type="button"
                        className={`add-track-cat-btn ${addCategory === "synth" ? "active" : ""}`}
                        onClick={() => setAddCategory("synth")}
                      >
                        <span className="ui-row">
                          <Music size={13} />
                          <span>{tr("common.synth")}</span>
                        </span>
                        <span className="badge mono">{ALL_PRESETS.length}</span>
                      </button>
                      <button
                        type="button"
                        className={`add-track-cat-btn ${addCategory === "vst3" ? "active" : ""}`}
                        onClick={() => setAddCategory("vst3")}
                      >
                        <span className="ui-row">
                          <Plug size={13} />
                          <span>{tr("arrangement.vst")}</span>
                        </span>
                        <span className="badge mono">{vst3Instruments.length}</span>
                      </button>
                    </nav>

                    <div className="add-track-pane">
                      <div className="add-track-pane-head">
                        <strong>
                          {addCategory === "vocal"
                            ? tr("arrangement.singers")
                            : addCategory === "synth"
                              ? tr("arrangement.native")
                              : tr("arrangement.external")}
                        </strong>
                        <div className="ui-row-tight">
                          {addCategory === "vocal" && (
                            <>
                              <button
                                type="button"
                                className="icon-btn xs"
                                title={withHint(keymap, "workspace.refreshVoices", tr("arrangement.refreshVoices"))}
                                aria-label={tr("commands.refreshVoices")}
                                disabled={isRefreshingVocalVoices}
                                onClick={() => void refreshVocalVoices()}
                              >
                                <RefreshCw size={12} className={isRefreshingVocalVoices ? "vocal-spin" : undefined} />
                              </button>
                              {onOpenPreferences && (
                                <button
                                  type="button"
                                  className="pill-btn compact"
                                  title={withHint(keymap, "workspace.voicePaths", tr("commands.voicePaths"))}
                                  onClick={() => {
                                    setAddMenuOpen(false);
                                    onOpenPreferences("vocal");
                                  }}
                                >
                                  <Settings2 size={11} />
                                  <span>{tr("arrangement.folder")}</span>
                                </button>
                              )}
                            </>
                          )}
                          {addCategory === "vst3" && (
                            <>
                              <button
                                type="button"
                                className="icon-btn compact"
                                title={withHint(keymap, "workspace.rescan", tr("arrangement.rescan"))}
                                aria-label={tr("arrangement.rescan")}
                                disabled={isScanningVst3}
                                onClick={() => void scanVst3Plugins()}
                              >
                                <RefreshCw size={12} className={isScanningVst3 ? "vocal-spin" : undefined} />
                              </button>
                              {onOpenPreferences && (
                                <button
                                  type="button"
                                  className="pill-btn compact"
                                  title={withHint(keymap, "workspace.pluginPaths", tr("commands.pluginPaths"))}
                                  onClick={() => {
                                    setAddMenuOpen(false);
                                    onOpenPreferences("vst");
                                  }}
                                >
                                  <Settings2 size={11} />
                                  <span>{tr("arrangement.folder")}</span>
                                </button>
                              )}
                            </>
                          )}
                          {addCategory === "synth" && (
                            <span className="ui-fs-2xs ui-text-3">{tr("arrangement.sounds", { count: ALL_PRESETS.length })}</span>
                          )}
                        </div>
                      </div>

                      {addCategory === "vocal" &&
                        vocalVoices.length > 0 &&
                        (availableVocalTypes.length > 0 || availableVocalLanguages.length > 1) && (
                          <div className="vocal-filter-bar" role="region" aria-label={tr("arrangement.filter")}>
                            {availableVocalTypes.length > 0 && (
                              <div className="vocal-filter-group" role="group" aria-label={tr("arrangement.voiceFilter")}>
                                <button
                                  type="button"
                                  className={`vocal-filter-chip ${vocalVoiceFilter === "" ? "active" : ""}`}
                                  aria-pressed={vocalVoiceFilter === ""}
                                  onClick={() => setVocalVoiceFilter("")}
                                >
                                  {tr("arrangement.allVoices")}
                                </button>
                                {availableVocalTypes.map((vt) => (
                                  <button
                                    key={vt}
                                    type="button"
                                    className={`vocal-filter-chip ${vocalVoiceFilter === vt ? "active" : ""}`}
                                    aria-pressed={vocalVoiceFilter === vt}
                                    onClick={() => setVocalVoiceFilter(vocalVoiceFilter === vt ? "" : vt)}
                                  >
                                    {VOCAL_TYPE_LABELS[vt]}
                                  </button>
                                ))}
                              </div>
                            )}
                            {availableVocalLanguages.length > 1 && (
                              <div className="vocal-filter-group" role="group" aria-label={tr("arrangement.languageFilter")}>
                                <button
                                  type="button"
                                  className={`vocal-filter-chip mono ${vocalLangFilter === "" ? "active" : ""}`}
                                  aria-pressed={vocalLangFilter === ""}
                                  onClick={() => setVocalLangFilter("")}
                                >
                                  {tr("common.all")}
                                </button>
                                {availableVocalLanguages.map((code) => (
                                  <button
                                    key={code}
                                    type="button"
                                    className={`vocal-filter-chip mono ${vocalLangFilter === code ? "active" : ""}`}
                                    aria-pressed={vocalLangFilter === code}
                                    onClick={() => setVocalLangFilter(vocalLangFilter === code ? "" : code)}
                                  >
                                    {formatVocalLangCode(code)}
                                  </button>
                                ))}
                              </div>
                            )}
                          </div>
                        )}

                      <div className="add-track-list">
                        {addCategory === "vocal" &&
                          (vocalVoices.length > 0 ? (
                            filteredVocalVoices.length > 0 ? (
                              filteredVocalVoices.map((singer) => {
                                const langs = orderedVocalLanguages(singer);
                                const visibleLangs = langs.slice(0, 3);
                                const overflowCount = langs.length - visibleLangs.length;
                                const dictSummary = singer.languages
                                  .map(
                                    (item) =>
                                      `${formatVocalLangCode(item.code)}${item.has_dictionary ? "" : tr("arrangement.phonemes")}`
                                  )
                                  .join(" / ");
                                const tooltip = [
                                  singer.name,
                                  singer.voice_type ? VOCAL_TYPE_LABELS[singer.voice_type] : null,
                                  tr("arrangement.languages", { languages: dictSummary || langs.map(formatVocalLangCode).join(" / ") }),
                                ]
                                  .filter(Boolean)
                                  .join(" · ");
                                return (
                                  <button
                                    key={singer.voice.voice_id}
                                    type="button"
                                    className="cmd-item"
                                    title={tooltip}
                                    onClick={() => handleAddVocalTrack(singer)}
                                  >
                                    <span className="ui-truncate">{singer.name}</span>
                                    <span className="vocal-row-tags">
                                      {singer.voice_type && (
                                        <span className="vocal-type-chip">
                                          {VOCAL_TYPE_SHORT[singer.voice_type]}
                                        </span>
                                      )}
                                      {visibleLangs.map((code) => (
                                        <span
                                          key={code}
                                          className={`mono vocal-lang-chip ${code === singer.voice.language ? "primary" : ""}`}
                                        >
                                          {formatVocalLangCode(code)}
                                        </span>
                                      ))}
                                      {overflowCount > 0 && (
                                        <span className="mono vocal-lang-more">+{overflowCount}</span>
                                      )}
                                    </span>
                                  </button>
                                );
                              })
                            ) : (
                              <div className="add-track-empty">
                                <span>{tr("arrangement.noSinger")}</span>
                                <button
                                  type="button"
                                  className="pill-btn compact"
                                  onClick={() => {
                                    setVocalVoiceFilter("");
                                    setVocalLangFilter("");
                                  }}
                                >
                                  {tr("arrangement.resetFilters")}
                                </button>
                              </div>
                            )
                          ) : (
                            <div className="add-track-empty">
                              <span>{vocalVoicesError ?? tr("arrangement.emptyVoices")}</span>
                              {onOpenPreferences && (
                                <button
                                  type="button"
                                  className="pill-btn compact"
                                  title={withHint(keymap, "workspace.voicePaths", tr("commands.voicePaths"))}
                                  onClick={() => {
                                    setAddMenuOpen(false);
                                    onOpenPreferences("vocal");
                                  }}
                                >
                                  {tr("arrangement.voicePaths")}
                                </button>
                              )}
                            </div>
                          ))}

                        {addCategory === "synth" &&
                          ALL_PRESETS.map((preset) => (
                            <button
                              key={preset}
                              type="button"
                              className="cmd-item"
                              title={preset === "acoustic_piano" ? withHint(keymap, "track.grandPiano", PRESET_LABELS[preset]) : undefined}
                              onClick={() => handleAddTrack(preset)}
                            >
                              <span>{PRESET_LABELS[preset]}</span>
                              <span className="arr-dot-sm" style={{ "--dot-bg": presetDot(preset) } as React.CSSProperties} />
                            </button>
                          ))}

                        {addCategory === "vst3" &&
                          (vst3Instruments.length > 0 ? (
                            vst3Instruments.map((plugin) => (
                              <button
                                key={plugin.installation_id ?? plugin.plugin_id}
                                type="button"
                                className="cmd-item"
                                title={plugin.vendor ? `${plugin.name} — ${plugin.vendor}` : plugin.name}
                                onClick={() => handleAddVst3Track(plugin)}
                              >
                                <span className="ui-truncate">
                                  {plugin.name}
                                </span>
                                {plugin.vendor && (
                                  <span className="arr-vendor-tag">
                                    {plugin.vendor}
                                  </span>
                                )}
                              </button>
                            ))
                          ) : (
                            <div className="add-track-empty">
                              <span>
                                {isScanningVst3
                                  ? tr("arrangement.scanningPlugins")
                                  : tr("arrangement.emptyPlugins")}
                              </span>
                              <div className="ui-row-tight">
                                <button
                                  type="button"
                                  className="pill-btn compact"
                                  title={withHint(keymap, "workspace.rescan", tr("arrangement.rescan"))}
                                  disabled={isScanningVst3}
                                  onClick={() => void scanVst3Plugins()}
                                >
                                  {isScanningVst3 ? tr("arrangement.scanning") : tr("arrangement.scan")}
                                </button>
                                {onOpenPreferences && (
                                  <button
                                    type="button"
                                    className="pill-btn compact"
                                    title={withHint(keymap, "workspace.pluginPaths", tr("commands.pluginPaths"))}
                                    onClick={() => {
                                      setAddMenuOpen(false);
                                      onOpenPreferences("vst");
                                    }}
                                  >
                                    {tr("arrangement.paths")}
                                  </button>
                                )}
                              </div>
                            </div>
                          ))}
                      </div>
                    </div>
                  </div>
                )}
                </div>,
                document.body
              )}
          </div>

          <ArrangementFold collapsed={toolbarWidth < 920} icon={Layers} label={tr("arrangement.globalTracks")}>
            <ToolbarGroup label={tr("arrangement.globalTracks")}>
              <button
                type="button"
                className={`tb-seg-btn ${showSections ? "active" : ""}`}
                aria-pressed={showSections}
                onClick={() => setShowSections(!showSections)}
              >
                {tr("common.section")}
              </button>
              <button
                type="button"
                className={`tb-seg-btn ${showChords ? "active-ai" : ""}`}
                aria-pressed={showChords}
                onClick={() => {
                  setShowChords(!showChords);
                  setChordPopoverPos(null);
                }}
              >
                {tr("common.chord")}
              </button>
            </ToolbarGroup>
          </ArrangementFold>
        </div>

        <span className="tb-sep" />

        {/* Module 2: Pointer & Edit Tools */}
        <div className="tb-module arrangement-tools" role="group" aria-label={tr("arrangement.tools")}>
          <ArrangementFold collapsed={toolbarWidth < 670} icon={activeTool.icon} label={tr("arrangement.tools")}>
            <ToolbarGroup label={tr("arrangement.tools")}>
              {arrangementTools.map(({ id, label, icon: Icon }) => {
                const command = hintCommand(keymap, `tool.${id}`);
                return (
                  <button
                    key={id}
                    type="button"
                    className={`tb-seg-btn icon-only ${tool === id ? "active" : ""}`}
                    aria-label={label}
                    title={withHint(keymap, command, label)}
                    data-active={tool === id}
                    aria-pressed={tool === id}
                    onClick={(event) => {
                      event.currentTarget.closest<HTMLElement>(".arr-fold-panel")?.hidePopover();
                      setTool(id);
                      if (event.detail > 0) editorRef.current?.focus({ preventScroll: true });
                    }}
                  >
                    <Icon size={14} />
                  </button>
                );
              })}
            </ToolbarGroup>
          </ArrangementFold>
          {hasRange && (
            <div className="ui-row-tight">
              <button
                type="button"
                className="tb-btn accent arr-edit-range"
                title={tr("arrangement.editRange")}
                aria-label={tr("arrangement.editRange")}
                onClick={() => setEditRange(true)}
              >
                <Scissors size={14} />
                <span>{tr("arrangement.editRange")}</span>
              </button>
              <button
                type="button"
                className="tb-icon-btn"
                title={withHint(keymap, "selection.clear", tr("arrangement.clearSelection"))}
                aria-label={tr("arrangement.clearSelection")}
                onClick={() => {
                  setRange(undefined);
                  setAgentFocus(undefined, "range");
                }}
              >
                <X size={14} />
              </button>
            </div>
          )}
        </div>

        <span className="tb-sep" />

        <button
          type="button"
          className="tb-btn ghost arr-media"
          title={tr("arrangement.pool")}
          aria-label={tr("common.audioMedia")}
          onClick={() => setMediaPool(true)}
        >
          <AudioLines size={14} />
          <span>{tr("common.audioMedia")}</span>
        </button>

        <span className="tb-spacer" />

        <TimelineControlGroup
          scope="arrangement"
          zoom={pxPerBeat}
          minZoom={minZoom}
          maxZoom={MAX_ZOOM}
          onZoomChange={zoomX}
          navigation={{
            foldZoom: toolbarWidth < 820,
            foldRuler: toolbarWidth < 550,
            controls:<>
              <Select label={tr("arrangement.view")} value={tr("arrangement.view")} variant="compact" className="arr-view-menu" searchable={false}
                options={[
                  {label:nav.overview?tr("arrangement.hideOverview"):tr("arrangement.showOverview"),value:"map"},
                  {label:tr("arrangement.fitAll"),value:"fit",description:hint(keymap,"navigation.song")},
                  ...(fitRange?[{label:tr("arrangement.fitSelection"),value:"selection",description:hint(keymap,"navigation.fit")}]:[]),
                  ...(nav.past?[{label:tr("arrangement.backViewport"),value:"back",description:hint(keymap,"navigation.back")}]:[]),
                ]}
                onChange={v=>{
                  if(v==="map")nav.setOverview(nav.overview?0:104);
                  else if(v==="back")back();
                  else if(v==="selection")fitSelection();
                  else fitAll();
                }}/>
              <div className="arr-view-controls">
              <button className={"tb-seg-btn"+(nav.overview?" active":"")} onClick={()=>nav.setOverview(nav.overview?0:104)} title={tr("dock.overview")}>{tr("arrangement.overview")}</button>
              <button className="tb-seg-btn" onClick={fitAll} title={withHint(keymap,"navigation.song",tr("arrangement.fitAll"))}>{tr("arrangement.all")}</button>
              <button className="tb-seg-btn" onClick={fitSelection} title={withHint(keymap,"navigation.fit",tr("arrangement.fitSelection"))} disabled={!fitRange}>{tr("arrangement.selection")}</button>
              <button className="tb-seg-btn" disabled={!nav.past} onClick={back} title={withHint(keymap,"navigation.back",tr("arrangement.backViewport"))}>{tr("arrangement.back")}</button>
              </div>
            </>,
            height:nav.height,onHeight:nav.zoomY,resetY:nav.resetHeight,
            resetX:()=>zoomX(settingsSnapshot?.settings.preferences.default_arrangement_zoom??24,undefined,true),
          }}
          zoomAriaLabel={tr("arrangement.zoom")}
        />
      </div>

      {/* Scrollable Arrangement Area */}
      <div
        ref={scrollHostRef}
        onScroll={(event) => {
          const nextLeft = event.currentTarget.scrollLeft;
          if (instance && !useProjectStore.getState().isPlaying) {
            scheduleProjectView(instance, { scroll_beat: nextLeft / pxPerBeat, scroll_y: event.currentTarget.scrollTop });
          }
          const delta = Math.abs(nextLeft - horizontalScroll.current);
          horizontalScroll.current = nextLeft;
          const nextWindow = Math.floor(nextLeft / rulerOverscan) * rulerOverscan;
          // A scrollbar jump or playback page turn can skip the entire painted margin.
          if (nextLeft < windowX - PREVIEW_MARGIN || nextLeft > windowX + rulerOverscan + PREVIEW_MARGIN) {
            flushSync(() => setWindowX(nextWindow));
          } else {
            setWindowX(nextWindow);
          }
          if (
            delta > 1 &&
            performance.now() > programmaticScrollUntilRef.current &&
            useProjectStore.getState().isPlaying &&
            followPlayheadRef.current
          ) {
            followPlayheadRef.current = false;
            suspendPlayheadFollow();
          }
        }}
        onWheel={(event) => {
          if (
            (Math.abs(event.deltaX) > 2 || (event.shiftKey && Math.abs(event.deltaY) > 2)) &&
            useProjectStore.getState().isPlaying &&
            followPlayheadRef.current
          ) {
            followPlayheadRef.current = false;
            suspendPlayheadFollow();
          }
        }}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          if (!(event.target as HTMLElement).closest("button,input,select")) {
            scrollHostRef.current?.closest<HTMLElement>("section")?.focus({ preventScroll: true });
          }
        }}
        onContextMenu={blankMenu}
        className="arr-scroll"
        data-testid="arrangement-scroll"
      >
        <div
          className="arr-canvas-stage"
          style={{
            width: headerWidth + timelineWidth,
            "--arr-viewport-width": headerWidth + visibleWidth + "px",
          } as React.CSSProperties}
        >
          {/* Sticky Top Ruler, Sections & Chords */}
          <div className="arr-sticky-top">
            <div className="arr-corner">
              <div className="ux-divider" title={tr("arrangement.resizeHeader")} onPointerDown={e=>resize(e,"x",headerWidth,nav.changeWidth)} onDoubleClick={()=>nav.changeWidth(296)} />

              <div className={`arr-global-label ruler-label ${dualRuler ? "dual" : ""}`}>
                <span>{tr("arrangement.ruler", { unit: RULER_UNIT_SHORT_LABELS[rulerUnit] })}</span>
              <button className="ux-batch" title={withHint(keymap, "track.batchRename", tr("arrangement.batch"))} onClick={()=>nav.setBatch(true)}>{tr("arrangement.number")}</button>
                <span className="mono arr-ruler-meta">
                  {rulerUnit === "timecode"
                    ? `${timecodeFps}fps`
                    : rulerUnit === "samples"
                      ? `${((globalContext.sample_rate || daemonSampleRate) / 1000).toFixed(1)}k`
                      : `${meterAt(meterMap, 0).numerator}/${meterAt(meterMap, 0).denominator}`}
                </span>
              </div>

              {showSections && (
                <div className="arr-global-label sections-label">
                  <span>{tr("arrangement.sectionMarkers")}</span>
                  <button
                    type="button"
                    title={tr("arrangement.addSection")}
                    className="ui-text-accent ui-fw-semi"
                    onClick={() => {
                      const startBeat = (globalContext.sections.at(-1)?.start_beat ?? -16) + 16;
                      void executeCommand({
                        type: "upsert_section",
                        section: {
                          id: newUuid(),
                          name: tr("arrangement.sectionName", { number: globalContext.sections.length + 1 }),
                          start_beat: Math.max(0, startBeat),
                          duration_beats: 16,
                          color: getTrackPaletteHex(5, derived.polarity),
                        },
                      });
                    }}
                  >
                    {tr("arrangement.section")}
                  </button>
                </div>
              )}

              {showChords && (
                <div className="arr-global-label chords-label ui-text-ai">
                  <span>{tr("arrangement.chordLane")}</span>
                  <button
                    type="button"
                    title={tr("arrangement.addChord")}
                    className="ui-text-ai ui-fw-semi"
                    onClick={(event) => {
                      event.stopPropagation();
                      if (chordPopoverPos) {
                        setChordPopoverPos(null);
                        return;
                      }
                      const nextStart = globalContext.chord_track.reduce((acc, c) => Math.max(acc, c.start_beat + c.duration_beats), 0);
                      const rect = event.currentTarget.getBoundingClientRect();
                      openChord(rect.left, rect.bottom + 6, nextStart);
                    }}
                  >
                    {tr("arrangement.chord")}
                  </button>
                </div>
              )}
            </div>

            <div
              ref={stickyTimelineRef}
              className="arr-sticky-timeline ui-shrink-0"
              style={{ width: timelineWidth }}
            >
              <div
                className={`arr-global-lane ruler ${dualRuler ? "dual" : ""}`}
                onContextMenu={rulerMenu}
                title={withActionHints(keymap, tr("arrangement.positionHint", { key: optionKey }), "navigation.panLeft", "navigation.panRight", "navigation.pageLeft", "navigation.pageRight")}
                onPointerDown={(e) => {
                  if (e.button !== 0) return;
                  const rect = e.currentTarget.getBoundingClientRect();
                  e.currentTarget.setPointerCapture(e.pointerId);
                  const rawBeat = Math.max(0, (e.clientX - rect.left) / pxPerBeat);
                  const beat = snapBeat(rawBeat, e.altKey);
                  rulerScrubRef.current = { active: true, rectLeft: rect.left, lastBeat: beat };
                  scheduleTransportSeek(beat, true);
                  const activeClipIds = selectedTrackId ? clipsByTrackId[selectedTrackId] ?? [] : [];
                  const coveringClip = activeClipIds
                    .map((id) => clipById[id])
                    .find((c) => c && beat >= c.start_beat && beat <= c.start_beat + c.duration_beats);
                  if (!selectedIds.size && selectedTrackId && coveringClip) selectClip(selectedTrackId, coveringClip.id, false);
                  focusTimelineBeat(beat, "arrangement");
                }}
                onPointerMove={(e) => {
                  if (!rulerScrubRef.current.active || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
                  const rawBeat = Math.max(0, (e.clientX - rulerScrubRef.current.rectLeft) / pxPerBeat);
                  const beat = snapBeat(rawBeat, e.altKey);
                  if (beat === rulerScrubRef.current.lastBeat) return;
                  rulerScrubRef.current.lastBeat = beat;
                  scheduleTransportSeek(beat, false);
                  focusTimelineBeat(beat, "arrangement");
                }}
                onPointerUp={(e) => {
                  rulerScrubRef.current.active = false;
                  if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                    e.currentTarget.releasePointerCapture(e.pointerId);
                  }
                }}
                onPointerCancel={() => {
                  rulerScrubRef.current.active = false;
                }}
              >
                <div
                  className="arr-cycle-strip"
                  title={tr("arrangement.loopHint")}
                  onPointerDown={(e) => {
                    if (e.button !== 0 || isRecording) return;
                    e.stopPropagation();
                    e.preventDefault();
                    const stripRect = e.currentTarget.getBoundingClientRect();
                    const minSpan = Math.max(0.25, minimumSpanBeats(snapConfig, timelineCtx, 0));
                    const raw = (e.clientX - stripRect.left) / pxPerBeat;
                    const anchor = Math.max(0, snapBeat(raw, e.altKey));
                    const preview = { start_beat: anchor, end_beat: anchor + minSpan };
                    cycleDragRef.current = {
                      mode: "create",
                      startX: e.clientX,
                      origStart: anchor,
                      origEnd: anchor + minSpan,
                      stripLeft: stripRect.left,
                      moved: false,
                      preview,
                    };
                    setCyclePreview(preview);
                    setCycleDragActive(true);
                  }}
                  onContextMenu={e => openMenu(e, cycleGroups(menuBeat(e)))}
                >
                  {displayedLoop && (
                    <div
                      className="arr-cycle-bar"
                      data-active={loopEnabled}
                      title={withHint(keymap, "transport.loop", tr("arrangement.loopRange", { range: formatRangeLabel(displayedLoop.start_beat, displayedLoop.end_beat, rulerUnit, timelineCtx) }))}
                      style={{
                        left: displayedLoop.start_beat * pxPerBeat,
                        width: Math.max(8, (displayedLoop.end_beat - displayedLoop.start_beat) * pxPerBeat),
                      }}
                      onPointerDown={(e) => {
                        if (e.button !== 0 || isRecording) return;
                        e.stopPropagation();
                        e.preventDefault();
                        const stripLeft = e.currentTarget.parentElement?.getBoundingClientRect().left ?? 0;
                        cycleDragRef.current = {
                          mode: "move",
                          startX: e.clientX,
                          origStart: displayedLoop.start_beat,
                          origEnd: displayedLoop.end_beat,
                          stripLeft,
                          moved: false,
                          preview: displayedLoop,
                        };
                        setCyclePreview(displayedLoop);
                        setCycleDragActive(true);
                      }}
                    >
                      <div
                        className="arr-cycle-handle left"
                        onPointerDown={(e) => {
                          if (e.button !== 0 || isRecording) return;
                          e.stopPropagation();
                          e.preventDefault();
                          const stripLeft =
                            e.currentTarget.parentElement?.parentElement?.getBoundingClientRect().left ?? 0;
                          cycleDragRef.current = {
                            mode: "resize-start",
                            startX: e.clientX,
                            origStart: displayedLoop.start_beat,
                            origEnd: displayedLoop.end_beat,
                            stripLeft,
                            moved: true,
                            preview: displayedLoop,
                          };
                          setCyclePreview(displayedLoop);
                          setCycleDragActive(true);
                        }}
                      />
                      {(displayedLoop.end_beat - displayedLoop.start_beat) * pxPerBeat >= 48 && (
                        <span className="mono arr-cycle-label">
                          {formatRangeLabel(displayedLoop.start_beat, displayedLoop.end_beat, rulerUnit, timelineCtx)}
                        </span>
                      )}
                      {cycleDragActive && cyclePreview && (
                        <div className="arr-cycle-tooltip mono">
                          {formatRangeLabel(cyclePreview.start_beat, cyclePreview.end_beat, rulerUnit, timelineCtx)} ·{" "}
                          {formatSpanDuration(cyclePreview.start_beat, cyclePreview.end_beat, rulerUnit, timelineCtx)}
                        </div>
                      )}
                      <div
                        className="arr-cycle-handle right"
                        onPointerDown={(e) => {
                          if (e.button !== 0 || isRecording) return;
                          e.stopPropagation();
                          e.preventDefault();
                          const stripLeft =
                            e.currentTarget.parentElement?.parentElement?.getBoundingClientRect().left ?? 0;
                          cycleDragRef.current = {
                            mode: "resize-end",
                            startX: e.clientX,
                            origStart: displayedLoop.start_beat,
                            origEnd: displayedLoop.end_beat,
                            stripLeft,
                            moved: true,
                            preview: displayedLoop,
                          };
                          setCyclePreview(displayedLoop);
                          setCycleDragActive(true);
                        }}
                      />
                    </div>
                  )}
                </div>

                <div
                  className="arr-project-end-marker"
                  data-custom={globalContext.project_end_beat != null || projectEndPreview != null}
                  style={{ left: displayedProjectEndBeat * pxPerBeat }}
                  title={
                    globalContext.project_end_beat != null
                      ? tr("arrangement.end", { position: formatPosition(displayedProjectEndBeat, rulerUnit, timelineCtx) })
                      : tr("arrangement.autoEnd", { position: formatPosition(displayedProjectEndBeat, rulerUnit, timelineCtx) })
                  }
                  onPointerDown={(e) => {
                    if (e.button !== 0 || isRecording) return;
                    e.stopPropagation();
                    e.preventDefault();
                    const rulerLeft = e.currentTarget.parentElement?.getBoundingClientRect().left ?? 0;
                    projectEndDragRef.current = {
                      startX: e.clientX,
                      rulerLeft,
                      previewBeat: displayedProjectEndBeat,
                      moved: false,
                    };
                    setProjectEndPreview(displayedProjectEndBeat);
                    setProjectEndDragActive(true);
                  }}
                  onDoubleClick={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (!isRecording && globalContext.project_end_beat != null) {
                      void executeCommand({ type: "set_project_end", project_end_beat: null });
                    }
                  }}
                  onContextMenu={e => openMenu(e, [ends(displayedProjectEndBeat)])}
                />

                <div className="arr-ruler-ticks">
                  {rulerData.ticks.map((tick, i) => (
                    <div
                      key={`${tick.tier}:${tick.beat}:${i}`}
                      className="arr-ruler-tick"
                      data-tier={tick.tier}
                      style={{ left: tick.beat * pxPerBeat }}
                    >
                      {tick.label && <span className="mono arr-ruler-label">{tick.label}</span>}
                    </div>
                  ))}
                  {secondaryRulerData && (
                    <div className="arr-dual-ruler" aria-hidden="true">
                      {secondaryRulerData.ticks
                        .filter((t) => t.label)
                        .map((tick, i) => (
                          <span
                            key={`sec:${tick.beat}:${i}`}
                            className="mono arr-dual-ruler-label"
                            style={{ left: tick.beat * pxPerBeat }}
                          >
                            {tick.label}
                          </span>
                        ))}
                    </div>
                  )}
                </div>
              </div>

              {showSections && (
                <div className="arr-global-lane sections" onContextMenu={rulerMenu}>
                  {globalContext.sections.map((sec, secIdx) => {
                    if(sec.start_beat+sec.duration_beats<firstVisibleBeat||sec.start_beat>lastVisibleBeat)return null;
                    const secTokens = derived.trackTokensFor(sec.color, secIdx + 1, true);
                    return (
                      <div
                        key={sec.id}
                        className="section-tag"
                        title={sec.name+tr("arrangement.sectionHint")}
                        style={{
                          left: sec.start_beat * pxPerBeat,
                          width: sec.duration_beats * pxPerBeat,
                          "--sec-fg": secTokens.titleFg,
                          "--sec-border": secTokens.glassBorder,
                          "--sec-bg": secTokens.glassBg,
                        } as React.CSSProperties}
                        onClick={(event) => {
                          event.stopPropagation();
                          setAgentFocus({
                            kind: "section",
                            id: sec.id,
                            label: sec.name,
                            start_beat: sec.start_beat,
                            end_beat: sec.start_beat + sec.duration_beats,
                          });
                        }}
                        onContextMenu={e => openMenu(e, markerGroups(sec, selectSpan, () => editSection(sec)))}
                      >
                        {sec.duration_beats*pxPerBeat>=32 && sec.name}
                      </div>
                    );
                  })}
                </div>
              )}

              {showChords && (
                <div className="arr-global-lane chords" onContextMenu={rulerMenu}>
                  {globalContext.chord_track.map((ch) => ch.start_beat<=lastVisibleBeat && ch.start_beat+ch.duration_beats>=firstVisibleBeat && (
                    <div
                      key={ch.id}
                      className="chord-tag"
                      onClick={() =>
                        setAgentFocus({
                          kind: "chord",
                          id: ch.id,
                          label: ch.label,
                          start_beat: ch.start_beat,
                          end_beat: ch.start_beat + ch.duration_beats,
                        })
                      }
                      onContextMenu={e => openMenu(e, markerGroups(ch, selectSpan,
                        () => openChord(e.clientX, e.clientY, ch.start_beat, ch)))}
                      title={ch.label+tr("arrangement.chordHint")}
                      style={{
                        left: ch.start_beat * pxPerBeat,
                        width: ch.duration_beats * pxPerBeat,
                      }}
                    >
                      {ch.duration_beats*pxPerBeat>=20 && ch.label}
                    </div>
                  ))}
                </div>
              )}

              <div ref={stickyPlayheadRef} className="playhead-needle playhead-sticky-head">
                <div
                  onContextMenu={rulerMenu}
                  className="playhead-cap"
                  title={tr("arrangement.playheadHint", { key: optionKey })}
                  onPointerDown={(e) => {
                    if (e.button !== 0) return;
                    e.stopPropagation();
                    e.preventDefault();
                    const rectLeft = stickyTimelineRef.current?.getBoundingClientRect().left ?? 0;
                    e.currentTarget.setPointerCapture(e.pointerId);
                    playheadCapDragRef.current = { active: true, rectLeft, lastBeat: Number.NaN };
                  }}
                  onPointerMove={(e) => {
                    if (!playheadCapDragRef.current.active || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
                    const rawBeat = Math.max(0, (e.clientX - playheadCapDragRef.current.rectLeft) / pxPerBeat);
                    const beat = snapBeat(rawBeat, e.altKey);
                    if (beat === playheadCapDragRef.current.lastBeat) return;
                    playheadCapDragRef.current.lastBeat = beat;
                    scheduleTransportSeek(beat, false);
                    focusTimelineBeat(beat, "arrangement");
                  }}
                  onPointerUp={(e) => {
                    playheadCapDragRef.current.active = false;
                    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                      e.currentTarget.releasePointerCapture(e.pointerId);
                    }
                  }}
                  onPointerCancel={() => {
                    playheadCapDragRef.current.active = false;
                  }}
                />
              </div>
            </div>
          </div>

          {/* Unified Track Rows & Playhead */}
          <div className="arr-canvas-stage">
            <div className="arr-grid-layer" style={{ width: timelineWidth }}>
              {rulerData.ticks.map((tick, i) => (
                <div
                  key={`grid:${tick.tier}:${tick.beat}:${i}`}
                  className="arr-grid-line"
                  data-tier={tick.tier}
                  style={{ left: tick.beat * pxPerBeat }}
                />
              ))}
              {loopEnabled && displayedLoop && (
                <div
                  className="arr-loop-band"
                  style={{
                    left: displayedLoop.start_beat * pxPerBeat,
                    width: Math.max(0, (displayedLoop.end_beat - displayedLoop.start_beat) * pxPerBeat),
                  }}
                />
              )}
              <div
                className="arr-past-end-shade"
                style={{ left: displayedProjectEndBeat * pxPerBeat }}
              />
              {range && (
                <div
                  className="arrangement-range"
                  style={{ left: Math.min(range.start, range.end) * pxPerBeat, width: Math.abs(range.end - range.start) * pxPerBeat }}
                />
              )}
              <div ref={playheadRef} className="playhead-needle playhead-body" />
            </div>

            {trackIds.map((trackId, idx) => {
              const track = trackMetaById[trackId];
              if (!track) return null;
              const offscreen=idx<nav.visible[0] || idx>=nav.visible[1];
              if(offscreen && nav.edit!==track.id && !takeGroups?.some(g=>g.track_id===track.id))
                return <div key={trackId} style={{height:nav.trackHeight(trackId)}} ref={el=>{rowRefs.current[trackId]=el}}/>;
              const trackClipIds = clipsByTrackId[trackId] ?? [];
              const trackDsp = dspByTrackId[trackId] ?? [];
              const baseClips = trackClipIds.map((cid) => clipById[cid]).filter(Boolean);
              const renderedClips: Clip[] = [];
              for (const base of baseClips) {
                const pending = pendingClips[base.id];
                if (pending && pending.targetTrackId !== trackId) continue;
                const effective = pending && pending.targetTrackId === trackId ? pending.clip : base;
                if (dragOverlay && dragOverlay.clipId === effective.id && dragOverlay.previewTrack !== trackId) {
                  continue;
                }
                renderedClips.push(effective);
              }
              for (const pending of Object.values(pendingClips)) {
                if (pending.targetTrackId === trackId && !trackClipIds.includes(pending.clip.id)) {
                  if (!dragOverlay || dragOverlay.clipId !== pending.clip.id || dragOverlay.previewTrack === trackId) {
                    renderedClips.push(pending.clip);
                  }
                }
              }
              if (dragOverlay && dragOverlay.previewTrack === trackId && !renderedClips.some((c) => c.id === dragOverlay.clipId)) {
                renderedClips.push(dragOverlay.clip);
              }

              const selected = track.id === selectedTrackId;
              const isBus = track.kind === "bus";
              const isAudio = track.kind === "audio";
              const groups = takeGroups?.filter((group) => group.track_id === track.id);
              const pitchLayout = trackPitchLayout(
                groups?.length ? renderedClips.concat(groups.flatMap((group) => group.takes)) : renderedClips,
                track.source.type === "native_synth" && isDrumPreset(track.source.preset),
              );
              const trackTokens = derived.trackTokensFor(track.color, idx, !!track.color_mode);
              const vst3Source = track.source.type === "external_vst3" ? track.source : null;
              const matchingVst3 = vst3Source
                ? vst3Plugins.find(
                    (plugin) =>
                      plugin.is_instrument &&
                      plugin.installation_id === vst3Source.installation_id &&
                      (vst3Source.class_id ? plugin.class_id === vst3Source.class_id : plugin.plugin_id === vst3Source.plugin_id)
                  )
                : undefined;
              const vst3Choice = matchingVst3?.installation_id ?? vst3Source?.plugin_id;

              return (
                <React.Fragment key={track.id}>
                <div
                  className="arr-track-row"
                  data-track-row={track.id}
                  style={{height:nav.trackHeight(track.id)}}
                  data-density={nav.trackHeight(track.id)<44?"mini":nav.trackHeight(track.id)<81?"small":"full"}
                  data-activity={nav.follow!=="off"&&nav.activity?.targets.some(x=>x.track===track.id)?nav.activity.state:undefined}
                  data-folded={folded.includes(track.id)}
                  ref={(el) => {
                    rowRefs.current[track.id] = el;
                  }}
                >
                  {/* Sticky Inline Card Track Header */}
                  <div
                    data-multi={currentHeaders.ids.length > 1 && currentHeaders.ids.includes(track.id) || undefined}
                    onClick={e => {
                      if(!(e.target as Element).closest("input,button,select,textarea,[role=button]"))editorRef.current?.focus({preventScroll:true});
                      setRange(undefined);
                      setAgentFocus(undefined, "range");
                      changeSelection(track.id,{toggle:platform==="macos"?e.metaKey:e.ctrlKey,range:e.shiftKey});
                    }}
                    onContextMenu={e => openHeader(e, track.id)}
                    className={`arr-track-head ${selected ? "selected" : ""}`}
                    data-kind={track.kind}
                  >
                    <div className="ux-divider" onPointerDown={e=>resize(e,"x",headerWidth,nav.changeWidth)} onDoubleClick={()=>nav.changeWidth(296)} />
                    <div className="ux-divider y" title={tr("arrangement.resizeTrack")} onPointerDown={e=>resize(e,"y",nav.trackHeight(track.id),n=>nav.changeRow(track.id,n))} onDoubleClick={()=>nav.changeRow(track.id)}/>
                    <div className="track-head-card">
                      <div className="track-head-card-row">
                        <div className="track-head-main">
                          {/* Row 1: Dot + Index + Title + M/S/Secondary */}
                          <div className="track-head-top">
                            <div className="track-head-identity">
                              <button type="button"
                                title={tr("context.color")}
                                aria-label={tr("context.color") + " · " + track.name}
                                onClick={e => openColors(e, track.id)}
                                onContextMenu={e => openColors(e, track.id)}
                                disabled={isRecording}
                                className="track-dot"
                                style={{
                                  "--track-dot-color": trackTokens.dot,
                                  "--track-dot-glow": trackTokens.dotGlow,
                                } as React.CSSProperties}
                              />
                              <button className="track-head-index" title={folded.includes(track.id) ? tr("arrangement.expandTrack") : tr("storage.collapsed")}
                                aria-expanded={!folded.includes(track.id)}
                                onClick={(event) => {
                                  event.stopPropagation();
                                  setFolded((ids) => ids.includes(track.id) ? ids.filter((id) => id !== track.id) : [...ids, track.id]);
                                }}>{folded.includes(track.id) ? "▸" : String(idx + 1).padStart(2, "0")}</button>
                              {nav.edit===track.id?<input className="ux-title-edit" aria-label={tr("arrangement.trackName")} defaultValue={track.name} autoFocus
                                onFocus={e=>e.target.select()} onClick={e=>e.stopPropagation()}
                                onKeyDown={e=>{
                                  e.stopPropagation();
                                  if(e.nativeEvent.isComposing || e.keyCode === 229)return;
                                  if (e.key === "Enter" || e.key === "Escape") {
                                    e.preventDefault();
                                    if (e.key === "Escape") e.currentTarget.value = track.name;
                                    editorRef.current?.focus({ preventScroll: true });
                                  }
                                }}
                                onBlur={e=>{
                                  const name=e.target.value.trim();nav.setEdit(undefined);
                                  const state = useProjectStore.getState();
                                  if (!name || name === track.name) return;
                                  if (!state.projectVersion || nav.editVersion !== versionKey(state) || state.recording.recording) {
                                    useProjectStore.setState({errorMessage:tr("shortcuts.renameStale")});
                                    return;
                                  }
                                  void executeCommand({type:"update_track_meta",track_id:track.id,name,color:null}, state.projectVersion);
                                }}/>:
                                <span className="track-head-name" title={withHint(keymap, "track.rename", track.name)} onDoubleClick={()=>nav.setEdit(track.id)}>{track.name}</span>}
                              <TrackIssueIndicator trackId={track.id} />
                            </div>
                            <TrackHeaderMixerButtons
                              trackId={track.id}
                              trackName={track.name}
                              isBus={isBus}
                              buses={buses}
                              onRequestDelete={() => {
                                if (baseClips.length > 0 || track.source.type === "external_vst3" || trackDsp.length > 0) {
                                  setConfirmDeleteTrack({
                                    id: track.id,
                                    name: track.name,
                                    clipCount: baseClips.length,
                                    dspCount: trackDsp.length,
                                  });
                                } else {
                                  void executeCommand({ type: "delete_track", track_id: track.id });
                                }
                              }}
                            />
                          </div>

                          {/* Row 2: Inline Source + VST3 Actions / Profile */}
                          <div className="track-head-bottom" onClick={(event) => event.stopPropagation()}>
                            {isBus || isAudio ? (
                              <TrackOutputBadge trackId={track.id} kind={track.kind} busNameLookup={busNameLookup} />
                            ) : track.source.type === "vocal" ? (
                              (() => {
                                const activeVoice = track.source;
                                const hasActiveVoice = vocalVoices.some((singer) => singer.voice.voice_id === activeVoice.voice_id);
                                const voiceOptions = [
                                  ...(hasActiveVoice
                                    ? []
                                    : [
                                        {
                                          value: activeVoice.voice_id,
                                          label: activeVoice.voice_id,
                                          description: activeVoice.language.toUpperCase(),
                                          dot: trackTokens.dot,
                                        },
                                      ]),
                                  ...vocalVoices.map((singer) => {
                                    const langsText = orderedVocalLanguages(singer)
                                      .map(formatVocalLangCode)
                                      .join("/");
                                    return {
                                      value: singer.voice.voice_id,
                                      label: singer.name,
                                      description: singer.voice_type
                                        ? `${VOCAL_TYPE_SHORT[singer.voice_type]} · ${langsText}`
                                        : langsText,
                                      dot: trackTokens.dot,
                                    };
                                  }),
                                ];
                                return (
                                  <>
                                    <Select
                                      label={tr("arrangement.bank")}
                                      variant="ghost"
                                      searchable={voiceOptions.length >= 8}
                                      menuWidth={210}
                                      width="136px"
                                      value={activeVoice.voice_id}
                                      options={voiceOptions}
                                      onChange={(id) => {
                                        const singer = vocalVoices.find((item) => item.voice.voice_id === id);
                                        if (singer) {
                                          void executeCommand({
                                            type: "set_track_source",
                                            track_id: track.id,
                                            source: { type: "vocal", ...singer.voice },
                                          });
                                        }
                                      }}
                                    />
                                    <span className="badge badge-ai">{tr("common.singer")}</span>
                                  </>
                                );
                              })()
                            ) : (
                              <>
                                <Select
                                  label={tr("common.source")}
                                  variant="ghost"
                                  searchable
                                  menuWidth={236}
                                  width={vst3Source ? "102px" : "128px"}
                                  value={track.source.type === "sampler" ? "sampler" : vst3Source ? `vst3:${vst3Choice}` : `native:${track.source.type === "native_synth" ? track.source.preset : "acoustic_piano"}`}
                                  onChange={(val) => {
                                    if (val.startsWith("native:")) {
                                      const p = val.slice("native:".length) as NativeSynthPreset;
                                      void executeCommand({
                                        type: "set_track_source",
                                        track_id: track.id,
                                        source: { type: "native_synth", ...PRESET_DEFAULTS[p] },
                                      });
                                    } else if (val.startsWith("vst3:")) {
                                      const pid = val.slice("vst3:".length);
                                      const desc = vst3Plugins.find((p) => (p.installation_id ?? p.plugin_id) === pid);
                                      if (!desc) return;
                                      void executeCommand({
                                        type: "set_track_source",
                                        track_id: track.id,
                                        source: {
                                          type: "external_vst3",
                                          instance_id: newUuid(),
                                          plugin_id: desc.plugin_id,
                                          class_id: desc.class_id,
                                          installation_id: desc.installation_id ?? desc.plugin_id,
                                          plugin_name: desc.name,
                                          vendor: desc.vendor,
                                          is_instrument: desc.is_instrument,
                                          reported_latency_samples: 0,
                                          state_blob: null,
                                        },
                                      });
                                    }
                                  }}
                                  options={[
                                    ...(track.source.type === "sampler" ? [{value:"sampler",label:tr("commands.sampler"),group:tr("vst.sampler")}] : []),
                                    ...nativePresetOptions,
                                    ...(vst3Source && !matchingVst3
                                      ? [
                                          {
                                            value: `vst3:${vst3Choice}`,
                                            label: vst3Source.instrument_selection?.name ?? vst3Source.plugin_name,
                                            group: tr("arrangement.vstInstrument"),
                                          },
                                        ]
                                      : []),
                                    ...(vst3Source?.instrument_selection?.name && matchingVst3
                                      ? vst3InstrumentOptions.map((opt) =>
                                          opt.value === `vst3:${matchingVst3.installation_id ?? matchingVst3.plugin_id}`
                                            ? { ...opt, label: vst3Source.instrument_selection!.name }
                                            : opt
                                        )
                                      : vst3InstrumentOptions),
                                  ]}
                                />

                                {vst3Source ? (
                                  <>
                                    <button
                                      type="button"
                                      className="pill-btn compact active-ai"
                                      title={withHint(keymap, "track.plugin", tr("arrangement.editor"))}
                                      onClick={() => {
                                        if (selectedTrackId !== track.id) selectTrack(track.id);
                                        setAgentFocus(undefined, "effect");
                                        void openVst3Editor(vst3Source.instance_id);
                                      }}
                                    >
                                      {tr("mixer.editor")}
                                    </button>
                                    <button
                                      type="button"
                                      className="pill-btn compact active"
                                      title={tr("arrangement.syncHint")}
                                      onClick={() => {
                                        if (selectedTrackId !== track.id) selectTrack(track.id);
                                        setAgentFocus(undefined, "effect");
                                        void syncVst3State(vst3Source.instance_id);
                                      }}
                                    >
                                      {tr("arrangement.sync")}
                                    </button>
                                    {(vst3Source.reported_latency_samples ?? 0) > 0 && (
                                      <span className="badge badge-warn mono" title={tr("arrangement.pdc")}>
                                        {vst3Source.reported_latency_samples}
                                      </span>
                                    )}
                                  </>
                                ) : (
                                  profiles.length > 0 && (
                                    <Select
                                      label={tr("arrangement.profile")}
                                      variant="ghost"
                                      searchable={false}
                                      width="94px"
                                      value={track.profile_id ?? ""}
                                      onChange={(value) =>
                                        void executeCommand({
                                          type: "set_track_profile",
                                          track_id: track.id,
                                          profile_id: value || null,
                                        })
                                      }
                                      options={profileOptions}
                                    />
                                  )
                                )}
                              </>
                            )}
                          </div>
                        </div>

                        <StereoMeter trackId={track.id} width={10} height={50} />
                      </div>
                    </div>
                  </div>

                  {/* Track Clip Lane */}
                  <div
                    className={`arr-lane ${selected ? "selected" : ""}`}
                    data-kind={track.kind}
                    style={{ width: timelineWidth }}
                    onContextMenu={e => {
                      const beat = menuBeat(e);
                      selectTrack(track.id);
                      selectIds([]);
                      const anchor = e.currentTarget.parentElement!;
                      openMenu(e, [
                        [
                          !isAudio && !isBus && item(Plus, tr("context.insertClip"), () => handleCreateClipAt(track, beat), locked),
                          track.kind !== "bus" && pasteClip(keyboard({trackId:track.id,beat}).actions),
                          ...importActions(beat),
                          item(FolderOpen, tr("context.openPool"), () => setMediaPool(true)),
                          isAudio && !!onGenerateMusic && item(AudioWaveform, tr("arrangement.generate"), onGenerateMusic, { command: "agent.generate" }),
                        ],
                        [selectionActions(), item(ArrowRightToLine, tr("context.seekHere"), () => scheduleTransportSeek(beat, true), locked),
                          submenu(Repeat, tr("context.loop"), cycleGroups(beat))],
                        [submenu(Layers, tr("context.trackActions"), trackActions(track.id, [track.id], anchor)), viewActions()],
                      ]);
                    }}
                    onPointerDown={(event) => {
                      if (event.button !== 0) return;
                      editorRef.current?.focus({ preventScroll: true });
                      if (tool !== "range" && tool !== "draw") {
                        if(event.currentTarget===event.target) {
                          selectTrack(track.id);
                          selectIds([]);
                          focusTimelineBeat(menuBeat(event),"arrangement");
                        }
                        return;
                      }
                      if (tool === "range") setChosen({scope,anchor:selectedClipId,ids:[]});
                      const lane = event.currentTarget;
                      const laneLeft = lane.getBoundingClientRect().left;
                      const beat = Math.max(0, snapBeat((event.clientX - laneLeft) / pxPerBeat, event.altKey));
                      if (tool === "draw") {
                        if (event.target === lane) handleCreateClipAt(track, beat);
                        return;
                      }
                      lane.setPointerCapture(event.pointerId);
                      rangeDragRef.current = { startBeat: beat, latestEnd: beat, laneLeft, rafId: null };
                      setIsRangeDragging(true);
                      setRange({ start: beat, end: beat });
                    }}
                    onPointerMove={(event) => {
                      const rDrag = rangeDragRef.current;
                      if (!rDrag || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
                      const beat = Math.max(0, snapBeat((event.clientX - rDrag.laneLeft) / pxPerBeat, event.altKey));
                      if (beat === rDrag.latestEnd) return;
                      rDrag.latestEnd = beat;
                      if (rDrag.rafId === null) {
                        rDrag.rafId = requestAnimationFrame(() => {
                          rDrag.rafId = null;
                          setRange({ start: rDrag.startBeat, end: rDrag.latestEnd });
                        });
                      }
                    }}
                    onPointerUp={(event) => {
                      const rDrag = rangeDragRef.current;
                      if (!rDrag || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
                      if (rDrag.rafId !== null) cancelAnimationFrame(rDrag.rafId);
                      rangeDragRef.current = null;
                      setIsRangeDragging(false);
                      const start = Math.min(rDrag.startBeat, rDrag.latestEnd);
                      const end = Math.max(rDrag.startBeat, rDrag.latestEnd);
                      if (end > start) {
                        setRange({ start, end });
                        setAgentFocus({
                          kind: "range",
                          id: `${start}-${end}`,
                          label: formatRangeLabel(start, end, rulerUnit, timelineCtx),
                          start_beat: start,
                          end_beat: end,
                        });
                      } else {
                        setRange(undefined);
                        setAgentFocus(undefined, "range");
                      }
                    }}
                    onPointerCancel={() => {
                      if (rangeDragRef.current?.rafId != null) cancelAnimationFrame(rangeDragRef.current.rafId);
                      rangeDragRef.current = null;
                      setIsRangeDragging(false);
                    }}
                    onLostPointerCapture={() => {
                      if (rangeDragRef.current?.rafId != null) cancelAnimationFrame(rangeDragRef.current.rafId);
                      rangeDragRef.current = null;
                      setIsRangeDragging(false);
                    }}
                    onDoubleClick={(e) => {
                      if (e.target !== e.currentTarget || tool !== "select") return;
                      const rect = e.currentTarget.getBoundingClientRect();
                      const beat = (e.clientX - rect.left) / pxPerBeat;
                      handleCreateClipAt(track, beat);
                    }}
                  >
                    {renderedClips.map((clip) => {
                      const isDraggingClip = dragOverlay?.clipId === clip.id;
                      const isPendingClip = Boolean(pendingClips[clip.id]);
                      const start = isDraggingClip ? dragOverlay.start : clip.start_beat;
                      const dur = isDraggingClip ? dragOverlay.dur : clip.duration_beats;
                      const isSelected = selectedIds.has(clip.id);
                      const notes = clip.content.type === "symbolic" ? clip.content.notes : [];
                      if(!isDraggingClip && (offscreen || start+dur < firstVisibleBeat || start>lastVisibleBeat))return null;
                      const widthPx = dur * pxPerBeat;
                      const mini = nav.trackHeight(track.id) < 44;
                      const small = widthPx < 48 || mini;
                      const tiny=widthPx<32;

                      return (
                        <div
                          key={clip.id}
                          data-clip-id={clip.id}
                          data-compact={small||undefined}
                          data-sliver={widthPx<4||undefined}
                          data-selected={isSelected}
                          data-muted={!!clip.muted}
                          data-pending={isPendingClip ? "true" : undefined}
                          data-dragging={isDraggingClip ? "true" : undefined}
                          className={`arr-clip ${isSelected ? "selected" : ""}`}
                          title={clipHints[clip.content.type]}
                          style={{
                            left: start * pxPerBeat,
                            width: widthPx,
                            "--clip-bg": trackTokens.glassBg,
                            "--clip-border": trackTokens.glassBorder,
                            "--clip-selected-bg": trackTokens.selectedBg,
                            "--clip-selected-border": trackTokens.selectedBorder,
                            "--clip-selected-glow": trackTokens.selectedGlow,
                            "--clip-title-fg": trackTokens.titleFg,
                            "--clip-badge-fg": trackTokens.badgeFg,
                          } as React.CSSProperties}
                          onMouseDown={(e) => {
                            if (e.button !== 0 || tool === "range" || isPendingClip) return;
                            e.stopPropagation();
                            const rect = e.currentTarget.getBoundingClientRect();
                            const clickedAbsBeat = start + Math.max(0, (e.clientX - rect.left) / pxPerBeat);
                            editorRef.current?.focus({preventScroll:true});
                            if(tool==="select" && (platform==="macos"?e.metaKey:e.ctrlKey)){
                              selectIds(isSelected?[...selectedIds].filter(id=>id!==clip.id):[...selectedIds,clip.id]);
                              return;
                            }
                            selectClip(track.id, clip.id);
                            selectIds([clip.id]);
                            focusTimelineBeat(clickedAbsBeat, "arrangement");
                            if (tool === "split" || e.altKey) {
                              splitClipAt(track.id, clip, snapBeat(clickedAbsBeat, tool === "split" && e.altKey));
                              return;
                            }
                            if (tool === "mute") {
                              void executeCommand({ type: "set_clip_muted", track_id: track.id, clip_id: clip.id, muted: !clip.muted });
                              return;
                            }
                            if (tool === "erase") {
                              void executeCommand({ type: "delete_clip", track_id: track.id, clip_id: clip.id });
                              return;
                            }
                            if (tool !== "select") return;
                            beginClipDrag({
                              trackId: track.id,
                              clip,
                              mode: "move",
                              startX: e.clientX,
                            });
                          }}
                          onDoubleClick={(event) => {
                            event.stopPropagation();
                            selectClip(track.id, clip.id, clip.content.type === "symbolic");
                            if (clip.content.type === "audio") setAudioEditor({ trackId: track.id, clipId: clip.id });
                          }}
                          onContextMenu={event => {
                            event.stopPropagation();
                            if (isPendingClip) return;
                            selectClip(track.id, clip.id, false);
                            selectIds([clip.id]);
                          openMenu(event, clipGroups(track.id, clip, {
                            commands: keyboard({ trackId: track.id, clipId: clip.id, beat: menuBeat(event) }).actions,
                            select: selectSpan, generate: !!onGenerateMusic,
                            pool: () => setMediaPool(true),
                            fit: () => nav.fit(true, { start: clip.start_beat, end: clip.start_beat + clip.duration_beats }),
                          }));
                          }}
                        >
                          {!mini && <div className="arr-clip-head">
                            {!tiny && <span className="arr-clip-title">
                              {isPendingClip ? `✦ ${clip.name}` : clip.name}
                            </span>}
                            {widthPx>=110 && <span className="arr-clip-meta">
                              <span className="arr-clip-type-badge">
                                {clip.content.type === "symbolic" ? "MIDI" : "AUDIO"}
                              </span>
                            </span>}
                          </div>}

                          {clip.content.type === "audio" && waveforms[clip.id] ? (
                            <WaveformPreview peaks={waveforms[clip.id]} widthPx={widthPx} tokens={trackTokens} />
                          ) : (
                            clip.content.type === "symbolic" && (
                              <NotePreview
                                notes={notes}
                                durationBeats={dur}
                                view={previewWindow(start, widthPx)}
                                tokens={trackTokens}
                                polarity={derived.polarity}
                                layout={pitchLayout}
                              />
                            )
                          )}

                          {!tiny && (clip.content.type === "audio" ? (["trim-start","resize"] as const) : (["resize"] as const)).map(mode => <div
                            key={mode}
                            className={mode === "trim-start" ? "arr-clip-resize arr-clip-trim-start" : "arr-clip-resize"}
                            title={mode === "trim-start" ? tr("arrangement.trimLeft") : tr("arrangement.trimRight")}
                            onMouseDown={(e) => {
                              if (e.button !== 0 || tool !== "select") return;
                              e.stopPropagation();
                              beginClipDrag({
                                trackId: track.id,
                                clip,
                                mode,
                                startX: e.clientX,
                              });
                            }}
                          />)}
                        </div>
                      );
                    })}
                  </div>
                </div>
                {groups?.map((group, index) =>
                  <TakeLanes key={group.id} group={group} trackClips={baseClips} index={index} pxPerBeat={pxPerBeat} timelineWidth={timelineWidth}
                    snapBeat={(b) => snapBeat(b)} color={trackTokens.dot} preview={(take, peaks) => {
                      const width = take.duration_beats * pxPerBeat;
                      if (take.content.type === "audio")
                        return peaks?.length ? <WaveformPreview peaks={peaks} widthPx={width} tokens={trackTokens} /> : null;
                      if (offscreen || take.start_beat + take.duration_beats < firstVisibleBeat || take.start_beat > lastVisibleBeat)
                        return null;
                      return <NotePreview notes={take.content.notes} durationBeats={take.duration_beats}
                        view={previewWindow(take.start_beat, width)} tokens={trackTokens} polarity={derived.polarity} layout={pitchLayout} />;
                    }} />
                )}
                </React.Fragment>
              );
            })}
          </div>
        </div>
      </div>

      {nav.overview>0&&<Overview inline={nav.overview} resize={nav.setOverview} />}
      {nav.batch && <StudioDialog title={tr("arrangement.batch")} size="compact" close={hideBatch}>
        <RenameTracks close={hideBatch} initial={batchTargets}/>
      </StudioDialog>}
      {/* Insert Chord Portal Popover */}
      {chordPopoverPos &&
        createPortal(
          <div
            data-shortcut-overlay ref={chordPopRef}
            className="hh-select-menu glass-surface arr-chord-pop"
            style={{ left: chordPopoverPos.left, top: chordPopoverPos.top }}
          >
            <div className="ui-fw-bold ui-fs-sm">{tr(editingChord ? "context.editChord" : "arrangement.insertChord")}</div>
            <div className="arr-chord-grid">
              <label className="ui-col-tight">
                <span className="ui-text-2">{tr("arrangement.start")}</span>
                <input
                  type="number"
                  min={0}
                  step={1}
                  value={chordStart}
                  onChange={(e) => setChordStart(Number(e.target.value))}
                  className="input-box mono no-spin"
                />
              </label>
              <label className="ui-col-tight">
                <span className="ui-text-2">{tr("arrangement.duration")}</span>
                <input
                  type="number"
                  min={1}
                  step={1}
                  value={chordDur}
                  onChange={(e) => setChordDur(Number(e.target.value))}
                  className="input-box mono no-spin"
                />
              </label>
              <label className="ui-col-tight">
                <span className="ui-text-2">{tr("common.rootNote")}</span>
                <Select
                  label={tr("arrangement.root")}
                  variant="compact"
                  searchable={false}
                  value={String(chordRoot)}
                  onChange={(value) => setChordRoot(Number(value))}
                  options={PITCH_CLASS_NAMES.map((label, index) => ({ value: String(index), label }))}
                />
              </label>
              <label className="ui-col-tight">
                <span className="ui-text-2">{tr("arrangement.quality")}</span>
                <Select
                  label={tr("arrangement.chordQuality")}
                  variant="compact"
                  searchable={false}
                  value={chordQuality}
                  onChange={setChordQuality}
                  options={(["major", "minor", "maj7", "min7", "dom7", "sus2", "sus4", "dim", "aug"] as const).map((value, index) => ({
                    value,
                    label: [tr("arrangement.major"), tr("arrangement.minor"), tr("arrangement.maj7"), tr("arrangement.min7"), tr("arrangement.dom7"), tr("arrangement.sus2"), tr("arrangement.sus4"), tr("arrangement.dim"), tr("arrangement.aug")][index],
                  }))}
                />
              </label>
            </div>
            <div className="ui-row-end">
              <button type="button" className="pill-btn compact" onClick={() => setChordPopoverPos(null)}>
                {tr("common.cancel")}
              </button>
              <button
                type="button"
                className="pill-btn compact cta"
                onClick={() => {
                  const suffix = chordQuality === "major" ? "" : chordQuality;
                  void executeCommand({
                    type: "upsert_chord",
                    chord: {
                      id: editingChord?.id ?? newUuid(),
                      start_beat: Math.max(0, chordStart),
                      duration_beats: Math.max(0.000001, chordDur),
                      root_pitch_class: chordRoot,
                      quality: chordQuality,
                      bass_pitch_class: editingChord?.bass_pitch_class ?? null,
                      label: `${PITCH_CLASS_NAMES[chordRoot]}${suffix}`,
                    },
                  });
                  setChordPopoverPos(null);
                }}
              >
                {tr(editingChord ? "common.apply" : "arrangement.add")}
              </button>
            </div>
          </div>,
          document.body
        )}

      {(() => {
        if (!audioEditor) return null;
        const liveTrack = useProjectStore.getState().project?.tracks.find((t) => t.id === audioEditor.trackId);
        const liveClip = liveTrack?.clips.find((c) => c.id === audioEditor.clipId);
        if (!liveTrack || !liveClip) return null;
        return <AudioEventDialog track={liveTrack} clip={liveClip} close={() => setAudioEditor(undefined)} />;
      })()}
      {confirmDeleteTrack && (
        <StudioDialog size="compact" title={tr("arrangement.deleteTitle")} close={() => setConfirmDeleteTrack(undefined)}>
          <div className="dialog-body">
            <p className="ui-m-0 ui-fs-xs ui-text-2">
              {tr("arrangement.deleteHint", { name: confirmDeleteTrack.name, count: confirmDeleteTrack.clipCount, effects: confirmDeleteTrack.dspCount > 0 ? tr("arrangement.effects", { count: confirmDeleteTrack.dspCount }) : "" })}
            </p>
          </div>
          <div className="dialog-footer">
            <button type="button" className="pill-btn" autoFocus data-initial-focus onClick={() => setConfirmDeleteTrack(undefined)}>
              {tr("common.cancel")}
            </button>
            <button
              type="button"
              className="pill-btn danger"
              onClick={() => {
                const targetId = confirmDeleteTrack.id;
                setConfirmDeleteTrack(undefined);
                void executeCommand({ type: "delete_track", track_id: targetId });
              }}
            >
              {tr("common.deleteTrack")}
            </button>
          </div>
        </StudioDialog>
      )}
      {mediaPool && <MediaPoolDialog close={() => setMediaPool(false)} />}
      {editRange && range && <RangeEditDialog tracks={useProjectStore.getState().project?.tracks ?? []}
        range={{start_beat: Math.min(range.start, range.end), end_beat: Math.max(range.start, range.end)}} close={() => setEditRange(false)} />}
    </section>
  );
});
