import { tr, type MessageKey } from "../../i18n/index.ts";
import type { Trace } from "./agentStore";
import type { Target } from "../../store/studioLink";
import type { ProjectVersion } from "../../types/schema";
import type { hearingStatus } from "./listeningState.ts";
export interface Entity extends Target {
  title?: string;
  unconfirmed?: boolean;
  tempo?: number[];
  kind: string;
  trackName?: string;
  clipName?: string;
  source?: string;
  lyrics?: string;
  controls?: Record<string, number | string | boolean>;
  noteCount?: number;
  events?: number;
  notes?: {
    id?: string;
    pitch?: number;
    start?: number;
    duration?: number;
    velocity?: number;
    before?: { pitch: number; velocity: number; duration: number; start: number };
  }[];
  points?: number[][];
  removed?: boolean;
  count?: { total: number; ready: number; pending: number; failed: number };
  from?: { start: number; duration: number };
}
interface Audit {
  skippedGroups?: number;
  version?: ProjectVersion;
  entities?: Entity[];
  changes?: { kind: string; track?: string; clip?: string; summary: string }[];
  error?: string;
  preview?: boolean;
  pending?: boolean;
  checkpoint?: { name: string; commit: string };
  persisted?: boolean;
  asset?: string;
  parameter?: { name: string; requested: number; actual: number; text: string; mismatch: boolean };
  render?: { duration: number; lufs: number; peak: number; tracks: number; silent: string[]; wave?: number[] };
  listen?: { samples: { id: string; label?: string; start?: number; end?: number }[]; text?: string };
  links?: { url: string; title: string }[];
}
export interface Action {
  hearing?: (import("../../../agent/media/listen").Hearing & { location?: Target })[];
  hostCallId?: string;
  status?: string;
  tool: string;
  revision?: number;
  error?: string;
  ms: number;
  queueMs?: number;
  hostMs?: number;
  renderMs?: number;
  receiptId?: string;
  inputBytes: number;
  outputBytes: number;
  audit?: Audit;
  resources?: { availableMiB: number; privateDeltaMiB: number; peak: number; xruns: number };
}
export interface Receipt {
  status?: string;
  actions?: Action[];
  baseVersion?: ProjectVersion;
  committed?: number[];
  mode?: string;
  changes?: string[];
  stats?: { ms: number; outputBytes: number };
  error?: string;
  probe?: { id: string; peakDbfs: number; status: string }[];
  committed_version?: ProjectVersion;
  diffs?: { affected_clip_id?: string; affected_track_id?: string; summary: string; kind: string }[];
}
export const receipt = (tool: Trace) => (tool.result ?? {}) as Receipt;
const hearingLabels: Record<ReturnType<typeof hearingStatus>, MessageKey> = {
  queued: "tools.audioQueued",
  delivered: "tools.audioDelivered",
  unconfirmed: "tools.audioUnconfirmed",
  heard: "effects.heard",
  cached: "effects.reused",
  failed: "effects.unfinished",
};
export const hearingLabel = (status: keyof typeof hearingLabels) => tr(hearingLabels[status]);
export function listeningLabel(tool: Trace) {
  return tool.listening && hearingLabel(tool.listening.status);
}
const words: Record<string, MessageKey> = {
  add_section: "actions.createSection",
  delete_section: "actions.deleteSection",
  update_section: "actions.updateSection",
  set_global_context: "actions.setGlobal",
  add_track: "actions.createTrack",
  delete_track: "common.deleteTrack",
  update_track_meta: "actions.updateTrack",
  update_mixer: "actions.mix",
  update_track_mixer: "actions.mix",
  write_notes: "actions.write",
  replace_notes: "actions.replace",
  patch_notes: "actions.patch",
  delete_notes: "actions.delete",
  delete_clip: "common.deleteClip",
  set_clip_muted: "actions.mute",
  move_clip: "actions.move",
  move_resize_clip: "actions.resize",
  rename_clip: "actions.rename",
  split_clip: "actions.split",
  duplicate_tracks: "actions.duplicate",
  insert_bars: "actions.insertBars",
  edit_audio_event: "actions.audioEvent",
  crossfade_events: "actions.crossfade",
  relink_audio_media: "actions.relink",
  edit_arrangement: "actions.arrange",
  edit_composition: "actions.composition",
  inspect_composition: "actions.inspectComposition",
  edit_constraint: "actions.constraint",
  publish_program: "actions.publish",
  run_generator: "actions.generate",
  insert_from_reference: "actions.reference",
  edit_chords: "actions.chords",
  set_track_profile: "actions.profile",
  set_track_input: "actions.input",
  edit_audio_route: "actions.routing",
  edit_take_comp: "actions.takes",
  set_track_source: "actions.assign",
  load_instruments: "actions.batch",
  set_vst3_parameters: "actions.params",
  edit_effect_chain: "actions.effects",
  edit_send: "actions.sends",
  edit_midi_events: "actions.control",
  set_expression_curve: "actions.expression",
  set_automation_lane: "actions.automation",
  submit_vocal_score: "actions.submitScore",
  edit_vocal_score: "actions.editScore",
  set_vst3_parameter: "actions.setParams",
  render_vocal: "actions.checkVocal",
  render_and_analyze: "shell.render",
  create_note_candidates: "tools.previews",
  read_note_candidates: "tools.readPreviews",
  listen: "models.listen",
  apply_project_edits: "actions.project",
  create_checkpoint: "history.checkpoint",
  move_branch_head: "actions.moveHead",
  branch_create: "actions.createBranch",
  branch_replace: "actions.replaceBranch",
  branch_switch: "actions.switchBranch",
  branch_merge: "actions.mergeBranch",
  compare_project_versions: "tools.compare",
  compare_audio: "actions.compareAudio",
  probe_instrument: "actions.probe",
  read_vocal_audio: "actions.vocalAudio",
  vocal_status: "actions.vocalStatus",
  query_notes: "actions.queryNotes",
  get_workspace: "actions.workspace",
  judge_audio: "models.decision",
  synthesize_speech: "models.speech",
  generate_music_clip: "models.music",
  audition_project_version: "actions.audition",
  get_clip: "actions.clip",
  get_vocal_clip: "actions.score",
  check_vocal_score: "actions.validateScore",
  check_vocal_pronunciation: "actions.pronunciation",
  find_sources: "actions.search",
  native_search: "models.nativeSearch",
  search_instruments: "common.searchSounds",
  list_vst3_parameters: "actions.readParams",
  find_vocal_voices: "actions.banks",
  list_project_history: "actions.history",
  update_effect: "actions.effect",
  capture_plugin_state: "actions.state",
  edit_timeline_range: "actions.range",
  set_tempo_map: "actions.tempo",
  get_track: "actions.track",
  export_audio: "actions.export",
  get_project_overview: "actions.read",
  list_vst3_plugins: "actions.plugins",
  list_instrument_profiles: "actions.profiles",
};
export const actionLabel = (s: string) => Object.hasOwn(words, s) ? tr(words[s]) : undefined;
export const label = (s: string) => actionLabel(s) ?? s;
export function actions(tool: Trace): Action[] {
  const r = receipt(tool);
  if (Array.isArray(r.actions)) return r.actions;
  if (tool.name === "listen" && tool.hearing)
    return [
      {
        tool: "listen",
        ms: 0,
        inputBytes: 0,
        outputBytes: 0,
        hearing: tool.hearing,
        audit: {
          listen: {
            samples: tool.hearing.map((item) => ({ id: item.id ?? "", label: item.label })),
            text: typeof tool.result === "string" ? tool.result : undefined,
          },
        },
      },
    ];
  if (!r.diffs?.length && !r.committed_version) return [];
  const changes = r.diffs?.map((d) => ({
    kind: d.kind,
    summary: d.summary,
    track: d.affected_track_id,
    clip: d.affected_clip_id,
  }));
  return [
    {
      tool: tool.name,
      revision: r.committed_version?.revision,
      ms: 0,
      inputBytes: 0,
      outputBytes: 0,
      audit: { version: r.committed_version, changes },
    },
  ];
}
export function entities(a: Action): Entity[] {
  const list = [
    ...(a.audit?.entities ?? []),
    ...(a.hearing ?? []).flatMap((h) => (h.location ? [{ ...h.location, kind: "listen" }] : [])),
  ];
  for (const d of a.audit?.changes ?? []) {
    if ((d.track || d.clip) && !list.some((t) => t.track === d.track && t.clip === d.clip))
      list.push({ kind: d.kind, track: d.track, clip: d.clip });
  }
  return list;
}
export const targets = (tool: Trace) =>
  actions(tool)
    .flatMap(entities)
    .filter((e) => e.track || e.clip || e.start != null);
