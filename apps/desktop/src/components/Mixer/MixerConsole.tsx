import { tr, useLocale } from "../../i18n/index.ts";
import { studio, useStudioFocus } from "../../store/studioLink";
import { optionKey } from "../../shortcuts/keymap";
import { action, dockCommands, useCommandScope, useKeymap, withActionHints, withHint } from "../../shortcuts/commands";
import React, { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import {
  AudioLines, AudioWaveform, ChevronDown, ChevronUp, CopyPlus, Crosshair, Download, Gauge, Layers,
  PanelRightClose, PanelRightOpen, Pin, Plug, Plus, Power, RefreshCw, RotateCcw, Sliders, Trash2, Volume2,
} from "lucide-react";
import { item, openMenu, submenu } from "../Studio/menuActions";
import { organizeColors, trackColorGroups } from "../Studio/TrackColors";
import { duplicationActions } from "../Studio/DuplicateTracks";
import { trackGroups } from "../Studio/trackMenus";
import { bridge } from "../../services/bridge";
import { createSingleFlightLatest } from "../../services/coalesce";
import { useProjectStore } from "../../store/projectStore";
import { useAppearance } from "../Studio/Appearance";
import { ParameterSlider } from "../Studio/ParameterSlider";
import { Select } from "../Studio/Select";
import { StereoMeter } from "../Studio/StereoMeter";
import { TrackIssueIndicator } from "../Studio/TrackIssueIndicator";
import { ToolbarHeading, WindowToolbar } from "../Studio/WindowToolbar";
import { useAgentStore } from "../Agent/agentStore";
import {
  newUuid,
  type CompressorParams,
  type DspKind,
  type DspSlot,
  type EqFilterType,
  type EqParams,
  type LimiterParams,
  type LiveParamCommand,
  type ReverbParams,
  type TrackId,
  type Vst3PluginDescriptor,
} from "../../types/schema";

const EQ_MIN_HZ = 25;
const EQ_MAX_HZ = 16000;
const EQ_LOG_SPAN = Math.log(EQ_MAX_HZ / EQ_MIN_HZ);
const EMPTY_SLOTS: DspSlot[] = [];

const freqToNorm = (hz: number) =>
  Math.max(
    0,
    Math.min(1, Math.log(Math.max(EQ_MIN_HZ, Math.min(EQ_MAX_HZ, hz)) / EQ_MIN_HZ) / EQ_LOG_SPAN)
  );

const normToFreq = (norm: number) =>
  Math.round(EQ_MIN_HZ * Math.exp(Math.max(0, Math.min(1, norm)) * EQ_LOG_SPAN));

function liveParamKey(cmd: LiveParamCommand): string {
  switch (cmd.type) {
    case "set_track_volume":
    case "set_track_pan":
    case "clear_track":
      return `track:${cmd.track_id}`;
    case "set_master_volume":
    case "clear_master":
      return "master";
    case "set_eq":
    case "set_compressor":
    case "set_limiter":
    case "set_reverb":
    case "clear_dsp":
      return `dsp:${cmd.node_id}`;
    case "clear_all":
      return "all";
  }
}

const liveParamDispatcher = createSingleFlightLatest<string, LiveParamCommand>((_key, cmd) =>
  bridge.setLiveParam(cmd)
);

function sendLiveParam(cmd: LiveParamCommand) {
  if (cmd.type === "clear_all") {
    liveParamDispatcher.clearAllPending();
  }
  liveParamDispatcher.schedule(liveParamKey(cmd), cmd);
}

function cancelPendingLiveParam(key: string) {
  liveParamDispatcher.cancelPending(key);
}

function formatPan(pan: number): string {
  if (Math.abs(pan) < 0.02) return "C";
  return `${pan < 0 ? "L" : "R"}${Math.round(Math.abs(pan) * 100)}`;
}

const formatDbReadout = (v: number) => `${v.toFixed(1)} dB`;
const formatEqFreqReadout = (norm: number) => {
  const hz = normToFreq(norm);
  return hz >= 1000 ? `${(hz / 1000).toFixed(1)}k` : `${Math.round(hz)}Hz`;
};
const formatEqGainReadout = (v: number) => `${v.toFixed(1)}dB`;
const formatEqQReadout = (v: number) => v.toFixed(2);

function computeEqResponseDb(params: EqParams, freqHz: number, sr = 48000): number {
  const w = (2 * Math.PI * freqHz) / sr;
  const cosW = Math.cos(w);
  const sinW = Math.sin(w);
  const cos2W = Math.cos(2 * w);
  const sin2W = Math.sin(2 * w);

  let totalMagSq = 1;
  for (const band of params.bands) {
    if (!band.enabled) continue;
    const f = Math.min(sr * 0.45, Math.max(20, band.freq_hz));
    const q = Math.min(20, Math.max(0.1, band.q));
    const A = Math.pow(10, Math.min(24, Math.max(-24, band.gain_db)) / 40);
    const w0 = (2 * Math.PI * f) / sr;
    const cw = Math.cos(w0);
    const sw = Math.sin(w0);
    const alpha = sw / (2 * q);

    let b0 = 1,
      b1 = 0,
      b2 = 0,
      a0 = 1,
      a1 = 0,
      a2 = 0;
    if (band.filter_type === "bell") {
      b0 = 1 + alpha * A;
      b1 = -2 * cw;
      b2 = 1 - alpha * A;
      a0 = 1 + alpha / A;
      a1 = -2 * cw;
      a2 = 1 - alpha / A;
    } else if (band.filter_type === "low_shelf") {
      const k = 2 * Math.sqrt(A) * (sw / 2) * Math.SQRT2;
      b0 = A * (A + 1 - (A - 1) * cw + k);
      b1 = 2 * A * (A - 1 - (A + 1) * cw);
      b2 = A * (A + 1 - (A - 1) * cw - k);
      a0 = A + 1 + (A - 1) * cw + k;
      a1 = -2 * (A - 1 + (A + 1) * cw);
      a2 = A + 1 + (A - 1) * cw - k;
    } else if (band.filter_type === "high_shelf") {
      const k = 2 * Math.sqrt(A) * (sw / 2) * Math.SQRT2;
      b0 = A * (A + 1 + (A - 1) * cw + k);
      b1 = -2 * A * (A - 1 + (A + 1) * cw);
      b2 = A * (A + 1 + (A - 1) * cw - k);
      a0 = A + 1 - (A - 1) * cw + k;
      a1 = 2 * (A - 1 - (A + 1) * cw);
      a2 = A + 1 - (A - 1) * cw - k;
    } else if (band.filter_type === "high_pass") {
      b0 = (1 + cw) * 0.5;
      b1 = -(1 + cw);
      b2 = (1 + cw) * 0.5;
      a0 = 1 + alpha;
      a1 = -2 * cw;
      a2 = 1 - alpha;
    } else {
      b0 = (1 - cw) * 0.5;
      b1 = 1 - cw;
      b2 = (1 - cw) * 0.5;
      a0 = 1 + alpha;
      a1 = -2 * cw;
      a2 = 1 - alpha;
    }
    const inv = 1 / (Math.abs(a0) < 1e-12 ? 1 : a0);
    const cb0 = b0 * inv,
      cb1 = b1 * inv,
      cb2 = b2 * inv,
      ca1 = a1 * inv,
      ca2 = a2 * inv;
    const numRe = cb0 + cb1 * cosW + cb2 * cos2W;
    const numIm = -(cb1 * sinW + cb2 * sin2W);
    const denRe = 1 + ca1 * cosW + ca2 * cos2W;
    const denIm = -(ca1 * sinW + ca2 * sin2W);
    const denSq = Math.max(1e-12, denRe * denRe + denIm * denIm);
    totalMagSq *= (numRe * numRe + numIm * numIm) / denSq;
  }
  return 10 * Math.log10(Math.max(1e-12, totalMagSq));
}

function EqCurve({ params }: { params: EqParams }) {
  const width = 420;
  const height = 94;
  const xAt = (frequency: number) => (Math.log10(Math.max(20, frequency) / 20) * width) / 3;
  const yAt = (gain: number) =>
    height / 2 - (Math.max(-18, Math.min(18, gain)) / 18) * (height / 2 - 6);
  const line = Array.from({ length: 211 }, (_, index) => {
    const x = index * 2;
    const frequency = 20 * Math.pow(1000, x / width);
    return `${x},${yAt(computeEqResponseDb(params, frequency))}`;
  }).join(" ");

  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      className="audio-viz-svg eq-curve-svg"
      role="img"
      aria-label={tr("mixer.eqCurve")}
    >
      <line x1={0} x2={width} y1={height / 2} y2={height / 2} stroke="var(--grid-bar)" />
      {[50, 100, 250, 500, 1000, 2500, 5000, 10000].map((frequency) => (
        <line
          key={frequency}
          x1={xAt(frequency)}
          x2={xAt(frequency)}
          y1={0}
          y2={height}
          stroke="var(--grid-sub)"
        />
      ))}
      <polyline
        points={line}
        stroke="var(--accent)"
        strokeWidth={2.2}
        vectorEffect="non-scaling-stroke"
        fill="none"
      />
      {params.bands.map(
        (band, index) =>
          band.enabled && (
            <circle
              key={index}
              cx={xAt(band.freq_hz)}
              cy={yAt(band.gain_db)}
              r={3.8}
              fill="var(--ai-accent)"
            />
          )
      )}
    </svg>
  );
}

