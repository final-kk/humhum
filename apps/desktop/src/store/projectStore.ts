import { failure, type Failure } from "../i18n/failure.ts";
import { tr } from "../i18n/index.ts";
import { uiSettings, setUiField, onUiSettings } from "../services/uiSettings";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { create } from "zustand";
import { bridge, isTauriRuntime } from "../services/bridge";
import { createSingleFlightLatest } from "../services/coalesce";
import { emitSelectionSync, onSelectionSync } from "../services/windows";
import { usePendingStore } from "./pendingStore";
import { telemetryBus } from "./telemetryBus";
import { buildMeterMap, meterAt, snapBeatToBar } from "../types/meter";
import {
  normalizeClip,
  normalizeDspChain,
  normalizeProjectState,
  type AppSettings, type ActiveProject, type ProjectSettings, type WorkspaceSnapshot, type SaveAsOptions,
  type AppSettingsSnapshot,
  type AudioRoute,
  type AudioTelemetry,
  type AutomationLane,
  type AutomationTarget,
  type BranchCommand,
  type Clip,
  type ClipId,
  type Command,
  type ConfigMigrationReport,
  type CrossTrackConstraint,
  type DaemonStatus,
  type DecodedPatchReply,
  type DecodedStateResponse,
  type DspSlot,
  type GlobalContext,
  type ImportMediaArgs,
  type InstrumentProfile,
  type MixerChannel,
  type PluginHydrationStatus,
  type PluginInstanceId,
  type ProjectLoadProgress,
  type ProjectState,
  type ProjectVersion,
  type RecordCommand,
  type RecordingStatus,
  type StateDiffEvent,
  type StatePatch,
  type TrackId,
  type TrackIssue,
  type TrackMetaView,
  type TransportCommand,
  type VocalVoiceInfo,
  type Vst3PluginDescriptor,
  type Vst3ScanProgress,
} from "../types/schema";

export type BottomTab =
  | "piano-roll"
  | "mixer"
  | "overview" | "inspector" | "performance"
  | "telemetry"
  | "sound-library"
  | "constraints"
  | "history"
  | "automation"
  | "export-master"
  | "creation";

export type CreationTool = "humming" | "drum" | "arrangement" | "jam" | "sampler" | "warp";

const CREATION_TOOLS: readonly CreationTool[] = [
  "humming",
  "drum",
  "arrangement",
  "jam",
  "sampler",
  "warp",
];
function savedCreationTool(): CreationTool {
  const raw = uiSettings().creationTool;
  return raw && (CREATION_TOOLS as readonly string[]).includes(raw) ? (raw as CreationTool) : "humming";
}

export interface ActivityEntry {
  id: string;
  revision: number;
  branch: string;
  summary: string | (() => string);
  timestamp: number;
}

// Multiple refresh requests can join one daemon batch. Keep only one polling
// loop in this window, even when the user adds work faster than the first poll.
let vst3Monitor: { id: string; result: Promise<boolean> } | undefined;
let vst3Submission = Promise.resolve();
// The native editor does not report individual unsynced parameter changes.
const editedPlugins = new Map<PluginInstanceId, string>();
export function mayHavePluginEdits(id: PluginInstanceId) {
  const instance = useProjectStore.getState().activeProject?.instance_id;
  return !!instance && editedPlugins.get(id) === instance;
}

function vst3PluginKey(plugin: Vst3PluginDescriptor): string {
  return plugin.installation_id ?? `${plugin.path.replace(/\//g, "\\").toLowerCase()}::${plugin.plugin_uid}`;
}

function mergeVst3Plugins(
  existing: Vst3PluginDescriptor[],
  incoming: Vst3PluginDescriptor[]
): Vst3PluginDescriptor[] {
  const merged = new Map<string, Vst3PluginDescriptor>();
  for (const plugin of existing) {
    merged.set(vst3PluginKey(plugin), plugin);
  }
  for (const plugin of incoming) {
    const key = vst3PluginKey(plugin);
    merged.set(key, { ...merged.get(key), ...plugin });
  }
  return [...merged.values()].sort(
    (a, b) =>
      a.name.toLowerCase().localeCompare(b.name.toLowerCase()) ||
      (a.installation_id ?? "").localeCompare(b.installation_id ?? "")
  );
}

export function automationTargetKey(target: AutomationTarget): string {
  if (target.type === "reverb_send") return `reverb_send:${target.bus_id}`;
  if (target.type === "vst3_parameter") {
    return `vst3_parameter:${target.instance_id}:${target.param_id}`;
  }
  return target.type;
}

export function automationLaneKey(
  trackId: TrackId | null | undefined,
  target: AutomationTarget
): string {
  return `${trackId ?? "master"}:${automationTargetKey(target)}`;
}

function buildAutomationMap(
  lanes: AutomationLane[] | undefined
): Record<string, AutomationLane> {
  const next: Record<string, AutomationLane> = {};
  for (const lane of lanes ?? []) {
    next[automationLaneKey(lane.track_id, lane.target)] = lane;
  }
  return next;
}

function buildTrackIssueMap(
  issues: TrackIssue[] | undefined
): Record<string, TrackIssue[]> {
  const next: Record<string, TrackIssue[]> = {};
  for (const issue of issues ?? []) {
    const key = issue.track_id ?? "__master__";
    const list = next[key];
    if (list) list.push(issue);
    else next[key] = [issue];
  }
  return next;
}

function trackIssuesEqual(a: TrackIssue[], b: TrackIssue[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const lhs = a[i];
    const rhs = b[i];
    if (
      lhs.track_id !== rhs.track_id ||
      lhs.code !== rhs.code ||
      lhs.label !== rhs.label ||
      lhs.message !== rhs.message
    ) {
      return false;
    }
  }
  return true;
}

function normalizeGlobalContext(global: GlobalContext): GlobalContext {
  return {
    ...global,
    tempo_map: global.tempo_map ?? [],
    time_signatures: global.time_signatures ?? [],
    sections: global.sections ?? [],
    chord_track: (global.chord_track ?? []).map((c) => ({
      ...c,
      bass_pitch_class: c.bass_pitch_class ?? null,
    })),
    loop_region: global.loop_region ?? null,
    project_end_beat: global.project_end_beat ?? null,
  };
}

interface NormalizedSlices {
  trackIds: TrackId[];
  trackMetaById: Record<TrackId, TrackMetaView>;
  mixerByTrackId: Record<TrackId, MixerChannel>;
  dspByTrackId: Record<TrackId, DspSlot[]>;
  masterVolumeDb: number;
  masterDspChain: DspSlot[];
  clipsByTrackId: Record<TrackId, ClipId[]>;
  clipById: Record<ClipId, Clip>;
  globalContext: GlobalContext;
  automationByKey: Record<string, AutomationLane>;
  audioRoutes: AudioRoute[];
  constraints: CrossTrackConstraint[];
}

function deriveNormalizedSlices(project: ProjectState): NormalizedSlices {
  const trackIds: TrackId[] = [];
  const trackMetaById: Record<TrackId, TrackMetaView> = {};
  const mixerByTrackId: Record<TrackId, MixerChannel> = {};
  const dspByTrackId: Record<TrackId, DspSlot[]> = {};
  const clipsByTrackId: Record<TrackId, ClipId[]> = {};
  const clipById: Record<ClipId, Clip> = {};

  for (const track of project.tracks) {
    trackIds.push(track.id);
    trackMetaById[track.id] = {
      id: track.id,
      name: track.name,
      color: track.color,
      color_mode: track.color_mode,
      kind: track.kind,
      source: track.source,
      profile_id: track.profile_id ?? null,
      input: track.input ?? null,
      sends: track.sends ?? [],
    };
    mixerByTrackId[track.id] = track.mixer;
    dspByTrackId[track.id] = track.dsp_chain;
    const clipIds: ClipId[] = [];
    for (const clip of track.clips) {
      clipIds.push(clip.id);
      clipById[clip.id] = clip;
    }
    clipsByTrackId[track.id] = clipIds;
  }

  return {
    trackIds,
    trackMetaById,
    mixerByTrackId,
    dspByTrackId,
    masterVolumeDb: project.master.volume_db,
    masterDspChain: project.master.dsp_chain,
    clipsByTrackId,
    clipById,
    globalContext: project.global,
    automationByKey: buildAutomationMap(project.automation),
    audioRoutes: project.audio_routes ?? [],
    constraints: project.constraints ?? [],
  };
}

