import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { AudioWaveform, Copy, FolderOpen, Music } from "lucide-react";
import { failure } from "../../i18n/failure";
import { tr } from "../../i18n";
import { isTauriRuntime } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import { copyText, item, type MenuGroup } from "./menuActions";

export function fileActions(path: string): MenuGroup {
  return [
    isTauriRuntime() && /^(?:[A-Za-z]:[\\/]|[\\/])/.test(path)
      && item(FolderOpen, tr("context.showFile"), () => invoke("reveal_storage", { path })),
    item(Copy, tr("context.copyPath"), () => copyText(path)),
  ];
}

export function recentMenu(path: string, load: () => void, disabled = false) {
  return [
    [item(FolderOpen, tr("common.openProject"), load, { disabled })],
    fileActions(path),
  ];
}

export async function chooseMedia(midi: boolean, beat?: number) {
  if (!isTauriRuntime()) return;
  const project = useProjectStore.getState();
  try {
    const paths = await open({
      multiple: true,
      defaultPath: project.settingsSnapshot?.settings.paths.import_directory ?? undefined,
      filters: [{ name: midi ? tr("commands.midi") : tr("common.audio"), extensions: midi ? ["mid", "midi"] : ["wav", "flac"] }],
    });
    if (!paths?.length) return;
    const current = useProjectStore.getState();
    if (current.activeProject?.instance_id !== project.activeProject?.instance_id ||
        current.projectVersion?.branch !== project.projectVersion?.branch ||
        current.projectVersion?.session_id !== project.projectVersion?.session_id ||
        current.projectVersion?.sequence !== project.projectVersion?.sequence) {
      useProjectStore.setState({ errorMessage: tr("context.stale") });
      return;
    }
    await current.importMedia({ paths, start_beat: beat ?? telemetryBus.getLatest().playhead_beat });
  } catch (error) {
    useProjectStore.setState({ errorMessage: failure("errors.import", error) });
  }
}

export function importActions(beat?: number): MenuGroup {
  if (!isTauriRuntime()) return [];
  const locked = { disabled: useProjectStore.getState().recording.recording };
  return [
    item(AudioWaveform, tr("commands.importAudio"), () => chooseMedia(false, beat), { ...locked, command: "file.importAudio" }),
    item(Music, tr("commands.importMidi"), () => chooseMedia(true, beat), { ...locked, command: "file.importMidi" }),
  ];
}