const DSP_TITLES: Record<string, string> = {
  get parametric_eq() { return tr("mixer.eq"); },
  get compressor() { return tr("mixer.compressor"); },
  get limiter() { return tr("mixer.limiter"); },
  get reverb() { return tr("mixer.reverb"); },
};

interface ChannelStripProps {
  trackId: TrackId;
  active: boolean;
  busNameLookup: Map<string, string>;
  registerStripRef: (key: string, el: HTMLDivElement | null) => void;
  onSelect: (trackId: TrackId) => void;
  adjustVolumeRef: React.RefObject<((steps: number, preview: boolean) => void) | null>;
  adjustPanRef: React.RefObject<((steps: number, preview: boolean) => void) | null>;
}

const MixerChannelStrip = React.memo(function MixerChannelStrip({
  trackId,
  active,
  busNameLookup,
  registerStripRef,
  onSelect,
  adjustVolumeRef,
  adjustPanRef,
}: ChannelStripProps) {
  useLocale();
  const derived = useAppearance((s) => s.derived);
  const meta = useProjectStore((s) => s.trackMetaById[trackId]);
  const mixer = useProjectStore((s) => s.mixerByTrackId[trackId]);
  const keys = useKeymap();
  const temp = useProjectStore(s=>s.monitoring);
  const mute=temp?temp.gates[trackId]==="mute":mixer?.mute;
  const solo=temp?temp.gates[trackId]==="solo":mixer?.solo;
  const updateTrackMixer = useProjectStore((s) => s.updateTrackMixer);
  const volReadoutRef = useRef<HTMLDivElement | null>(null);
  const panReadoutRef = useRef<HTMLSpanElement | null>(null);

  if (!meta || !mixer) return null;

  const trackTokens = derived.trackTokensFor(meta.color, 0, !!meta.color_mode);
  const outLabel =
    mixer.output_target.type === "bus"
      ? busNameLookup.get(mixer.output_target.bus_id) ?? tr("mixer.bus")
      : tr("common.master");

  const openColor = (e: React.MouseEvent) => {
    onSelect(trackId);
    if (useProjectStore.getState().recording.recording) { e.stopPropagation(); return; }
    openMenu(e, trackColorGroups([trackId]));
  };

  return (
    <div
      ref={(el) => registerStripRef(trackId, el)}
      tabIndex={active ? 0 : -1}
      onContextMenu={event => {
        onSelect(trackId);
        const output = mixer.output_target;
        const state = useProjectStore.getState();
        const locked = { disabled: state.recording.recording };
        openMenu(event, trackGroups([trackId], {
          inMixer: true,
          view: [
            item(Volume2, tr("context.resetVolume"), () => updateTrackMixer(trackId, { volume_db: 0 }), { disabled: mixer.volume_db === 0 }),
            item(Crosshair, tr("context.centerPan"), () => updateTrackMixer(trackId, { pan: 0 }), { disabled: mixer.pan === 0 }),
            submenu(Plug, tr("context.output"), [
              [item(AudioLines, tr("common.master"), () => updateTrackMixer(trackId, { output_target: { type: "master" } }),
                { checked: output.type === "master" })],
              Array.from(busNameLookup, ([bus_id, name]) => bus_id !== trackId &&
                item(Layers, name, () => updateTrackMixer(trackId, { output_target: { type: "bus", bus_id } }),
                  { checked: output.type === "bus" && output.bus_id === bus_id })),
            ], locked),
          ],
          more: [
            item(Crosshair, tr("context.showLane"), () => studio("locate", { track: trackId })),
            item(AudioLines, tr("context.editAutomation"), () => studio("show", { tab: "automation", detach: false }), { command: dockCommands.automation }),
          ],
        }));
      }}
      onClick={(event) => {
        onSelect(trackId);
        event.currentTarget.focus({ preventScroll: true });
      }}
      onFocus={(event) => {
        if (
          event.target === event.currentTarget ||
          (event.target as HTMLElement).matches("[data-parameter-slider]")
        ) {
          if (!active) onSelect(trackId);
        }
      }}
      className={`channel-strip ${active ? "active" : ""}`}
      data-active={active}
      data-kind={meta.kind}
    >
      <div className="mixer-strip-head">
        <div className="ui-row-tight">
          <button type="button"
            title={tr("context.color")} aria-label={tr("context.color") + " · " + meta.name}
            onClick={openColor} onContextMenu={openColor}
            className="track-dot"
            style={
              {
                "--track-dot-color": trackTokens.dot,
                "--track-dot-glow": trackTokens.dotGlow,
              } as CSSProperties
            }
          />
          <span className="mixer-strip-name" title={withActionHints(keys, meta.name, "mixer.previous", "mixer.next")}>
            {meta.name}
          </span>
          <TrackIssueIndicator trackId={trackId} />
        </div>
        <div className="mixer-strip-route">
          {meta.kind === "bus" ? tr("mixer.groupBus") : `→ ${outLabel}`}
        </div>
      </div>

      <div className="mixer-fader-bay">
        <ParameterSlider
          aria-label={tr("mixer.volume")}
          title={withActionHints(keys, tr("mixer.volume"), "mixer.gainUp", "mixer.gainDown")}
          adjustmentRef={active ? adjustVolumeRef : undefined}
          automation={{ trackId, target: { type: "volume" } }}
          pendingKey={`vol:${trackId}`}
          commitDebounceMs={200}
          readoutRef={volReadoutRef}
          formatReadout={formatDbReadout}
          min={-60}
          max={6}
          step={0.5}
          defaultValue={0}
          keyboardStep={0.1}
          value={mixer.volume_db}
          onLiveChange={(volume_db) =>
            sendLiveParam({ type: "set_track_volume", track_id: trackId, volume_db })
          }
          onLiveEnd={() => sendLiveParam({ type: "clear_track", track_id: trackId })}
          onValue={(volume_db) => {
            cancelPendingLiveParam(`track:${trackId}`);
            return updateTrackMixer(trackId, { volume_db });
          }}
          vertical
        />
        <StereoMeter trackId={trackId} width={12} height={112} className="fader-meter" />
      </div>

      <div className="mixer-strip-foot">
        <div ref={volReadoutRef} className="mono mixer-vol-readout">
          {formatDbReadout(mixer.volume_db)}
        </div>
        <div className="mixer-pan-row">
          <ParameterSlider
            aria-label={tr("mixer.pan")}
            title={withActionHints(keys, tr("mixer.pan"), "mixer.panLeft", "mixer.panRight")}
            adjustmentRef={active ? adjustPanRef : undefined}
            horizontalKeys
            min={-1}
            max={1}
            step={0.05}
            defaultValue={0}
            keyboardStep={0.1}
            value={mixer.pan}
            automation={{ trackId, target: { type: "pan" } }}
            pendingKey={`pan:${trackId}`}
            commitDebounceMs={200}
            readoutRef={panReadoutRef}
            formatReadout={formatPan}
            onLiveChange={(pan) => sendLiveParam({ type: "set_track_pan", track_id: trackId, pan })}
            onLiveEnd={() => sendLiveParam({ type: "clear_track", track_id: trackId })}
            onValue={(pan) => {
              cancelPendingLiveParam(`track:${trackId}`);
              return updateTrackMixer(trackId, { pan });
            }}
            className="mixer-pan-slider"
          />
          <span ref={panReadoutRef} className="mono mixer-pan-readout">
            {formatPan(mixer.pan)}
          </span>
        </div>
        <div className="mixer-ms-row">
          <button
            type="button"
            className={`trk-mini-btn ui-flex-1 ${mute ? "mute" : ""}`}
            title={withHint(keys, "track.mute", temp ? tr("mixer.monitorMute") : tr("mixer.muteHint", { key: optionKey }))} aria-pressed={mute}
            onClick={(e) => {
              e.stopPropagation();
              void updateTrackMixer(trackId, { mute: !mute }, e.altKey);
            }}
          >
            M
          </button>
          <button
            type="button"
            className={`trk-mini-btn ui-flex-1 ${solo ? "solo" : ""}`}
            disabled={!!temp&&meta.kind==="bus"} title={withHint(keys, "track.solo", temp ? tr("mixer.monitorSolo") : tr("mixer.soloHint", { key: optionKey }))}
            aria-pressed={solo}
            onClick={(e) => {
              e.stopPropagation();
              if (e.altKey && meta.kind==="bus") return;
          void updateTrackMixer(trackId, { solo: !solo }, e.altKey);
            }}
          >
            S
          </button>
        </div>
      </div>
    </div>
  );
});

