import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { beginAudioExport, useAudioExporting, useStudioFocus } from "../../store/studioLink";
import { rememberExport } from "../../services/projectPaths";
import { invoke } from "@tauri-apps/api/core";
import { AudioLines, Check, Copy, FileAudio, Hash, Layers, ListChecks, Music, Pencil, Plus, RotateCcw, Search, SquareDashed, Trash2, TrendingUp } from "lucide-react";
import { fileActions } from "./fileMenus";
import { useEffect, useId, useMemo, useRef, useState, type MouseEvent, type PointerEvent } from "react";
import { copyText, item, openMenu, openMenuForm, submenu } from "./menuActions";
import { numberField, valueGroups } from "./valueMenus";
import { useShallow } from "zustand/react/shallow";
import { bridge, isTauriRuntime } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import { useTimelinePrefsStore } from "../../store/timelinePrefsStore";
import { buildMeterMap } from "../../types/meter";
import { computeRulerTicks, snapBeatValue, type SnapConfig, type TimelineContext } from "../../types/timelineRuler";
import { newUuid, type AutomationPoint, type AutomationTarget, type ExportAudioResult, type ExportFormat, type Vst3ParamInfo } from "../../types/schema";
import { useAgentStore } from "../Agent/agentStore";
import { Select } from "./Select";
import { Switch } from "./Switch";
import { AutomationRecorder } from "./AutomationRecorder";
import { ToolbarHeading, WindowToolbar } from "./WindowToolbar";

interface Instrument {
  id: string;
  name: string;
  plugin: string;
  library?: string;
}
interface InstrumentSearch {
  instruments: Instrument[];
  next_cursor?: string;
  diagnostics?: { message: string }[];
}

