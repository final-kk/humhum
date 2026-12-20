import {
  Copy, CopyPlus, Settings2, AudioLines, AudioWaveform, CircleDot, Ear, Headphones, PanelBottom, Pencil, Pin,
  Plug, RefreshCw, SlidersHorizontal, Trash2, Volume2, VolumeX,
} from "lucide-react";
import { tr } from "../../i18n";
import { confirmAction } from "../../services/dialogs";
import { useProjectStore } from "../../store/projectStore";
import type { Command, TrackId } from "../../types/schema";
import { draftAction } from "../../shortcuts/commands";
import { colorSubmenu } from "./TrackColors";
import { renameItem } from "./valueMenus";
import { duplicationActions, type SelectCopies } from "./DuplicateTracks";
import { commandItem, item, submenu, type MenuGroup, type MenuGroups } from "./menuActions";

export function mixerGroups(ids: TrackId[]): MenuGroups {
  const state = useProjectStore.getState();
  const { monitoring, mixerByTrackId, recording, controlRecording, projectVersion, trackMetaById } = state;
  const id = ids[0];
  const bus = ids.some(k => trackMetaById[k].kind === "bus");
  const armed = recording.armed_track_ids.includes(id);
  const monitored = recording.monitored_track_ids?.includes(id);
  const gate = (key: "mute" | "solo") => {
    const checked = ids.every(k => monitoring ? monitoring.gates[k] === key : mixerByTrackId[k]?.[key]);
    return item(key === "mute" ? VolumeX : Headphones, tr(key === "mute" ? "context.mute" : "context.solo"), () => {
      if (ids.length === 1) return state.updateTrackMixer(id, { [key]: !checked });
      return state.executeCommand({
        type: "batch", commands: ids.map(track_id => ({
          type: "update_track_mixer", track_id, mixer: { ...mixerByTrackId[track_id], [key]: !checked },
        })),
      }, projectVersion ?? undefined);
    }, {
      command: ids.length === 1 ? `track.${key}` : undefined,
      checked, disabled: !!monitoring && (ids.length > 1 || (key === "solo" && bus)),
    });
  };
  return [
    [gate("mute"), gate("solo")],
    ids.length === 1 && !bus ? [
      item(CircleDot, tr("context.arm"), () => controlRecording({ type: "arm", track_id: id, armed: !armed }),
        { command:"track.arm", checked: armed, disabled: recording.recording }),
      item(Ear, tr("context.monitor"), () => controlRecording({ type: "monitor", track_id: id, enabled: !monitored }),
        { command: "track.monitor", checked: !!monitored }),
    ] : [],
    !monitoring ? [
      item(Volume2, tr("context.clearMute"), state.clearAllMute, { command: "mixer.clearMute", disabled: !Object.values(mixerByTrackId).some(m => m.mute) }),
      item(AudioLines, tr("context.clearSolo"), state.clearAllSolo, { command: "mixer.clearSolo", disabled: !Object.values(mixerByTrackId).some(m => m.solo) }),
    ] : [],
  ];
}

type TrackOptions = {
  selectCopies?: SelectCopies;
  renameBatch?: () => void;
  view?: MenuGroup;
  more?: MenuGroup;
  routing?: () => void;
  inMixer?: boolean;
};

export function trackGroups(ids: TrackId[], options: TrackOptions = {}): MenuGroups {
  const state = useProjectStore.getState();
  const { trackMetaById, projectVersion, recording } = state;
  const id = ids[0];
  const one = ids.length === 1;
  const { name, source } = trackMetaById[id];
  const locked = recording.recording;
  const duplicate = duplicationActions(ids, options.selectCopies);
  const commit = (cmd: Command) => state.executeCommand(cmd, projectVersion ?? undefined);
  const pin = draftAction(ids.map(track_id => ({
    kind: "track", label: trackMetaById[track_id].name, id: track_id, track_id,
  })));
  const remove = async () => {
    const commands: Command[] = ids.map(track_id => ({ type: "delete_track", track_id }));
    const effects = state.dspByTrackId[id]?.length ?? 0;
    if (await confirmAction(() => ({
      title: one ? tr("arrangement.deleteTrack", { name }) : tr("context.multiDelete", { n: ids.length }),
      message: one ? tr("arrangement.deleteHint", {
        name, count: state.clipsByTrackId[id]?.length ?? 0,
        effects: effects ? tr("arrangement.effects", { count: effects }) : "",
      }) : tr("context.deleteHint"),
      confirmLabel: tr("common.delete"), danger: true,
    }))) return commit(one ? commands[0] : { type: "batch", commands });
  };
  return [
    [
      one && { ...renameItem(name, name => commit({ type: "update_track_meta", track_id: id, color: null, name }), locked),
        command: options.inMixer ? undefined : "track.rename" },
      options.renameBatch && item(Pencil, tr("arrangement.batch"), options.renameBatch, { command:"track.batchRename", disabled: locked }),
      colorSubmenu(ids),
    ],
    [
      commandItem(CopyPlus, one ? tr("context.dupTrack") : tr("context.dupMany", { n: ids.length }),
        duplicate, "editor.duplicateSelection"),
      commandItem(Copy, one ? tr("context.dupEmpty") : tr("context.dupManyEmpty", { n: ids.length }),
        duplicate, "track.duplicateEmpty"),
      commandItem(Settings2, tr("context.dupOptions"), duplicate, "track.duplicateOptions"),
    ],
    [
      submenu(SlidersHorizontal, tr("context.mixer"), mixerGroups(ids)),
      one && options.routing && item(AudioWaveform, tr("context.route"), options.routing),
      one && source.type === "external_vst3" && item(Plug, tr("arrangement.editor"), () => state.openVst3Editor(source.instance_id), { command: "track.plugin" }),
      one && source.type === "external_vst3" && item(RefreshCw, tr("arrangement.syncHint"), () => state.syncVst3State(source.instance_id), { disabled: locked }),
      !options.inMixer && item(PanelBottom, tr("context.openMixer"), () => state.openBottomTab("mixer"), { command: "workspace.mixer" }),
    ],
    options.view ?? [],
    [
      ...options.more ?? [],
      item(Pin, tr("context.pin"), () => pin.run(1), { command: options.inMixer ? undefined : "agent.pin" }),
    ],
    [item(Trash2, one ? tr("context.deleteTrack") : tr("context.multiDelete", { n: ids.length }), remove, {
      danger: true, disabled: locked,
    })],
  ];
}