const MasterChannelStrip = React.memo(function MasterChannelStrip({
  active,
  registerStripRef,
  onSelectMaster,
}: {
  active: boolean;
  registerStripRef: (key: string, el: HTMLDivElement | null) => void;
  onSelectMaster: () => void;
}) {
  useLocale();
  const volumeDb = useProjectStore((s) => s.masterVolumeDb);
  const updateMasterVolume = useProjectStore((s) => s.updateMasterVolume);
  const masterReadoutRef = useRef<HTMLDivElement | null>(null);

  return (
    <div className="mixer-master-dock">
      <div
        ref={(el) => registerStripRef("master", el)}
        tabIndex={active ? 0 : -1}
        className={`channel-strip master ${active ? "active" : ""}`}
        data-active={active}
        data-kind="master"
        onFocus={onSelectMaster}
        onContextMenu={event => {
          onSelectMaster();
          openMenu(event, [
            [item(Volume2, tr("context.resetVolume"), () => updateMasterVolume(0), { disabled: volumeDb === 0 })],
            [item(AudioLines, tr("dock.analysis"), () => studio("show", { tab: "telemetry", detach: false }), { command: dockCommands.telemetry }),
              item(Download, tr("dock.master"), () => studio("show", { tab: "export-master", detach: false }), { command: dockCommands["export-master"] })],
          ]);
        }}
        onClick={(event) => {
          onSelectMaster();
          event.currentTarget.focus({ preventScroll: true });
        }}
      >
        <div className="mixer-master-title">
          {tr("mixer.masterBus")}
          <TrackIssueIndicator trackId={null} />
        </div>
        <div className="mixer-fader-bay">
          <ParameterSlider
            aria-label={tr("mixer.masterVolume")}
            min={-48}
            max={6}
            step={0.5}
            defaultValue={0}
            keyboardStep={0.1}
            value={volumeDb}
            pendingKey="vol:master"
            commitDebounceMs={200}
            readoutRef={masterReadoutRef}
            formatReadout={formatDbReadout}
            onLiveChange={(volume_db) => sendLiveParam({ type: "set_master_volume", volume_db })}
            onLiveEnd={() => sendLiveParam({ type: "clear_master" })}
            onValue={(volume_db) => {
              cancelPendingLiveParam("master");
              return updateMasterVolume(volume_db);
            }}
            vertical
          />
          <StereoMeter width={14} height={112} className="fader-meter master" />
        </div>
        <div className="mixer-strip-foot">
          <div ref={masterReadoutRef} className="mono mixer-vol-readout master">
            {formatDbReadout(volumeDb)}
          </div>
        </div>
      </div>
    </div>
  );
});

const EqSlotCard = React.memo(function EqSlotCard({
  slot,
  eq,
  onUpdateSlot,
}: {
  slot: DspSlot;
  eq: EqParams;
  onUpdateSlot: (slot: DspSlot) => Promise<unknown>;
}) {
  useLocale();
  const [curvePreview, setCurvePreview] = useState<{
    bandIdx: number;
    field: "freq_hz" | "gain_db" | "q";
    value: number;
  }>();

  useEffect(() => {
    setCurvePreview(undefined);
  }, [eq]);

  const mergedEq = useMemo<EqParams>(() => {
    if (!curvePreview) return eq;
    const bands = [...eq.bands] as EqParams["bands"];
    bands[curvePreview.bandIdx] = {
      ...bands[curvePreview.bandIdx],
      [curvePreview.field]: curvePreview.value,
    };
    return { bands };
  }, [eq, curvePreview]);

  const sendLiveEqBand = (
    bandIdx: number,
    patch: Partial<EqParams["bands"][number]>
  ) => {
    const nextBands = [...eq.bands] as EqParams["bands"];
    nextBands[bandIdx] = { ...nextBands[bandIdx], ...patch };
    sendLiveParam({ type: "set_eq", node_id: slot.id, params: { bands: nextBands } });
  };

  return (
    <div className="ui-col">
      <EqCurve params={mergedEq} />
      <div className="dsp-grid-2">
        {eq.bands.map((band, bIdx) => (
          <EqBandCell
            key={bIdx}
            slot={slot}
            eq={eq}
            bandIdx={bIdx}
            band={band}
            onUpdateSlot={onUpdateSlot}
            onLiveBand={(patch) => {
              sendLiveEqBand(bIdx, patch);
              if (patch.freq_hz !== undefined) {
                setCurvePreview({ bandIdx: bIdx, field: "freq_hz", value: patch.freq_hz });
              } else if (patch.gain_db !== undefined) {
                setCurvePreview({ bandIdx: bIdx, field: "gain_db", value: patch.gain_db });
              } else if (patch.q !== undefined) {
                setCurvePreview({ bandIdx: bIdx, field: "q", value: patch.q });
              }
            }}
            onLiveEnd={() => {
              setCurvePreview(undefined);
              sendLiveParam({ type: "clear_dsp", node_id: slot.id });
            }}
          />
        ))}
      </div>
    </div>
  );
});

