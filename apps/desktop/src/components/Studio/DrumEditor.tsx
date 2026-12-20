import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { ChevronLeft, ChevronRight, Lock, Play, SlidersHorizontal, Trash2, Plus, Shuffle, Sparkles, Unlock } from "lucide-react";
import { item, openMenu, submenu } from "./menuActions";
import { valueGroups } from "./valueMenus";
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import { buildMeterMap, measureStarts, meterAt } from "../../types/meter";
import {
  newUuid,
  isDrumPreset,
  PRESET_DEFAULTS,
  type BeatRange,
  type Clip,
  type Command,
  type DrumRecipe,
  type SemanticNote,
  type TrackMetaView,
} from "../../types/schema";
import { Select } from "./Select";
import { Switch } from "./Switch";

const defaults: DrumRecipe = {
  settings: { seed: 1, density: 0.55, intensity: 0.7, swing: 0, fills: true },
};

export function DrumEditor() {
  const studio = useProjectStore(
    useShallow((s) => {
      const tId = s.selectedTrackId;
      const cId = s.selectedClipId;
      const trackClipIds = tId ? s.clipsByTrackId[tId] : undefined;
      return {
        hasProject: Boolean(s.project),
        projectVersion: s.projectVersion,
        track: tId ? s.trackMetaById[tId] : undefined,
        clip: tId && cId && trackClipIds?.includes(cId) ? s.clipById[cId] : undefined,
        timeSignatures: s.globalContext?.time_signatures,
        timelineFocus: s.timelineFocus,
        executeCommand: s.executeCommand,
        selectClip: s.selectClip,
      };
    })
  );
  if (!studio.hasProject) return <div className="studio-empty">{tr("drums.noProject")}</div>;
  const track = studio.track;
  const clip = studio.clip;

  async function create() {
    if (!studio.hasProject || !studio.projectVersion || !studio.timeSignatures) return;
    const trackId = newUuid();
    const clipId = newUuid();
    const start = studio.timelineFocus?.beat ?? 0;
    const map = buildMeterMap(studio.timeSignatures);
    const end =
      measureStarts(map, start, start + 256).filter((m) => m.beat > start + 1e-8)[3]?.beat ??
      start + 4 * meterAt(map, start).barLength;
    const ok = await studio.executeCommand(
      {
        type: "batch",
        commands: [
          {
            type: "add_track",
            track_id: trackId,
            name: tr("common.drums"),
            kind: "instrument",
            color: null,
            source: { type: "native_synth", ...PRESET_DEFAULTS.drum_kit },
            profile_id: null,
          },
          {
            type: "add_clip",
            track_id: trackId,
            clip: {
              id: clipId,
              name: tr("drums.phrase"),
              start_beat: start,
              duration_beats: end - start,
              content: { type: "symbolic", notes: [], expression_lanes: [] },
            },
          },
        ],
      },
      studio.projectVersion
    );
    if (ok) studio.selectClip(trackId, clipId, false);
  }

  return (
    <div className="creation-panel">
      {clip?.content.type === "symbolic" && track?.kind === "instrument" ? (
        <DrumGrid key={clip.id} track={track} clip={clip} onCreateNew={() => void create()} />
      ) : (
        <div className="set-group drum-empty-card">
          <div className="studio-empty drum-empty-msg">
            {tr("drums.choose")}
          </div>
          <button type="button" className="pill-btn cta" onClick={() => void create()}>
            <Plus size={13} />
            <span>{tr("drums.new")}</span>
          </button>
        </div>
      )}
    </div>
  );
}

