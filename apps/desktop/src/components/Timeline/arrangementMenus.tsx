import {
  AudioLines, AudioWaveform, ClipboardPaste, Copy, CopyPlus, Drum, FolderOpen, History, Info,
  Mic, Music, Palette, Pencil, Piano, Pin, Repeat, Scissors, Sparkles, SquareDashed, SquareSplitHorizontal, Trash2, Volume2, VolumeX, ZoomIn,
} from "lucide-react";
import { tr } from "../../i18n";
import { useProjectStore } from "../../store/projectStore";
import { inspectStep } from "../../store/studioLink";
import { newUuid, type BeatRange, type ChordEvent, type Clip, type Command, type SectionMarker } from "../../types/schema";
import { useAgentStore } from "../Agent/agentStore";
import { colorChoices, colorSubmenu } from "../Studio/TrackColors";
import { commandItem, item, openMenuForm, submenu, type MenuGroup, type MenuGroups } from "../Studio/menuActions";
import { noteTools } from "../Studio/NoteTools";
import { setCycle } from "../Studio/cycle";
import { showMusic } from "../Studio/musicSource";
import { renameItem } from "../Studio/valueMenus";
import type { Actions } from "../../shortcuts/commands";

type Timed = { id: string; start_beat: number; duration_beats: number };
export function extent(object: Timed) {
  return { start_beat: object.start_beat, end_beat: object.start_beat + object.duration_beats };
}

function transaction() {
  const { projectVersion, executeCommand } = useProjectStore.getState();
  return (cmd: Command) => executeCommand(cmd, projectVersion ?? undefined);
}

export { setCycle } from "../Studio/cycle";

type RangeAction = (range: BeatRange) => void;

function spanActions(object: Timed, select: RangeAction, clip = false): MenuGroup {
  const range = extent(object);
  return [
    item(Repeat, tr("arrangement.setLoop"), () => setCycle(range), {
      command: clip ? "transport.locators" : undefined, disabled: useProjectStore.getState().recording.recording,
    }),
    item(SquareDashed, tr(clip ? "context.clipRange" : "context.markerRange"), () => select(range), {
      command: clip ? "selection.clip" : undefined,
    }),
  ];
}

export function editSection(section: SectionMarker, create = false) {
  const commit = transaction();
  openMenuForm({
    title: tr(create ? "arrangement.addSection" : "context.editSection"),
    content: <>
      <label>{tr("context.nameField")}
        <input className="input-box" name="name" defaultValue={section.name} data-initial-focus required onFocus={e => e.target.select()}/>
      </label>
      <label>{tr("arrangement.start")}
        <input className="input-box" type="number" min="0" step="any" required name="start" defaultValue={section.start_beat}/>
      </label>
      <label>{tr("arrangement.duration")}
        <input className="input-box" type="number" min="0.000001" step="any" required name="duration" defaultValue={section.duration_beats}/>
      </label>
    </>,
    submit: data => commit({ type: "upsert_section", section: {
      ...section, name: String(data.get("name")).trim() || section.name,
      start_beat: Number(data.get("start")), duration_beats: Number(data.get("duration")),
    } }),
  });
}

export function markerGroups(marker: SectionMarker | ChordEvent, select: RangeAction, edit: () => void): MenuGroups {
  const disabled = useProjectStore.getState().recording.recording;
  const commit = transaction();
  const section = "name" in marker;
  return [
    [
      item(Pencil, tr(section ? "context.editSection" : "context.editChord"), edit, { disabled }),
      section && submenu(Palette, tr("context.markerColor"), colorChoices(marker.color,
        color => commit({ type: "upsert_section", section: { ...marker, color } })), { disabled }),
      item(CopyPlus, tr("arrangement.duplicate"), () => {
        const copy = { id: newUuid(), start_beat: marker.start_beat + marker.duration_beats };
        return commit(section ? { type: "upsert_section", section: { ...marker, ...copy } }
          : { type: "upsert_chord", chord: { ...marker, ...copy } });
      }, { disabled }),
    ],
    spanActions(marker, select),
    [item(Pin, tr("context.pin"), () => useAgentStore.getState().pinReference({
      kind: section ? "section" : "chord", label: section ? marker.name : marker.label, id: marker.id, ...extent(marker),
    }))],
    [item(Trash2, tr(section ? "context.sectionRemove" : "context.chordRemove"), () => commit(section
      ? { type: "delete_section", section_id: marker.id } : { type: "delete_chord", chord_id: marker.id }), { disabled, danger: true })],
  ];
}

