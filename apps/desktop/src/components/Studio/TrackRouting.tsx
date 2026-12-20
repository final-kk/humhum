import { tr, useLocale } from "../../i18n/index.ts";
import { AudioLines, Ear, Layers, Plug, Plus, RotateCcw, Sliders, Trash2, X } from "lucide-react";
import { item, openMenu, submenu } from "./menuActions";
import { memo, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import { midiToNoteName, type Articulation, type SendRoute, type Track } from "../../types/schema";
import { ParameterSlider } from "./ParameterSlider";
import { PluginRouting } from "./PluginRouting";
import { TrackInputRouting } from "./TrackInputRouting";
import { FreezeOutputs } from "./FreezeOutputs";
import { Select } from "./Select";
import { Switch } from "./Switch";

const articulationNames: Record<Articulation, string> = {
  get normal() { return tr("piano.normal"); },
  get legato() { return tr("piano.legato"); },
  get staccato() { return tr("piano.staccato"); },
  get spiccato() { return tr("piano.spiccato"); },
  get pizzicato() { return tr("piano.pizzicato"); },
  get accent() { return tr("piano.accent"); },
  get hammer_on() { return tr("piano.hammer"); },
  get pull_off() { return tr("piano.pull"); },
  get slide() { return tr("piano.slide"); },
  get attack_mute() { return tr("piano.muted"); },
  get palm_mute() { return tr("piano.palm"); },
  get natural_harmonic() { return tr("piano.harmonic"); },
  get artificial_harmonic() { return tr("piano.artificial"); },
  get body_hit() { return tr("piano.tap"); },
  get string_slap() { return tr("piano.slap"); },
  get left_hand_tap() { return tr("piano.leftTap"); },
};

type RoutingTab = "io" | "monitor" | "plugins";

export const TrackRouting = memo(function TrackRouting({
  trackId,
  buses,
}: {
  trackId: string;
  buses: { id: string; name: string }[];
}) {
  useLocale();
  const {
    trackMeta,
    mixer,
    dspChain,
    execute,
    updateMixer,
    monitored,
    routes,
  } = useProjectStore(
    useShallow((state) => ({
      trackMeta: state.trackMetaById[trackId],
      mixer: state.mixerByTrackId[trackId],
      dspChain: state.dspByTrackId[trackId],
      execute: state.executeCommand,
      updateMixer: state.updateTrackMixer,
      monitored: state.recording.monitored_track_ids?.includes(trackId) ?? false,
      routes: state.audioRoutes,
    }))
  );
  const profileId = trackMeta?.profile_id ?? null;
  const profile = useProjectStore((state) =>
    profileId ? state.profiles.find(({ id }) => id === profileId) : undefined
  );
  const [position, setPosition] = useState<{ left: number; top: number }>();
  const [tab, setTab] = useState<RoutingTab>("io");
  const [previewSend, setPreviewSend] = useState<{ bus: string; db: number }>();

  useEffect(() => {
    if (!position) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !event.isComposing) {
        setPosition(undefined);
      }
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [position]);

  const track = useMemo<Track | null>(() => {
    if (!position || !trackMeta || !mixer) return null;
    return {
      ...trackMeta,
      input: trackMeta.input ?? undefined,
      mixer,
      dsp_chain: dspChain ?? [],
      clips: [],
    };
  }, [position, trackMeta, mixer, dspChain]);

  if (!trackMeta || !mixer) return null;

  const sends = trackMeta.sends ?? [];
  const available = buses.filter(({ id }) => id !== trackId);
  const options = available.map(({ id, name }) => ({ value: id, label: name }));
  const unused = options.filter(({ value }) => !sends.some((send) => send.target_bus === value));

  const ownInstances = new Set<string>();
  if (trackMeta.source.type === "external_vst3") ownInstances.add(trackMeta.source.instance_id);
  for (const slot of dspChain ?? []) {
    if (slot.kind.type === "external_vst3") ownInstances.add(slot.kind.instance_id);
  }
  const hasPluginRoutes = routes.some((r) =>
    r.type === "plugin_output" ? ownInstances.has(r.instance_id) : r.source_track === trackId
  );
  const hasCustomRouting =
    mixer.output_target.type === "bus" || sends.length > 0 || monitored || hasPluginRoutes || Boolean(trackMeta.input);

  const mapping = Object.entries(profile?.articulations ?? {}).flatMap(([articulation, rule]) => {
    const controls = [
      ...(rule.keyswitch_note == null ? [] : [midiToNoteName(rule.keyswitch_note)]),
      ...(rule.cc_overrides ?? []).map(([controller, value]) => `CC ${controller} = ${value}`),
    ];
    return controls.length ? [{ articulation, controls }] : [];
  });

  const setSends = (routesList: SendRoute[]) => void execute({ type: "set_track_sends", track_id: trackId, sends: routesList });
  const changeSend = (id: string, patch: Partial<SendRoute>) =>
    setSends(sends.map((send) => (send.target_bus === id ? { ...send, ...patch } : send)));

  return (
    <>
      <button
        type="button"
        data-routing-trigger=""
        className={`trk-mini-btn ${hasCustomRouting ? "active" : ""}`}
        title={tr("routing.details")}
        aria-label={tr("routing.routing")}
        aria-expanded={!!position}
        onClick={(event) => {
          event.stopPropagation();
          const button = event.currentTarget;
          const bounds = (button.offsetWidth ? button : button.closest(".arr-track-head") ?? button).getBoundingClientRect();
          const maxPopH = Math.min(500, window.innerHeight - 64);
          setPosition(
            position
              ? undefined
              : {
                  left: Math.max(12, Math.min(bounds.right + 8, window.innerWidth - 380)),
                  top: Math.max(48, Math.min(bounds.top - 8, window.innerHeight - maxPopH - 12)),
                }
          );
        }}
      >
        <Sliders size={11} />
      </button>

      {position && track &&
        createPortal(
          <div
            className="track-routing-backdrop"
            onPointerDown={(event) => {
              event.stopPropagation();
              if (event.button === 0 && event.target === event.currentTarget) setPosition(undefined);
            }}
            onContextMenu={event => event.stopPropagation()}
            onClick={(event) => event.stopPropagation()}
          >
            <section className="track-routing-pop glass-surface" style={position} role="dialog" aria-label={tr("routing.track", { name: trackMeta.name })}
              onContextMenu={event => {
                const locked = { disabled: useProjectStore.getState().recording.recording };
                openMenu(event, [
                  [
                    item(AudioLines, tr("routing.sends"), () => setTab("io"), { checked: tab === "io" }),
                    item(Ear, tr("routing.input"), () => setTab("monitor"), { checked: tab === "monitor" }),
                    item(Plug, tr("routing.articulations"), () => setTab("plugins"), { checked: tab === "plugins" }),
                  ],
                  [
                    submenu(Layers, tr("routing.output"), [
                      [item(AudioLines, tr("mixer.masterBus"), () => updateMixer(trackId, { output_target: { type: "master" } }),
                        { checked: mixer.output_target.type === "master" })],
                      options.map(({ label, value }) => item(Layers, label, () =>
                        updateMixer(trackId, { output_target: { type: "bus", bus_id: value } }),
                        { checked: mixer.output_target.type === "bus" && mixer.output_target.bus_id === value })),
                    ], locked),
                    submenu(Plus, tr("routing.newSend"), [unused.map(({ value, label }) =>
                      item(Layers, label, () => setSends([...sends, { target_bus: value, gain_db: -12, pre_fader: false }])))], locked),
                  ],
                  [item(X, tr("common.close"), () => setPosition(undefined))],
                ]);
              }}>
              <div className="ui-row-between">
                <strong
                  className="ui-fs-xs ui-min-w-0 ui-truncate"
                  title={tr("routing.title", { name: trackMeta.name })}
                >
                  {tr("routing.title", { name: trackMeta.name })}
                </strong>
                <button
                  type="button"
                  className="icon-btn compact"
                  title={tr("common.close")}
                  onClick={() => setPosition(undefined)}
                >
                  <X size={13} />
                </button>
              </div>

              <div className="sess-tabs routing-tabs-3" role="tablist" aria-label={tr("routing.category")}>
                <button
                  type="button"
                  role="tab"
                  aria-selected={tab === "io"}
                  className={`sess-tab ${tab === "io" ? "active" : ""}`}
                  onClick={() => setTab("io")}
                >
                  {tr("routing.sends")}
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={tab === "monitor"}
                  className={`sess-tab ${tab === "monitor" ? "active" : ""}`}
                  onClick={() => setTab("monitor")}
                >
                  {tr("routing.input")}
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={tab === "plugins"}
                  className={`sess-tab ${tab === "plugins" ? "active" : ""}`}
                  onClick={() => setTab("plugins")}
                >
                  {tr("routing.articulations")}
                </button>
              </div>

              {tab === "io" && (
                <>
                  <div className="set-row">
                    <span className="ui-text-2">{tr("routing.output")}</span>
                    <Select
                      label={tr("routing.trackOutput")}
                      variant="compact"
                      searchable={false}
                      width="164px"
                      value={mixer.output_target.type === "bus" ? mixer.output_target.bus_id : ""}
                      options={[{ value: "", label: tr("mixer.masterBus") }, ...options]}
                      onChange={(target) =>
                        void updateMixer(trackId, {
                          output_target: target ? { type: "bus", bus_id: target } : { type: "master" },
                        })
                      }
                    />
                  </div>

                  <div className="routing-section">
                    <div className="ui-row-between">
                      <span className="ui-fs-xs ui-text-2">{tr("routing.aux", { total: sends.length })}</span>
                      {unused.length > 0 && (
                        <Select
                          label={tr("routing.newSend")}
                          variant="compact"
                          searchable={false}
                          width="164px"
                          value={tr("routing.addSend")}
                          options={unused}
                          onChange={(target_bus) => {
                            if (target_bus) setSends([...sends, { target_bus, gain_db: -12, pre_fader: false }]);
                          }}
                        />
                      )}
                    </div>

                    {available.length === 0 && (
                      <div className="studio-notice" data-tone="info">
                        {tr("routing.noBus")}
                      </div>
                    )}

                    {sends.map((send) => {
                      const shownDb = previewSend?.bus === send.target_bus ? previewSend.db : send.gain_db;
                      return (
                        <div key={send.target_bus} className="plugin-route-card"
                          onContextMenu={event => {
                            const disabled = useProjectStore.getState().recording.recording;
                            openMenu(event, [
                              [
                                item(Sliders, tr("routing.preFader"), () => changeSend(send.target_bus, { pre_fader: !send.pre_fader }),
                                  { checked: send.pre_fader, disabled }),
                                item(RotateCcw, tr("context.reset"), () => changeSend(send.target_bus, { gain_db: -12 }),
                                  { disabled: disabled || send.gain_db === -12 }),
                              ],
                              [item(Trash2, tr("routing.removeSend"), () => setSends(sends.filter(route => route !== send)),
                                { danger: true, disabled })],
                            ]);
                          }}>
                          <div className="ui-row-between">
                            <strong>{options.find(({ value }) => value === send.target_bus)?.label ?? send.target_bus}</strong>
                            <div className="studio-inline-row">
                              <span className="ui-text-3 ui-fs-2xs">{tr("routing.preFader")}</span>
                              <Switch
                                aria-label={tr("routing.preFader")}
                                checked={send.pre_fader}
                                onChange={(checked) => changeSend(send.target_bus, { pre_fader: checked })}
                              />
                              <button
                                type="button"
                                className="icon-btn xs danger"
                                title={tr("routing.removeSend")}
                                onClick={() => setSends(sends.filter((route) => route !== send))}
                              >
                                <X size={12} />
                              </button>
                            </div>
                          </div>
                          <div className="ui-row">
                            <ParameterSlider
                              aria-label={tr("routing.level")}
                              value={send.gain_db}
                              defaultValue={-12}
                              min={-60}
                              max={6}
                              step={0.5}
                              className="ui-flex-1"
                              onPreview={(db) => setPreviewSend(db === undefined ? undefined : { bus: send.target_bus, db })}
                              onValue={(gain_db) => changeSend(send.target_bus, { gain_db })}
                            />
                            <span className="mono routing-gain-readout">
                              {shownDb.toFixed(1)} dB
                            </span>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </>
              )}

              {tab === "monitor" && (
                <>
                  {trackMeta.kind !== "bus" ? (
                    <TrackInputRouting track={track} />
                  ) : (
                    <div className="studio-notice" data-tone="info">
                      {tr("routing.busHint")}
                    </div>
                  )}
                  <FreezeOutputs trackId={trackId} />
                </>
              )}

              {tab === "plugins" && (
                <>
                  <PluginRouting track={track} />
                  {mapping.length > 0 ? (
                    <div className="routing-section">
                      <div className="ui-fs-2xs ui-text-3">
                        {tr("routing.keys", { profile: profile?.name })}
                      </div>
                      <div className="articulation-grid">
                        {mapping.map(({ articulation, controls }) => (
                          <div key={articulation} className="articulation-chip">
                            <span className="articulation-label">
                              {articulationNames[articulation as Articulation] ?? articulation}
                            </span>
                            <span
                              className="mono ui-text-accent ui-truncate"
                              title={controls.join(" · ")}
                            >
                              {controls.join(" · ")}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  ) : (
                    <div className="studio-empty studio-empty-compact">
                      {tr("routing.noKeys")}
                    </div>
                  )}
                </>
              )}
            </section>
          </div>,
          document.body
        )}
    </>
  );
});