const EqBandCell = React.memo(function EqBandCell({
  slot,
  eq,
  bandIdx,
  band,
  onUpdateSlot,
  onLiveBand,
  onLiveEnd,
}: {
  slot: DspSlot;
  eq: EqParams;
  bandIdx: number;
  band: EqParams["bands"][number];
  onUpdateSlot: (slot: DspSlot) => Promise<unknown>;
  onLiveBand: (patch: Partial<EqParams["bands"][number]>) => void;
  onLiveEnd: () => void;
}) {
  useLocale();
  const freqRef = useRef<HTMLSpanElement | null>(null);
  const gainRef = useRef<HTMLSpanElement | null>(null);
  const qRef = useRef<HTMLSpanElement | null>(null);

  return (
    <div className={`dsp-param-cell ${band.enabled ? "" : "bypassed"}`}
      onContextMenu={e => {
        const update = (change: Partial<typeof band>) => {
          const bands = [...eq.bands] as EqParams["bands"];
          bands[bandIdx] = { ...band, ...change };
          return onUpdateSlot({ ...slot, kind: { type: "parametric_eq", bands } });
        };
        const eqDefault = nativeDefaults("eq");
        openMenu(e, [[
          item(Power, tr("context.bypass"), () => update({ enabled: !band.enabled }), { checked: !band.enabled }),
          eqDefault.type === "parametric_eq" && !!eqDefault.bands[bandIdx] &&
            item(RotateCcw, tr("context.reset"), () => update(eqDefault.bands[bandIdx])),
        ]]);
      }}>
      <div className="ui-row-between">
        <button
          type="button"
          className={`pill-btn compact dsp-band-toggle ${band.enabled ? "active" : ""}`}
          title={band.enabled ? tr("mixer.bypassBand") : tr("mixer.enableBand")}
          onClick={() => {
            const nextBands = [...eq.bands] as EqParams["bands"];
            nextBands[bandIdx] = { ...band, enabled: !band.enabled };
            void onUpdateSlot({ ...slot, kind: { type: "parametric_eq", bands: nextBands } });
          }}
        >
          {tr("mixer.band", { band: bandIdx + 1 })}
        </button>
        <Select<EqFilterType>
          label={tr("mixer.filterType", { band: bandIdx + 1 })}
          variant="compact"
          searchable={false}
          width="66px"
          value={band.filter_type}
          onChange={(value) => {
            const nextBands = [...eq.bands] as EqParams["bands"];
            nextBands[bandIdx] = { ...band, filter_type: value };
            void onUpdateSlot({ ...slot, kind: { type: "parametric_eq", bands: nextBands } });
          }}
          options={[
            { value: "high_pass", label: tr("mixer.highPass") },
            { value: "low_shelf", label: tr("mixer.lowShelf") },
            { value: "bell", label: tr("mixer.bell") },
            { value: "high_shelf", label: tr("mixer.highShelf") },
            { value: "low_pass", label: tr("mixer.lowPass") },
          ]}
        />
      </div>
      <div className="dsp-param-row">
        <span className="dsp-param-label">{tr("mixer.frequency")}</span>
        <ParameterSlider
          aria-label={tr("mixer.bandFrequency", { band: bandIdx + 1 })}
          min={0}
          max={1}
          step={0.004}
          keyboardStep={0.015}
          value={freqToNorm(band.freq_hz)}
          pendingKey={`dsp:${slot.id}:eq:${bandIdx}:freq`}
          commitDebounceMs={200}
          readoutRef={freqRef}
          formatReadout={formatEqFreqReadout}
          className="ui-flex-1"
          onLiveChange={(norm) => onLiveBand({ freq_hz: normToFreq(norm) })}
          onLiveEnd={onLiveEnd}
          onValue={(norm) => {
            cancelPendingLiveParam(`dsp:${slot.id}`);
            const nextBands = [...eq.bands] as EqParams["bands"];
            nextBands[bandIdx] = { ...band, freq_hz: normToFreq(norm) };
            return onUpdateSlot({ ...slot, kind: { type: "parametric_eq", bands: nextBands } });
          }}
        />
        <span ref={freqRef} className="mono dsp-param-val">
          {formatEqFreqReadout(freqToNorm(band.freq_hz))}
        </span>
      </div>
      <div className="dsp-param-row">
        <span className="dsp-param-label">{tr("mixer.gain")}</span>
        <ParameterSlider
          aria-label={tr("mixer.bandGain", { band: bandIdx + 1 })}
          min={-15}
          max={15}
          step={0.5}
          defaultValue={0}
          value={band.gain_db}
          pendingKey={`dsp:${slot.id}:eq:${bandIdx}:gain`}
          commitDebounceMs={200}
          readoutRef={gainRef}
          formatReadout={formatEqGainReadout}
          className="ui-flex-1"
          onLiveChange={(gain_db) => onLiveBand({ gain_db })}
          onLiveEnd={onLiveEnd}
          onValue={(gain_db) => {
            cancelPendingLiveParam(`dsp:${slot.id}`);
            const nextBands = [...eq.bands] as EqParams["bands"];
            nextBands[bandIdx] = { ...band, gain_db };
            return onUpdateSlot({ ...slot, kind: { type: "parametric_eq", bands: nextBands } });
          }}
        />
        <span ref={gainRef} className="mono dsp-param-val">
          {formatEqGainReadout(band.gain_db)}
        </span>
      </div>
      <div className="dsp-param-row">
        <span className="dsp-param-label">{tr("mixer.quality")}</span>
        <ParameterSlider
          aria-label={tr("mixer.bandQ", { band: bandIdx + 1 })}
          min={0.3}
          max={8}
          step={0.1}
          defaultValue={1}
          value={band.q}
          pendingKey={`dsp:${slot.id}:eq:${bandIdx}:q`}
          commitDebounceMs={200}
          readoutRef={qRef}
          formatReadout={formatEqQReadout}
          className="ui-flex-1"
          onLiveChange={(q) => onLiveBand({ q })}
          onLiveEnd={onLiveEnd}
          onValue={(q) => {
            cancelPendingLiveParam(`dsp:${slot.id}`);
            const nextBands = [...eq.bands] as EqParams["bands"];
            nextBands[bandIdx] = { ...band, q };
            return onUpdateSlot({ ...slot, kind: { type: "parametric_eq", bands: nextBands } });
          }}
        />
        <span ref={qRef} className="mono dsp-param-val">
          {formatEqQReadout(band.q)}
        </span>
      </div>
    </div>
  );
});

interface NativeParamCellProps {
  label: string;
  min: number;
  max: number;
  step: number;
  defaultValue: number;
  value: number;
  pendingKey: string;
  format: (v: number) => string;
  onLiveChange?: (v: number) => void;
  onLiveEnd?: () => void;
  onValue: (v: number) => Promise<unknown>;
}

const NativeParamCell = React.memo(function NativeParamCell({
  label,
  min,
  max,
  step,
  defaultValue,
  value,
  pendingKey,
  format,
  onLiveChange,
  onLiveEnd,
  onValue,
}: NativeParamCellProps) {
  useLocale();
  const readoutRef = useRef<HTMLSpanElement | null>(null);
  return (
    <div className="dsp-param-cell">
      <div className="ui-row-between">
        <span className="ui-text-2">{label}</span>
        <span ref={readoutRef} className="mono ui-fw-semi">
          {format(value)}
        </span>
      </div>
      <ParameterSlider
        aria-label={label}
        min={min}
        max={max}
        step={step}
        defaultValue={defaultValue}
        value={value}
        pendingKey={pendingKey}
        commitDebounceMs={200}
        readoutRef={readoutRef}
        formatReadout={format}
        className="ui-w-full"
        onLiveChange={onLiveChange}
        onLiveEnd={onLiveEnd}
        onValue={onValue}
      />
    </div>
  );
});

const CompressorSlotCard = React.memo(function CompressorSlotCard({
  slot,
  comp,
  onUpdateSlot,
}: {
  slot: DspSlot;
  comp: CompressorParams;
  onUpdateSlot: (slot: DspSlot) => Promise<unknown>;
}) {
  useLocale();
  const fields: [string, keyof CompressorParams, number, number, number, string, number][] = [
    [tr("mixer.threshold"), "threshold_db", -48, 0, 0.5, "dB", -18],
    [tr("mixer.ratio"), "ratio", 1, 16, 0.2, ":1", 3],
    [tr("mixer.attack"), "attack_ms", 1, 120, 1, "ms", 12],
    [tr("mixer.release"), "release_ms", 20, 800, 10, "ms", 140],
    [tr("mixer.knee"), "knee_db", 0, 24, 0.5, "dB", 4],
    [tr("mixer.makeup"), "makeup_db", -6, 18, 0.5, "dB", 0],
  ];
  return (
    <div className="dsp-grid-2">
      {fields.map(([label, field, min, max, step, unit, defVal]) => (
        <NativeParamCell
          key={field}
          label={label}
          min={min}
          max={max}
          step={step}
          defaultValue={defVal}
          value={comp[field]}
          pendingKey={`dsp:${slot.id}:comp:${field}`}
          format={(v) => `${v.toFixed(1)}${unit}`}
          onLiveChange={(v) =>
            sendLiveParam({
              type: "set_compressor",
              node_id: slot.id,
              params: { ...comp, [field]: v },
            })
          }
          onLiveEnd={() => sendLiveParam({ type: "clear_dsp", node_id: slot.id })}
          onValue={(v) => {
            cancelPendingLiveParam(`dsp:${slot.id}`);
            return onUpdateSlot({ ...slot, kind: { type: "compressor", ...comp, [field]: v } });
          }}
        />
      ))}
    </div>
  );
});