interface StudioStore {
  project: ProjectState | null;
  trackIds: TrackId[];
  trackMetaById: Record<TrackId, TrackMetaView>;
  mixerByTrackId: Record<TrackId, MixerChannel>;
  dspByTrackId: Record<TrackId, DspSlot[]>;
  masterVolumeDb: number;
  masterDspChain: DspSlot[];
  clipsByTrackId: Record<TrackId, ClipId[]>;
  clipById: Record<ClipId, Clip>;
  globalContext: GlobalContext | null;
  automationByKey: Record<string, AutomationLane>;
  audioRoutes: AudioRoute[];
  constraints: CrossTrackConstraint[];
  trackIssuesByTrackId: Record<string, TrackIssue[]>;

  revision: number;
  projectVersion: ProjectVersion | null;
  activeBranch: string;
  branches: string[];
  canUndo: boolean;
  canRedo: boolean;
  pdcSamples: number;
  trackIssues: TrackIssue[];
  pluginHydration: PluginHydrationStatus | null;
  dormantPluginCount: number;
  profiles: InstrumentProfile[];
  vst3Plugins: Vst3PluginDescriptor[];
  isScanningVst3: boolean;
  vst3Scan: Vst3ScanProgress | null;
  vocalVoices: VocalVoiceInfo[];
  isRefreshingVocalVoices: boolean;
  vocalVoicesError: string | null;
  daemonStatus: DaemonStatus;

  isPlaying: boolean;
  playheadFollowEnabled: boolean;
  playheadFollowSuspended: boolean;
  playheadFollowNonce: number;
  recording: RecordingStatus;
  loopEnabled: boolean;
  monitoring: MonitorState|null;
  toggleMonitor:()=>Promise<void>;
  metronomeEnabled: boolean;
  selectedTrackId: TrackId | null;
  selectedClipId: ClipId | null;
  dockRequest: { tab: BottomTab } | null;
  creationTool: CreationTool;

  latestBounce: AudioTelemetry | null;
  lastRenderMs: number | null;
  lastWavPath: string | null;
  isRendering: boolean;

  timelineFocus: { beat: number; source: "arrangement" | "piano-roll"; seq: number } | null;
  settingsSnapshot: AppSettingsSnapshot | null;
  fileModalMode: "save" | "load" | null;
  currentProjectPath: string | null;
  activeProject: ActiveProject | null;
  workspaceReady: boolean;
  closeProject: () => Promise<void>;
  updateProjectSettings: (patch: Partial<Pick<ProjectSettings, "view" | "export">>) => Promise<void>;
  projectLoading: { filePath: string; startedAt: number } | null;
  isDirty: boolean;
  saveNotice: { message: string; detail?: string } | null;

  activityLog: ActivityEntry[];
  errorMessage: Failure | null;

  initialize: () => Promise<() => void>;
  syncFromDaemon: () => Promise<void>;
  refreshProjectState: (openedPath?: string) => Promise<void>;
  executeCommand: (cmd: Command, expected?: ProjectVersion, applied?: (diffs: StateDiffEvent[]) => void) => Promise<boolean>;
  updateTrackMixer: (trackId: TrackId, patch: Partial<MixerChannel>, temporary?: boolean) => Promise<boolean>;
  clearAllMute: () => Promise<boolean>;
  clearAllSolo: () => Promise<boolean>;
  updateMasterVolume: (volumeDb: number) => Promise<boolean>;
  undo: () => Promise<void>;
  redo: () => Promise<void>;
  manageBranch: (cmd: BranchCommand) => Promise<void>;
  controlTransport: (cmd: TransportCommand, onSuccess?: () => void) => Promise<void>;
  toggleLoop: () => Promise<void>;
  controlRecording: (cmd: RecordCommand) => Promise<void>;
  auditionNote: (
    trackId: TrackId,
    pitch: number,
    velocity?: number,
    durationMs?: number
  ) => Promise<void>;
  renderAndAnalyze: () => Promise<void>;
  saveProject: (filePath: string, options?: SaveAsOptions) => Promise<boolean>;
  quickSaveProject: () => Promise<boolean>;
  loadProject: (filePath: string) => Promise<void>;
  newProject: (name: string, directory?: string) => Promise<void>;
  importMedia: (args: ImportMediaArgs) => Promise<void>;
  scanVst3Plugins: (searchPaths?: string[], force?: boolean, refreshInstallations?: string[]) => Promise<boolean>;
  watchVst3Scan: (first: Vst3ScanProgress) => Promise<boolean>;
  cancelVst3Scan: (installationId?: string) => Promise<void>;
  refreshVocalVoices: () => Promise<boolean>;
  openVst3Editor: (instanceId: PluginInstanceId) => Promise<void>;
  closeVst3Editor: (instanceId: PluginInstanceId) => Promise<void>;
  syncVst3State: (instanceId: PluginInstanceId) => Promise<void>;
  updateSettings: (next: AppSettings) => Promise<boolean>;
  switchConfigDir: (newDir: string) => Promise<ConfigMigrationReport | null>;

  setFileModalMode: (mode: "save" | "load" | null) => void;
  selectTrack: (trackId: TrackId | null) => void;
  selectClip: (trackId: TrackId, clipId: ClipId, openPianoRoll?: boolean) => void;
  focusTimelineBeat: (beat: number, source: "arrangement" | "piano-roll") => void;
  openBottomTab: (tab: BottomTab) => void;
  setCreationTool: (tool: CreationTool) => void;
  openCreationTool: (tool: CreationTool) => void;
  suspendPlayheadFollow: () => void;
  resumePlayheadFollow: () => void;
  togglePlayheadFollow: () => Promise<void>;
  clearError: () => void;
  clearSaveNotice: () => void;
}

function selectInitialSelection(
  project: ProjectState,
  curTrackId: TrackId | null,
  curClipId: ClipId | null
): { trackId: TrackId | null; clipId: ClipId | null } {
  const validTrack =
    project.tracks.find((t) => t.id === curTrackId) ??
    project.tracks.find((t) => t.clips.length > 0) ??
    project.tracks[0] ??
    null;
  if (!validTrack) return { trackId: null, clipId: null };
  const validClip =
    validTrack.clips.find((c) => c.id === curClipId) ?? validTrack.clips[0] ?? null;
  return { trackId: validTrack.id, clipId: validClip?.id ?? null };
}

interface PatchEnvelope {
  revision: number;
  active_branch: string;
  branches: string[];
  can_undo: boolean;
  can_redo: boolean;
  pdc_samples: number;
  track_issues?: TrackIssue[];
  project_version?: ProjectVersion | null;
  diffs?: StateDiffEvent[];
}

function derivePluginHydrationFields(
  issues: TrackIssue[],
  explicitHydration?: PluginHydrationStatus | null,
  prevHydration?: PluginHydrationStatus | null,
  resetTotal = false
): Pick<StudioStore, "pluginHydration" | "dormantPluginCount"> {
  let loadingCount = 0;
  let dormantCount = 0;
  let firstLoadingLabel: string | null = null;
  for (const issue of issues) {
    if (issue.code === "vst3_loading") {
      loadingCount++;
      if (!firstLoadingLabel) firstLoadingLabel = issue.label;
    } else if (issue.code === "vst3_dormant") {
      dormantCount++;
    }
  }
  if (loadingCount === 0) {
    return { pluginHydration: null, dormantPluginCount: dormantCount };
  }
  if (explicitHydration && explicitHydration.total > 0) {
    return {
      pluginHydration: explicitHydration,
      dormantPluginCount: dormantCount,
    };
  }
  const prevTotal = !resetTotal && prevHydration ? prevHydration.total : 0;
  const total = Math.max(prevTotal, loadingCount);
  return {
    pluginHydration: {
      completed: Math.max(0, total - loadingCount),
      total,
      active_plugin: firstLoadingLabel,
    },
    dormantPluginCount: dormantCount,
  };
}

function nextIssuesFields(
  currentIssues: TrackIssue[],
  incoming: TrackIssue[] | undefined,
  prevHydration?: PluginHydrationStatus | null,
  explicitHydration?: PluginHydrationStatus | null,
  resetTotal = false
): Partial<
  Pick<
    StudioStore,
    "trackIssues" | "trackIssuesByTrackId" | "pluginHydration" | "dormantPluginCount"
  >
> {
  if (!incoming) {
    return explicitHydration !== undefined
      ? derivePluginHydrationFields(currentIssues, explicitHydration, prevHydration, resetTotal)
      : {};
  }
  const runtimeFields = derivePluginHydrationFields(
    incoming,
    explicitHydration,
    prevHydration,
    resetTotal
  );
  if (trackIssuesEqual(currentIssues, incoming)) {
    return runtimeFields;
  }
  return {
    trackIssues: incoming,
    trackIssuesByTrackId: buildTrackIssueMap(incoming),
    ...runtimeFields,
  };
}

