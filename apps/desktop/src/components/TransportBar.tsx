import { tr, useLocale } from "../i18n/index.ts";
import { decimal, neighboring } from "../types/numeric";
import { ResourceMeter } from "./Studio/PerformancePanel";
import { Activity, Circle, Cpu, Headphones, History, LocateFixed, Metronome, Pause, Play, Redo2, Repeat, SkipBack, Sliders, Square, Undo2, Volume2, VolumeX, X } from "lucide-react";
import { item, openMenu } from "./Studio/menuActions";
import { memo, useEffect, useId, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../store/projectStore";
import { telemetryBus } from "../store/telemetryBus";
import { PITCH_CLASS_NAMES, type ScaleMode } from "../types/schema";
import { buildMeterMap, musicalPosition } from "../types/meter";
import { Select } from "./Studio/Select";
import { LoopOptions } from "./Studio/LoopOptions";
import { RecordingOptions } from "./Studio/RecordingOptions";
import { iecMeterNorm } from "./Studio/StereoMeter";
import { StudioDialog } from "./Studio/StudioDialogs";
import { dockCommands, useKeymap, withActionHints, withHint } from "../shortcuts/commands";

const meters = [
  { value: "4/4", label: "4/4" },
  { value: "3/4", label: "3/4" },
  { value: "6/8", label: "6/8" },
];

const modes: { value: ScaleMode; label: string }[] = [
  { value: "major", get label() { return tr("transport.major"); } },
  { value: "minor", get label() { return tr("transport.minor"); } },
  { value: "dorian", get label() { return tr("transport.dorian"); } },
  { value: "phrygian", get label() { return tr("transport.phrygian"); } },
  { value: "lydian", get label() { return tr("transport.lydian"); } },
  { value: "mixolydian", get label() { return tr("transport.mixolydian"); } },
];

function MonitorToggle(){
  const keys = useKeymap();
  const state=useProjectStore(s=>s.monitoring);
  const toggle=useProjectStore(s=>s.toggleMonitor);
  return <>
    <button type="button" className={"tb-icon-btn ux-monitor"+(state?" active":"")} aria-pressed={!!state} title={withHint(keys, "mixer.temporary", tr("transport.monitorHint"))} onClick={()=>void toggle()}>
      {state?tr("transport.monitorExit")+Object.keys(state.gates).length:tr("transport.monitor")}
    </button>
    {!state&&<GlobalMuteSolo/>}
  </>;
}
const GlobalMuteSolo = memo(function GlobalMuteSolo() {
  const keys = useKeymap();
  useLocale();
  const { mutedCount, soloedCount, clearAllMute, clearAllSolo } = useProjectStore(
    useShallow((s) => {
      let muted = 0;
      let soloed = 0;
      for (const id of s.trackIds) {
        const m = s.mixerByTrackId[id];
        if (m?.mute) muted++;
        if (m?.solo) soloed++;
      }
      return {
        mutedCount: muted,
        soloedCount: soloed,
        clearAllMute: s.clearAllMute,
        clearAllSolo: s.clearAllSolo,
      };
    })
  );

  return (
    <div className="tb-module" role="group" aria-label={tr("transport.resetMuteSolo")}>
      <button
        type="button"
        className="tb-ms-btn mute"
        data-active={mutedCount > 0}
        disabled={mutedCount === 0}
        aria-label={mutedCount > 0 ? tr("transport.unmute", { count: mutedCount }) : tr("transport.noneMuted")}
        title={withHint(keys, "mixer.clearMute", mutedCount > 0 ? tr("transport.muteHint", { count: mutedCount }) : tr("transport.noneMuted"))}
        onClick={() => void clearAllMute()}
      >
        <span>M</span>
        {mutedCount > 0 && <span className="mono tb-ms-count">{mutedCount}</span>}
      </button>
      <button
        type="button"
        className="tb-ms-btn solo"
        data-active={soloedCount > 0}
        disabled={soloedCount === 0}
        aria-label={soloedCount > 0 ? tr("transport.unsolo", { count: soloedCount }) : tr("transport.noneSolo")}
        title={withHint(keys, "mixer.clearSolo", soloedCount > 0 ? tr("transport.soloHint", { count: soloedCount }) : tr("transport.noneSolo"))}
        onClick={() => void clearAllSolo()}
      >
        <span>S</span>
        {soloedCount > 0 && <span className="mono tb-ms-count">{soloedCount}</span>}
      </button>
    </div>
  );
});

const MasterMiniMeter = memo(function MasterMiniMeter() {
  useLocale();
  const gradId = useId();
  const barL = useRef<SVGRectElement>(null);
  const barR = useRef<SVGRectElement>(null);
  const peakL = useRef<SVGRectElement>(null);
  const peakR = useRef<SVGRectElement>(null);
  const lufsRef = useRef<HTMLSpanElement>(null);
  const [clipped, setClipped] = useState(false);

  const stateRef = useRef({
    dbL: -60,
    dbR: -60,
    holdL: -60,
    holdR: -60,
    holdTimeL: 0,
    holdTimeR: 0,
    lastTs: 0,
  });

  useEffect(() => {
    const RELEASE_DB_PER_SEC = 13;
    const PEAK_HOLD_MS = 1500;
    return telemetryBus.subscribe((frame) => {
      const now = performance.now();
      const s = stateRef.current;
      const dtSec = s.lastTs > 0 ? Math.min(0.15, Math.max(0.001, (now - s.lastTs) / 1000)) : 0.016;
      s.lastTs = now;

      const ampL = Number.isFinite(frame.master_peak_l) ? frame.master_peak_l : 0;
      const ampR = Number.isFinite(frame.master_peak_r) ? frame.master_peak_r : 0;
      const targetDbL = ampL <= 0.0005 ? -60 : 20 * Math.log10(ampL);
      const targetDbR = ampR <= 0.0005 ? -60 : 20 * Math.log10(ampR);

      if (ampL >= 1 || ampR >= 1) setClipped(true);

      s.dbL = targetDbL >= s.dbL ? targetDbL : Math.max(targetDbL, s.dbL - RELEASE_DB_PER_SEC * dtSec);
      s.dbR = targetDbR >= s.dbR ? targetDbR : Math.max(targetDbR, s.dbR - RELEASE_DB_PER_SEC * dtSec);

      if (s.dbL >= s.holdL || now - s.holdTimeL > PEAK_HOLD_MS) {
        s.holdL = Math.max(s.dbL, s.holdL - RELEASE_DB_PER_SEC * 0.8 * dtSec);
        if (s.dbL >= s.holdL) {
          s.holdL = s.dbL;
          s.holdTimeL = now;
        }
      }
      if (s.dbR >= s.holdR || now - s.holdTimeR > PEAK_HOLD_MS) {
        s.holdR = Math.max(s.dbR, s.holdR - RELEASE_DB_PER_SEC * 0.8 * dtSec);
        if (s.dbR >= s.holdR) {
          s.holdR = s.dbR;
          s.holdTimeR = now;
        }
      }

      const wL = iecMeterNorm(s.dbL) * 66;
      const wR = iecMeterNorm(s.dbR) * 66;
      barL.current?.setAttribute("width", String(wL));
      barR.current?.setAttribute("width", String(wR));

      const holdX_L = 1 + iecMeterNorm(s.holdL) * 65;
      const holdX_R = 1 + iecMeterNorm(s.holdR) * 65;
      peakL.current?.setAttribute("x", String(Math.min(65.5, holdX_L)));
      peakR.current?.setAttribute("x", String(Math.min(65.5, holdX_R)));
      peakL.current?.setAttribute("opacity", s.holdL > -59 ? "0.9" : "0");
      peakR.current?.setAttribute("opacity", s.holdR > -59 ? "0.9" : "0");

      if (lufsRef.current) {
        const lufs = frame.master_lufs_m;
        lufsRef.current.textContent =
          Number.isFinite(lufs) && lufs > -65 ? `${lufs.toFixed(1)} LUFS` : "--.- LUFS";
      }
    });
  }, []);

  return (
    <button
      type="button"
      className="tb-meter-well"
      data-clipped={clipped}
      onContextMenu={e => openMenu(e, [
        [item(X, tr("context.resetPeak"), () => setClipped(false), { disabled: !clipped })],
        [
          item(Sliders, tr("context.openMixer"), () => useProjectStore.getState().openBottomTab("mixer"), { command: dockCommands.mixer }),
          item(Activity, tr("dock.analysis"), () => useProjectStore.getState().openBottomTab("telemetry"), { command: dockCommands.telemetry }),
        ],
      ])}
      onClick={() => setClipped(false)}
      title={clipped ? tr("transport.masterClip") : tr("transport.masterLevel")}
      aria-label={clipped ? tr("transport.meterClip") : tr("transport.meter")}
    >
      <svg width={68} height={12} viewBox="0 0 68 12" className="tb-mini-meter-svg" aria-hidden="true">
        <defs>
          <linearGradient id={gradId} gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="68" y2="0">
            <stop offset="0" stopColor="var(--meter-low)" />
            <stop offset="0.45" stopColor="var(--meter-mid)" />
            <stop offset="0.82" stopColor="var(--meter-high)" />
            <stop offset="0.94" stopColor="var(--meter-hot)" />
            <stop offset="1" stopColor="var(--meter-clip)" />
          </linearGradient>
        </defs>
        <rect x="0" y="1" width="68" height="4.2" rx="2.1" fill="var(--meter-track)" />
        <rect x="0" y="6.8" width="68" height="4.2" rx="2.1" fill="var(--meter-track)" />
        <rect ref={barL} x="1" y="1" width="0" height="4.2" rx="2.1" fill={`url(#${gradId})`} />
        <rect ref={barR} x="1" y="6.8" width="0" height="4.2" rx="2.1" fill={`url(#${gradId})`} />
        <rect ref={peakL} x="1" y="1" width="1.5" height="4.2" rx="0.75" fill="var(--text-1)" opacity="0" />
        <rect ref={peakR} x="1" y="6.8" width="1.5" height="4.2" rx="0.75" fill="var(--text-1)" opacity="0" />
      </svg>
      <span className="tb-clip-led" data-clipped={clipped} aria-hidden="true" />
      <span ref={lufsRef} className="mono tb-lufs-readout">
        --.- LUFS
      </span>
    </button>
  );
});

const EnginePerfMeter = memo(function EnginePerfMeter() {
  useLocale();
  const { sampleRate, pdcSamples } = useProjectStore(
    useShallow((s) => ({
      sampleRate: s.daemonStatus.sample_rate || 48000,
      pdcSamples: s.pdcSamples,
    }))
  );
  const fillRef = useRef<HTMLSpanElement>(null);
  const pctRef = useRef<HTMLSpanElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let previous=telemetryBus.getLatest().xrun_count, lastDrop=0;
    return telemetryBus.subscribe((frame) => {
      const load = Number.isFinite(frame.cpu_load) ? Math.max(0,frame.cpu_load) : 0;
      const pct = Math.round(load * 100);
      const xruns = Number.isFinite(frame.xrun_count) ? frame.xrun_count : 0;
      if(xruns>previous)lastDrop=Date.now();
      previous=xruns;
      const recent=Date.now()-lastDrop<3000;
      const level = recent || pct >= 82 ? "hot" : pct >= 55 ? "warm" : "normal";
      if (fillRef.current) {
        fillRef.current.style.width = `${Math.min(100,Math.max(4, pct))}%`;
      }
      if (pctRef.current) {
        pctRef.current.textContent = `${pct}%`;
      }
      if (wrapRef.current) {
        wrapRef.current.dataset.level = level;
        wrapRef.current.dataset.xrun = recent ? "true" : "false";
        wrapRef.current.title = tr("transport.performance", { rate: (sampleRate / 1000).toFixed(1), load: pct, pdc: pdcSamples, xruns });
      }
    });
  }, [sampleRate, pdcSamples]);

  return (
    <div
      ref={wrapRef}
      className="tb-perf-well"
      data-level="normal"
      data-xrun="false"
      title={tr("transport.engine", { rate: (sampleRate / 1000).toFixed(1), pdc: pdcSamples })}
      aria-label={tr("transport.dsp")}
    >
      <Cpu size={13} className="tb-perf-icon" aria-hidden="true" />
      <span className="tb-perf-track" aria-hidden="true">
        <span ref={fillRef} className="tb-perf-fill" />
      </span>
      <span ref={pctRef} className="mono tb-perf-pct">
        0%
      </span>
    </div>
  );
});

