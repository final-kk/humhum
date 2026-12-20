import { tr } from "../i18n";
import { useProjectStore } from "../store/projectStore";
import { studio } from "../store/studioLink";
import { bridge } from "../services/bridge";
import { useAppearance } from "../components/Studio/Appearance";
import { addNativeTrack } from "../components/Studio/instrumentTrack";
import { openMenuForm } from "../components/Studio/menuActions";
import type { PreferencesTab } from "../components/Studio/StudioDialogs";
import { action, dockCommands, draftAction, panelActions, stillCurrent, type Actions, type Source } from "./commands";
import { beforeSelection } from "./navigation";

export interface WindowCommands {
  preferences: (tab: PreferencesTab) => unknown;
  main?: () => Actions;
  loadProject?: (path: string) => unknown;
  blocked?: boolean;
}

export function projectActions(source: Source, windowCommands: WindowCommands): Actions {
  const state = useProjectStore.getState();
  const { projectVersion, recording, monitoring, controlRecording, controlTransport, mixerByTrackId } = state;
  const { range, track: id } = source.local ?? {};
  const track = id ? state.trackMetaById[id] : undefined;
  const plugin = track?.source.type === "external_vst3" ? track.source.instance_id : undefined;
  const needTrack = !track && tr("shortcuts.needTrack");
  const noInput = needTrack || track?.kind === "bus";
  const needRange = !range && tr("shortcuts.needRange");
  const armed = recording.armed_track_ids;
  const preferences = (tab: PreferencesTab) => action(() => windowCommands.preferences(tab));
  const gate = (key: "mute" | "solo") =>
    action(
      () => {
        if (!id) return;
        const enabled = monitoring ? monitoring.gates[id] === key : mixerByTrackId[id]?.[key];
        return state.updateTrackMixer(id, { [key]: !enabled });
      },
      needTrack || (!!monitoring && key === "solo" && track?.kind === "bus")
    );
  const clear = (key: "mute" | "solo") =>
    action(
      key === "mute" ? state.clearAllMute : state.clearAllSolo,
      !!monitoring || !Object.values(mixerByTrackId).some((m) => m[key])
    );
  const head = projectVersion?.head_commit;
  return {
    "file.save": action(state.quickSaveProject),
    "editor.undo": action(state.undo, !state.canUndo),
    "editor.redo": action(state.redo, !state.canRedo),
    "transport.play": action(() => controlTransport({ type: state.isPlaying ? "pause" : "play" })),
    "transport.stop": action(() => controlTransport({ type: "stop" })),
    "transport.start": action(() => controlTransport({ type: "seek", beat: 0 })),
    "transport.record": action(
      () => controlRecording({ type: recording.recording ? "stop" : "start" }),
      !recording.recording && !armed.length && tr("shortcuts.needArm")
    ),
    "transport.loop": action(state.toggleLoop),
    "transport.metronome": action(() =>
      controlTransport({ type: "set_metronome", enabled: !state.metronomeEnabled })
    ),
    "transport.panic": action(() => controlTransport({ type: "panic" })),
    "transport.preRoll": action(() => {
      const beat = beforeSelection(range!.start_beat, state.globalContext?.time_signatures ?? []);
      return controlTransport({ type: "seek", beat }, () => {
        if (stillCurrent(source) && !useProjectStore.getState().isPlaying) void controlTransport({ type: "play" });
      });
    }, needRange || recording.recording),
    "transport.locators": action(
      () =>
        state.executeCommand(
          {
            type: "set_loop_region",
            loop_region: range!,
          },
          projectVersion!
        ),
      needRange
    ),
    "navigation.follow": action(state.togglePlayheadFollow),
    "track.grandPiano": action(() =>
      state.executeCommand(addNativeTrack("acoustic_piano", state.trackIds.length + 1), projectVersion!)
    ),
    "track.mute": gate("mute"),
    "track.solo": gate("solo"),
    "track.arm": action(
      () => controlRecording({ type: "arm", track_id: id!, armed: !armed.includes(id!) }),
      noInput || recording.recording
    ),
    "track.monitor": action(
      () =>
        controlRecording({
          type: "monitor",
          track_id: id!,
          enabled: !recording.monitored_track_ids?.includes(id!),
        }),
      noInput
    ),
    "track.plugin": action(() => state.openVst3Editor(plugin!), needTrack || !plugin),
    "mixer.clearMute": clear("mute"),
    "mixer.clearSolo": clear("solo"),
    "mixer.temporary": action(state.toggleMonitor, recording.recording),
    "workspace.preferences": preferences("appearance"),
    "workspace.storage": preferences("storage"),
    "workspace.pluginPaths": preferences("vst"),
    "workspace.voicePaths": preferences("vocal"),
    "workspace.cycleThemes": action(() => useAppearance.getState().cycle()),
    "workspace.reconnect": action(state.syncFromDaemon),
    "workspace.rescan": action(() => state.scanVst3Plugins(), state.isScanningVst3),
    "workspace.refreshVoices": action(() => state.refreshVocalVoices(), state.isRefreshingVocalVoices),
    "workspace.arrangement": action(() => studio("locate", { focusArrangement: true })),
    ...panelActions(dockCommands, (tab) => studio("show", { tab, detach: false, focus: true })),
    "history.checkpoint": action(
      () =>
        openMenuForm({
          title: tr("history.checkpoint"),
          content: (
            <label>
              {tr("history.checkpointName")}
              <input data-initial-focus className="input-box" name="name" required maxLength={100} />
            </label>
          ),
          submit: async (data) => {
            const name = String(data.get("name")).trim();
            if (!name) throw Error(tr("history.checkpointName"));
            if (!stillCurrent(source)) throw Error(tr("shortcuts.stale"));
            await bridge.projectHistory(
              {
                type: "checkpoint",
                args: { name, target: { type: "commit", hash: head! } },
              },
              projectVersion ?? undefined
            );
            if (stillCurrent(source)) studio("locate", { commit: head, tab: "history" });
          },
        }),
      !head
    ),
    "agent.focus": draftAction(),
    ...windowCommands.main?.(),
  };
}