function DrumGrid({ track, clip, onCreateNew }: { track: TrackMetaView; clip: Clip; onCreateNew: () => void }) {
  const studio = useProjectStore(
    useShallow((s) => ({
      global: s.globalContext,
      projectVersion: s.projectVersion,
      auditionNote: s.auditionNote,
      executeCommand: s.executeCommand,
    }))
  );
  const content = clip.content.type === "symbolic" ? clip.content : undefined;
  const [page, setPage] = useState(0);
  const [division, setDivision] = useState(4);
  const [recipe, setRecipe] = useState<DrumRecipe>(content?.drummer ?? defaults);
  const savedRecipe = JSON.stringify(content?.drummer ?? defaults);
  useEffect(() => {
    setRecipe(JSON.parse(savedRecipe) as DrumRecipe);
  }, [savedRecipe]);
  const [scope, setScope] = useState("clip");
  const [status, setStatus] = useMessage();
  const [isError, setIsError] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dragVel, setDragVel] = useState<{ noteId: string; velocity: number }>();
  const tableRef = useRef<HTMLTableElement>(null);
  const prevStepRef = useRef<number | undefined>(undefined);
  const gesture = useRef<{ id?: string; y: number; velocity: number; moved: boolean } | null>(null);
  const global = studio.global!;
  const map = buildMeterMap(global.time_signatures);
  const start = clip.start_beat;
  const end = start + clip.duration_beats;
  const bars = [
    start,
    ...measureStarts(map, start, end)
      .map((m) => m.beat)
      .filter((b) => b > start + 1e-8 && b < end - 1e-8),
  ];
  const index = Math.min(page, bars.length - 1);
  const first = bars[index];
  const last = bars[index + 1] ?? end;
  const unit = 1 / division;
  const steps = Array.from({ length: Math.ceil((last - first) / unit - 1e-8) }, (_, i) => first + i * unit);
  const beatCount = Math.ceil(steps.length / division);
  const notes = content?.notes ?? [];
  const lanes = new Map([
    [36, tr("drums.kick")],
    [38, tr("drums.snare")],
    [42, tr("drums.hat")],
    [45, tr("drums.lowTom")],
    [47, tr("drums.midTom")],
    [49, tr("drums.crash")],
  ]);
  if (track.source.type === "sampler") {
    for (const zone of track.source.zones) {
      const key = Math.max(zone.low, Math.min(zone.high, zone.root));
      lanes.set(key, zone.file_path.split(/[\\/]/).pop() ?? String(key));
    }
  }

  useEffect(() => {
    const applyStep = (nextStep: number | undefined) => {
      if (prevStepRef.current === nextStep) return;
      const root = tableRef.current;
      if (root && prevStepRef.current !== undefined) {
        root.querySelectorAll<HTMLElement>(`[data-step="${prevStepRef.current}"]`).forEach((el) => {
          delete el.dataset.playing;
        });
      }
      if (root && nextStep !== undefined) {
        root.querySelectorAll<HTMLElement>(`[data-step="${nextStep}"]`).forEach((el) => {
          el.dataset.playing = "true";
        });
      }
      prevStepRef.current = nextStep;
    };

    const unsub = telemetryBus.subscribe((frame) => {
      if (!frame.is_playing || frame.playhead_beat < first || frame.playhead_beat >= last) {
        applyStep(undefined);
        return;
      }
      applyStep(Math.floor((frame.playhead_beat - first) / unit));
    });
    return () => {
      unsub();
      applyStep(undefined);
    };
  }, [first, last, unit]);

  const scopeOptions = [
    { value: "clip", label: tr("drums.all") },
    { value: "bar", label: tr("drums.current") },
    ...global.sections
      .filter((s) => s.start_beat < end && s.start_beat + s.duration_beats > start)
      .map((s) => ({ value: s.id, label: s.name })),
  ];
  const effectiveScope = scopeOptions.some((o) => o.value === scope) ? scope : "clip";
  const target = global.sections.find((s) => s.id === effectiveScope);
  const selectedRange: BeatRange =
    effectiveScope === "bar"
      ? { start_beat: first, end_beat: last }
      : target
        ? {
            start_beat: Math.max(start, target.start_beat),
            end_beat: Math.min(end, target.start_beat + target.duration_beats),
          }
        : { start_beat: start, end_beat: end };

  const address = { track_id: track.id, clip_id: clip.id };
  const rangeLock = { start_beat: first - start, end_beat: last - start };
  const lockedBar = recipe.locked_ranges?.some(
    (r) => r.start_beat <= rangeLock.start_beat && r.end_beat >= rangeLock.end_beat
  );

  const isMelodicTrack =
    !(track.source.type === "native_synth" && isDrumPreset(track.source.preset)) &&
    track.source.type !== "sampler" &&
    !notes.some((n) => n.channel === 10);

  function edit(cmd: Command) {
    if (studio.projectVersion) void studio.executeCommand(cmd, studio.projectVersion);
  }

  function toggle(pitch: number, beat: number, note?: SemanticNote) {
    if (note) {
      edit({ type: "delete_notes", ...address, note_ids: [note.id] });
      return;
    }
    void studio.auditionNote(track.id, pitch, 0.85, 220);
    edit({
      type: "upsert_notes",
      ...address,
      notes: [
        {
          id: newUuid(),
          pitch,
          channel: 10,
          start_beat: beat - start,
          duration_beats: Math.min(unit * 0.7, end - beat),
          velocity: 0.8,
          articulation: "normal",
          humanize_offset_ms: 0,
        },
      ],
    });
  }

  function toggleBarLock() {
    setRecipe({
      ...recipe,
      locked_ranges: !lockedBar
        ? [...(recipe.locked_ranges ?? []), rangeLock]
        : (recipe.locked_ranges ?? []).flatMap((r) =>
            r.end_beat <= rangeLock.start_beat || r.start_beat >= rangeLock.end_beat
              ? [r]
              : [
                  { start_beat: r.start_beat, end_beat: rangeLock.start_beat },
                  { start_beat: rangeLock.end_beat, end_beat: r.end_beat },
                ].filter((x) => x.end_beat > x.start_beat)
          ),
    });
  }

  function toggleLaneLock(pitch: number) {
    const locked = recipe.locked_pitches?.includes(pitch) ?? false;
    setRecipe({
      ...recipe,
      locked_pitches: !locked
        ? [...(recipe.locked_pitches ?? []), pitch]
        : recipe.locked_pitches?.filter((p) => p !== pitch),
    });
  }

  async function generate() {
    if (!studio.projectVersion) return;
    setBusy(true);
    setStatus("");
    setIsError(false);
    try {
      const version = studio.projectVersion;
      const cmd = await invoke<Command>("generate_drum_edit", {
        trackId: track.id,
        clipId: clip.id,
        range: selectedRange,
        recipe,
        expectedVersion: version,
      });
      if (await studio.executeCommand(cmd, version)) setStatus(() => tr("drums.generated"));
    } catch (e) {
      setIsError(true);
      setStatus(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      {isMelodicTrack && (
        <div className="studio-notice" data-tone="warn">
          {tr("drums.warning", { track: track.name })}
        </div>
      )}
      {status && (
        <div className="studio-notice" data-tone={isError ? "danger" : "success"} role="status">
          {status}
        </div>
      )}

      <div className="set-group drum-section-group">
        <div className="creation-controls-row creation-controls-between">
          <div className="creation-controls-row">
            <button
              type="button"
              className="pill-btn compact"
              disabled={index === 0}
              aria-label={tr("drums.previous")}
              onClick={() => setPage(index - 1)}
            >
              <ChevronLeft size={12} />
              <span>{tr("drums.previous")}</span>
            </button>
            <span className="badge badge-accent mono">
              {clip.name} · {index + 1} / {bars.length}
            </span>
            <button
              type="button"
              className="pill-btn compact"
              disabled={index + 1 >= bars.length}
              aria-label={tr("drums.next")}
              onClick={() => setPage(index + 1)}
            >
              <span>{tr("drums.next")}</span>
              <ChevronRight size={12} />
            </button>
            {dragVel && (
              <span className="badge badge-accent mono">
                {tr("drums.velocity", { value: Math.round(dragVel.velocity * 127) })}
              </span>
            )}
          </div>

          <div className="creation-controls-row">
            <button
              type="button"
              className={`pill-btn compact ${lockedBar ? "active" : ""}`}
              aria-pressed={!!lockedBar}
              onClick={toggleBarLock}
              title={tr("drums.lockHint")}
            >
              {lockedBar ? <Lock size={11} /> : <Unlock size={11} />}
              <span>{tr("drums.lockBar")}</span>
            </button>
            <Select
              label={tr("drums.step")}
              variant="compact"
              searchable={false}
              width="104px"
              value={String(division)}
              options={[
                { value: "4", label: tr("drums.sixteenths") },
                { value: "3", label: tr("drums.triplets") },
              ]}
              onChange={(v) => setDivision(Number(v))}
            />
            <button type="button" className="pill-btn compact" onClick={onCreateNew}>
              <Plus size={12} />
              <span>{tr("drums.new")}</span>
            </button>
          </div>
        </div>

        <div className="drum-scroll drum-scroll-compact">
          <table ref={tableRef} className="drum-grid drum-grid-compact">
            <thead>
              <tr>
                <th>{tr("drums.kit")}</th>
                {Array.from({ length: beatCount }, (_, b) => (
                  <th key={b} colSpan={Math.min(division, steps.length - b * division)}>
                    {tr("common.beat", { beat: b + 1 })}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {Array.from(lanes, ([pitch, label]) => {
                const laneLocked = recipe.locked_pitches?.includes(pitch) ?? false;
                const locks = [
                  item(Lock, tr("drums.lock", { label }), () => toggleLaneLock(pitch), { checked: laneLocked }),
                  item(Lock, tr("drums.lockBar"), toggleBarLock, { checked: !!lockedBar }),
                ];
                return (
                  <tr key={pitch} onContextMenu={event => openMenu(event, [
                    [item(Play, tr("drums.audition", { label }), () => studio.auditionNote(track.id, pitch, 0.85, 250))],
                    locks,
                  ])}>
                    <th>
                      <div className="drum-lane-head">
                        <button
                          type="button"
                          className="drum-lane-trigger"
                          title={tr("drums.audition", { label })}
                          onClick={() => void studio.auditionNote(track.id, pitch, 0.85, 250)}
                        >
                          {label}
                        </button>
                        <button
                          type="button"
                          className={`icon-btn xs ${laneLocked ? "active" : ""}`}
                          aria-label={tr("drums.lock", { label })}
                          aria-pressed={laneLocked}
                          title={laneLocked ? tr("drums.locked", { label }) : tr("drums.lockPiece", { label })}
                          onClick={() => toggleLaneLock(pitch)}
                        >
                          {laneLocked ? <Lock size={11} /> : <Unlock size={11} />}
                        </button>
                      </div>
                    </th>
                    {steps.map((beat, i) => {
                      const hits = notes.filter(
                        (n) =>
                          n.pitch === pitch &&
                          n.start_beat >= beat - start - 1e-8 &&
                          n.start_beat < Math.min(beat + unit, last) - start - 1e-8
                      );
                      const note = hits[0];
                      const off = note && Math.abs(note.start_beat - (beat - start)) > 1e-6;
                      const beatAlt = Math.floor(i / division) % 2 === 1;
                      const activeVel = note && dragVel?.noteId === note.id ? dragVel.velocity : note?.velocity;
                      return (
                        <td key={i}>
                          <button
                            type="button"
                            className="drum-step-btn drum-step-btn-compact"
                            data-step={i}
                            data-beat-alt={beatAlt ? "true" : undefined}
                            aria-label={tr("drums.stepLabel", { label, index: i + 1 })}
                            aria-pressed={!!note}
                            title={
                              note
                                ? tr("drums.hit", { velocity: Math.round((activeVel ?? note.velocity) * 127), offset: (note.start_beat - beat + start).toFixed(3) })
                                : tr("drums.add")
                            }
                            onContextMenu={event => openMenu(event, [
                              [
                                item(Play, tr("drums.audition", { label }), () => studio.auditionNote(track.id, pitch, note?.velocity ?? 0.85, 250)),
                                !note && item(Plus, tr("context.insertNote"), () => toggle(pitch, beat)),
                                note && submenu(SlidersHorizontal, tr("common.velocity"), valueGroups({
                                  label: tr("common.velocity"), min: 0.01, max: 1, value: note.velocity, defaultValue: 0.8,
                                  apply: velocity => edit({ type: "patch_notes", ...address, patches: [{ note_id: note.id, velocity }] }),
                                })),
                              ],
                              locks,
                              [note && item(Trash2, tr("piano.delete"), () => toggle(pitch, beat, note), { danger: true })],
                            ])}
                            onPointerDown={(e) => {
                              if (e.button !== 0) return;
                              gesture.current = { id: note?.id, y: e.clientY, velocity: note?.velocity ?? 0.8, moved: false };
                              e.currentTarget.setPointerCapture(e.pointerId);
                            }}
                            onPointerMove={(e) => {
                              const g = gesture.current;
                              if (!g || !note || g.id !== note.id) return;
                              const delta = g.y - e.clientY;
                              if (!g.moved && Math.abs(delta) < 4) return;
                              g.moved = true;
                              setDragVel({ noteId: note.id, velocity: Math.max(0.01, Math.min(1, g.velocity + delta / 100)) });
                            }}
                            onPointerCancel={() => {
                              gesture.current = null;
                              setDragVel(undefined);
                            }}
                            onPointerUp={(e) => {
                              if (e.button !== 0) return;
                              const g = gesture.current;
                              gesture.current = null;
                              setDragVel(undefined);
                              if (!g) return;
                              const delta = g.y - e.clientY;
                              if (note && g.id === note.id && Math.abs(delta) >= 4) {
                                edit({
                                  type: "patch_notes",
                                  ...address,
                                  patches: [{ note_id: note.id, velocity: Math.max(0.01, Math.min(1, g.velocity + delta / 100)) }],
                                });
                              } else if (Math.abs(delta) < 4) {
                                toggle(pitch, beat, note);
                              }
                            }}
                            onClick={(e) => {
                              if (e.detail === 0) toggle(pitch, beat, note);
                            }}
                          >
                            <span>{hits.length > 1 ? hits.length : off ? "~" : note ? "●" : "·"}</span>
                            {note && activeVel !== undefined && (
                              <span className="drum-step-vel" style={{ transform: `scaleX(${Math.max(0.1, activeVel)})` }} />
                            )}
                          </button>
                        </td>
                      );
                    })}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      </div>

      <div className="set-group drum-section-group" aria-disabled={busy}>
        <div className="creation-controls-row creation-controls-between">
          <div className="creation-controls-row">
            <strong className="ui-fs-xs">{tr("drums.generate")}</strong>
            {(["density", "intensity", "swing"] as const).map((k, i) => (
              <label key={k} className="studio-field">
                <span>{[tr("drums.density"), tr("common.velocity"), tr("drums.swing")][i]}</span>
                <input
                  className="sleek-range drum-param-slider"
                  aria-label={[tr("drums.density"), tr("common.velocity"), tr("drums.swing")][i]}
                  type="range"
                  min="0"
                  max="1"
                  step="0.05"
                  disabled={busy}
                  value={recipe.settings[k]}
                  onContextMenu={event => openMenu(event, valueGroups({
                    label: event.currentTarget.getAttribute("aria-label") ?? undefined,
                    min: 0, max: 1, step: 0.05, value: recipe.settings[k], defaultValue: defaults.settings[k],
                    apply: n => setRecipe({ ...recipe, settings: { ...recipe.settings, [k]: n } }),
                  }))}
                  onChange={(e) => setRecipe({ ...recipe, settings: { ...recipe.settings, [k]: +e.target.value } })}
                />
                <span className="mono drum-param-val">
                  {Math.round(recipe.settings[k] * 100)}%
                </span>
              </label>
            ))}
            <label className="studio-field">
              <span>{tr("variants.seed")}</span>
              <input
                className="input-box mono studio-field-num no-spin"
                type="number"
                min="0"
                step="1"
                disabled={busy}
                value={recipe.settings.seed}
                onChange={(e) => {
                  if (Number.isFinite(e.target.valueAsNumber)) {
                    setRecipe({ ...recipe, settings: { ...recipe.settings, seed: Math.max(0, Math.round(e.target.valueAsNumber)) } });
                  }
                }}
              />
              <button
                type="button"
                className="icon-btn compact"
                title={tr("variants.randomSeed")}
                disabled={busy}
                onClick={() => setRecipe({ ...recipe, settings: { ...recipe.settings, seed: Math.floor(Math.random() * 100000) } })}
              >
                <Shuffle size={12} />
              </button>
            </label>
            <div className="studio-field">
              <span>{tr("drums.fill")}</span>
              <Switch
                aria-label={tr("drums.fill")}
                disabled={busy}
                checked={recipe.settings.fills}
                onChange={(checked) => setRecipe({ ...recipe, settings: { ...recipe.settings, fills: checked } })}
              />
            </div>
          </div>

          <div className="creation-controls-row">
            <Select
              label={tr("drums.range")}
              variant="compact"
              searchable={false}
              width="116px"
              disabled={busy}
              value={effectiveScope}
              options={scopeOptions}
              onChange={setScope}
            />
            <button
              type="button"
              className="pill-btn compact cta"
              disabled={busy || !(selectedRange.end_beat > selectedRange.start_beat)}
              onClick={() => void generate()}
            >
              <Sparkles size={12} />
              <span>{busy ? tr("common.generating") : tr("drums.regenerate")}</span>
            </button>
          </div>
        </div>
      </div>
    </>
  );
}