function applyDecodedState(
  set: (fn: (s: StudioStore) => Partial<StudioStore>) => void,
  reply: DecodedStateResponse,
  summary?: ActivityEntry["summary"],
  clearPending = true
) {
  let applied = false;
  set((s) => {
    const version = reply.project_version;
    if (
      version &&
      s.projectVersion &&
      s.projectVersion.session_id === version.session_id &&
      version.sequence < s.projectVersion.sequence
    ) {
      return s;
    }
    const normalized = normalizeProjectState(reply.state);
    const slices = deriveNormalizedSlices(normalized);
    const sel = selectInitialSelection(normalized, s.selectedTrackId, s.selectedClipId);
    const nextLog = summary
      ? [
          {
            id: `${reply.revision}-${Date.now()}`,
            revision: reply.revision,
            branch: reply.active_branch,
            summary,
            timestamp: Date.now(),
          },
          ...s.activityLog,
        ].slice(0, 60)
      : s.activityLog;

    applied = true;
    const resolvedIssues = reply.track_issues ?? [];
    const issuesPatch =
      !trackIssuesEqual(s.trackIssues, resolvedIssues)
        ? {
            trackIssues: resolvedIssues,
            trackIssuesByTrackId: buildTrackIssueMap(resolvedIssues),
            ...derivePluginHydrationFields(resolvedIssues, undefined, null, true),
          }
        : derivePluginHydrationFields(resolvedIssues, undefined, s.pluginHydration, true);

    return {
      project: normalized,
      ...slices,
      revision: reply.revision,
      projectVersion: version ?? s.projectVersion,
      activeBranch: reply.active_branch,
      branches: reply.branches,
      canUndo: reply.can_undo,
      canRedo: reply.can_redo,
      pdcSamples: reply.pdc_samples,
      ...issuesPatch,
      selectedTrackId: sel.trackId,
      selectedClipId: sel.clipId,
      activityLog: nextLog,
      errorMessage: null,
    };
  });
  if (applied && clearPending) {
    usePendingStore.getState().clearAllPending();
  }
}

function applyStatePatch(
  set: (fn: (s: StudioStore) => Partial<StudioStore>) => void,
  patch: StatePatch,
  envelope: PatchEnvelope,
  summary?: ActivityEntry["summary"]
): boolean {
  if (patch.kind === "runtime_status") {
    set((s) => {
      const version = envelope.project_version;
      if (
        !s.project ||
        (version &&
          s.projectVersion &&
          (version.session_id !== s.projectVersion.session_id ||
            version.branch !== s.projectVersion.branch))
      ) {
        return s;
      }
      return {
        pdcSamples: envelope.pdc_samples,
        ...nextIssuesFields(
          s.trackIssues,
          envelope.track_issues,
          s.pluginHydration,
          patch.plugin_hydration
        ),
      };
    });
    return true;
  }

  if (patch.kind === "full_snapshot") {
    let sessionOrBranchChanged = false;
    set((s) => {
      const version = envelope.project_version;
      if (
        version &&
        s.projectVersion &&
        s.projectVersion.session_id === version.session_id &&
        version.sequence <= s.projectVersion.sequence &&
        s.project
      ) {
        return s.errorMessage ? { errorMessage: null } : s;
      }
      sessionOrBranchChanged = Boolean(
        version &&
          s.projectVersion &&
          (version.session_id !== s.projectVersion.session_id ||
            version.branch !== s.projectVersion.branch)
      );
      const normalized = normalizeProjectState(patch.state);
      const slices = deriveNormalizedSlices(normalized);
      const sel = selectInitialSelection(normalized, s.selectedTrackId, s.selectedClipId);
      const diffKind = envelope.diffs?.[0]?.kind ?? "";
      const nextLog = summary
        ? [
            {
              id: `${envelope.revision}-${Date.now()}`,
              revision: envelope.revision,
              branch: envelope.active_branch,
              summary,
              timestamp: Date.now(),
            },
            ...s.activityLog,
          ].slice(0, 60)
        : s.activityLog;

      return {
        project: normalized,
        ...slices,
        revision: envelope.revision,
        projectVersion: version ?? s.projectVersion,
        activeBranch: envelope.active_branch,
        branches: envelope.branches,
        canUndo: envelope.can_undo,
        canRedo: envelope.can_redo,
        pdcSamples: envelope.pdc_samples,
        ...nextIssuesFields(
          s.trackIssues,
          envelope.track_issues,
          s.pluginHydration,
          undefined,
          sessionOrBranchChanged || diffKind === "load_project" || diffKind === "new_project"
        ),
        selectedTrackId: sel.trackId,
        selectedClipId: sel.clipId,
        isDirty:
          diffKind === "load_project" || diffKind === "new_project"
            ? false
            : diffKind === "vst3_recovery" || diffKind === "vst3_hydration"
              ? s.isDirty
              : true,
        activityLog: nextLog,
        errorMessage: null,
      };
    });
    if (sessionOrBranchChanged) {
      usePendingStore.getState().clearAllPending();
    }
    return true;
  }

  let needsResync = false;
  set((s) => {
    const version = envelope.project_version;
    const prev = s.projectVersion;
    if (version && prev && prev.session_id === version.session_id && version.sequence <= prev.sequence) {
      return s.errorMessage ? { errorMessage: null } : s;
    }
    if (
      !s.project ||
      !version ||
      !prev ||
      prev.session_id !== version.session_id ||
      prev.branch !== version.branch ||
      prev.sequence + 1 !== version.sequence
    ) {
      needsResync = true;
      return s;
    }

    const baseProject = s.project;
    let nextProject = baseProject;
    const sliceUpdates: Partial<StudioStore> = {};

    switch (patch.kind) {
      case "track_mixer": {
        const idx = baseProject.tracks.findIndex((t) => t.id === patch.track_id);
        if (idx === -1) {
          needsResync = true;
          return s;
        }
        const tracks = baseProject.tracks.slice();
        tracks[idx] = { ...tracks[idx], mixer: patch.mixer };
        nextProject = { ...baseProject, tracks };
        sliceUpdates.mixerByTrackId = {
          ...s.mixerByTrackId,
          [patch.track_id]: patch.mixer,
        };
        break;
      }
      case "track_meta": {
        const idx = baseProject.tracks.findIndex((t) => t.id === patch.track_id);
        const existingMeta = s.trackMetaById[patch.track_id];
        if (idx === -1 || !existingMeta) {
          needsResync = true;
          return s;
        }
        const tracks = baseProject.tracks.slice();
        tracks[idx] = { ...tracks[idx], name: patch.name, color: patch.color, color_mode: patch.color_mode };
        nextProject = { ...baseProject, tracks };
        sliceUpdates.trackMetaById = {
          ...s.trackMetaById,
          [patch.track_id]: {
            ...existingMeta,
            name: patch.name,
            color: patch.color,
            color_mode: patch.color_mode,
          },
        };
        break;
      }
      case "track_dsp": {
        const idx = baseProject.tracks.findIndex((t) => t.id === patch.track_id);
        if (idx === -1) {
          needsResync = true;
          return s;
        }
        const dspChain = normalizeDspChain(patch.dsp_chain);
        const tracks = baseProject.tracks.slice();
        tracks[idx] = { ...tracks[idx], dsp_chain: dspChain };
        nextProject = { ...baseProject, tracks };
        sliceUpdates.dspByTrackId = {
          ...s.dspByTrackId,
          [patch.track_id]: dspChain,
        };
        break;
      }
      case "master_bus": {
        const dspChain = normalizeDspChain(patch.master.dsp_chain);
        const master = { ...patch.master, dsp_chain: dspChain };
        nextProject = { ...baseProject, master };
        sliceUpdates.masterVolumeDb = master.volume_db;
        sliceUpdates.masterDspChain = dspChain;
        break;
      }
      case "clip_upsert": {
        const idx = baseProject.tracks.findIndex((t) => t.id === patch.track_id);
        if (idx === -1) {
          needsResync = true;
          return s;
        }
        const clip = normalizeClip(patch.clip);
        const track = baseProject.tracks[idx];
        const existingClipIdx = track.clips.findIndex((c) => c.id === clip.id);
        const nextTrackClips = track.clips.slice();
        if (existingClipIdx === -1) {
          nextTrackClips.push(clip);
          sliceUpdates.clipsByTrackId = {
            ...s.clipsByTrackId,
            [patch.track_id]: [...(s.clipsByTrackId[patch.track_id] ?? []), clip.id],
          };
        } else {
          nextTrackClips[existingClipIdx] = clip;
        }
        const tracks = baseProject.tracks.slice();
        tracks[idx] = { ...track, clips: nextTrackClips };
        nextProject = { ...baseProject, tracks };
        sliceUpdates.clipById = {
          ...s.clipById,
          [clip.id]: clip,
        };
        break;
      }
      case "clip_remove": {
        const idx = baseProject.tracks.findIndex((t) => t.id === patch.track_id);
        if (idx === -1) {
          needsResync = true;
          return s;
        }
        const track = baseProject.tracks[idx];
        const nextTrackClips = track.clips.filter((c) => c.id !== patch.clip_id);
        const tracks = baseProject.tracks.slice();
        tracks[idx] = { ...track, clips: nextTrackClips };
        nextProject = { ...baseProject, tracks };
        const nextClipById = { ...s.clipById };
        delete nextClipById[patch.clip_id];
        sliceUpdates.clipById = nextClipById;
        sliceUpdates.clipsByTrackId = {
          ...s.clipsByTrackId,
          [patch.track_id]: (s.clipsByTrackId[patch.track_id] ?? []).filter(
            (id) => id !== patch.clip_id
          ),
        };
        if (s.selectedClipId === patch.clip_id) {
          sliceUpdates.selectedClipId = nextTrackClips[0]?.id ?? null;
        }
        break;
      }
      case "clip_transfer": {
        const fromIdx = baseProject.tracks.findIndex((t) => t.id === patch.from_track_id);
        const toIdx = baseProject.tracks.findIndex((t) => t.id === patch.to_track_id);
        if (fromIdx === -1 || toIdx === -1) {
          needsResync = true;
          return s;
        }
        const clip = normalizeClip(patch.clip);
        const tracks = baseProject.tracks.slice();
        const fromTrack = tracks[fromIdx];
        tracks[fromIdx] = {
          ...fromTrack,
          clips: fromTrack.clips.filter((c) => c.id !== clip.id),
        };
        const toTrack = tracks[toIdx];
        tracks[toIdx] = {
          ...toTrack,
          clips: [...toTrack.clips.filter((c) => c.id !== clip.id), clip],
        };
        nextProject = { ...baseProject, tracks };
        sliceUpdates.clipById = {
          ...s.clipById,
          [clip.id]: clip,
        };
        sliceUpdates.clipsByTrackId = {
          ...s.clipsByTrackId,
          [patch.from_track_id]: (s.clipsByTrackId[patch.from_track_id] ?? []).filter(
            (id) => id !== clip.id
          ),
          [patch.to_track_id]: [
            ...(s.clipsByTrackId[patch.to_track_id] ?? []).filter((id) => id !== clip.id),
            clip.id,
          ],
        };
        if (s.selectedClipId === clip.id) {
          sliceUpdates.selectedTrackId = patch.to_track_id;
        }
        break;
      }
      case "global": {
        const global = normalizeGlobalContext(patch.global);
        nextProject = { ...baseProject, global };
        sliceUpdates.globalContext = global;
        break;
      }
      case "automation": {
        nextProject = { ...baseProject, automation: patch.automation };
        sliceUpdates.automationByKey = buildAutomationMap(patch.automation);
        break;
      }
    }

    const nextLog = summary
      ? [
          {
            id: `${envelope.revision}-${Date.now()}`,
            revision: envelope.revision,
            branch: envelope.active_branch,
            summary,
            timestamp: Date.now(),
          },
          ...s.activityLog,
        ].slice(0, 60)
      : s.activityLog;

    return {
      project: nextProject,
      ...sliceUpdates,
      revision: envelope.revision,
      projectVersion: version,
      activeBranch: envelope.active_branch,
      branches: envelope.branches,
      canUndo: envelope.can_undo,
      canRedo: envelope.can_redo,
      pdcSamples: envelope.pdc_samples,
      ...nextIssuesFields(s.trackIssues, envelope.track_issues, s.pluginHydration),
      isDirty: true,
      activityLog: nextLog,
      errorMessage: null,
    };
  });
  return !needsResync;
}

