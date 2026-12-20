import { tr } from "../i18n/index.ts";
import { checkEditNumbers } from "../types/numeric";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppSettings, WorkspaceSnapshot, ProjectSettings, ProjectSaveStatus, SaveAsOptions,
  AppSettingsSnapshot,
  AudioBackend,
  AudioMediaQuery,
  AudioMediaReport,
  BeatRange,
  BranchCommand,
  Command,
  ConfigMigrationReport,
  DaemonStatus,
  DawProjectOperation,
  DawProjectReceipt,
  DecodedPatchReply,
  DecodedRenderReply,
  DecodedStateResponse,
  ProjectLoadProgress,
  DeviceCatalog,
  ExportAudioArgs,
  ExportAudioResult,
  HistoryAudition,
  HistoryOperation,
  InstrumentProfile,
  ImportMediaArgs,
  LiveParamCommand,
  PluginInstanceId,
  ProjectVersion,
  RecordCommand,
  RecordingStatus,
  StateUpdatePayload,
  TelemetryPayload,
  TransportCommand,
  TransportReplyPayload,
  VocalAction,
  VocalResponse,
  Vst3ParamInfo,
  Vst3ParameterWriteReceipt,
  Vst3PluginDescriptor,
  Vst3ScanProgress,
  SoundPage,
  Vst3StatusPayload,
} from "../types/schema";
import type { AudioArtifact } from "../../agent/protocol";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const HTTP_BASE =
  (typeof import.meta !== "undefined" &&
    (import.meta as { env?: Record<string, string> }).env?.VITE_HUMHUM_HTTP_URL) ||
  "http://127.0.0.1:47712";

async function httpRequest<T>(path: string, init?: RequestInit): Promise<T> {
  const resp = await fetch(`${HTTP_BASE}${path}`, {
    headers: { "Content-Type": "application/json" },
    ...init,
  });
  if (!resp.ok) {
    const text = await resp.text();
    throw new Error(text || `HTTP ${resp.status} calling ${path}`);
  }
  return (await resp.json()) as T;
}

type ProjectLoadMessage =
  | { type: "progress"; data: ProjectLoadProgress }
  | { type: "project"; data: DecodedStateResponse }
  | { type: "error"; data: string };