export function pasteClip(commands: Actions) {
  return commandItem(ClipboardPaste, tr("context.pasteClip"), commands, "editor.paste", {
    disabled: useProjectStore.getState().recording.recording,
  });
}

export function clipGroups(track_id: string, clip: Clip, options: {
  commands: Actions; generate: boolean; select: RangeAction; fit: () => void; pool: () => void;
}): MenuGroups {
  const { commands } = options;
  const { selectClip, openCreationTool, recording } = useProjectStore.getState();
  const commit = transaction();
  const disabled = recording.recording;
  const clip_id = clip.id;
  const generation = clip.content.type === "audio" ? clip.content.generation : undefined;
  const openTool = (tool: "drum" | "warp" | "humming") => { selectClip(track_id, clip_id); openCreationTool(tool); };
  const audio = clip.content.type === "audio";
  return [
    [
      commandItem(audio ? AudioWaveform : Piano, tr(audio ? "arrangement.editAudio" : "context.openPiano"),
        commands, "arrangement.open", { disabled: audio && disabled }),
      audio ? submenu(AudioLines, tr("context.clipTools"), [
        [
          item(AudioLines, tr("arrangement.warp"), () => openTool("warp"), { command: "workspace.warp" }),
          item(Mic, tr("arrangement.transcribe"), () => openTool("humming"), { command: "workspace.humming" }),
          item(FolderOpen, tr("context.openPool"), options.pool),
        ],
        [
          options.generate && item(Sparkles, tr("arrangement.generateFrom"), () => showMusic({ action: "reference", clipId: clip_id })),
          options.generate && !!generation?.continuation_id && item(Music, tr("arrangement.continue"), () => showMusic({ action: "continue", clipId: clip_id, generation })),
          options.generate && !!generation && item(Info, tr("arrangement.generationInfo"), () => showMusic({ action: "info", clipId: clip_id, generation })),
        ],
      ]) : item(Drum, tr("arrangement.openDrums"), () => openTool("drum"), { command: "workspace.drum" }),
      renameItem(clip.name, name => commit({ type: "rename_clip", track_id, clip_id, name }), disabled),
      colorSubmenu([track_id]),
    ],
    [
      commandItem(Scissors, tr("context.cut"), commands, "editor.cut", { disabled }),
      commandItem(Copy, tr("context.copyClip"), commands, "editor.copy"),
      commandItem(CopyPlus, tr("arrangement.duplicate"), commands, "editor.duplicateSelection", { disabled }),
      commandItem(SquareSplitHorizontal, tr("context.splitHere"), commands, "arrangement.splitAtCursor", { disabled }),
      commandItem(SquareSplitHorizontal, tr("shortcuts.splitPlayhead"), commands, "arrangement.splitAtPlayhead", { disabled }),
      commandItem(clip.muted ? Volume2 : VolumeX, tr(clip.muted ? "arrangement.unmute" : "arrangement.clipMute"),
        commands, "arrangement.toggleMute", { disabled }),
    ],
    clip.content.type === "symbolic"
      ? noteTools({ track_id, clip_id, clipStart: clip.start_beat, notes: clip.content.notes }) : [],
    [...spanActions(clip, options.select, true), item(ZoomIn, tr("context.fitClip"), options.fit, { command: "navigation.fit" })],
    [
      commandItem(Pin, tr("context.pin"), commands, "agent.pin"),
      item(History, tr("arrangement.activity"), () => inspectStep({ clip: clip_id, changes: true })),
    ],
    [commandItem(Trash2, tr("common.deleteClip"), commands, "arrangement.delete", { disabled, danger: true })],
  ];
}