let paramCommitQueue: Promise<boolean> = Promise.resolve(false);
let pendingResync: Promise<void> | undefined;

function coalesceResync(refresh: () => Promise<void>): Promise<void> {
  pendingResync ??= refresh().finally(() => {
    pendingResync = undefined;
  });
  return pendingResync;
}

function queueSerializedEdit(
  get: () => StudioStore,
  build: () => Command | undefined
): Promise<boolean> {
  const origin = get().projectVersion;
  paramCommitQueue = paramCommitQueue.then(() => {
    const { projectVersion: version, executeCommand } = get();
    if (
      !version ||
      origin?.session_id !== version.session_id ||
      origin.branch !== version.branch
    ) {
      return false;
    }
    const cmd = build();
    return cmd ? executeCommand(cmd, version) : false;
  });
  return paramCommitQueue;
}

export const useProjectLoadProgress = create<{ progress: ProjectLoadProgress | null }>(() => ({
  progress: null,
}));

export interface MonitorState {
  id:string;originalLoop:boolean;range?:import("../types/schema").BeatRange|null;gates:Record<string,"mute"|"solo">;
}
let monitorQueue=Promise.resolve();
function monitorTransaction(run:()=>Promise<void>){
  monitorQueue=monitorQueue.then(run).catch(error=>useProjectStore.setState({errorMessage: failure("errors.transport", error)}));
  return monitorQueue;
}
export const useProjectStore = create<StudioStore>((set, get) => ({
  project: null,
  trackIds: [],
  trackMetaById: {},
  mixerByTrackId: {},
  dspByTrackId: {},
  masterVolumeDb: 0,
  masterDspChain: [],
  clipsByTrackId: {},
  clipById: {},
  globalContext: null,
  automationByKey: {},
  audioRoutes: [],
  constraints: [],
  trackIssuesByTrackId: {},

  revision: 0,
  projectVersion: null,
  activeBranch: "main",
  branches: ["main"],
  canUndo: false,
  canRedo: false,
  pdcSamples: 0,
  trackIssues: [],
  pluginHydration: null,
  dormantPluginCount: 0,
  profiles: [],
  vst3Plugins: [],
  isScanningVst3: false,
  vst3Scan: null,
  vocalVoices: [],
  isRefreshingVocalVoices: false,
  vocalVoicesError: null,
  daemonStatus: {
    connected: false,
    addr: "127.0.0.1:47711",
    version: "",
    pid: 0,
    audio_device: "",
    headless: false,
    sample_rate: 48000,
    spawned_by_desktop: false,
    error: null,
  },

  isPlaying: false,
  playheadFollowEnabled: true,
  playheadFollowSuspended: false,
  playheadFollowNonce: 0,
  recording: { armed_track_ids: [], recording: false },
  loopEnabled: false,
  monitoring:null,
  toggleMonitor:()=> {
    const id=get().activeProject?.instance_id;
    return monitorTransaction(async()=>{
      if(!id||get().activeProject?.instance_id!==id)return;
      const m=get().monitoring;
      if(!m){set({monitoring:{id,originalLoop:get().loopEnabled,gates:{}}});return;}
      const loop=await bridge.controlTransport({type:"set_loop",enabled:m.originalLoop,range:null});
      if(get().monitoring?.id!==id)return;
      await bridge.controlTransport({type:"set_monitor",session_id:id,track_id:null,mute:false,solo:false});
      if(get().monitoring?.id===id)set({monitoring:null,loopEnabled:loop.loop_enabled});
    });
  },
  metronomeEnabled: false,
  selectedTrackId: null,
  selectedClipId: null,
  dockRequest: null,
  creationTool: savedCreationTool(),

  latestBounce: null,
  lastRenderMs: null,
  lastWavPath: null,
  isRendering: false,

  timelineFocus: null,
  settingsSnapshot: null,
  fileModalMode: null,
  currentProjectPath: null,
  activeProject: null,
  workspaceReady: false,
  projectLoading: null,
  isDirty: false,
  saveNotice: null,

  activityLog: [],
  errorMessage: null,

  initialize: async () => {
    const unlistenStatus = await bridge.onDaemonStatus((status) => {
      const prior = get().daemonStatus;
      if (status.connected && status.pid !== prior.pid) {
        set({ projectVersion: null });
      }
      set({
        daemonStatus: status,
        ...(status.starting || (status.connected && !prior.connected)
          ? { errorMessage: null }
          : {}),
      });
      if (
        status.connected &&
        (!get().workspaceReady || status.pid !== prior.pid || !prior.connected)
      ) {
        void get().syncFromDaemon();
      }
    });

    const unlistenState = await bridge.onStateUpdate((ev) => {
      if (ev.project_version && ev.project_version.session_id !== get().activeProject?.instance_id) {
        void get().syncFromDaemon();
        return;
      }
      const patch = ev.patch ?? (ev.state ? { kind: "full_snapshot" as const, state: ev.state } : null);
      if (patch && !applyStatePatch(set, patch, ev, ev.summary)) {
        void coalesceResync(get().refreshProjectState).catch((error) =>
          set({ errorMessage: failure("errors.syncProject", error) })
        );
      } else if (ev.call_id) {
        observeProjectSave();
      }
    });

    const unlistenTel = await bridge.onTelemetry((frame) => {
      telemetryBus.publish(frame);
      const current = get();
      const metronomeEnabled = frame.metronome_enabled ?? current.metronomeEnabled;
      if (
        frame.is_playing !== current.isPlaying ||
        frame.loop_enabled !== current.loopEnabled ||
        metronomeEnabled !== current.metronomeEnabled
      ) {
        const startedPlaying = frame.is_playing && !current.isPlaying;
        set({
          isPlaying: frame.is_playing,
          loopEnabled: frame.loop_enabled,
          metronomeEnabled,
          ...(startedPlaying
            ? { playheadFollowSuspended: false, playheadFollowNonce: current.playheadFollowNonce + 1 }
            : {}),
        });
      }
    });

    const unlistenSelection = await onSelectionSync(({ trackId, clipId }) => {
      set((s) => {
        const validTrack =
          trackId && s.trackMetaById[trackId] ? trackId : s.selectedTrackId;
        const trackClips = validTrack ? s.clipsByTrackId[validTrack] ?? [] : [];
        const validClip =
          clipId && trackClips.includes(clipId) ? clipId : trackClips[0] ?? null;
        if (validTrack === s.selectedTrackId && validClip === s.selectedClipId) {
          return s;
        }
        return { selectedTrackId: validTrack, selectedClipId: validClip };
      });
    });

    const extraUnlistens: UnlistenFn[] = [];
    if (isTauriRuntime()) {
      extraUnlistens.push(
        await listen<AppSettingsSnapshot>("humhum://settings-updated", ({ payload }) => {
          set({
            settingsSnapshot: payload,
            playheadFollowEnabled: payload.settings.preferences.follow_playhead,
          });
        }),
        await listen<WorkspaceSnapshot>("humhum://workspace", ({payload}) => {
          if (payload.active?.instance_id !== get().activeProject?.instance_id) void get().syncFromDaemon();
          else if (payload.active) set({ activeProject: payload.active });
        }),
        await listen<string>("humhum://project-saved", () => { void get().refreshProjectState(); }),
        // The initiating webview can disappear while the daemon is still working.
        await listen<Vst3ScanProgress>("humhum://vst3-scan-started", ({ payload }) => {
          if (vst3Monitor?.id !== payload.id && get().vst3Scan?.id !== payload.id) {
            void get().watchVst3Scan(payload);
          }
        }),
        await listen<VocalVoiceInfo[]>("humhum://vocal-updated", ({ payload }) => {
          set({ vocalVoices: payload, vocalVoicesError: null });
        })
      );
    }

    void get().syncFromDaemon();

    return () => {
      unlistenStatus();
      unlistenState();
      unlistenTel();
      unlistenSelection();
      extraUnlistens.forEach((fn) => fn());
    };
  },

  syncFromDaemon: async () => {
    try {
      const status = await bridge.getDaemonStatus();
      if (!status.connected) {
        if (!get().daemonStatus.connected) {
          set({
            daemonStatus: status,
            errorMessage: status.starting || !status.error ? null : failure("errors.connection", status.error),
          });
        }
        return;
      }
      const [workspace, profiles, vst3Plugins, settingsSnapshot, activeScan] = await Promise.all([
        bridge.getWorkspace(),
        bridge.listProfiles(),
        bridge.listVst3Plugins().catch(() => [] as Vst3PluginDescriptor[]),
        bridge.getSettings(),
        bridge.getActiveVst3Scan(),
      ]);
      set({
        daemonStatus: status,
        profiles,
        vst3Plugins,
        settingsSnapshot,
        playheadFollowEnabled: settingsSnapshot.settings.preferences.follow_playhead,
      });
      if (activeScan && !vst3Monitor) void get().watchVst3Scan(activeScan);
      await adoptWorkspace(workspace);
      const vocalResult = await bridge
        .vocalOperation({ type: "list_voices" })
        .then((reply) => ({ vocalVoices: reply.voices ?? [], vocalVoicesError: null }))
        .catch((err: unknown) => ({
          vocalVoices: [],
          vocalVoicesError: err instanceof Error ? err.message : String(err),
        }));
      if (
        get().daemonStatus.pid === status.pid &&
        get().settingsSnapshot === settingsSnapshot
      ) {
        set(vocalResult);
      }
    } catch (err) {
      if (!get().daemonStatus.starting) {
        set({ errorMessage: failure("errors.syncProject", err) });
      }
    }
  },

  refreshProjectState: async (openedPath) => {
    const workspace = await bridge.getWorkspace();
    await adoptWorkspace(workspace);
    if (openedPath) set({ latestBounce: null, settingsSnapshot: await bridge.getSettings() });
  },

  closeProject: async () => {
    try {
      await prepareProjectSwitch();
      await adoptWorkspace(await bridge.closeProject());
      set({ settingsSnapshot: await bridge.getSettings() });
    } catch (error) { set({ errorMessage: failure("errors.closeCurrent", error) }); }
  },

  updateProjectSettings: async (patch) => {
    const active = get().activeProject;
    if (!active) throw new Error(tr("common.projectRequired"));
    const next = await bridge.updateProjectSettings(active.instance_id, { ...active.settings, ...patch });
    if (get().activeProject?.instance_id === active.instance_id) set({ activeProject: next.active });
  },

  executeCommand: async (cmd, expected, applied) => {
    const instance = get().activeProject?.instance_id;
    const temp=get().monitoring;
    if(temp&&cmd.type==="set_loop_region"){
      await monitorTransaction(async()=>{
        if(get().monitoring?.id!==temp.id)return;
        const result=await bridge.controlTransport({type:"set_loop",enabled:!!cmd.loop_region,range:cmd.loop_region});
        if(get().monitoring?.id===temp.id)set({monitoring:{...get().monitoring!,range:cmd.loop_region},loopEnabled:result.loop_enabled});
      });
      return false; // transport already handled activation, no follow-up project commands
    }
    try {
      const reply: DecodedPatchReply = await bridge.executeCommand(cmd, expected);
      const summary = reply.diffs[0]?.summary ?? (() => tr("history.commandApplied"));
      if (!applyStatePatch(set, reply.patch, reply, summary)) {
        await coalesceResync(get().refreshProjectState);
      }
      set((s) => (s.isDirty ? s : { isDirty: true }));
      const current = get().projectVersion;
      if (instance === get().activeProject?.instance_id && current && current.session_id === reply.project_version?.session_id &&
          current.branch === reply.project_version.branch && current.sequence === reply.project_version.sequence)
        applied?.(reply.diffs);
      return true;
    } catch (err) {
      set({ errorMessage: failure("errors.edit", err) });
      return false;
    }
  },

  updateTrackMixer: async (trackId, patch, temporary) => {
    const id = get().activeProject?.instance_id;
    const temp = get().monitoring ?? (temporary && id ? { id, originalLoop: get().loopEnabled, gates: {} } : null);
    if (temporary && !temp) return false;
    if(temp&&(patch.mute!=null||patch.solo!=null)&&Object.keys(patch).length===1){
      let success=false;
      await monitorTransaction(async()=>{
        if(get().activeProject?.instance_id!==temp.id || (!temporary && !get().monitoring))return;
        const current = get().monitoring?.gates[trackId];
        const mute = temporary ? patch.mute != null && current !== "mute" : !!patch.mute;
        const solo = temporary ? patch.solo != null && current !== "solo" : !!patch.solo;
        await bridge.controlTransport({type:"set_monitor",session_id:temp.id,track_id:trackId,mute,solo});
        if(get().activeProject?.instance_id!==temp.id)return;
        const m=get().monitoring ?? temp;
        const gates={...m.gates};
        if(mute||solo)gates[trackId]=solo?"solo":"mute";
        else delete gates[trackId];
        set({monitoring:{...m,gates}});success=true;
      });
      return success;
    }
    return queueSerializedEdit(get, () => {
      const mixer = get().mixerByTrackId[trackId];
      return mixer && { type: "update_track_mixer", track_id: trackId, mixer: { ...mixer, ...patch } };
    });
  },

  clearAllMute: () => {
    const { trackIds, mixerByTrackId, executeCommand } = get();
    const commands: Command[] = [];
    for (const trackId of trackIds) {
      const mixer = mixerByTrackId[trackId];
      if (mixer?.mute) {
        commands.push({ type: "update_track_mixer", track_id: trackId, mixer: { ...mixer, mute: false } });
      }
    }
    if (!commands.length) return Promise.resolve(false);
    return executeCommand(commands.length === 1 ? commands[0] : { type: "batch", commands });
  },

  clearAllSolo: () => {
    const { trackIds, mixerByTrackId, executeCommand } = get();
    const commands: Command[] = [];
    for (const trackId of trackIds) {
      const mixer = mixerByTrackId[trackId];
      if (mixer?.solo) {
        commands.push({ type: "update_track_mixer", track_id: trackId, mixer: { ...mixer, solo: false } });
      }
    }
    if (!commands.length) return Promise.resolve(false);
    return executeCommand(commands.length === 1 ? commands[0] : { type: "batch", commands });
  },

  updateMasterVolume: (volumeDb) =>
    queueSerializedEdit(get, () => ({
      type: "update_master_bus",
      volume_db: volumeDb,
      dsp_chain: null,
    })),

  undo: async () => {
    try {
      const reply = await bridge.undo();
      const summary = reply.diffs[0]?.summary ?? (() => tr("common.undo"));
      if (!applyStatePatch(set, reply.patch, reply, summary)) {
        await coalesceResync(get().refreshProjectState);
      }
      set({ isDirty: true });
    } catch (err) {
      set({ errorMessage: failure("errors.undo", err) });
    }
  },

  redo: async () => {
    try {
      const reply = await bridge.redo();
      const summary = reply.diffs[0]?.summary ?? (() => tr("common.redo"));
      if (!applyStatePatch(set, reply.patch, reply, summary)) {
        await coalesceResync(get().refreshProjectState);
      }
      set({ isDirty: true });
    } catch (err) {
      set({ errorMessage: failure("errors.redo", err) });
    }
  },

  manageBranch: async (cmd) => {
    try {
      const reply = await bridge.manageBranch(cmd);
      const summary = reply.diffs[0]?.summary ?? (() => tr("history.branchUpdated"));
      if (!applyStatePatch(set, reply.patch, reply, summary)) {
        await coalesceResync(get().refreshProjectState);
      }
      set({ isDirty: true });
    } catch (err) {
      set({ errorMessage: failure("errors.branch", err) });
    }
  },

  controlTransport: async (cmd, onSuccess) => {
    if (cmd.type === "seek" || cmd.type === "play" || cmd.type === "stop") {
      scrubSeekDispatcher.cancelPending("seek");
    }
    try {
      const temp=get().monitoring;
      const reply = await bridge.controlTransport(cmd.type==="set_loop"&&temp?.range?{...cmd,range:temp.range}:cmd);
      const shouldResumeFollow = cmd.type === "play" || cmd.type === "stop" || cmd.type === "seek";
      set((s) => ({
        isPlaying: reply.is_playing,
        loopEnabled: reply.loop_enabled,
        metronomeEnabled: reply.metronome_enabled ?? s.metronomeEnabled,
        ...(shouldResumeFollow
          ? {
              playheadFollowSuspended: false,
              playheadFollowNonce: cmd.type === "play" || cmd.type === "seek" ? s.playheadFollowNonce + 1 : s.playheadFollowNonce,
            }
          : {}),
      }));
      onSuccess?.();
    } catch (err) {
      set({ errorMessage: failure("errors.transport", err) });
    }
  },

  toggleLoop: async () => {
    const { loopEnabled, globalContext, executeCommand, controlTransport } = get();
    const loop=get().monitoring?.range;
    if (!loopEnabled && !(loop===undefined?globalContext?.loop_region:loop)) {
      const meterMap = buildMeterMap(globalContext?.time_signatures ?? []);
      const playheadBeat = telemetryBus.getLatest().playhead_beat;
      const startBeat = snapBeatToBar(meterMap, playheadBeat, "floor");
      const seg = meterAt(meterMap, startBeat);
      const ok = await executeCommand({
        type: "set_loop_region",
        loop_region: { start_beat: startBeat, end_beat: startBeat + 4 * seg.barLength },
      });
      if (!ok) return;
    }
    await controlTransport({ type: "set_loop", enabled: !loopEnabled, range: null });
  },

  auditionNote: async (trackId, pitch, velocity, durationMs) => {
    const settings = get().settingsSnapshot?.settings.preferences;
    const effectiveVel = velocity ?? settings?.audition_velocity ?? 0.85;
    const effectiveDur = durationMs ?? settings?.audition_duration_ms ?? 320;
    try {
      await bridge.controlTransport({
        type: "audition_note",
        track_id: trackId,
        pitch: Math.max(0, Math.min(127, Math.round(pitch))),
        velocity: Math.max(0.05, Math.min(1, effectiveVel)),
        duration_ms: Math.max(40, Math.min(4000, Math.round(effectiveDur))),
      });
    } catch {
      // Ignore transient transport audition errors so rapid clicks never block editing
    }
  },

  renderAndAnalyze: async () => {
    set({ isRendering: true, errorMessage: null });
    try {
      const reply = await bridge.renderAndAnalyze(null, null);
      set({
        latestBounce: reply.telemetry,
        lastRenderMs: reply.render_ms,
        lastWavPath: reply.wav_path,
        isRendering: false,
        dockRequest: { tab: "telemetry" },
      });
    } catch (err) {
      set({
        isRendering: false,
        errorMessage: failure("errors.analyze", err),
      });
    }
  },

  saveProject: async (filePath, options) => {
    try {
      if (filePath && filePath !== get().currentProjectPath) await prepareProjectSwitch();
      const message = await bridge.saveProject(filePath, options);
      if (filePath) await get().refreshProjectState(filePath);
      if (isTauriRuntime()) await flushProjectSaves();
      else set({ isDirty: false });
      set({ saveNotice: { get message() { return tr("common.savedProject"); }, detail: filePath ? message : undefined }, errorMessage: null });
      return true;
    } catch (err) {
      set({ errorMessage: failure("errors.writeProject", err) });
      return false;
    }
  },

  // An empty destination resolves inside the daemon's edit lock, including after another client uses Save As.
  quickSaveProject: () => get().saveProject(""),

  loadProject: async (filePath) => {
    if (get().projectLoading) return;
    const loading = { filePath, startedAt: performance.now() };
    useProjectLoadProgress.setState({ progress: null });
    set({ projectLoading: loading, errorMessage: null, saveNotice: null });
    try {
      await prepareProjectSwitch();
      const resp = await bridge.loadProject(filePath, (progress) => {
        if (get().projectLoading === loading) {
          useProjectLoadProgress.setState({ progress });
        }
      });
      await adoptWorkspace(await bridge.getWorkspace(), resp);
      set({
        saveNotice: { get message() { return tr("common.loadedProject", { path: filePath }); } },
        projectLoading: null,
      });
      useProjectLoadProgress.setState({ progress: null });
      void bridge
        .getSettings()
        .then((settingsSnapshot) => set({ settingsSnapshot }))
        .catch(() => {});
    } catch (err) {
      set({ errorMessage: failure("errors.loadProject", err) });
    } finally {
      set({ projectLoading: null });
      useProjectLoadProgress.setState({ progress: null });
    }
  },

  newProject: async (name, directory) => {
    try {
      await prepareProjectSwitch();
      const result = await bridge.newProject(name, directory);
      await adoptWorkspace(await bridge.getWorkspace(), result);
      set({ latestBounce: null, saveNotice: null, settingsSnapshot: await bridge.getSettings() });
    } catch (error) { set({ errorMessage: failure("errors.createProject", error) }); }
  },

  importMedia: async (args) => {
    try {
      const result = await bridge.importMedia(args);
      const count = args.paths.length;
      const warnings = result.warnings ?? [];
      const fullSummary = () => [tr("errors.imported", { count }), ...warnings].join(" · ");
      if (!applyStatePatch(set, result.patch, result, fullSummary)) {
        await coalesceResync(get().refreshProjectState);
      }
      set({ isDirty: true });
    } catch (error) {
      set({ errorMessage: failure("errors.import", error) });
    }
  },

  controlRecording: async (action) => {
    try {
      const recording = await bridge.controlRecording(action);
      const previous = get().recording;
      if (
        recording.monitoring ||
        previous.monitoring ||
        action.type !== "status" ||
        previous.input_error !== recording.input_error ||
        previous.recording_offset_samples !== recording.recording_offset_samples ||
        previous.pending_take !== recording.pending_take ||
        JSON.stringify(previous.options) !== JSON.stringify(recording.options) ||
        previous.recording !== recording.recording ||
        previous.armed_track_ids.join() !== recording.armed_track_ids.join()
      ) {
        set({ recording });
      }
    } catch (error) {
      if (action.type !== "status") {
        set({ errorMessage: failure("errors.recording", error) });
        void get().controlRecording({ type: "status" });
      }
    }
  },

  scanVst3Plugins: async (searchPaths = [], force = false, refreshInstallations = []) => {
    const refreshOnly = refreshInstallations.length > 0;
    if (!refreshOnly && get().isScanningVst3) return false;
    if (!refreshOnly) set({ isScanningVst3: true, vst3Scan: null });
    set({ errorMessage: null });

    // Serialize admission only. A queued batch can accept another request
    // while the previous plugin is still scanning.
    const submitted = vst3Submission.then(() => bridge.startVst3Scan(searchPaths, force, refreshInstallations));
    vst3Submission = submitted.then(() => {}, () => {});
    let first: Vst3ScanProgress;
    try {
      first = await submitted;
    } catch (err) {
      set({ errorMessage: failure("errors.scanFailed", err) });
      if (!refreshOnly && !vst3Monitor) set({ isScanningVst3: false });
      return false;
    }
    if (isTauriRuntime() && vst3Monitor?.id !== first.id) {
      void emit("humhum://vst3-scan-started", first).catch(() => {});
    }
    return get().watchVst3Scan(first);
  },

  watchVst3Scan: (first) => {
    const id = first.id;
    if (vst3Monitor?.id === id) return vst3Monitor.result;

    const publish = (progress: Vst3ScanProgress, scanning: boolean, plugins?: Vst3PluginDescriptor[]) => {
      set({ vst3Scan: progress, isScanningVst3: scanning, ...(plugins && { vst3Plugins: plugins }) });
    };
    const monitor = async () => {
      let progress = first;
      let lastKey = "";
      let previousItems = 0;
      let previousIndexed = 0;
      try {
        while (["enumerating", "scanning", "cancelling"].includes(progress.status)) {
          if (vst3Monitor?.id !== id) return false;
          const key = [progress.status, progress.items.length, progress.indexed, progress.index_total,
            progress.sound_tasks?.map(task => task.status).join(",")].join("/");
          if (lastKey !== key) {
            let plugins: Vst3PluginDescriptor[] | undefined;
            if (progress.indexed !== previousIndexed || (progress.index_total > 0 && !previousIndexed && !lastKey)) {
              plugins = await bridge.listVst3Plugins();
            } else if (progress.items.length > previousItems) {
              const discovered = progress.items.slice(previousItems).flatMap(item => item.plugins);
              if (discovered.length) plugins = mergeVst3Plugins(get().vst3Plugins, discovered);
            }
            if (vst3Monitor?.id !== id) return false;
            previousItems = progress.items.length;
            previousIndexed = progress.indexed;
            lastKey = key;
            publish(progress, true, plugins);
          }
          await new Promise<void>(resolve => setTimeout(resolve, 250));
          progress = await bridge.getVst3Scan(id);
        }
        const plugins = await bridge.listVst3Plugins();
        const settingsSnapshot = progress.refresh_only ? null : await bridge.getSettings().catch(() => null);
        if (vst3Monitor?.id !== id) return false;
        publish(progress, false, plugins);
        if (progress.status === "cancelled") return false;
        if (progress.status !== "complete") {
          set({ errorMessage: failure("errors.scanFailed", progress.error ?? "") });
          return false;
        }
        set((s) => ({
          ...(settingsSnapshot && { settingsSnapshot }),
          activityLog: [
            {
              id: "vst3-scan-" + id,
              revision: s.revision,
              branch: s.activeBranch,
              summary: () => progress.refresh_only
                ? tr("history.refresh", { count: progress.index_total })
                : tr("history.scan", { count: plugins.length }),
              timestamp: Date.now(),
            },
            ...s.activityLog,
          ].slice(0, 60),
        }));
        return true;
      } catch (err) {
        if (vst3Monitor?.id === id) {
          const error = err instanceof Error ? err.message : String(err);
          set({ errorMessage: failure("errors.scanFailed", error) });
          publish({ ...progress, status: "failed", error }, false);
        }
        return false;
      } finally {
        if (vst3Monitor?.id === id) vst3Monitor = undefined;
      }
    };
    const result = Promise.resolve().then(monitor);
    vst3Monitor = { id, result };
    return result;
  },

  cancelVst3Scan: async (installationId) => {
    const scan = get().vst3Scan;
    if (!scan || !get().isScanningVst3) return;
    try {
      const update = await bridge.cancelVst3Scan(scan.id, installationId);
      if (get().vst3Scan?.id === scan.id && get().isScanningVst3) set({ vst3Scan: update });
    } catch (err) {
      set({ errorMessage: failure("errors.scanFailed", err) });
    }
  },

  refreshVocalVoices: async () => {
    if (get().isRefreshingVocalVoices) return false;
    set({ isRefreshingVocalVoices: true, vocalVoicesError: null });
    try {
      const reply = await bridge.vocalOperation({ type: "list_voices" });
      const voices = reply.voices ?? [];
      if (isTauriRuntime()) {
        void emit("humhum://vocal-updated", voices).catch(() => {});
      }
      set((s) => ({
        vocalVoices: voices,
        isRefreshingVocalVoices: false,
        vocalVoicesError: null,
        activityLog: [
          {
            id: `vocal-refresh-${Date.now()}`,
            revision: s.revision,
            branch: s.activeBranch,
            summary: () => tr("errors.voices", { count: voices.length }),
            timestamp: Date.now(),
          },
          ...s.activityLog,
        ].slice(0, 60),
      }));
      return true;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      set({
        isRefreshingVocalVoices: false,
        vocalVoicesError: msg,
        errorMessage: failure("errors.scanVoices", msg),
      });
      return false;
    }
  },

  openVst3Editor: async (instanceId) => {
    try {
      const project = get().activeProject?.instance_id;
      await bridge.openVst3Editor(instanceId);
      if (project && project === get().activeProject?.instance_id) {
        for (const [key, owner] of editedPlugins) if (owner !== project) editedPlugins.delete(key);
        editedPlugins.set(instanceId, project);
      }
    } catch (err) {
      set({ errorMessage: failure("errors.editor", err) });
    }
  },

  closeVst3Editor: async (instanceId) => {
    try {
      await bridge.closeVst3Editor(instanceId);
    } catch (err) {
      set({ errorMessage: failure("errors.editor", err) });
    }
  },

  syncVst3State: async (instanceId) => {
    try {
      const project = get().activeProject?.instance_id;
      const reply = await bridge.syncVst3State(instanceId);
      if (project === get().activeProject?.instance_id) editedPlugins.delete(instanceId);
      const summary = reply.diffs[0]?.summary ?? (() => tr("history.vstSynced"));
      if (!applyStatePatch(set, reply.patch, reply, summary)) {
        await coalesceResync(get().refreshProjectState);
      }
      set({
        isDirty: true,
        saveNotice: {
          get message() { return tr("history.vstMemory"); },
        },
      });
    } catch (err) {
      set({ errorMessage: failure("errors.pluginSync", err) });
    }
  },

  updateSettings: async (next) => {
    try {
      const snap = await bridge.updateSettings(next);
      set({
        settingsSnapshot: snap,
        playheadFollowEnabled: snap.settings.preferences.follow_playhead,
        errorMessage: null,
      });
      return true;
    } catch (err) {
      set({ errorMessage: failure("errors.settings", err) });
      return false;
    }
  },

  switchConfigDir: async (newDir) => {
    try {
      const report = await bridge.switchConfigDir(newDir);
      const [vst3Plugins, vocalResult] = await Promise.all([
        bridge.listVst3Plugins().catch(() => get().vst3Plugins),
        bridge
          .vocalOperation({ type: "list_voices" })
          .then((reply) => ({ vocalVoices: reply.voices ?? [], vocalVoicesError: null }))
          .catch((err: unknown) => ({
            vocalVoices: get().vocalVoices,
            vocalVoicesError: err instanceof Error ? err.message : String(err),
          })),
      ]);
      set({
        settingsSnapshot: report.snapshot,
        playheadFollowEnabled: report.snapshot.settings.preferences.follow_playhead,
        vst3Plugins,
        ...vocalResult,
        saveNotice: { get message() { return tr(report.action === "copy" ? "common.configCopied" : "common.configAdopted"); }, detail: report.message },
        errorMessage: null,
      });
      return report;
    } catch (err) {
      set({ errorMessage: failure("errors.configDir", err) });
      return null;
    }
  },

  setFileModalMode: (mode) => set({ fileModalMode: mode }),
  selectTrack: (trackId) => {
    let broadcastClip: ClipId | null | undefined;
    set((s) => {
      if (s.selectedTrackId === trackId) return s;
      const clipIds = trackId ? s.clipsByTrackId[trackId] ?? [] : [];
      const currentClipStillValid = s.selectedClipId
        ? clipIds.includes(s.selectedClipId)
        : false;
      const nextClip = currentClipStillValid ? s.selectedClipId : clipIds[0] ?? null;
      broadcastClip = nextClip;
      return { selectedTrackId: trackId, selectedClipId: nextClip };
    });
    if (broadcastClip !== undefined) {
      emitSelectionSync(trackId, broadcastClip);
    }
  },
  selectClip: (trackId, clipId, openPianoRoll = false) => {
    set((s) => ({
      selectedTrackId: trackId,
      selectedClipId: clipId,
      dockRequest: openPianoRoll ? { tab: "piano-roll" } : s.dockRequest,
    }));
    emitSelectionSync(trackId, clipId);
  },
  focusTimelineBeat: (beat, source) =>
    set((s) => ({
      timelineFocus: {
        beat: Math.max(0, beat),
        source,
        seq: (s.timelineFocus?.seq ?? 0) + 1,
      },
    })),
  openBottomTab: (tab) => set({ dockRequest: { tab } }),
  setCreationTool: (creationTool) => {
    setUiField("creationTool", creationTool);
    set({ creationTool });
  },
  openCreationTool: (creationTool) => {
    setUiField("creationTool", creationTool);
    set({ creationTool, dockRequest: { tab: "creation" } });
  },
  suspendPlayheadFollow: () =>
    set((s) => (s.playheadFollowSuspended ? s : { playheadFollowSuspended: true })),
  resumePlayheadFollow: () =>
    set((s) => ({
      playheadFollowEnabled: true,
      playheadFollowSuspended: false,
      playheadFollowNonce: s.playheadFollowNonce + 1,
    })),
  togglePlayheadFollow: async () => {
    const { playheadFollowEnabled, playheadFollowSuspended, settingsSnapshot, updateSettings } = get();
    // If suspended by manual scrolling, one click immediately resumes & re-locks onto playhead
    if (playheadFollowEnabled && playheadFollowSuspended) {
      set((s) => ({
        playheadFollowSuspended: false,
        playheadFollowNonce: s.playheadFollowNonce + 1,
      }));
      return;
    }
    const next = !playheadFollowEnabled;
    set((s) => ({
      playheadFollowEnabled: next,
      playheadFollowSuspended: false,
      playheadFollowNonce: next ? s.playheadFollowNonce + 1 : s.playheadFollowNonce,
    }));
    if (settingsSnapshot) {
      await updateSettings({ ...settingsSnapshot.settings, preferences: { ...settingsSnapshot.settings.preferences, follow_playhead: next } });
    }
  },
  clearError: () => set({ errorMessage: null }),
  clearSaveNotice: () => set({ saveNotice: null }),
}));

