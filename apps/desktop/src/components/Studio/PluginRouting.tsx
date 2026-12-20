import { tr } from "../../i18n/index.ts";
import { Copy, RotateCcw, Sliders, Trash2, X } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { AudioRoute, RoutingPlugin, Track } from "../../types/schema";
import { ParameterSlider } from "./ParameterSlider";
import { Select } from "./Select";
import { Switch } from "./Switch";

function routeKey(route: AudioRoute): string {
  if (route.type === "plugin_output") return `out:${route.instance_id}:${route.bus_index}:${route.target_bus}`;
  if (route.type === "sidechain") return `sc:${route.source_track}:${route.instance_id}:${route.bus_index}`;
  return `cue:${route.source_track}:${route.output_pair}`;
}

export function PluginRouting({ track }: { track: Track }) {
  const {
    projectId,
    trackIds,
    trackMetaById,
    dspByTrackId,
    masterDspChain,
    audioRoutes,
    revision,
    execute,
  } = useProjectStore(
    useShallow((s) => ({
      projectId: s.project?.id ?? null,
      trackIds: s.trackIds,
      trackMetaById: s.trackMetaById,
      dspByTrackId: s.dspByTrackId,
      masterDspChain: s.masterDspChain,
      audioRoutes: s.audioRoutes,
      revision: s.revision,
      execute: s.executeCommand,
    }))
  );
  const [plugins, setPlugins] = useState<RoutingPlugin[]>([]);
  const [pairs, setPairs] = useState(1);
  const [error, setError] = useState("");
  const [previewGain, setPreviewGain] = useState<{ key: string; db: number }>();

  useEffect(() => {
    let active = true;
    async function read() {
      let cursor: string | undefined;
      const result: RoutingPlugin[] = [];
      do {
        const page = await bridge.getAudioRouting(cursor);
        if (!active) return;
        result.push(...page.plugins);
        setPairs(page.max_output_pair);
        cursor = page.next_cursor;
      } while (cursor);
      setPlugins(result);
      setError("");
    }
    void read().catch((reason) => {
      if (active) setError(String(reason));
    });
    return () => {
      active = false;
    };
  }, [revision, projectId]);

  if (!projectId) return null;

  const names = new Map<string, string>();
  const own = new Set<string>();
  const tracks = trackIds
    .map((id) => trackMetaById[id])
    .filter((t): t is NonNullable<typeof t> => Boolean(t));
  for (const owner of [
    ...tracks.map((t) => ({ id: t.id, name: t.name, source: t.source, dsp_chain: dspByTrackId[t.id] ?? [] })),
    { id: null, name: tr("common.master"), source: null, dsp_chain: masterDspChain },
  ]) {
    const configs = [owner.source, ...owner.dsp_chain.map((s) => s.kind)];
    for (const config of configs) {
      if (config?.type !== "external_vst3") continue;
      names.set(config.instance_id, `${owner.name} · ${config.plugin_name}`);
      if (owner.id === track.id) own.add(config.instance_id);
    }
  }

  const routes = audioRoutes;
  const buses = tracks.filter((t) => t.kind === "bus" && t.id !== track.id);
  const current = routes.filter((r) => (r.type === "plugin_output" ? own.has(r.instance_id) : r.source_track === track.id));
  const activeKeys = new Set(current.map(routeKey));

  function edit(route: AudioRoute, enabled = true) {
    return execute({ type: "edit_audio_route", route, enabled }).catch((reason) => setError(String(reason)));
  }

  const candidates: { route: AudioRoute; label: string; group: string }[] = [];
  for (const plugin of plugins) {
    const id = plugin.instance_id;
    const name = names.get(id) ?? id;
    if (own.has(id)) {
      for (const port of plugin.outputs.filter((p) => p.enabled && p.index > 0)) {
        for (const bus of buses) {
          const route: AudioRoute = { type: "plugin_output", instance_id: id, bus_index: port.index, target_bus: bus.id };
          if (!activeKeys.has(routeKey(route))) {
            candidates.push({ route, label: `${name} · ${port.name} → ${bus.name}`, group: tr("routing.multiOutput") });
          }
        }
      }
    } else {
      for (const port of plugin.inputs.filter((p) => p.enabled && p.index > 0)) {
        const route: AudioRoute = {
          type: "sidechain",
          instance_id: id,
          bus_index: port.index,
          source_track: track.id,
          pre_fader: false,
          gain_db: 0,
        };
        if (!activeKeys.has(routeKey(route))) {
          candidates.push({ route, label: `${name} · ${port.name}`, group: tr("routing.toSidechain") });
        }
      }
    }
  }

  for (let pair = 2; pair <= pairs; pair++) {
    const route: AudioRoute = { type: "cue", source_track: track.id, output_pair: pair, pre_fader: false, gain_db: 0 };
    if (!activeKeys.has(routeKey(route))) {
      candidates.push({ route, label: tr("routing.monitorPair", { left: pair * 2 - 1, right: pair * 2 }), group: tr("routing.cue") });
    }
  }

  const routeName = (r: AudioRoute) => {
    if (r.type === "cue") return tr("routing.monitorPair", { left: r.output_pair * 2 - 1, right: r.output_pair * 2 });
    const plugin = plugins.find((p) => p.instance_id === r.instance_id);
    const port = (r.type === "sidechain" ? plugin?.inputs : plugin?.outputs)?.find((p) => p.index === r.bus_index);
    const label = `${names.get(r.instance_id) ?? r.instance_id} · ${port?.name ?? r.bus_index}`;
    return r.type === "sidechain"
      ? tr("routing.sidechain", { target: label })
      : `${label} → ${buses.find((b) => b.id === r.target_bus)?.name ?? r.target_bus}`;
  };

  return (
    <div className="ui-col-tight">
      <div className="set-row">
        <span className="ui-text-2">{tr("routing.pluginMonitor")}</span>
        <Select
          label={tr("routing.monitorRoutes")}
          value={candidates.length > 0 ? tr("routing.add") : tr("routing.noRoutes")}
          variant="compact"
          disabled={candidates.length === 0}
          menuWidth={240}
          width="164px"
          options={candidates.map((c, index) => ({ value: String(index), label: c.label, group: c.group }))}
          onChange={(key) => {
            const candidate = candidates[Number(key)];
            if (candidate) void edit(candidate.route);
          }}
        />
      </div>
      {current.length === 0 && (
        <div className="ui-fs-2xs ui-text-3">
          {candidates.length > 0 ? tr("routing.choose") : tr("routing.unavailable")}
        </div>
      )}
      {current.map((route) => {
        const key = routeKey(route);
        const label = routeName(route);
        const shownDb = route.type !== "plugin_output" ? (previewGain?.key === key ? previewGain.db : route.gain_db) : 0;
        return (
          <div className="plugin-route-card" key={key}
              onContextMenu={event => openMenu(event, [
                route.type !== "plugin_output" ? [
                  item(Sliders, tr("routing.preFader"), () => edit({ ...route, pre_fader: !route.pre_fader }), { checked: route.pre_fader }),
                  item(RotateCcw, tr("context.reset"), () => edit({ ...route, gain_db: 0 }), { disabled: route.gain_db === 0 }),
                ] : [],
                [item(Copy, tr("context.copyName"), () => copyText(label))],
                [item(Trash2, tr("routing.remove"), () => edit(route, false), { danger: true })],
              ])}>
            <div className="ui-row-between">
              <strong className="ui-min-w-0 ui-truncate" title={label}>
                {label}
              </strong>
              <button
                type="button"
                className="icon-btn xs danger"
                title={tr("routing.remove")}
                onClick={() => void edit(route, false)}
              >
                <X size={12} />
              </button>
            </div>
            {route.type !== "plugin_output" && (
              <div className="ui-row">
                <div className="studio-field ui-fs-2xs">
                  <span>{tr("routing.preFader")}</span>
                  <Switch
                    aria-label={tr("routing.preFader")}
                    checked={route.pre_fader}
                    onChange={(pre_fader) => void edit({ ...route, pre_fader })}
                  />
                </div>
                <ParameterSlider
                  aria-label={tr("routing.gain")}
                  min={-60}
                  max={12}
                  step={0.5}
                  defaultValue={0}
                  value={route.gain_db}
                  className="ui-flex-1"
                  onPreview={(db) => setPreviewGain(db === undefined ? undefined : { key, db })}
                  onValue={(gain_db) => edit({ ...route, gain_db })}
                />
                <span className="mono routing-gain-readout">
                  {shownDb.toFixed(1)} dB
                </span>
              </div>
            )}
          </div>
        );
      })}
      {error && (
        <div className="studio-notice" data-tone="danger" role="alert">
          {error}
        </div>
      )}
    </div>
  );
}