const LimiterSlotCard = React.memo(function LimiterSlotCard({
  slot,
  lim,
  onUpdateSlot,
}: {
  slot: DspSlot;
  lim: LimiterParams;
  onUpdateSlot: (slot: DspSlot) => Promise<unknown>;
}) {
  useLocale();
  const fields: [string, keyof LimiterParams, number, number, number, string, number][] = [
    [tr("mixer.ceiling"), "ceiling_db", -12, 0, 0.2, "dB", -1],
    [tr("mixer.release"), "release_ms", 10, 500, 10, "ms", 80],
    [tr("mixer.lookahead"), "lookahead_samples", 0, 512, 16, "smp", 64],
  ];
  return (
    <div className="dsp-grid-2">
      {fields.map(([label, field, min, max, step, unit, defVal]) => (
        <NativeParamCell
          key={field}
          label={label}
          min={min}
          max={max}
          step={step}
          defaultValue={defVal}
          value={lim[field]}
          pendingKey={`dsp:${slot.id}:lim:${field}`}
          format={(v) => `${field === "ceiling_db" ? v.toFixed(1) : Math.round(v)}${unit}`}
          onLiveChange={
            field === "lookahead_samples"
              ? undefined
              : (v) =>
                  sendLiveParam({
                    type: "set_limiter",
                    node_id: slot.id,
                    ceiling_db: field === "ceiling_db" ? v : lim.ceiling_db,
                    release_ms: field === "release_ms" ? v : lim.release_ms,
                  })
          }
          onLiveEnd={
            field === "lookahead_samples"
              ? undefined
              : () => sendLiveParam({ type: "clear_dsp", node_id: slot.id })
          }
          onValue={(v) => {
            cancelPendingLiveParam(`dsp:${slot.id}`);
            return onUpdateSlot({ ...slot, kind: { type: "limiter", ...lim, [field]: v } });
          }}
        />
      ))}
    </div>
  );
});

const ReverbSlotCard = React.memo(function ReverbSlotCard({
  slot,
  rev,
  onUpdateSlot,
}: {
  slot: DspSlot;
  rev: ReverbParams;
  onUpdateSlot: (slot: DspSlot) => Promise<unknown>;
}) {
  useLocale();
  const fields: [string, keyof ReverbParams, number, number, number, string, number][] = [
    [tr("mixer.room"), "room_size", 0, 1, 0.02, "", 0.72],
    [tr("mixer.damping"), "damping", 0, 1, 0.02, "", 0.48],
    [tr("mixer.wet"), "wet", 0, 1, 0.02, "", 0.35],
    [tr("mixer.dry"), "dry", 0, 1, 0.02, "", 0.85],
    [tr("mixer.width"), "width", 0, 1, 0.02, "", 0.9],
    [tr("mixer.preDelay"), "pre_delay_ms", 0, 120, 2, "ms", 18],
  ];
  return (
    <div className="dsp-grid-2">
      {fields.map(([label, field, min, max, step, unit, defVal]) => (
        <NativeParamCell
          key={field}
          label={label}
          min={min}
          max={max}
          step={step}
          defaultValue={defVal}
          value={rev[field]}
          pendingKey={`dsp:${slot.id}:rev:${field}`}
          format={(v) => `${field === "pre_delay_ms" ? Math.round(v) : v.toFixed(2)}${unit}`}
          onLiveChange={(v) =>
            sendLiveParam({
              type: "set_reverb",
              node_id: slot.id,
              params: { ...rev, [field]: v },
            })
          }
          onLiveEnd={() => sendLiveParam({ type: "clear_dsp", node_id: slot.id })}
          onValue={(v) => {
            cancelPendingLiveParam(`dsp:${slot.id}`);
            return onUpdateSlot({ ...slot, kind: { type: "reverb", ...rev, [field]: v } });
          }}
        />
      ))}
    </div>
  );
});

function nativeDefaults(kind: "eq" | "comp" | "limiter" | "reverb"): DspKind {
  return kind === "eq"
      ? {
          type: "parametric_eq",
          bands: [
            { enabled: true, filter_type: "high_pass", freq_hz: 60, gain_db: 0, q: 0.707 },
            { enabled: true, filter_type: "bell", freq_hz: 320, gain_db: 0, q: 1.0 },
            { enabled: true, filter_type: "bell", freq_hz: 2400, gain_db: 0, q: 1.0 },
            { enabled: true, filter_type: "high_shelf", freq_hz: 8500, gain_db: 0, q: 0.707 },
          ],
        }
      : kind === "comp"
        ? {
            type: "compressor",
            threshold_db: -18,
            ratio: 3,
            attack_ms: 12,
            release_ms: 140,
            knee_db: 4,
            makeup_db: 1.5,
          }
        : kind === "reverb"
          ? {
              type: "reverb",
              room_size: 0.72,
              damping: 0.48,
              wet: 0.35,
              dry: 0.85,
              width: 0.9,
              pre_delay_ms: 18,
            }
          : { type: "limiter", ceiling_db: -1, release_ms: 80, lookahead_samples: 64 };
}