const scrubSeekDispatcher = createSingleFlightLatest<"seek", { beat: number; resumeFollow: boolean }>(
  async (_key, { beat, resumeFollow }) => {
    try {
      const reply = await bridge.controlTransport({ type: "seek", beat });
      useProjectStore.setState((s) => ({
        isPlaying: reply.is_playing,
        loopEnabled: reply.loop_enabled,
        metronomeEnabled: reply.metronome_enabled ?? s.metronomeEnabled,
        ...(resumeFollow
          ? {
              playheadFollowSuspended: false,
              playheadFollowNonce: s.playheadFollowNonce + 1,
            }
          : {}),
      }));
    } catch (err) {
      useProjectStore.setState({ errorMessage: failure("errors.transport", err) });
    }
  }
);

export function scheduleTransportSeek(beat: number, resumeFollow = false): void {
  scrubSeekDispatcher.schedule("seek", { beat, resumeFollow });
}

onUiSettings(() => useProjectStore.setState({ creationTool: savedCreationTool() }));

let workspaceLoad = 0;
async function adoptWorkspace(workspace: WorkspaceSnapshot, response?: Awaited<ReturnType<typeof bridge.getProjectState>>) {
  const load = ++workspaceLoad;
  const { active } = workspace;
  const set = useProjectStore.setState;
  if (!active) {
    usePendingStore.getState().clearAllPending();
    set({ project: null, projectVersion: null, currentProjectPath: null, activeProject: null, workspaceReady: true,
      latestBounce: null, selectedTrackId: null, selectedClipId: null, isDirty: false, errorMessage: workspace.startup_error ? failure("errors.loadProject", workspace.startup_error) : null });
    return;
  }
  const state = response ?? await bridge.getProjectState();
  if (load !== workspaceLoad || state.project_version?.session_id !== active.instance_id) return;
  set({ activeProject: active, currentProjectPath: active.root, isDirty: active.dirty, workspaceReady: true });
  applyDecodedState(set, state);
  if (active.dirty) observeProjectSave();
}

