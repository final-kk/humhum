import type { Trace } from "./agentStore";
import type { Vst3PluginDescriptor } from "../../types/schema";

export interface SourceLabel {
  track?: string;
  plugin?: string;
  sound?: string;
}

interface ProjectNames {
  trackMetaById: Readonly<Record<string, { name: string }>>;
  vst3Plugins: readonly Pick<Vst3PluginDescriptor, "catalog_id" | "name">[];
}

function object(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value.trim() : undefined;
}

// Follow only earlier receipts in this session. A later rename or search must not
// change the meaning of an already displayed assignment.
export function labelSourceCalls<T extends { trace: Trace[] }>(
  turns: T[],
  project?: ProjectNames,
  live = false,
): T[] {
  if (!turns.some((turn) => turn.trace.some((call) => call.name === "set_track_source" && !call.sourceLabel))) return turns;

  const tracks = new Map<string, string>();
  const plugins = new Map<string, string>();
  const sounds = new Map<string, Pick<SourceLabel, "plugin" | "sound">>();
  const remember = (names: Map<string, string>, id: unknown, name: unknown) => {
    if (typeof id === "string" && typeof name === "string" && name.trim()) names.set(id, name.trim());
  };

  function observe(call: Trace) {
    const result = object(call.result);
    if (!result || call.state !== "complete" || result.preview) return;
    const input = object(call.input);
    if (call.name === "get_track") {
      remember(tracks, result.id, result.name);
    } else if (call.name === "get_project_overview" && Array.isArray(result.tracks)) {
      for (const row of result.tracks) remember(tracks, object(row)?.id, object(row)?.name);
    } else if (call.name === "add_track") {
      remember(tracks, result.track_id, input?.name);
    } else if (call.name === "apply_project_edits" && Array.isArray(input?.steps) && Array.isArray(result.steps)) {
      const replies = result.steps;
      input.steps.forEach((row, index) => {
        const step = object(row);
        if (step?.tool === "add_track") remember(tracks, object(replies[index])?.track_id, object(step.args)?.name);
      });
    } else if (call.name === "list_vst3_plugins" && Array.isArray(result.plugins)) {
      for (const row of result.plugins) remember(plugins, object(row)?.id, object(row)?.name);
    } else if (call.name === "search_instruments" && Array.isArray(result.instruments)) {
      for (const row of result.instruments) {
        const item = object(row);
        if (typeof item?.id === "string") sounds.set(item.id, { plugin: text(item.plugin), sound: text(item.name) });
      }
    }
  }

  return turns.map((turn) => {
    let updated: Trace[] | undefined;
    turn.trace.forEach((call, index) => {
      if (call.name !== "set_track_source") {
        observe(call);
        return;
      }
      if (call.sourceLabel) return;
      const input = object(call.input);
      const source = object(input?.source);
      const id = text(input?.track_id);
      if (!source || !id) return;
      const current = project?.trackMetaById[id]?.name;
      const label: SourceLabel = {
        track: text(input?.track_name) ?? (live ? current ?? tracks.get(id) : tracks.get(id) ?? current),
      };
      if (source.type === "instrument" && typeof source.id === "string") {
        Object.assign(label, sounds.get(source.id));
      } else if (source.type === "plugin" && typeof source.plugin_id === "string") {
        label.plugin = plugins.get(source.plugin_id)
          ?? project?.vst3Plugins.find((plugin) => plugin.catalog_id === source.plugin_id)?.name;
      }
      updated ??= [...turn.trace];
      updated[index] = { ...call, sourceLabel: label };
    });
    return updated ? { ...turn, trace: updated } : turn;
  });
}