export function effectTitle(t: Trace) {
  const r = receipt(t),
    aa = actions(t);
  if (t.name !== "execute_script" || !t.result) return;
  const versions = new Set(aa.flatMap((a) => (a.revision != null ? [a.revision] : [])));
  const visible = versions.size ? aa.filter((a) => a.revision != null && !a.audit?.preview) : aa;
  const affected = visible.flatMap((a) => (a.revision != null || a.audit?.preview ? (a.audit?.changes ?? []) : []));
  const n = affected.length || r.changes?.length || 0;
  const fallback =
    r.mode === "check"
      ? tr("actions.typeCheck")
      : r.mode === "preview"
        ? tr("actions.previewEdit")
        : versions.size
          ? tr("tools.project")
          : aa.length
            ? tr("actions.host")
            : tr("actions.script");
  // A preview often reads several clips before it edits them. Lead with the edits.
  const previews = visible.filter((a) => a.audit?.preview);
  const focus = previews.length ? previews : visible;
  const kinds = [...new Set(focus.flatMap((a) => {
    const labels = a.audit?.entities?.flatMap((e) => actionLabel(e.kind) ?? []) ?? [];
    return labels.length ? labels : actionLabel(a.tool) ?? [];
  }))];
  const failed = t.state === "partial" || t.state === "failed";
  const listening = listeningLabel(t);
  if (listening && !failed && aa.every(a => a.tool === "listen" && !a.error)) return listening;
  const state = failed
    ? versions.size
      ? tr("actions.partial")
      : tr("common.failed")
    : r.mode === "preview" || (!versions.size && aa.some((a) => a.audit?.preview))
      ? tr("actions.preview")
      : versions.size
        ? tr("actions.committed")
        : aa.some((a) => a.error)
          ? tr("common.issues")
          : tr("status.complete");
  const details = [n ? tr("actions.changes", { count: n }) : "", versions.size > 1 ? tr("actions.versions", { count: versions.size }) : ""].filter(Boolean);
  if (listening) details.push(listening);
  return (
    state +
    " · " +
    (kinds.slice(0, 2).join(tr("common.listSeparator")) || fallback) +
    (kinds.length > 2 ? tr("actions.more") : "") +
    (details.length ? " · " + details.join(" / ") : "")
  );
}
export function related(e: Entity, clip?: string, track?: string) {
  return (!clip || e.clip === clip) && (!track || e.track === track);
}
export function changesFor(tools: Trace[]) {
  const groups = new Map<string, number>();
  for (const a of tools.flatMap(actions)) {
    if (a.revision == null || a.audit?.preview) continue;
    for (const e of a.audit?.entities ?? []) {
      if (e.unconfirmed) continue;
      const unit = ["write_notes", "delete_notes", "patch_notes", "replace_notes"].includes(e.kind);
      const key = label(e.kind) + (unit ? tr("actions.notes") : "");
      groups.set(key, (groups.get(key) ?? 0) + (unit ? (e.noteCount ?? 0) : 1));
    }
  }
  return [...groups];
}
export function metrics(turn: {
  usage: { input: number; output: number; cached: number }[];
  steps?: { budget?: number; estimatedInput?: number; step: number }[];
}) {
  const total = turn.usage.reduce(
    (s, u) => ({ input: s.input + u.input, output: s.output + u.output, cached: s.cached + u.cached }),
    { input: 0, output: 0, cached: 0 },
  );
  const step = turn.steps?.at(-1),
    budget = step?.budget ?? 0;
  const current = turn.usage.at(-1)?.input,
    context = current ?? step?.estimatedInput ?? 0;
  return {
    ...total,
    budget,
    context,
    measured: current != null,
    rate: total.input ? (100 * total.cached) / total.input : undefined,
    percent: budget ? (100 * context) / budget : undefined,
  };
}