export async function flushProjectSaves() {
  const instance = useProjectStore.getState().activeProject?.instance_id;
  if (!instance || !isTauriRuntime()) return;
  const status = await bridge.flushProjectSaves();
  useProjectStore.setState((current) => {
    const active = current.activeProject;
    if (active?.instance_id !== instance || status.instance_id !== instance ||
        current.projectVersion?.session_id !== instance ||
        current.projectVersion.sequence > status.sequence) return current;
    if (active.dirty === status.dirty && current.isDirty === status.dirty) return current;
    return { activeProject: { ...active, dirty: status.dirty }, isDirty: status.dirty };
  });
}

function observeProjectSave() {
  const instance = useProjectStore.getState().activeProject?.instance_id;
  void flushProjectSaves().catch((error) => {
    if (instance === useProjectStore.getState().activeProject?.instance_id) {
      useProjectStore.setState({ isDirty: true, errorMessage: tr("errors.autoSave", { detail: error }) });
    }
  });
}

let flushAgent: (() => Promise<void>) | undefined;
export function registerAgentFlush(flush: () => Promise<void>) {
  flushAgent = flush;
}

export async function prepareProjectSwitch() {
  if(useProjectStore.getState().recording.recording) throw new Error(tr("errors.stopRecording"));
  await flushProjectView();
  if (isTauriRuntime()) {
    if (!flushAgent) throw new Error(tr("errors.assistantNotReady"));
    await flushAgent();
    await flushProjectSaves();
  }
}