const DspSlotCard = React.memo(function DspSlotCard({
  slot,
  slotIdx,
  totalSlots,
  focusTrackId,
  onUpdateSlot,
  onRemoveSlot,
  onMoveSlot,
  onDuplicateSlot,
  onOpenVst3Editor,
  onSyncVst3State,
}: {
  slot: DspSlot;
  slotIdx: number;
  totalSlots: number;
  focusTrackId: TrackId | null;
  onUpdateSlot: (slot: DspSlot) => Promise<unknown>;
  onRemoveSlot: (slotId: string) => Promise<unknown>;
  onMoveSlot: (idx: number, delta: -1 | 1) => void;
  onDuplicateSlot: (idx: number) => void;
  onOpenVst3Editor: (instanceId: string) => Promise<void>;
  onSyncVst3State: (instanceId: string) => Promise<void>;
}) {
  useLocale();
  return (
    <div
      tabIndex={0}
      className={`dsp-module ${slot.enabled ? "" : "bypassed"}`}
      onContextMenu={e => {
        const kind = slot.kind;
        const label = kind.type === "external_vst3" ? kind.plugin_name : DSP_TITLES[kind.type] ?? kind.type;
        const locked = useProjectStore.getState().recording.recording;
        const preset = kind.type === "parametric_eq" ? "eq" : kind.type === "compressor" ? "comp"
          : kind.type === "reverb" || kind.type === "limiter" ? kind.type : undefined;
        openMenu(e, [
          [
            item(Power, tr("context.bypass"), () => onUpdateSlot({ ...slot, enabled: !slot.enabled }), { checked: !slot.enabled }),
            kind.type === "external_vst3" && item(Plug, tr("arrangement.editor"), () => onOpenVst3Editor(kind.instance_id)),
            kind.type === "external_vst3" && item(RefreshCw, tr("context.snapshotFx"), () => onSyncVst3State(kind.instance_id), { disabled: locked }),
            !!preset && item(RotateCcw, tr("context.reset"), () => onUpdateSlot({ ...slot, kind: nativeDefaults(preset) }), { disabled: locked }),
          ],
          [
            item(ChevronUp, tr("mixer.moveUp"), () => onMoveSlot(slotIdx, -1), { disabled: locked || slotIdx === 0 }),
            item(ChevronDown, tr("mixer.moveDown"), () => onMoveSlot(slotIdx, 1), { disabled: locked || slotIdx === totalSlots - 1 }),
            item(CopyPlus, tr("context.duplicateFx"), () => onDuplicateSlot(slotIdx), { disabled: locked }),
          ],
          [!!focusTrackId && item(Pin, tr("context.pin"), () => useAgentStore.getState().pinReference({
            kind: "effect", id: slot.id, track_id: focusTrackId, label,
            details: { effect: kind.type, enabled: slot.enabled },
          }))],
          [item(Trash2, tr("mixer.remove"), () => onRemoveSlot(slot.id), { disabled: locked, danger: true })],
        ]);
      }}
      onFocus={() => {
        if (focusTrackId) {
          useAgentStore.getState().setFocus({
            kind: "effect",
            id: slot.id,
            track_id: focusTrackId,
            label:
              slot.kind.type === "external_vst3"
                ? slot.kind.plugin_name
                : DSP_TITLES[slot.kind.type] ?? slot.kind.type,
            details: { effect: slot.kind.type, enabled: slot.enabled },
          });
        }
      }}
    >
      <div className="ui-row-between">
        <div className="ui-row-tight ui-min-w-0">
          <strong className="ui-fs-xs ui-truncate">
            {slot.kind.type === "external_vst3"
              ? slot.kind.plugin_name
              : DSP_TITLES[slot.kind.type] ?? slot.kind.type}
          </strong>
          {slot.kind.type === "external_vst3" && (slot.kind.reported_latency_samples ?? 0) > 0 && (
            <span className="badge badge-warn mono">
              PDC {slot.kind.reported_latency_samples} smp
            </span>
          )}
        </div>

        <div className="ui-row-tight ui-shrink-0">
          {totalSlots > 1 && (
            <>
              <button
                type="button"
                className="icon-btn xs"
                title={tr("mixer.moveUp")}
                disabled={slotIdx === 0}
                onClick={() => onMoveSlot(slotIdx, -1)}
              >
                <ChevronUp size={12} />
              </button>
              <button
                type="button"
                className="icon-btn xs"
                title={tr("mixer.moveDown")}
                disabled={slotIdx === totalSlots - 1}
                onClick={() => onMoveSlot(slotIdx, 1)}
              >
                <ChevronDown size={12} />
              </button>
            </>
          )}
          {slot.kind.type === "external_vst3" && (
            <>
              <button
                type="button"
                className="pill-btn compact active-ai"
                onClick={() => {
                  if (slot.kind.type === "external_vst3") {
                    void onOpenVst3Editor(slot.kind.instance_id);
                  }
                }}
              >
                {tr("mixer.editor")}
              </button>
              <button
                type="button"
                className="pill-btn compact active"
                onClick={() => {
                  if (slot.kind.type === "external_vst3") {
                    void onSyncVst3State(slot.kind.instance_id);
                  }
                }}
              >
                {tr("mixer.sync")}
              </button>
            </>
          )}
          <button
            type="button"
            className={`pill-btn compact ${slot.enabled ? "active" : "warn"}`}
            aria-pressed={slot.enabled}
            title={slot.enabled ? tr("mixer.bypassHint") : tr("mixer.enableHint")}
            onClick={() => void onUpdateSlot({ ...slot, enabled: !slot.enabled })}
          >
            {slot.enabled ? tr("common.enabled") : tr("mixer.bypassed")}
          </button>
          <button
            type="button"
            className="icon-btn compact danger"
            title={tr("mixer.remove")}
            onClick={() => void onRemoveSlot(slot.id)}
          >
            <Trash2 size={12} />
          </button>
        </div>
      </div>

      {slot.kind.type === "external_vst3" && (
        <div className="ui-row-between ui-fs-xs ui-text-2">
          <span>{tr("mixer.vendor", { vendor: slot.kind.vendor || "VST3" })}</span>
          <span className="mono ui-text-accent">
            {slot.kind.state_blob ? tr("mixer.synced") : tr("mixer.default")}
          </span>
        </div>
      )}

      {slot.kind.type === "parametric_eq" && (
        <EqSlotCard slot={slot} eq={slot.kind} onUpdateSlot={onUpdateSlot} />
      )}
      {slot.kind.type === "compressor" && (
        <CompressorSlotCard slot={slot} comp={slot.kind} onUpdateSlot={onUpdateSlot} />
      )}
      {slot.kind.type === "limiter" && (
        <LimiterSlotCard slot={slot} lim={slot.kind} onUpdateSlot={onUpdateSlot} />
      )}
      {slot.kind.type === "reverb" && (
        <ReverbSlotCard slot={slot} rev={slot.kind} onUpdateSlot={onUpdateSlot} />
      )}
    </div>
  );
});