export const TransportBar = memo(function TransportBar() {
  useLocale();
  const project = useProjectStore(
    useShallow((s) => ({
      global: s.globalContext,
      recording: s.recording,
      isPlaying: s.isPlaying,
      playheadFollowEnabled: s.playheadFollowEnabled,
      playheadFollowSuspended: s.playheadFollowSuspended,
      loopEnabled: s.loopEnabled,
      metronomeEnabled: s.metronomeEnabled,
      canUndo: s.canUndo,
      canRedo: s.canRedo,
      executeCommand: s.executeCommand,
      controlTransport: s.controlTransport,
      toggleLoop: s.toggleLoop,
      controlRecording: s.controlRecording,
      togglePlayheadFollow: s.togglePlayheadFollow,
      undo: s.undo,
      redo: s.redo,
    }))
  );
  const shortcuts = useKeymap();
  const title = (label: string, action: "record" | "metronome" | "loop" | "play") =>
    withHint(shortcuts, `transport.${action}`, label);
  const global = project.global;
  const bpm = global?.tempo_map[0]?.bpm ?? 120;
  const timeSignatures = useMemo(() => buildMeterMap(global?.time_signatures ?? []), [global?.time_signatures]);
  const signature = timeSignatures[0];
  const key = global?.key_signature ?? { root_pitch_class: 0, mode: "major" as const };
  const beatReadout = useRef<HTMLSpanElement>(null);
  const clock = useRef<HTMLSpanElement>(null);
  const importedTempo = global?.imported_midi_tempo?.[0];
  const tempoDetail = importedTempo
    ? tr("transport.midiTempo", { beat: importedTempo.beat, micros: importedTempo.micros_per_quarter, tempo: 60_000_000 / importedTempo.micros_per_quarter, projectTempo: bpm })
    : tr("transport.tempo", { bpm, micros: Number((60_000_000 / bpm).toFixed(6)) });
  const displayBpm = String(Number(bpm.toFixed(3)));
  const [tempo, setTempo] = useState(displayBpm);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const editedTempo = useRef(false);

  useEffect(() => {
    setTempo(displayBpm);
    editedTempo.current = false;
  }, [bpm, displayBpm]);

  useEffect(() => {
    return telemetryBus.subscribe((frame) => {
      const position = musicalPosition(timeSignatures, frame.playhead_beat);
      if (beatReadout.current) {
        beatReadout.current.textContent = `${String(position.bar).padStart(3, "0")}:${position.beat.toFixed(2)}`;
      }
      const safeSec = Number.isFinite(frame.playhead_sec) ? frame.playhead_sec : 0;
      const centiseconds = Math.round(Math.max(0, safeSec) * 100);
      if (clock.current) {
        clock.current.textContent = `${String(Math.floor(centiseconds / 6000)).padStart(2, "0")}:${((centiseconds % 6000) / 100).toFixed(2).padStart(5, "0")}`;
      }
    });
  }, [timeSignatures]);

  function commitTempo() {
    if (!editedTempo.current) return;
    editedTempo.current = false;
    const raw = Number(tempo);
    const value = neighboring(raw, 20) ? 20 : neighboring(raw, 300) ? 300 : raw;
    if (!Number.isFinite(value) || value < 20 || value > 300) {
      setTempo(displayBpm);
      return;
    }
    const normalized = decimal(value, 3);
    if (value === bpm || normalized === bpm) {
      setTempo(displayBpm);
      return;
    }
    // The authoritative snapshot updates the field on success. A rejected
    // write must not leave an unsaved draft displayed as the project BPM.
    setTempo(displayBpm);
    void project.executeCommand({
      type: "set_tempo",
      tempo_map: [{ beat: 0, bpm: normalized }, ...(global?.tempo_map.slice(1) ?? [])],
    });
  }

  const recordDisabled = !project.recording.armed_track_ids.length && !project.recording.recording;
  const followState: "active" | "suspended" | "off" = !project.playheadFollowEnabled
    ? "off"
    : project.playheadFollowSuspended
      ? "suspended"
      : "active";
  const followTitle =
    followState === "active"
      ? tr("transport.following")
      : followState === "suspended"
        ? tr("transport.pausedFollow")
        : tr("transport.disabledFollow");

  return (
    <div className="global-transport-bar tb-bar" aria-label={tr("transport.controls")}
      onContextMenu={e => openMenu(e, [
        [
          item(project.isPlaying ? Pause : Play, tr(project.isPlaying ? "common.pause" : "common.play"),
            () => project.controlTransport({ type: project.isPlaying ? "pause" : "play" }), { command: "transport.play" }),
          item(Square, tr("transport.stop"), () => project.controlTransport({ type: "stop" }), { command: "transport.stop" }),
          item(SkipBack, tr("shortcuts.start"), () => project.controlTransport({ type: "seek", beat: 0 }), { command: "transport.start" }),
          item(Circle, tr(project.recording.recording ? "transport.stopRecording" : "transport.record"),
            () => project.controlRecording({ type: project.recording.recording ? "stop" : "start" }), { command: "transport.record", disabled: recordDisabled }),
        ],
        [
          item(Repeat, tr("transport.loop"), project.toggleLoop, { command: "transport.loop", checked: project.loopEnabled }),
          item(Metronome, tr("shortcuts.metronome"), () => project.controlTransport({
            type: "set_metronome", enabled: !project.metronomeEnabled,
          }), { command: "transport.metronome", checked: project.metronomeEnabled }),
          item(LocateFixed, tr(followState === "suspended" ? "transport.resumeFollow" : "transport.follow"),
            project.togglePlayheadFollow, { command: "navigation.follow", checked: followState === "active" }),
        ],
        [
          item(History, tr("dock.history"), () => useProjectStore.getState().openBottomTab("history"), { command: dockCommands.history }),
          item(Activity, tr("dock.performance"), () => useProjectStore.getState().openBottomTab("performance"), { command: dockCommands.performance }),
        ],
        [item(VolumeX, tr("commands.panic"), () => project.controlTransport({ type: "panic" }), { command: "transport.panic" })],
      ])}>
      {/* Left Wing: History + Global M/S Reset + Follow Playhead */}
      <div className="tb-module" role="group" aria-label={tr("transport.undoRedo")}
        onContextMenu={e => {
          const state = useProjectStore.getState();
          openMenu(e, [
            [
              item(Undo2, tr("common.undo"), project.undo, { command: "editor.undo", disabled: !project.canUndo }),
              item(Redo2, tr("common.redo"), project.redo, { command: "editor.redo", disabled: !project.canRedo }),
              item(History, tr("dock.history"), () => state.openBottomTab("history"), { command: dockCommands.history }),
            ],
            [
              item(Headphones, tr("transport.monitor"), state.toggleMonitor, { command: "mixer.temporary", checked: !!state.monitoring }),
              item(Volume2, tr("context.clearMute"), state.clearAllMute, { command: "mixer.clearMute", disabled: !!state.monitoring || !Object.values(state.mixerByTrackId).some(m => m.mute) }),
              item(Headphones, tr("context.clearSolo"), state.clearAllSolo, { command: "mixer.clearSolo", disabled: !!state.monitoring || !Object.values(state.mixerByTrackId).some(m => m.solo) }),
            ],
          ]);
        }}>
        <button
          type="button"
          className="tb-icon-btn"
          title={withHint(shortcuts, "editor.undo", tr("common.undo"))}
          aria-label={tr("common.undo")}
          disabled={!project.canUndo}
          onClick={() => void project.undo()}
        >
          <Undo2 size={14} />
        </button>
        <button
          type="button"
          className="tb-icon-btn"
          title={withHint(shortcuts, "editor.redo", tr("common.redo"))}
          aria-label={tr("common.redo")}
          disabled={!project.canRedo}
          onClick={() => void project.redo()}
        >
          <Redo2 size={14} />
        </button>
      </div>

      <span className="tb-sep" />

      <MonitorToggle />

      <span className="tb-sep" />

      <button
        type="button"
        className="tb-btn tb-follow-btn"
        data-state={followState}
        aria-pressed={followState === "active"}
        title={withHint(shortcuts, "navigation.follow", followTitle)}
        aria-label={followTitle}
        onClick={() => void project.togglePlayheadFollow()}
      >
        <LocateFixed size={14} />
        <span>{followState === "suspended" ? tr("transport.resumeFollow") : tr("transport.follow")}</span>
      </button>

      <span className="tb-spacer" />

      {/* Module 2: Transport & Recording */}
      <div className="tb-module" role="group" aria-label={tr("transport.playback")}>
        <button
          type="button"
          className="tb-icon-btn"
          title={withHint(shortcuts, "transport.stop", tr("transport.stop"))}
          aria-label={tr("transport.stop")}
          onClick={() => void project.controlTransport({ type: "stop" })}
        >
          <Square size={12} fill="currentColor" />
        </button>

        <button
          type="button"
          className={`tb-icon-btn play ${project.isPlaying ? "playing" : ""}`}
          aria-pressed={project.isPlaying}
          title={withActionHints(shortcuts, title(tr(project.isPlaying ? "common.pause" : "common.play"), "play"), "transport.preRoll")}
          aria-label={project.isPlaying ? tr("common.pause") : tr("common.play")}
          onClick={() => void project.controlTransport({ type: project.isPlaying ? "pause" : "play" })}
        >
          {project.isPlaying ? <Pause size={14} /> : <Play size={14} />}
        </button>

        <div className="ui-row-tight">
          <button
            type="button"
            className={`tb-icon-btn ${project.loopEnabled ? "active" : ""}`}
            aria-pressed={project.loopEnabled}
            title={title(tr("transport.loop"), "loop")}
            aria-label={tr("transport.loop")}
            onClick={() => void project.toggleLoop()}
          >
            <Repeat size={14} />
          </button>
          <LoopOptions />
        </div>

        <div className="popover-anchor ui-row-tight">
          <button
            type="button"
            className="tb-icon-btn transport-record-btn"
            aria-pressed={project.recording.recording}
            data-active={project.recording.recording}
            title={title(recordDisabled ? tr("transport.armFirst") : tr(project.recording.recording ? "transport.stopRecording" : "transport.record"), "record")}
            aria-label={project.recording.recording ? tr("transport.stopRecording") : tr("transport.record")}
            disabled={recordDisabled}
            onClick={() => void project.controlRecording({ type: project.recording.recording ? "stop" : "start" })}
          >
            <Circle size={12} fill="currentColor" />
          </button>
          <RecordingOptions />

          {project.recording.pending_take && (
            <div className="popover-menu left glass-surface popover-menu-pending" role="status">
              <div className="ui-fs-2xs ui-text-warn ui-fw-semi">
                {tr("transport.pending")}
              </div>
              <div className="ui-row-tight">
                <button type="button" className="pill-btn compact active" title={title(tr("transport.stopRecording"), "record")} onClick={() => void project.controlRecording({ type: "stop" })}>
                  {tr("transport.retry")}
                </button>
                <button type="button" className="pill-btn compact danger" onClick={() => setConfirmDiscard(true)}>
                  {tr("transport.discard")}
                </button>
              </div>
            </div>
          )}
        </div>

        <button
          type="button"
          className={`tb-icon-btn ${project.metronomeEnabled ? "active" : ""}`}
          aria-pressed={project.metronomeEnabled}
          title={title(tr("shortcuts.metronome"), "metronome")}
          aria-label={tr("shortcuts.metronome")}
          onClick={() => void project.controlTransport({ type: "set_metronome", enabled: !project.metronomeEnabled })}
        >
          <Metronome size={14} />
        </button>
      </div>

      {confirmDiscard && (
        <StudioDialog size="compact" title={tr("transport.discardTitle")} close={() => setConfirmDiscard(false)}>
          <div className="dialog-body">
            <p className="ui-m-0 ui-fs-xs ui-text-2">
              {tr("transport.discardHint")}
            </p>
          </div>
          <div className="dialog-footer">
            <button type="button" className="pill-btn" autoFocus data-initial-focus onClick={() => setConfirmDiscard(false)}>
              {tr("transport.keep")}
            </button>
            <button
              type="button"
              className="pill-btn danger"
              onClick={() => {
                setConfirmDiscard(false);
                void project.controlRecording({ type: "cancel" });
              }}
            >
              {tr("transport.confirmDiscard")}
            </button>
          </div>
        </StudioDialog>
      )}

      <span className="tb-sep" />

      {/* Module 3: Master Time LCD */}
      <div className="tb-lcd" aria-label={tr("transport.position")}
        title={withActionHints(shortcuts, tr("transport.position"), "navigation.jump", "transport.start")}>
        <span ref={beatReadout} className="transport-readout-beat">
          001:1.00
        </span>
        <span className="tb-lcd-sep" />
        <span ref={clock} className="transport-readout-clock">
          00:00.00
        </span>
      </div>

      <span className="tb-sep" />

      {/* Module 4: Tempo, Meter & Key Signature */}
      <div className="tb-select-group" role="group" aria-label={tr("transport.tempoKey")}>
        <label className="transport-bpm-label">
          <input
            type="number"
            aria-label="BPM"
            className="mono no-spin transport-bpm-input"
            min={20}
            max={300}
            title={tempoDetail}
            step="any"
            value={tempo}
            onChange={(event) => {
              editedTempo.current = true;
              setTempo(event.target.value);
            }}
            onBlur={commitTempo}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.currentTarget.blur();
              } else if (event.key === "Escape") {
                editedTempo.current = false;
                setTempo(displayBpm);
                event.currentTarget.blur();
              }
            }}
          />
          <span>BPM</span>
        </label>

        <span className="tb-lcd-sep" />

        <Select
          label={tr("common.signature")}
          variant="ghost"
          searchable={false}
          options={meters}
          value={`${signature.numerator}/${signature.denominator}`}
          onChange={(value) => {
            const [numerator, denominator] = value.split("/").map(Number);
            void project.executeCommand({
              type: "set_time_signature",
              time_signatures: [
                { beat: 0, numerator, denominator },
                ...(global?.time_signatures.filter((point) => point.beat > 0) ?? []),
              ],
            });
          }}
        />

        <span className="tb-lcd-sep" />

        <Select
          label={tr("common.rootNote")}
          variant="ghost"
          searchable={false}
          value={String(key.root_pitch_class)}
          options={PITCH_CLASS_NAMES.map((label, index) => ({ label, value: String(index) }))}
          onChange={(value) =>
            void project.executeCommand({
              type: "set_key_signature",
              key_signature: { ...key, root_pitch_class: Number(value) },
            })
          }
        />

        <Select
          label={tr("transport.mode")}
          variant="ghost"
          searchable={false}
          value={key.mode}
          options={modes}
          onChange={(mode) =>
            void project.executeCommand({
              type: "set_key_signature",
              key_signature: { ...key, mode },
            })
          }
        />
      </div>

      <span className="tb-spacer" />

      {/* Right Wing: Master Mini Stereo Meter + LUFS & Engine DSP Performance */}
      <div className="tb-module" role="group" aria-label={tr("transport.output")}>
        <MasterMiniMeter />
        <ResourceMeter />
        <EnginePerfMeter />
      </div>
    </div>
  );
});