type ViewChanges = Partial<ProjectSettings["view"]>;
let pendingView: { instance: string; patch: ViewChanges } | undefined;
let viewTimer: ReturnType<typeof setTimeout> | undefined;
let writingView: Promise<void> | null = null;

export function scheduleProjectView(instance: string, patch: ViewChanges) {
  if (instance !== useProjectStore.getState().activeProject?.instance_id) return;
  pendingView = { instance, patch: { ...(pendingView?.instance === instance ? pendingView.patch : {}), ...patch } };
  clearTimeout(viewTimer);
  viewTimer = setTimeout(() => void flushProjectView().catch((err) => useProjectStore.setState({ errorMessage: failure("errors.configSave", err) })), 350);
}

export async function flushProjectView(): Promise<void> {
  clearTimeout(viewTimer);
  if (writingView) await writingView;
  if (!pendingView) return;
  const { instance, patch } = pendingView;
  pendingView = undefined;
  const current = useProjectStore.getState();
  if (current.activeProject?.instance_id !== instance) return;
  const view = { ...current.activeProject.settings.view, ...patch };
  if (JSON.stringify(view) === JSON.stringify(current.activeProject.settings.view)) return;
  writingView = current.updateProjectSettings({ view }).finally(() => { writingView = null; });
  await writingView;
  await flushProjectView();
}