const DspRackPane = React.memo(function DspRackPane({
  mixerScope,
  masterSelected,
  targetTrackId,
  onCollapseRack,
}: {
  mixerScope: string;
  masterSelected: boolean;
  targetTrackId: TrackId | null;
  onCollapseRack?: () => void;
}) {
  useLocale();
  const activeChain = useProjectStore((s) =>
    masterSelected
      ? s.masterDspChain
      : targetTrackId
        ? s.dspByTrackId[targetTrackId] ?? EMPTY_SLOTS
        : EMPTY_SLOTS
  );
  const rackTargetName = useProjectStore((s) =>
    masterSelected
      ? tr("mixer.masterBus")
      : targetTrackId
        ? s.trackMetaById[targetTrackId]?.name ?? tr("mixer.noTrack")
        : tr("mixer.noTrack")
  );
  const vst3Plugins = useProjectStore((s) => s.vst3Plugins);
  const executeCommand = useProjectStore((s) => s.executeCommand);
  const openVst3Editor = useProjectStore((s) => s.openVst3Editor);
  const syncVst3State = useProjectStore((s) => s.syncVst3State);

  const vst3Effects = useMemo(
    () => vst3Plugins.filter((plugin) => !plugin.is_instrument),
    [vst3Plugins]
  );

  const updateMasterChain = useCallback(
    (dsp_chain: DspSlot[]) =>
      executeCommand({ type: "update_master_bus", volume_db: null, dsp_chain }),
    [executeCommand]
  );

  const updateSlot = useCallback(
    (slot: DspSlot) => {
      if (masterSelected) {
        return updateMasterChain(
          useProjectStore
            .getState()
            .masterDspChain.map((item) => (item.id === slot.id ? slot : item))
        );
      }
      if (!targetTrackId) return Promise.resolve(false);
      return executeCommand({ type: "update_dsp_slot", track_id: targetTrackId, slot });
    },
    [executeCommand, masterSelected, targetTrackId, updateMasterChain]
  );

  const removeSlot = useCallback(
    (slotId: string) => {
      if (masterSelected) {
        return updateMasterChain(
          useProjectStore.getState().masterDspChain.filter((item) => item.id !== slotId)
        );
      }
      if (!targetTrackId) return Promise.resolve(false);
      return executeCommand({ type: "remove_dsp_slot", track_id: targetTrackId, node_id: slotId });
    },
    [executeCommand, masterSelected, targetTrackId, updateMasterChain]
  );

  const moveSlot = useCallback(
    (index: number, delta: -1 | 1) => {
      const nextIdx = index + delta;
      if (nextIdx < 0 || nextIdx >= activeChain.length) return;
      const next = [...activeChain];
      const [moved] = next.splice(index, 1);
      next.splice(nextIdx, 0, moved);
      if (masterSelected) {
        void updateMasterChain(next);
      } else if (targetTrackId) {
        void executeCommand({
          type: "reorder_dsp_chain",
          track_id: targetTrackId,
          ordered_node_ids: next.map((item) => item.id),
        });
      }
    },
    [activeChain, executeCommand, masterSelected, targetTrackId, updateMasterChain]
  );

  const addDsp = (kind: "eq" | "comp" | "limiter" | "reverb") => {
    if (!masterSelected && !targetTrackId) return;
    const dspKind = nativeDefaults(kind);

    const slot: DspSlot = { id: newUuid(), enabled: true, kind: dspKind };
    if (masterSelected) {
      void updateMasterChain([...activeChain, slot]);
    } else if (targetTrackId) {
      void executeCommand({ type: "insert_dsp_slot", track_id: targetTrackId, index: null, slot });
    }
  };

  const addVst3Dsp = (desc: Vst3PluginDescriptor) => {
    if (!masterSelected && !targetTrackId) return;
    const slot: DspSlot = {
      id: newUuid(),
      enabled: true,
      kind: {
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
    };
    if (masterSelected) {
      void updateMasterChain([...activeChain, slot]);
    } else if (targetTrackId) {
      void executeCommand({ type: "insert_dsp_slot", track_id: targetTrackId, index: null, slot });
    }
  };

  const duplicateSlot = useCallback((index: number) => {
    const slot = structuredClone(activeChain[index]);
    slot.id = newUuid();
    if (slot.kind.type === "external_vst3") slot.kind.instance_id = newUuid();
    if (masterSelected) {
      void updateMasterChain([...activeChain.slice(0, index + 1), slot, ...activeChain.slice(index + 1)]);
    } else if (targetTrackId) {
      void executeCommand({ type: "insert_dsp_slot", track_id: targetTrackId, slot, index: index + 1 });
    }
  }, [activeChain, masterSelected, targetTrackId, updateMasterChain, executeCommand]);

  const setEnabled = (enabled: boolean) => {
    const slots = activeChain.map(slot => ({ ...slot, enabled }));
    if (masterSelected) return updateMasterChain(slots);
    if (targetTrackId) return executeCommand({ type: "batch", commands: slots.map(slot => ({
      type: "update_dsp_slot", track_id: targetTrackId, slot,
    })) });
  };

  return (
    <div
      className="mixer-rack-pane"
      onContextMenu={e => {
        const locked = { disabled: (!masterSelected && !targetTrackId) || useProjectStore.getState().recording.recording };
        openMenu(e, [
          [
            item(Plus, tr("mixer.eq"), () => addDsp("eq"), locked),
            item(Plus, tr("mixer.compressor"), () => addDsp("comp"), locked),
            item(Plus, tr("mixer.limiter"), () => addDsp("limiter"), locked),
            item(Plus, tr("mixer.reverb"), () => addDsp("reverb"), locked),
            submenu(Plug, tr("mixer.insertVst"), [vst3Effects.map(desc =>
              item(Plug, desc.name, () => addVst3Dsp(desc)))], locked),
          ],
          [
            item(Power, tr("context.bypassAll"), () => setEnabled(false), { disabled: !activeChain.some(s => s.enabled) }),
            item(Power, tr("context.enableAll"), () => setEnabled(true), { disabled: !activeChain.some(s => !s.enabled) }),
          ],
          [onCollapseRack && item(PanelRightClose, tr("mixer.collapse"), onCollapseRack)],
        ]);
      }}
      key={`${mixerScope}:${masterSelected ? "master" : targetTrackId ?? ""}`}
    >
      <div className="ui-row-between ui-row-wrap">
        <div className="ui-min-w-0 ui-flex-1">
          <strong className="ui-fs-md">{tr("mixer.rackTitle", { target: rackTargetName })}</strong>
          <div className="ui-fs-2xs ui-text-3">
            {tr("mixer.rackHint")}
          </div>
        </div>
        {onCollapseRack && (
          <button
            type="button"
            className="icon-btn compact"
            title={tr("mixer.collapse")}
            onClick={onCollapseRack}
          >
            <PanelRightClose size={13} />
          </button>
        )}
      </div>
      <div className="ui-row-wrap">
          <button type="button" className="pill-btn compact active" onClick={() => addDsp("eq")}>
            <Plus size={11} /> EQ
          </button>
          <button type="button" className="pill-btn compact" onClick={() => addDsp("comp")}>
            <Plus size={11} />{tr("mixer.compress")}
          </button>
          <button type="button" className="pill-btn compact" onClick={() => addDsp("limiter")}>
            <Plus size={11} />{tr("mixer.limit")}
          </button>
          <button type="button" className="pill-btn compact" onClick={() => addDsp("reverb")}>
            <Plus size={11} />{tr("mixer.verb")}
          </button>
          {vst3Effects.length > 0 && (
            <Select
              value="+ VST3"
              variant="compact"
              searchable
              label={tr("mixer.insertVst")}
              menuWidth={240}
              width="82px"
              onChange={(value) => {
                const desc = vst3Effects.find((p) => (p.installation_id ?? p.plugin_id) === value);
                if (desc) addVst3Dsp(desc);
              }}
              options={vst3Effects.map((p) => ({
                value: p.installation_id ?? p.plugin_id,
                label: p.name,
                description: p.vendor,
                group: tr("mixer.vst"),
              }))}
            />
          )}
      </div>

      {activeChain.length === 0 && (
        <div className="dsp-rack-empty">
          {tr("mixer.empty", { target: masterSelected ? tr("mixer.masterBus") : tr("common.track") })}
        </div>
      )}

      {activeChain.map((slot, slotIdx) => (
        <DspSlotCard
          key={slot.id}
          slot={slot}
          slotIdx={slotIdx}
          totalSlots={activeChain.length}
          focusTrackId={masterSelected ? null : targetTrackId}
          onUpdateSlot={updateSlot}
          onRemoveSlot={removeSlot}
          onMoveSlot={moveSlot}
          onDuplicateSlot={duplicateSlot}
          onOpenVst3Editor={openVst3Editor}
          onSyncVst3State={syncVst3State}
        />
      ))}
    </div>
  );
});

export const MixerConsole: React.FC<{ mode?: "docked" | "detached" }> = ({
  mode = "docked",
}) => {
  const trackIds = useProjectStore((s) => s.trackIds);
  const trackMetaById = useProjectStore((s) => s.trackMetaById);
  const projectId = useProjectStore((s) => s.project?.id ?? null);
  const sessionId = useProjectStore((s) => s.projectVersion?.session_id ?? null);
  const branch = useProjectStore((s) => s.projectVersion?.branch ?? "");
  const selectedTrackId = useProjectStore((s) => s.selectedTrackId);
  const selectTrack = useProjectStore((s) => s.selectTrack);

  const wrapRef = useRef<HTMLDivElement | null>(null);
  const adjustVolume = useRef<(steps: number, preview: boolean) => void>(null);
  const adjustPan = useRef<(steps: number, preview: boolean) => void>(null);
  const stripRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const jumped=useStudioFocus(s=>s.target);
  const [masterSelected, setMasterSelected] = useState(false);
  const [channelFilter, setChannelFilter] = useState<"all" | "tracks" | "buses">("all");
  const [showMasterZone, setShowMasterZone] = useState(true);
  const [rackPref, setRackPref] = useState<"auto" | "open" | "closed">("auto");
  const [compactWidth, setCompactWidth] = useState(false);

  useEffect(() => {
    setMasterSelected(false);
    if(selectedTrackId&&selectedTrackId===jumped?.track){
      setChannelFilter("all");
      const id=requestAnimationFrame(()=>stripRefs.current[selectedTrackId]?.scrollIntoView({inline:"center",block:"nearest"}));
      return ()=>cancelAnimationFrame(id);
    }
  }, [selectedTrackId, projectId,jumped]);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const syncWidth = () => {
      setCompactWidth(el.clientWidth > 0 && el.clientWidth < 760);
    };
    syncWidth();
    const observer = new ResizeObserver(syncWidth);
    observer.observe(el);
    return () => observer.disconnect();
  }, [projectId]);

  const effectiveTrackId = useMemo(
    () =>
      masterSelected
        ? null
        : selectedTrackId && trackIds.includes(selectedTrackId)
          ? selectedTrackId
          : trackIds[0] ?? null,
    [masterSelected, trackIds, selectedTrackId]
  );

  const busNameLookup = useMemo(() => {
    const map = new Map<string, string>();
    for (const id of trackIds) {
      const meta = trackMetaById[id];
      if (meta?.kind === "bus") map.set(id, meta.name);
    }
    return map;
  }, [trackIds, trackMetaById]);

  const visibleTrackIds = useMemo(() => {
    if (mode !== "detached" || channelFilter === "all") return trackIds;
    return trackIds.filter((id) => {
      const kind = trackMetaById[id]?.kind;
      return channelFilter === "buses" ? kind === "bus" : kind !== "bus";
    });
  }, [mode, channelFilter, trackIds, trackMetaById]);

  const registerStripRef = useCallback((key: string, el: HTMLDivElement | null) => {
    stripRefs.current[key] = el;
  }, []);

  const handleSelectTrack = useCallback(
    (trackId: TrackId) => {
      setMasterSelected(false);
      selectTrack(trackId);
    },
    [selectTrack]
  );

  const handleSelectMaster = useCallback(() => {
    setMasterSelected(true);
  }, []);

  const masterVisible = mode === "docked" || showMasterZone;

  const stepTrackSelection = useCallback(
    (currentTrackId: string | "master", delta: -1 | 1) => {
      const order = masterVisible ? [...visibleTrackIds, "master"] : [...visibleTrackIds];
      const idx = order.indexOf(currentTrackId);
      if (idx < 0) return;
      const nextId = order[Math.max(0, Math.min(order.length - 1, idx + delta))];
      if (nextId === "master") {
        setMasterSelected(true);
      } else {
        setMasterSelected(false);
        selectTrack(nextId);
      }
      requestAnimationFrame(() => stripRefs.current[nextId]?.focus({ preventScroll: true }));
    },
    [visibleTrackIds, masterVisible, selectTrack]
  );

  useCommandScope(wrapRef, () => {
    const track = effectiveTrackId && visibleTrackIds.includes(effectiveTrackId) ? effectiveTrackId : undefined;
    const current = masterSelected ? "master" : track;
    const step = (delta: -1 | 1) => action(() => stepTrackSelection(current!, delta), !current);
    const nudge = (slider: typeof adjustVolume, direction: number) => {
      const adjust = slider.current;
      return action(steps => adjust?.(direction * steps, false), !track || !adjust,
        steps => adjust?.(direction * steps, true));
    };
    return {
      panel: "mixer", target: JSON.stringify([current, channelFilter]), track,
      actions: {
        ...duplicationActions(track ? [track] : []),
        "mixer.gainUp": nudge(adjustVolume, 1), "mixer.gainDown": nudge(adjustVolume, -1),
        "mixer.panLeft": nudge(adjustPan, -1), "mixer.panRight": nudge(adjustPan, 1),
        "mixer.previous": step(-1), "mixer.next": step(1),
      },
    };
  });

  if (!projectId) return null;

  const mixerScope = `${sessionId ?? projectId}:${branch}`;
  const busCount = busNameLookup.size;
  const trackCount = Math.max(0, trackIds.length - busCount);
  const showRack = rackPref === "open" ? true : rackPref === "closed" ? false : !compactWidth;
  const focusLabel = masterSelected
    ? tr("mixer.masterBus")
    : effectiveTrackId
      ? trackMetaById[effectiveTrackId]?.name ?? tr("mixer.noTrack")
      : tr("mixer.noTrack");

  return (
    <div ref={wrapRef} data-command-scope="mixer" className="mixer-console-wrap" data-layout={mode}
      onContextMenu={e => openMenu(e, [
        [
          item(PanelRightOpen, tr("mixer.rack"), () => setRackPref(showRack ? "closed" : "open"), { checked: showRack }),
          mode === "detached" && item(Gauge, tr("common.master"), () => setShowMasterZone(!showMasterZone), { checked: showMasterZone }),
        ],
        mode === "detached" ? [
          item(Sliders, tr("context.allChannels"), () => setChannelFilter("all"), { checked: channelFilter === "all" }),
          item(AudioWaveform, tr("common.track"), () => setChannelFilter("tracks"), { checked: channelFilter === "tracks" }),
          item(Layers, tr("mixer.bus"), () => setChannelFilter("buses"), { checked: channelFilter === "buses" }),
        ] : [],
        [organizeColors()],
      ])}>
      {mode === "detached" && (
        <WindowToolbar className="mixer-zone-bar">
          <div className="ui-row">
            <ToolbarHeading>
              <span className="ui-row-tight ui-fs-sm ui-fw-semi">
                <Sliders size={13} className="ui-text-accent" />
                <span>{tr("mixer.console")}</span>
              </span>
            </ToolbarHeading>
            <span className="badge mono">
              {tr("mixer.counts", { tracks: trackCount, buses: busCount })}
            </span>
            <div className="tb-segment" role="group" aria-label={tr("mixer.filter")}>
              <button
                type="button"
                className={`tb-seg-btn ${channelFilter === "all" ? "active" : ""}`}
                onClick={() => setChannelFilter("all")}
              >
                {tr("common.all")}
              </button>
              <button
                type="button"
                className={`tb-seg-btn ${channelFilter === "tracks" ? "active" : ""}`}
                onClick={() => setChannelFilter("tracks")}
              >
                {tr("common.track")}
              </button>
              <button
                type="button"
                className={`tb-seg-btn ${channelFilter === "buses" ? "active" : ""}`}
                onClick={() => setChannelFilter("buses")}
              >
                {tr("mixer.bus")}
              </button>
            </div>
            <span className="badge badge-accent ui-truncate mixer-focus-badge" title={focusLabel}>
              {tr("mixer.focus", { target: focusLabel })}
            </span>
          </div>

          <div className="ui-row-tight">
            <button
              type="button"
              className={`tb-btn ${showMasterZone ? "accent" : ""}`}
              aria-pressed={showMasterZone}
              title={tr("mixer.rightZone")}
              onClick={() => setShowMasterZone((v) => !v)}
            >
              {tr("common.master")}
            </button>
            <button
              type="button"
              className={`tb-btn ${showRack ? "accent" : ""}`}
              aria-pressed={showRack}
              title={tr("mixer.toggle")}
              onClick={() => setRackPref(showRack ? "closed" : "open")}
            >
              {showRack ? <PanelRightClose size={13} /> : <PanelRightOpen size={13} />}
              <span>{tr("mixer.rack")}</span>
            </button>
          </div>
        </WindowToolbar>
      )}

      <div className="mixer-body">
        <div className="mixer-channels-area">
          <div className="mixer-channels">
            {visibleTrackIds.map((trackId) => (
              <MixerChannelStrip
                key={trackId}
                trackId={trackId}
                active={!masterSelected && effectiveTrackId === trackId}
                busNameLookup={busNameLookup}
                registerStripRef={registerStripRef}
                onSelect={handleSelectTrack}
                adjustVolumeRef={adjustVolume}
                adjustPanRef={adjustPan}
              />
            ))}
            {mode === "detached" && visibleTrackIds.length === 0 && (
              <div className="studio-empty mixer-filter-empty">{tr("mixer.noMatch")}</div>
            )}
          </div>

          {masterVisible && (
            <MasterChannelStrip
              active={masterSelected}
              registerStripRef={registerStripRef}
              onSelectMaster={handleSelectMaster}
            />
          )}
        </div>

        {showRack ? (
          <DspRackPane
            mixerScope={mixerScope}
            masterSelected={masterSelected}
            targetTrackId={effectiveTrackId}
            onCollapseRack={() => setRackPref("closed")}
          />
        ) : (
          mode === "docked" && (
            <div className="mixer-rack-collapsed-rail">
              <button
                type="button"
                className="icon-btn compact"
                title={tr("mixer.expand")}
                onClick={() => setRackPref("open")}
              >
                <PanelRightOpen size={14} />
              </button>
            </div>
          )
        )}
      </div>
    </div>
  );
};
