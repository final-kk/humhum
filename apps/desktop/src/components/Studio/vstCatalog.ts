import { tr } from "../../i18n/index.ts";
import type { SoundScanTask, Vst3PluginDescriptor, Vst3ScanThreads } from "../../types/schema.ts";

export const statusLabels = {
  get ready() { return tr("vst.ok"); }, get partial() { return tr("vst.partial"); }, get failed() { return tr("vst.failed"); }, get unindexed() { return tr("vst.notScanned"); },
  get running() { return tr("vst.scanning"); }, get queued() { return tr("vst.queued"); }, get standard() { return tr("vst.notNeeded"); },
} as const;
export type CatalogStatus = keyof typeof statusLabels;
export type AdapterState = "supported" | "unsupported" | "unavailable";

export const categoryLabels: Record<string, string> = {
  get synth() { return tr("vst.synth"); }, get sampler() { return tr("vst.sampler"); }, get piano() { return tr("common.piano"); }, get drum() { return tr("common.drums"); }, get drums() { return tr("common.drums"); },
  get reverb() { return tr("common.reverb"); }, get delay() { return tr("common.delay"); }, get eq() { return tr("common.eq"); }, get dynamics() { return tr("common.dynamics"); }, get distortion() { return tr("vst.distortion"); },
  get modulation() { return tr("vst.modulation"); }, get filter() { return tr("vst.filterFx"); }, get mastering() { return tr("vst.mastering"); }, get spatial() { return tr("vst.spatial"); }, get tools() { return tr("common.tools"); },
  get analyzer() { return tr("vst.analysis"); }, get pitchshift() { return tr("common.transpose"); }, get restoration() { return tr("vst.repair"); }, get generator() { return tr("vst.generator"); },
  get other() { return tr("vst.uncategorized"); },
};

export function categoriesOf(plugin: Vst3PluginDescriptor): string[] {
  const tags = plugin.category.split("|").map(value => value.trim().toLowerCase())
    .filter(value => value && value !== "fx" && value !== "instrument");
  return tags.length ? [...new Set(tags)] : ["other"];
}

export function adapterState(plugin: Vst3PluginDescriptor): AdapterState {
  return plugin.adapter_error ? "unavailable" : plugin.adapter_id ? "supported" : "unsupported";
}

export function catalogStatus(plugin: Vst3PluginDescriptor, task?: SoundScanTask["status"]): CatalogStatus {
  if (task === "running" || task === "queued") return task;
  if (plugin.adapter_error || plugin.scan_error || task === "failed") return "failed";
  if (plugin.catalog?.warning) return "partial";
  if (plugin.catalog) return "ready";
  return plugin.can_refresh_sounds ? "unindexed" : "standard";
}

export interface CatalogFilters {
  text: string;
  type: "all" | "instrument" | "effect";
  category: string;
  status: "all" | "issues" | CatalogStatus;
  adapter: "all" | AdapterState;
  vendor: string;
}

export const emptyFilters: CatalogFilters = {
  text: "", type: "all", category: "", status: "all", adapter: "all", vendor: "",
};

export function matchesFilters(plugin: Vst3PluginDescriptor, status: CatalogStatus, filters: CatalogFilters): boolean {
  if (filters.type !== "all" && plugin.is_instrument !== (filters.type === "instrument")) return false;
  if (filters.vendor && filters.vendor !== plugin.vendor) return false;
  if (filters.category && !categoriesOf(plugin).includes(filters.category)) return false;
  if (filters.adapter !== "all" && filters.adapter !== adapterState(plugin)) return false;
  // Refreshing a warning must not make it disappear from the user's filtered view.
  const cached = status === "running" || status === "queued" ? catalogStatus(plugin) : status;
  if (filters.status === "issues") {
    if (cached !== "partial" && cached !== "failed") return false;
  } else if (filters.status !== "all" && status !== filters.status && cached !== filters.status) return false;
  const query = filters.text.trim().toLowerCase();
  return !query || [plugin.name, plugin.vendor, plugin.path, plugin.adapter_id]
    .some(value => value?.toLowerCase().includes(query));
}

export function scanThreadCount(setting: Vst3ScanThreads, cores: number): number {
  if (setting.mode === "all") return cores;
  if (setting.mode === "manual") return Math.min(setting.threads, cores);
  return Math.max(1, Math.floor(cores / 2));
}

export function validThreadCount(input: string, cores: number): boolean {
  return /^\d+$/.test(input) && Number(input) >= 1 && Number(input) <= cores;
}