async function loadProjectOverHttp(filePath: string, progress: (update: ProjectLoadProgress) => void): Promise<DecodedStateResponse> {
  const request = {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ file_path: filePath }),
  };
  const response = await fetch(`${HTTP_BASE}/api/load/progress?ui_projection=true`, request);
  if (response.status === 404) return httpRequest<DecodedStateResponse>("/api/load?ui_projection=true", request);
  if (!response.ok) throw new Error(await response.text());
  const reader = response.body?.pipeThrough(new TextDecoderStream()).getReader();
  if (!reader) throw new Error(tr("errors.noLoadingStream"));
  let buffer = "";
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) throw new Error(tr("errors.loadingEnded"));
      const lines = (buffer + value).split("\n");
      buffer = lines.pop() ?? "";
      for (const line of lines) {
        const message = JSON.parse(line) as ProjectLoadMessage;
        if (message.type === "project") return message.data;
        if (message.type === "error") throw new Error(message.data);
        progress(message.data);
      }
    }
  } finally {
    void reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

export const bridge = {
  manageKnowledge: (action: import("../types/knowledge").KnowledgeAction) =>
    invoke<import("../types/knowledge").KnowledgeResponse>("manage_knowledge", { action }),
  getMonitorPath: async (trackId: string) => {
    const query = { tool: "get_track", args: { track_id: trackId, include_monitor_path: true, limit: 1 } };
    type Detail = { monitor_path: import("../types/schema").MonitorPath };
    const detail = isTauriRuntime() ? await invoke<Detail>("query_project", { query })
      : await httpRequest<Detail>("/api/project/query", { method: "POST", body: JSON.stringify(query) });
    return detail.monitor_path;
  },
  getAudioRouting: (cursor?: string) => {
    const page = { cursor, limit: 256 };
    return isTauriRuntime() ? invoke<import("../types/schema").RoutingPage>("get_audio_routing", { page })
      : httpRequest<import("../types/schema").RoutingPage>("/api/audio/routing", { method: "POST", body: JSON.stringify(page) });
  },
  dawProjectOperation: (action: DawProjectOperation, expectedVersion?: ProjectVersion) =>
    isTauriRuntime()
      ? invoke<DawProjectReceipt>("daw_project_operation", { action, expectedVersion })
      : httpRequest<DawProjectReceipt>("/api/project/dawproject", { method: "POST", body: JSON.stringify(action) }),
  vocalOperation: async (action: VocalAction) => {
    checkEditNumbers(action);
    return isTauriRuntime()
      ? invoke<VocalResponse>("vocal_operation", { action })
      : httpRequest<VocalResponse>("/api/vocal", { method: "POST", body: JSON.stringify(action) });
  },
  restartDaemon: () => invoke<void>("restart_daemon"),
  getDaemonStatus: () =>
    isTauriRuntime()
      ? invoke<DaemonStatus>("get_daemon_status")
      : httpRequest<DaemonStatus>("/api/status"),

  listAudioDevices: (backend: AudioBackend) =>
    isTauriRuntime()
      ? invoke<DeviceCatalog>("list_audio_devices", { backend })
      : httpRequest<DeviceCatalog>("/api/audio/devices", { method: "POST", body: JSON.stringify(backend) }),

  controlRecording: async (action: RecordCommand) => {
    checkEditNumbers(action);
    return isTauriRuntime()
      ? invoke<RecordingStatus>("control_recording", { action })
      : httpRequest<RecordingStatus>("/api/audio/recording", { method: "POST", body: JSON.stringify(action) });
  },
  auditionRange: (args: import("../types/schema").RangeAudition) => isTauriRuntime()
    ? invoke<{ audio_base64: string }>("audition_range", { args })
    : httpRequest<{ audio_base64: string }>("/api/audio/audition-range", { method: "POST", body: JSON.stringify(args) }),

  getProjectState: () =>
    isTauriRuntime()
      ? invoke<DecodedStateResponse>("get_project_state")
      : httpRequest<DecodedStateResponse>("/api/state?ui_projection=true"),

  setLiveParam: async (cmd: LiveParamCommand) => {
    checkEditNumbers(cmd);
    return isTauriRuntime()
      ? invoke<void>("set_live_param", { cmd })
      : httpRequest<void>("/api/audio/live-param", {
          method: "POST",
          body: JSON.stringify(cmd),
        });
  },

  getClipWaveforms: (clipIds: string[], bins: number) =>
    isTauriRuntime()
      ? invoke<{ clips: { clip_id: string; peaks: number[] }[] }>("get_clip_waveforms", { clipIds, bins })
      : httpRequest<{ clips: { clip_id: string; peaks: number[] }[] }>("/api/media/waveforms", {
        method: "POST", body: JSON.stringify({ clip_ids: clipIds, bins }),
      }),

  automationGesture: async (query:import("../types/schema").AutomationGesture) => {
    checkEditNumbers(query);
    return isTauriRuntime()
      ? invoke<import("../types/schema").AutomationPass>("automation_gesture",{query})
      : httpRequest<import("../types/schema").AutomationPass>("/api/audio/automation-gesture",{method:"POST",body:JSON.stringify(query)});
  },

  freezeTrack: (query: { action: "status" | "freeze" | "thaw"; track_id:string; outputs?:import("../types/schema").FreezePort[] }) =>
    isTauriRuntime() ? invoke<import("../types/schema").FreezeStatus>("freeze_track", {query})
      : httpRequest<import("../types/schema").FreezeStatus>("/api/audio/freeze", {method:"POST", body:JSON.stringify(query)}),

  inspectAudioMedia: (query: AudioMediaQuery) => isTauriRuntime()
    ? invoke<AudioMediaReport>("inspect_audio_media", { query })
    : httpRequest<AudioMediaReport>("/api/media/inspect", { method: "POST", body: JSON.stringify(query) }),

  recoverAudioAsset: (query: {package_path: string; relative_path: string; replacement_path: string}) => isTauriRuntime()
    ? invoke<void>("recover_audio_asset", { query })
    : httpRequest("/api/media/recover", { method: "POST", body: JSON.stringify(query) }),

  flushProjectSaves: () => invoke<ProjectSaveStatus>("flush_project_saves"),

  getWorkspace: () => isTauriRuntime()
    ? invoke<WorkspaceSnapshot>("get_workspace")
    : httpRequest<WorkspaceSnapshot>("/api/workspace"),

  updateProjectSettings: async (instance_id: string, settings: ProjectSettings) => {
    checkEditNumbers(settings);
    return isTauriRuntime()
      ? invoke<WorkspaceSnapshot>("update_project_settings", { update: { instance_id, settings } })
      : httpRequest<WorkspaceSnapshot>("/api/project/settings", { method: "POST", body: JSON.stringify({ instance_id, settings }) });
  },

  closeProject: () => isTauriRuntime()
    ? invoke<WorkspaceSnapshot>("close_project")
    : httpRequest<WorkspaceSnapshot>("/api/project/close", { method: "POST" }),

  newProject: (name: string, directory?: string) =>
    isTauriRuntime()
      ? invoke<DecodedStateResponse>("new_project", { name, directory })
      : httpRequest<DecodedStateResponse>("/api/project/new?ui_projection=true", { method: "POST", body: JSON.stringify({ name, directory }) }),

  importMedia: async (args: ImportMediaArgs) => {
    checkEditNumbers(args);
    return isTauriRuntime()
      ? invoke<DecodedPatchReply>("import_media", { args })
      : httpRequest<DecodedPatchReply>("/api/media/import?ui_projection=true", { method: "POST", body: JSON.stringify(args) });
  },

  exportHandoff: (version:ProjectVersion,dry:boolean)=>invoke<{directory:string;tracks:number;issues:unknown[]}>("export_handoff",{version,dry}),
  exportMidi: (path: string) => {
    const args = { path };
    return isTauriRuntime()
      ? invoke<{ path: string }>("export_midi", { args })
      : httpRequest<{ path: string }>("/api/media/export-midi", { method: "POST", body: JSON.stringify(args) });
  },

  exportAudio: async (args: ExportAudioArgs) => {
    checkEditNumbers(args);
    return isTauriRuntime()
      ? invoke<ExportAudioResult>("export_audio", { args })
      : httpRequest<ExportAudioResult>("/api/media/export", { method: "POST", body: JSON.stringify(args) });
  },

  executeCommand: async (command: Command, expectedVersion?: ProjectVersion) => {
    checkEditNumbers(command);
    return isTauriRuntime()
      ? invoke<DecodedPatchReply>("execute_command", { command, expectedVersion })
      : httpRequest<DecodedPatchReply>("/api/command?ui_projection=true", {
          method: "POST",
          body: JSON.stringify(expectedVersion ? { command, expected_version: expectedVersion } : command),
        });
  },

  undo: () =>
    isTauriRuntime()
      ? invoke<DecodedPatchReply>("undo")
      : httpRequest<DecodedPatchReply>("/api/undo?ui_projection=true", { method: "POST" }),

  redo: () =>
    isTauriRuntime()
      ? invoke<DecodedPatchReply>("redo")
      : httpRequest<DecodedPatchReply>("/api/redo?ui_projection=true", { method: "POST" }),

  manageBranch: (command: BranchCommand) =>
    isTauriRuntime()
      ? invoke<DecodedPatchReply>("manage_branch", { command })
      : httpRequest<DecodedPatchReply>("/api/branch?ui_projection=true", {
          method: "POST",
          body: JSON.stringify(command),
        }),

  projectHistory: <T>(operation: HistoryOperation, expectedVersion?: ProjectVersion) =>
    isTauriRuntime()
      ? invoke<T>("project_history", { operation, expectedVersion })
      : httpRequest<T>("/api/project/history", {
          method: "POST",
          body: JSON.stringify({ operation, expected_version: expectedVersion }),
        }),

  historyAudio: async (args: HistoryAudition): Promise<ArrayBuffer> => {
    if (isTauriRuntime()) {
      const card = await invoke<AudioArtifact>("audition_project_version", { args });
      return invoke<ArrayBuffer>("read_agent_audio", { id: card.id });
    }
    const response = await fetch(`${HTTP_BASE}/api/project/history/audition`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(args),
    });
    if (!response.ok) throw new Error(await response.text());
    return response.arrayBuffer();
  },

  controlTransport: (command: TransportCommand) =>
    isTauriRuntime()
      ? invoke<TransportReplyPayload>("control_transport", { command })
      : httpRequest<TransportReplyPayload>("/api/transport", {
          method: "POST",
          body: JSON.stringify(command),
        }),

  renderAndAnalyze: (range: BeatRange | null = null, outputWavPath: string | null = null) =>
    isTauriRuntime()
      ? invoke<DecodedRenderReply>("render_and_analyze", { range, outputWavPath })
      : httpRequest<DecodedRenderReply>("/api/render", {
          method: "POST",
          body: JSON.stringify({ range, output_wav_path: outputWavPath }),
        }),

  saveProject: (filePath: string, options: SaveAsOptions = { excludeSessions: false, includeExports: false }) =>
    isTauriRuntime()
      ? invoke<string>("save_project", { filePath, ...options })
      : httpRequest<string>("/api/save", {
          method: "POST",
          body: JSON.stringify({ file_path: filePath, exclude_sessions: options.excludeSessions, include_exports: options.includeExports }),
        }),

  loadProject: (filePath: string, onProgress: (progress: ProjectLoadProgress) => void) =>
    isTauriRuntime()
      ? invoke<DecodedStateResponse>("load_project_with_progress", { filePath, progress: new Channel(onProgress) })
      : loadProjectOverHttp(filePath, onProgress),

  listProfiles: () =>
    isTauriRuntime()
      ? invoke<InstrumentProfile[]>("list_profiles")
      : httpRequest<InstrumentProfile[]>("/api/profiles"),

  startVst3Scan: (searchPaths: string[] = [], force = false, refreshInstallations: string[] = []) =>
    isTauriRuntime()
      ? invoke<Vst3ScanProgress>("start_vst3_scan", { searchPaths, force, refreshInstallations })
      : httpRequest<Vst3ScanProgress>("/api/vst3/scan/jobs", {
          method: "POST",
          body: JSON.stringify({ search_paths: searchPaths, force, refresh_installations: refreshInstallations }),
        }),

  getActiveVst3Scan: () =>
    isTauriRuntime()
      ? invoke<Vst3ScanProgress | null>("get_active_vst3_scan")
      : httpRequest<Vst3ScanProgress | null>("/api/vst3/scan/active"),

  getVst3Scan: (id: string) =>
    isTauriRuntime()
      ? invoke<Vst3ScanProgress>("get_vst3_scan", { id })
      : httpRequest<Vst3ScanProgress>(`/api/vst3/scan/jobs/${encodeURIComponent(id)}`),

  cancelVst3Scan: (id: string, installationId?: string) =>
    isTauriRuntime()
      ? invoke<Vst3ScanProgress>("cancel_vst3_scan", { id, installationId })
      : httpRequest<Vst3ScanProgress>(`/api/vst3/scan/jobs/${encodeURIComponent(id)}/cancel${installationId ? "?installation_id=" + encodeURIComponent(installationId) : ""}`, { method: "POST" }),

  searchVst3Sounds: (plugin: string, query: string, cursor?: string) => {
    const args = { plugin, query, cursor, limit: 30 };
    return isTauriRuntime()
      ? invoke<SoundPage>("studio_instrument_tool", { name: "search_instruments", arguments: args })
      : httpRequest<SoundPage>("/api/vst3/sounds", { method: "POST", body: JSON.stringify(args) });
  },

  listVst3Plugins: () =>
    isTauriRuntime()
      ? invoke<Vst3PluginDescriptor[]>("list_vst3_plugins")
      : httpRequest<Vst3PluginDescriptor[]>("/api/vst3/list"),

  openVst3Editor: (instanceId: PluginInstanceId) =>
    isTauriRuntime()
      ? invoke<Vst3StatusPayload>("open_vst3_editor", { instanceId })
      : httpRequest<Vst3StatusPayload>("/api/vst3/open_editor", {
          method: "POST",
          body: JSON.stringify({ instance_id: instanceId }),
        }),

  closeVst3Editor: (instanceId: PluginInstanceId) =>
    isTauriRuntime()
      ? invoke<Vst3StatusPayload>("close_vst3_editor", { instanceId })
      : httpRequest<Vst3StatusPayload>("/api/vst3/close_editor", {
          method: "POST",
          body: JSON.stringify({ instance_id: instanceId }),
        }),

  syncVst3State: (instanceId: PluginInstanceId) =>
    isTauriRuntime()
      ? invoke<DecodedPatchReply>("sync_vst3_state", { instanceId })
      : httpRequest<DecodedPatchReply>("/api/vst3/sync_state?ui_projection=true", {
          method: "POST",
          body: JSON.stringify({ instance_id: instanceId }),
        }),

  listVst3Parameters: (instanceId: PluginInstanceId, paramId?: number) =>
    isTauriRuntime()
      ? invoke<Vst3ParamInfo[]>("list_vst3_parameters", { instanceId, paramId })
      : httpRequest<Vst3ParamInfo[]>("/api/vst3/params", {
          method: "POST",
          body: JSON.stringify({ instance_id: instanceId, param_id: paramId }),
        }),

  setVst3Parameter: async (
    instanceId: PluginInstanceId,
    paramIndex: number,
    normalizedValue: number
  ) => {
    checkEditNumbers({ paramIndex, normalizedValue });
    return isTauriRuntime()
      ? invoke<Vst3ParameterWriteReceipt>("set_vst3_parameter", {
          instanceId,
          paramIndex,
          normalizedValue,
        })
      : httpRequest<Vst3ParameterWriteReceipt>("/api/vst3/set_param", {
          method: "POST",
          body: JSON.stringify({
            instance_id: instanceId,
            param_index: paramIndex,
            normalized_value: normalizedValue,
          }),
        });
  },

  getSettings: () =>
    isTauriRuntime()
      ? invoke<AppSettingsSnapshot>("get_settings")
      : httpRequest<AppSettingsSnapshot>("/api/settings"),

  updateSettings: async (settings: AppSettings) => {
    checkEditNumbers(settings);
    return isTauriRuntime()
      ? invoke<AppSettingsSnapshot>("update_settings", { settings })
      : httpRequest<AppSettingsSnapshot>("/api/settings", {
          method: "POST",
          body: JSON.stringify(settings),
        });
  },

  switchConfigDir: (newDir: string) =>
    isTauriRuntime()
      ? invoke<ConfigMigrationReport>("switch_config_dir", { newDir })
      : httpRequest<ConfigMigrationReport>("/api/settings/config_dir", {
          method: "POST",
          body: JSON.stringify({ new_dir: newDir }),
        }),

  onDaemonStatus: (cb: (status: DaemonStatus) => void): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) {
      const timer = window.setInterval(() => {
        void httpRequest<DaemonStatus>("/api/status")
          .then(cb)
          .catch(() => {});
      }, 5000);
      return Promise.resolve(() => window.clearInterval(timer));
    }
    return listen<DaemonStatus>("humhum://daemon-status", (e) => cb(e.payload));
  },

  onStateUpdate: (cb: (ev: StateUpdatePayload) => void): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) {
      const es = new EventSource(`${HTTP_BASE}/api/events/state?ui_projection=true`);
      es.onmessage = (msg) => {
        try {
          cb(JSON.parse(msg.data) as StateUpdatePayload);
        } catch {
          // ignore malformed SSE chunk
        }
      };
      return Promise.resolve(() => es.close());
    }
    return listen<StateUpdatePayload>("humhum://state-update", (e) => cb(e.payload));
  },

  onTelemetry: (cb: (frame: TelemetryPayload) => void): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) {
      const es = new EventSource(`${HTTP_BASE}/api/events/telemetry`);
      es.onmessage = (msg) => {
        try {
          cb(JSON.parse(msg.data) as TelemetryPayload);
        } catch {
          // ignore malformed SSE chunk
        }
      };
      return Promise.resolve(() => es.close());
    }
    return listen<TelemetryPayload>("humhum://telemetry", (e) => cb(e.payload));
  },
};