export function SoundLibrary() {
  const project = useProjectStore(
    useShallow((s) => ({
      selected: s.selectedTrackId ? s.trackMetaById[s.selectedTrackId] : undefined,
      isScanningVst3: s.isScanningVst3,
      scanVst3Plugins: s.scanVst3Plugins,
    }))
  );
  const selected = project.selected;
  const [query, setQuery] = useState("");
  const [result, setResult] = useState<InstrumentSearch>();
  const [currentQuery, setCurrentQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useMessage();

  async function search(cursor?: string) {
    setBusy(true);
    setStatus("");
    try {
      const term = cursor ? currentQuery : query.trim();
      const next = await invoke<InstrumentSearch>("studio_instrument_tool", {
        name: "search_instruments",
        arguments: { query: term || null, limit: 20, cursor },
      });
      setResult(cursor ? { ...next, instruments: [...(result?.instruments ?? []), ...next.instruments] } : next);
      setCurrentQuery(term);
    } catch (error) {
      setStatus(String(error));
    } finally {
      setBusy(false);
    }
  }

  async function load(instrument: Instrument) {
    if (!selected || selected.kind !== "instrument") return;
    setBusy(true);
    setStatus("");
    try {
      const loaded = await invoke<{ name?: string; profile_id?: string }>("studio_instrument_tool", {
        name: "set_track_source",
        arguments: { track_id: selected.id, source: { type: "instrument", id: instrument.id } },
      });
      setStatus(() => tr("dock.loaded", { name: loaded.name ?? instrument.name, profile: loaded.profile_id ? ` · ${loaded.profile_id}` : "" }));
    } catch (error) {
      setStatus(String(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="extended-dock-wrap">
      <WindowToolbar
        onSubmit={(event) => {
          event.preventDefault();
          void search();
        }}
      >
        <div className="ui-row">
          <ToolbarHeading><strong className="ui-fs-md">{tr("dock.soundBrowser")}</strong></ToolbarHeading>
          <span className="badge badge-accent sound-target" title={selected?.name}>
            {tr("dock.target", { track: selected?.kind === "instrument" ? selected.name : tr("dock.chooseTrack") })}
          </span>
        </div>
        <div className="ui-row">
          <div className="dock-search-wrap">
            <Search size={13} className="cmd-search-icon" />
            <input
              className="input-box dock-search-input"
              aria-label={tr("dock.search")}
              placeholder={tr("dock.searchHint")}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
          </div>
          <button className="pill-btn compact cta" disabled={busy || !isTauriRuntime()}>
            {tr("common.searchSounds")}
          </button>
          <button
            type="button"
            className="pill-btn compact"
            disabled={project.isScanningVst3}
            onClick={() => void project.scanVst3Plugins()}
          >
            {tr("dock.rescan")}
          </button>
        </div>
      </WindowToolbar>

      <div className="extended-dock-body">
        {status && (
          <div className="badge badge-accent studio-self-start" role="status">
            {status}
          </div>
        )}
        {result?.instruments.length ? (
          <div className="sound-lib-grid">
            {result.instruments.map((instrument) => (
              <div
                className="pm-card sound-lib-card"
                key={instrument.id}
                onContextMenu={e => openMenu(e, [
                  [item(Music, tr("dock.load"), () => load(instrument), { disabled: busy || selected?.kind !== "instrument" })],
                  [item(Copy, tr("context.copyName"), () => copyText(instrument.name)),
                    item(Hash, tr("context.copyId"), () => copyText(instrument.id))],
                ])}
              >
                <div className="ui-min-w-0">
                  <strong className="sound-lib-name ui-truncate">
                    {instrument.name}
                  </strong>
                  <div className="sound-lib-meta">
                    {[instrument.plugin, instrument.library].filter(Boolean).join(" · ")}
                  </div>
                </div>
                <button
                  type="button"
                  className="pill-btn compact cta"
                  disabled={busy || selected?.kind !== "instrument"}
                  onClick={() => void load(instrument)}
                >
                  {tr("dock.load")}
                </button>
              </div>
            ))}
          </div>
        ) : result ? (
          <div className="studio-empty">{tr("dock.noSounds")}</div>
        ) : (
          <div className="studio-empty">{tr("dock.emptySounds")}</div>
        )}

        {result?.next_cursor && (
          <button type="button" className="pill-btn studio-self-center" disabled={busy} onClick={() => void search(result.next_cursor)}>
            {tr("dock.more")}
          </button>
        )}

        {!!result?.diagnostics?.length && (
          <details className="chat-proposals-box">
            <summary className="chat-proposals-head">{tr("dock.diagnostics", { total: result.diagnostics.length })}</summary>
            <div className="chat-proposals-body">
              {result.diagnostics.map((item, index) => (
                <div key={index}>{item.message}</div>
              ))}
            </div>
          </details>
        )}
      </div>
    </div>
  );
}

export function ConstraintsPanel() {
  const project = useProjectStore(
    useShallow((s) => ({
      constraints: s.constraints,
      trackIds: s.trackIds,
      trackMetaById: s.trackMetaById,
      executeCommand: s.executeCommand,
    }))
  );
  const tracks = project.trackIds
    .map((id) => project.trackMetaById[id])
    .filter((track): track is NonNullable<typeof track> => Boolean(track && track.kind === "instrument"));
  const options = tracks.map((track) => ({ value: track.id, label: track.name, dot: track.color }));
  const [kind, setKind] = useState<"bass_follow_chord_root" | "register_avoidance">("bass_follow_chord_root");
  const [trackId, setTrackId] = useState("");
  const [referenceId, setReferenceId] = useState("");
  const [value, setValue] = useState(3);
  const target = tracks.find((track) => track.id === trackId) ?? tracks[0];
  const reference = tracks.find((track) => track.id === referenceId && track.id !== target?.id) ?? tracks.find((track) => track.id !== target?.id);

  return (
    <div className="extended-dock-wrap">
      <WindowToolbar
        onSubmit={(event) => {
          event.preventDefault();
          if (!target) return;
          if (kind === "bass_follow_chord_root") {
            void project.executeCommand({
              type: "upsert_constraint",
              constraint: { type: kind, id: newUuid(), track_id: target.id, octave: value, rhythm_step_beats: 1 },
            });
          } else if (reference) {
            void project.executeCommand({
              type: "upsert_constraint",
              constraint: {
                type: kind,
                id: newUuid(),
                target_track_id: target.id,
                reference_track_id: reference.id,
                min_semitone_gap: Math.max(1, value),
              },
            });
          }
        }}
      >
        <div className="ui-row">
          <ToolbarHeading><strong className="ui-fs-md">{tr("dock.rules")}</strong></ToolbarHeading>
          <Select
            label={tr("dock.constraintType")}
            variant="compact"
            searchable={false}
            width="148px"
            value={kind}
            options={[
              { value: "bass_follow_chord_root", label: tr("dock.followRoot") },
              { value: "register_avoidance", label: tr("dock.avoidClash") },
            ]}
            onChange={(choice) => {
              setKind(choice);
              setValue(choice === "bass_follow_chord_root" ? 2 : 3);
            }}
          />
          <Select
            label={tr("dock.targetTrack")}
            variant="compact"
            searchable={false}
            width="124px"
            value={target?.id ?? ""}
            options={options}
            onChange={setTrackId}
          />
          {kind === "register_avoidance" && (
            <Select
              label={tr("dock.referenceTrack")}
              variant="compact"
              searchable={false}
              width="124px"
              value={reference?.id ?? ""}
              options={options.filter((track) => track.value !== target?.id)}
              onChange={setReferenceId}
            />
          )}
          <label className="studio-field">
            <span>{kind === "bass_follow_chord_root" ? tr("dock.octave") : tr("dock.minimum")}</span>
            <input
              type="number"
              aria-label={tr("dock.value")}
              className="input-box mono dock-num-input"
              min={kind === "bass_follow_chord_root" ? -1 : 1}
              max={kind === "bass_follow_chord_root" ? 6 : 24}
              value={value}
              onChange={(event) => setValue(+event.target.value)}
            />
          </label>
        </div>

        <button className="pill-btn compact active" disabled={!target || (kind === "register_avoidance" && !reference)}>
          {tr("dock.addRule")}
        </button>
      </WindowToolbar>

      <div className="extended-dock-body">
        {project.constraints.map((constraint) => (
          <div className="set-row dock-item-card" key={constraint.id}
            onContextMenu={e => {
              const bass = constraint.type === "bass_follow_chord_root";
              const value = bass ? constraint.octave : constraint.min_semitone_gap;
              const track = bass ? constraint.track_id : constraint.target_track_id;
              openMenu(e, [
                [item(ListChecks, tr("context.selectTrack"), () => useProjectStore.getState().selectTrack(track))],
                ...valueGroups({
                  value, step: 1, label: tr(bass ? "dock.octave" : "dock.minimum"), min: bass ? -1 : 1, max: bass ? 6 : 24,
                  apply: n => project.executeCommand({ type: "upsert_constraint", constraint: bass
                    ? { ...constraint, octave: Math.round(n) } : { ...constraint, min_semitone_gap: Math.round(n) } }),
                }),
                [item(Trash2, tr("common.remove"), () => project.executeCommand({
                  type: "delete_constraint", constraint_id: constraint.id,
                }), { danger: true })],
              ]);
            }}>
            <strong>
              {constraint.type === "bass_follow_chord_root"
                ? tr("dock.bassRule", { track: tracks.find((track) => track.id === constraint.track_id)?.name ?? tr("common.track"), octave: constraint.octave })
                : tr("dock.rangeRule", { target: tracks.find((track) => track.id === constraint.target_track_id)?.name ?? tr("dock.targetLabel"), reference: tracks.find((track) => track.id === constraint.reference_track_id)?.name ?? tr("dock.reference"), gap: constraint.min_semitone_gap })}
            </strong>
            <button
              type="button"
              className="pill-btn compact danger"
              onClick={() => void project.executeCommand({ type: "delete_constraint", constraint_id: constraint.id })}
            >
              {tr("common.remove")}
            </button>
          </div>
        ))}
        {!project.constraints.length && <div className="studio-empty">{tr("dock.noRules")}</div>}
      </div>
    </div>
  );
}

export function AutomationPanel() {
  const project = useProjectStore(
    useShallow((s) => ({
      hasProject: Boolean(s.project),
      trackIds: s.trackIds,
      trackMetaById: s.trackMetaById,
      mixerByTrackId: s.mixerByTrackId,
      dspByTrackId: s.dspByTrackId,
      clipsByTrackId: s.clipsByTrackId,
      clipById: s.clipById,
      masterDspChain: s.masterDspChain,
      automationByKey: s.automationByKey,
      globalContext: s.globalContext,
      daemonSampleRate: s.daemonStatus.sample_rate || 48000,
      projectVersion: s.projectVersion,
      selectedTrackId: s.selectedTrackId,
      isPlaying: s.isPlaying,
      executeCommand: s.executeCommand,
    }))
  );
  const {
    rulerUnit,
    timecodeFps,
    arrangementDivision,
    arrangementSnapEnabled,
    arrangementSnapMode,
    arrangementSnapReference,
  } = useTimelinePrefsStore(
    useShallow((s) => ({
      rulerUnit: s.rulerUnit,
      timecodeFps: s.timecodeFps,
      arrangementDivision: s.arrangementDivisionByUnit[s.rulerUnit],
      arrangementSnapEnabled: s.arrangementSnapEnabled,
      arrangementSnapMode: s.arrangementSnapMode,
      arrangementSnapReference: s.arrangementSnapReference,
    }))
  );
  const [scope, setScope] = useState("");
  const [device, setDevice] = useState("");
  const [parameter, setParameter] = useState("volume");
  const jump=useStudioFocus(s=>s.target);
  useEffect(()=>{
    if(!jump?.lane&&jump?.parameter==null)return;
    setScope(jump.track??"master");
    setDevice(jump.plugin??"mixer");setDraft(undefined);
    setParameter(String(jump.parameter??jump.lane));
  },[jump]);
  const [interpolation, setInterpolation] = useState<"linear" | "hold">("linear");
  const [catalog, setCatalog] = useState<{ device: string; entries: Vst3ParamInfo[]; error?: string }>();
  const [live, setLive] = useState<{ device: string; param: number; text: string }>();
  const [draft, setDraft] = useState<AutomationPoint[]>();
  const drag = useRef<{ pointer: number; originBeat?: number; points: AutomationPoint[]; latest: AutomationPoint[] } | null>(null);
  const playhead = useRef<SVGLineElement>(null);
  const tracks = project.trackIds
    .map((id) => project.trackMetaById[id])
    .filter((item): item is NonNullable<typeof item> => Boolean(item));
  const onMaster = scope === "master" || !tracks.length;
  const track = onMaster
    ? undefined
    : tracks.find((item) => item.id === scope) ??
      tracks.find((item) => item.id === project.selectedTrackId) ??
      tracks[0];
  const trackId = track?.id;
  const trackMixer = trackId ? project.mixerByTrackId[trackId] : undefined;
  const scopeId = trackId ?? "master";
  const session = project.projectVersion?.session_id;
  const lanes = Object.values(project.automationByKey).filter(
    (lane) => (lane.track_id ?? undefined) === trackId
  );
  const inserts = (onMaster ? project.masterDspChain : trackId ? project.dspByTrackId[trackId] : undefined) ?? [];
  const devices = [
    ...(track?.source.type === "external_vst3" ? [track.source] : []),
    ...inserts.flatMap((slot) => (slot.kind.type === "external_vst3" ? [slot.kind] : [])),
  ];
  const vstLanes = lanes.flatMap((lane) => (lane.target.type === "vst3_parameter" ? [lane.target] : []));
  const missingDevices = [...new Set(vstLanes.map((lane) => lane.instance_id))].filter(
    (id) => !devices.some((item) => item.instance_id === id)
  );
  const deviceOptions = [
    ...(track ? [{ value: "mixer", label: tr("automation.mixer") }] : []),
    ...devices.map((item) => ({ value: item.instance_id, label: item.plugin_name })),
    ...missingDevices.map((id) => ({ value: id, label: tr("automation.unlinkedPlugin") + id.slice(0, 8) })),
  ];
  const effectiveDevice = deviceOptions.some((option) => option.value === device) ? device : deviceOptions[0]?.value;
  const instanceId = devices.find((item) => item.instance_id === effectiveDevice)?.instance_id;
  const isMixer = effectiveDevice === "mixer";
  const vstEntries = catalog && catalog.device === effectiveDevice ? catalog.entries : [];
  const parameterOptions = isMixer
    ? [
        { value: "volume", label: tr("automation.fader") },
        { value: "pan", label: tr("mixer.pan") },
        { value: "low_pass", label: tr("automation.cutoff") },
        ...(track?.sends ?? []).map((send) => ({
          value: send.target_bus,
          label: tr("automation.send") + (project.trackMetaById[send.target_bus]?.name ?? send.target_bus),
        })),
      ]
    : [
        ...vstEntries.map((entry) => ({
          value: String(entry.param_id),
          label: [entry.name, entry.label, "#" + entry.param_id].filter(Boolean).join(" · "),
        })),
        ...vstLanes
          .filter((lane) => lane.instance_id === effectiveDevice && !vstEntries.some((entry) => entry.param_id === lane.param_id))
          .map((lane) => ({ value: String(lane.param_id), label: tr("automation.unlinkedParameter") + lane.param_id })),
      ];
  const effective = parameterOptions.some((option) => option.value === parameter) ? parameter : parameterOptions[0]?.value;
  const selectedMeta = vstEntries.find((entry) => String(entry.param_id) === effective);
  let target: AutomationTarget | undefined;
  if (isMixer && effective) {
    target =
      effective === "volume" || effective === "pan" || effective === "low_pass"
        ? { type: effective }
        : { type: "reverb_send", bus_id: effective };
  } else if (effectiveDevice && effective !== undefined) {
    target = { type: "vst3_parameter", instance_id: effectiveDevice, param_id: Number(effective) };
  }
  const savedPoints =
    lanes.find((lane) => {
      if (!target || lane.target.type !== target.type) return false;
      if (target.type === "reverb_send") return lane.target.type === "reverb_send" && lane.target.bus_id === target.bus_id;
      if (target.type === "vst3_parameter")
        return (
          lane.target.type === "vst3_parameter" &&
          lane.target.instance_id === target.instance_id &&
          lane.target.param_id === target.param_id
        );
      return true;
    })?.points ?? [];
  const points = draft ?? savedPoints;
  const trackClipEnds = (trackId ? project.clipsByTrackId[trackId] ?? [] : [])
    .map((cid) => project.clipById[cid])
    .filter((clip): clip is NonNullable<typeof clip> => Boolean(clip))
    .map((clip) => clip.start_beat + clip.duration_beats);
  const extent = Math.max(16, ...trackClipEnds, ...savedPoints.map((point) => point.beat));
  const meterMap = useMemo(
    () => buildMeterMap(project.globalContext?.time_signatures ?? []),
    [project.globalContext?.time_signatures]
  );
  const timelineCtx = useMemo<TimelineContext>(
    () => ({
      meterMap,
      tempoMap: project.globalContext?.tempo_map ?? [],
      sampleRate: project.globalContext?.sample_rate || project.daemonSampleRate,
      timecodeFps,
    }),
    [meterMap, project.globalContext?.tempo_map, project.globalContext?.sample_rate, project.daemonSampleRate, timecodeFps]
  );
  const autoPxPerBeat = 1000 / extent;
  const snapCfg: SnapConfig = {
    enabled: arrangementSnapEnabled,
    mode: arrangementSnapMode,
    reference: arrangementSnapReference,
    unit: rulerUnit,
    division: arrangementDivision,
    pxPerBeat: autoPxPerBeat,
  };
  const rulerTicks = useMemo(
    () => computeRulerTicks(0, extent, autoPxPerBeat, rulerUnit, arrangementDivision, timelineCtx).ticks,
    [extent, autoPxPerBeat, rulerUnit, arrangementDivision, timelineCtx]
  );
  const minimum = !isMixer ? 0 : effective === "pan" ? -1 : effective === "low_pass" ? 20 : -72;
  const maximum = !isMixer || effective === "pan" ? 1 : effective === "low_pass" ? 20_000 : 12;
  const stepCount = selectedMeta?.step_count ?? 0;
  const yFrom = (value: number) => (1 - (value - minimum) / (maximum - minimum)) * 110 + 22;
  const xFrom = (beat: number) => (beat / extent) * 1000;

  useEffect(() => {
    if (!instanceId) return;
    let active = true;
    void bridge.listVst3Parameters(instanceId).then(
      (entries) => { if (active) setCatalog({ device: instanceId, entries: entries.filter((entry) => entry.is_automatable && entry.param_id !== undefined) }); },
      (error: unknown) => { if (active) setCatalog({ device: instanceId, entries: [], error: String(error) }); },
    );
    return () => { active = false; };
  }, [instanceId, session]);

  const liveParamId = selectedMeta?.param_id;
  useEffect(() => {
    if (!instanceId || liveParamId === undefined) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function read() {
      if (document.visibilityState === "visible") {
        try {
          const [observed] = await bridge.listVst3Parameters(instanceId!, liveParamId);
          if (active) setLive({ device: instanceId!, param: liveParamId!, text: observed?.text ?? tr("automation.unlinked") });
        } catch {
          if (active) setLive({ device: instanceId!, param: liveParamId!, text: tr("automation.readFailed") });
        }
      }
      if (active && project.isPlaying) {
        timer = setTimeout(() => void read(), 750);
      }
    }
    const onVisibility = () => {
      if (document.visibilityState === "visible" && active) {
        if (timer) clearTimeout(timer);
        void read();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    void read();
    return () => {
      active = false;
      document.removeEventListener("visibilitychange", onVisibility);
      if (timer) clearTimeout(timer);
    };
  }, [instanceId, liveParamId, project.isPlaying, session]);

  useEffect(() => {
    return telemetryBus.subscribe((frame) => {
      const x = String(Math.min(1000, xFrom(frame.playhead_beat)));
      playhead.current?.setAttribute("x1", x);
      playhead.current?.setAttribute("x2", x);
    });
  }, [extent]);

  useEffect(() => { drag.current = null; setDraft(undefined); }, [scopeId, effectiveDevice, effective]);
  if (!project.hasProject) return <div className="studio-empty">{tr("automation.openFirst")}</div>;

  function update(next: AutomationPoint[]) {
    if (target) void project.executeCommand({ type: "set_automation_lane", lane: { track_id: trackId, target, points: next } });
  }

  function coordinates(event: MouseEvent<SVGSVGElement>) {
    const bounds = event.currentTarget.getBoundingClientRect();
    const x = (event.clientX - bounds.left) / bounds.width;
    const y = (event.clientY - bounds.top) / bounds.height;
    const rawBeat = Math.max(0, Math.min(extent, x * extent));
    const beat = Math.max(
      0,
      Math.min(
        extent,
        snapBeatValue(
          rawBeat,
          event.altKey ? { ...snapCfg, bypass: true } : snapCfg,
          timelineCtx,
          { playheadBeat: telemetryBus.getLatest().playhead_beat }
        )
      )
    );
    const value = Math.max(minimum, Math.min(maximum, minimum + (1 - (y * 140 - 22) / 110) * (maximum - minimum)));
    return { beat, value: stepCount ? Math.round(value * stepCount) / stepCount : value };
  }

  function move(event: PointerEvent<SVGSVGElement>) {
    const change = drag.current;
    if (!change || change.pointer !== event.pointerId) return;
    const point: AutomationPoint = { ...coordinates(event), interpolation: stepCount ? "hold" : interpolation };
    change.latest = [...change.points.filter((item) => item.beat !== change.originBeat && item.beat !== point.beat), point]
      .sort((a, b) => a.beat - b.beat);
    setDraft(change.latest);
  }

  function automationMenu(event: MouseEvent<SVGSVGElement>) {
    const bounds = event.currentTarget.getBoundingClientRect();
    const location = coordinates(event);
    const distance = (p: AutomationPoint) => Math.hypot(
      event.clientX - bounds.left - xFrom(p.beat) * bounds.width / 1000,
      event.clientY - bounds.top - yFrom(p.value) * bounds.height / 140,
    );
    const nearest = savedPoints.filter(p => distance(p) <= 10).sort((a, b) => distance(a) - distance(b))[0];
    const point: AutomationPoint = nearest ?? { ...location, interpolation: stepCount ? "hold" : interpolation };
    const save = (next: AutomationPoint) => update([
      ...savedPoints.filter(p => p !== nearest && p.beat !== next.beat), next,
    ].sort((a, b) => a.beat - b.beat));
    const locked = { disabled: useProjectStore.getState().recording.recording };
    openMenu(event, [
      [
        !nearest && item(Plus, tr("context.insertPoint"), () => save(point), locked),
        item(Pencil, tr("context.point"), () => openMenuForm({
          title: tr("context.point"),
          content: <>
            {numberField({ label: tr("context.position"), min: 0, max: extent, value: point.beat }, "beat")}
            {numberField({ min: minimum, max: maximum, value: point.value })}
          </>,
          submit: data => {
            const value = Number(data.get("value"));
            save({ ...point, beat: Number(data.get("beat")), value: stepCount ? Math.round(value * stepCount) / stepCount : value });
          },
        }), locked),
        !!nearest && !stepCount && submenu(TrendingUp, tr("automation.interpolation"), [
          (["linear", "hold"] as const).map(mode => item(Check, tr(mode === "hold" ? "automation.hold" : "automation.linear"),
            () => save({ ...point, interpolation: mode }), { checked: (point.interpolation ?? "linear") === mode })),
        ], locked),
      ],
      [item(Copy, tr("context.copyValue"), () => copyText(String(point.value)))],
      [
        !!nearest && item(Trash2, tr("context.deletePoint"), () => update(savedPoints.filter(p => p !== nearest)), { danger: true, ...locked }),
        item(Trash2, tr("automation.clear"), () => update([]), { danger: true, disabled: locked.disabled || !savedPoints.length }),
      ],
    ]);
  }

  const curvePath = points.map((point, index) => {
    const position = xFrom(point.beat) + " " + yFrom(point.value);
    if (index === 0) return "M " + position;
    return points[index - 1].interpolation === "hold" ? "H " + xFrom(point.beat) + " V " + yFrom(point.value) : "L " + position;
  }).join(" ");
  const liveText = live?.device === instanceId && live?.param === liveParamId ? live?.text : undefined;

  return <div className="extended-dock-wrap">
    <WindowToolbar>
      <div className="ui-row-wrap">
        <Select label={tr("automation.track")} variant="compact" width="132px" value={scopeId}
          options={[...tracks.map((item) => ({ value: item.id, label: item.name, dot: item.color })), { value: "master", label: tr("automation.master") }]}
          onChange={(value) => { setScope(value); setDevice(""); setParameter("volume"); }} />
        {effectiveDevice && <Select label={tr("automation.device")} variant="compact" width="142px" value={effectiveDevice}
          options={deviceOptions} onChange={(value) => { setDevice(value); setParameter(value === "mixer" ? "volume" : ""); }} />}
        {effective !== undefined && <Select label={tr("automation.param")} variant="compact" searchable={!isMixer} width="183px"
          value={effective} options={parameterOptions} onChange={setParameter} />}
        {target && !stepCount && <Select label={tr("automation.interpolation")} variant="compact" width="94px" value={interpolation}
          options={[{ value: "linear", label: tr("automation.linear") }, { value: "hold", label: tr("automation.hold") }]}
          onChange={(value) => setInterpolation(value === "hold" ? "hold" : "linear")} />}
        {target && <AutomationRecorder key={scopeId + effectiveDevice + effective} trackId={trackId} target={target}
          initial={target.type==="volume" ? trackMixer?.volume_db ?? 0 : target.type==="pan" ? trackMixer?.pan ?? 0 :
            target.type==="low_pass" ? 20_000 : target.type==="reverb_send" ? track?.sends?.find(s=>s.target_bus===target.bus_id)?.gain_db ?? -12 : selectedMeta?.value ?? 0}
          min={minimum} max={maximum} step={stepCount ? 1/stepCount : (maximum-minimum)/1000}/>}
        {stepCount > 0 && <span className="mono">{tr("automation.steps", { total: stepCount + 1 })}</span>}
        {liveText && <span className="mono" aria-label={tr("automation.readback")}>{liveText}</span>}
      </div>
      <button type="button" className="pill-btn compact" disabled={!savedPoints.length} onClick={() => update([])}>{tr("automation.clear")}</button>
    </WindowToolbar>
    <div className="extended-dock-body">
      {catalog?.device === effectiveDevice && catalog?.error && <span role="alert">{catalog.error}</span>}
      {!target ? <div className="studio-empty">{instanceId && catalog?.device !== instanceId ? tr("automation.reading") : tr("automation.empty")}</div> :
        <div className="automation-canvas-card">
          <svg viewBox="0 0 1000 140" preserveAspectRatio="none" aria-label={tr("dock.automation")}
            className="automation-canvas-svg"
            onPointerDown={(event) => {
              if (event.button !== 0) return;
              const { beat } = coordinates(event);
              const nearest = savedPoints.find((point) => Math.abs(point.beat - beat) <= Math.max(0.15, extent / 100));
              event.currentTarget.setPointerCapture(event.pointerId);
              drag.current = { pointer: event.pointerId, originBeat: nearest?.beat, points: savedPoints, latest: savedPoints };
              move(event);
            }}
            onPointerMove={move}
            onPointerUp={(event) => {
              if (drag.current?.pointer !== event.pointerId) return;
              const next = drag.current.latest;
              drag.current = null;
              setDraft(undefined);
              update(next);
            }}
            onPointerCancel={() => { drag.current = null; setDraft(undefined); }}
            onContextMenu={automationMenu}>
            <rect x={0} y={0} width={1000} height={16} fill="var(--surface-well)" />
            <line x1={0} x2={1000} y1={16} y2={16} stroke="var(--panel-border)" />
            {rulerTicks.map((tick, idx) => (
              <g key={`auto:${tick.tier}:${tick.beat}:${idx}`}>
                <line
                  x1={xFrom(tick.beat)}
                  x2={xFrom(tick.beat)}
                  y1={tick.tier === "major" ? 0 : 10}
                  y2={140}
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
                    x={xFrom(tick.beat) + 4}
                    y={11}
                    className={`piano-legend ${tick.tier === "major" ? "piano-legend-primary" : "piano-legend-sub"}`}
                  >
                    {tick.label}
                  </text>
                )}
              </g>
            ))}
            <path d={curvePath} stroke="var(--accent)" strokeWidth={2.4} vectorEffect="non-scaling-stroke" fill="none" />
            {points.map((point) => <circle key={point.beat} cx={xFrom(point.beat)} cy={yFrom(point.value)} r={4.5} fill="var(--accent)" />)}
            <line ref={playhead} y1={0} y2={140} stroke="var(--playhead-resolved)" vectorEffect="non-scaling-stroke" />
          </svg>
        </div>}
    </div>
  </div>;
}

export function ExportPanel() {
  const instance = useProjectStore((s) => s.activeProject?.instance_id ?? s.projectVersion?.session_id);
  return <ExportForm key={instance} />;
}

function ExportForm() {
  const formId = useId();
  const projectName = useProjectStore((s) => s.project?.name);
  const active=useProjectStore((state)=>state.activeProject);
  const [remember,setRemember]=useState(true);
  const range = useAgentStore((state) => state.focused.range);
  const [format, setFormat] = useState<ExportFormat>(active?.settings.export.format ?? "wav24");
  const [sampleRate, setSampleRate] = useState(String(active?.settings.export.sample_rate ?? 48000));
  const [loudness, setLoudness] = useState("source");
  const [stems, setStems] = useState(active?.settings.export.stems ?? false);
  const [onlyRange, setOnlyRange] = useState(false);
  const [customPath, setPath] = useState("");
  const busy = useAudioExporting();
  const [message, setMessage] = useMessage();
  const [result, setResult] = useState<ExportAudioResult>();
  const extension = format === "flac" ? "flac" : "wav";

  const name=(projectName ?? "humhum").replace(/[<>:"/\\|?*]/g, " ").trim();
  const path=customPath || (active ? name+"."+extension : "");

  async function run() {
    if (!path.trim() || busy) return;
    const version = useProjectStore.getState().projectVersion;
    const current = () => {
      const state = useProjectStore.getState();
      return state.activeProject?.instance_id === active?.instance_id &&
        state.projectVersion?.session_id === version?.session_id &&
        state.projectVersion?.branch === version?.branch &&
        state.projectVersion?.sequence === version?.sequence;
    };
    const finish = beginAudioExport();
    setResult(undefined);
    setMessage("");
    try {
      const exported = await bridge.exportAudio({
        path: path.trim(),
        format,
        sample_rate: +sampleRate,
        target_lufs: loudness === "source" ? null : +loudness,
        stems,
        range: onlyRange && range?.start_beat != null && range.end_beat != null ? { start_beat: range.start_beat, end_beat: range.end_beat } : null,
      });
      if (!current()) return;
      setResult(exported);
      if (active && remember) await rememberExport(active, { format, sample_rate: +sampleRate, stems });
      if (!current()) return;
      useProjectStore.setState({ latestBounce: exported.telemetry, lastRenderMs: exported.render_ms, lastWavPath: exported.path });
      setMessage(() => tr("exportMix.complete"));
    } catch (error) {
      if (current()) setMessage(String(error));
    } finally {
      finish();
    }
  }

  return (
    <form
      id={formId}
      className="extended-dock-wrap"
      onContextMenu={e => openMenu(e, [
        [item(FileAudio, tr("exportMix.start"), run, { disabled: !path.trim() || busy })],
        [
          item(Layers, tr("exportMix.includeStems"), () => setStems(!stems), { checked: stems, disabled: busy }),
          item(SquareDashed, tr("exportMix.selectionOnly"), () => setOnlyRange(!onlyRange), { checked: onlyRange && !!range, disabled: !range || busy }),
          item(AudioLines, tr("exportMix.remember"), () => setRemember(!remember), { checked: remember, disabled: busy }),
        ],
        [
            item(Copy, tr("context.copyPath"), () => copyText(path), { disabled: !path }),
          item(RotateCcw, tr("context.reset"), () => {
            setFormat(active?.settings.export.format ?? "wav24");
            setSampleRate(String(active?.settings.export.sample_rate ?? 48000));
            setStems(active?.settings.export.stems ?? false);
            setPath(""); setLoudness("source"); setOnlyRange(false); setRemember(true);
          }, { disabled: busy }),
        ],
      ])}
      onSubmit={(event) => {
        event.preventDefault();
        void run();
      }}
    >
      <WindowToolbar>
        <ToolbarHeading><strong className="ui-fs-md">{tr("exportMix.title")}</strong></ToolbarHeading>
        <button type="submit" form={formId} className="pill-btn compact cta" disabled={!path.trim() || busy}>
          {busy ? tr("exportMix.exporting") : tr("exportMix.start")}
        </button>
      </WindowToolbar>

      <div className="extended-dock-body">
        <div className="set-grid-2">
          <div className="set-group">
            <div className="set-row">
              <span>{tr("exportMix.encoding")}</span>
              <Select
                label={tr("audio.exportFormat")}
                variant="compact"
                searchable={false}
                width="160px"
                value={format}
                options={[
                  { value: "wav24", label: tr("exportMix.pcm") },
                  { value: "wav32_float", label: tr("exportMix.wav") },
                  { value: "flac", label: tr("exportMix.flac") },
                ]}
                onChange={(value) => { setFormat(value); setPath(""); }}
              />
            </div>
            <div className="set-row">
              <span>{tr("audio.exportRate")}</span>
              <Select
                label={tr("audio.exportRate")}
                variant="compact"
                searchable={false}
                width="160px"
                value={sampleRate}
                options={[
                  { value: "44100", label: "44.1 kHz" },
                  { value: "48000", label: tr("exportMix.projectRate") },
                  { value: "96000", label: tr("exportMix.oversample") },
                ]}
                onChange={setSampleRate}
              />
            </div>
          </div>

          <div className="set-group">
            <div className="set-row">
              <span>{tr("exportMix.targetPreset")}</span>
              <Select
                label={tr("exportMix.target")}
                variant="compact"
                searchable={false}
                width="160px"
                value={loudness}
                options={[
                  { value: "source", label: tr("exportMix.keep") },
                  { value: "-14", label: tr("exportMix.streaming") },
                  { value: "-16", label: tr("exportMix.podcast") },
                  { value: "-9", label: tr("exportMix.loud") },
                ]}
                onChange={setLoudness}
              />
            </div>
            <div className="set-row">
              <label><input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />{tr("exportMix.remember")}</label>
              <span>{tr("exportMix.stems")}</span>
              <Switch aria-label={tr("exportMix.includeStems")} checked={stems} onChange={setStems} />
            </div>
          </div>
        </div>

        <div className="set-group">
          <div className="set-row">
            <span>{tr("exportMix.selection", { range: range ? tr("common.beatRange", { start: range.start_beat, end: range.end_beat }) : tr("exportMix.noSelection") })}</span>
            <Switch aria-label={tr("exportMix.selectionOnly")} checked={onlyRange && !!range} disabled={!range} onChange={setOnlyRange} />
          </div>
          <div className="ui-row">
            <input
              className="input-box mono ui-flex-1"
              aria-label={tr("exportMix.filename")}
              placeholder={tr("exportMix.extension")}
              value={path}
              onChange={(event) => setPath(event.target.value)}
            />
            <small>{tr("exportMix.batch")}</small>
          </div>
        </div>

        {message && (
          <div className="badge badge-accent studio-self-start" role="status">
            {message}
          </div>
        )}
        {result && (
          <div className="set-row dock-result-card" onContextMenu={e => {
            const info = e.currentTarget.innerText;
              openMenu(e, [fileActions(result.path), [item(Copy, tr("context.copyInfo"), () => copyText(info))]]);
          }}>
            <span className="mono">{result.path}</span>
            <span className="mono ui-text-accent ui-fw-semi">
              {result.target_lufs != null && tr("exportMix.normalization", { target: result.target_lufs, gain: result.normalization_gain_db.toFixed(2), limit: result.peak_limited ? tr("exportMix.limited") : "" })}{tr("exportMix.measured", { lufs: result.telemetry.integrated_lufs.toFixed(1), peak: result.telemetry.true_peak_dbtp.toFixed(1), count: result.stems.length })}
              {!!result.telemetry.skipped_plugins?.length && <span>{tr("exportMix.skipped", { plugins: result.telemetry.skipped_plugins.join(tr("common.listSeparator")) })}</span>}
            </span>
          </div>
        )}
      </div>
    </form>
  );
}
