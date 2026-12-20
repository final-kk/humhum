import {
  ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ChevronsDown, ChevronsUp, ClipboardPaste, Copy, CopyPlus, Grid2X2,
  Minus, MoveHorizontal, Music2, Piano, Pin, Plus, Repeat, Scissors, Shuffle, Sliders, SquareSplitHorizontal, Trash2, Volume2,
} from "lucide-react";
import { tr } from "../../i18n";
import { useProjectStore } from "../../store/projectStore";
import { midiToNoteName, type SemanticNote } from "../../types/schema";
import { noteTools } from "../Studio/NoteTools";
import { setCycle } from "../Studio/cycle";
import { commandItem, item, openMenuForm, submenu, type MenuAction, type MenuGroups } from "../Studio/menuActions";
import { numberField } from "../Studio/valueMenus";

import type { Actions } from "../../shortcuts/commands";
import { boundsOf } from "../../shortcuts/edits";

export function pasteNotes(commands: Actions) {
  return commandItem(ClipboardPaste, tr("context.pasteNotes"), commands, "editor.paste", {
    disabled: useProjectStore.getState().recording.recording,
  });
}

export function velocityAction(notes: SemanticNote[], patch: (notes: SemanticNote[]) => void) {
  return item(Sliders, tr("context.velocity"), () => openMenuForm({
    title: tr("common.velocity"),
    content: numberField({ min: 0, max: 1, value: notes[0].velocity, label: tr("common.velocity") + " (0 – 1)" }),
    submit: data => patch(notes.map(n => ({ ...n, velocity: Number(data.get("value")) }))),
  }), { disabled: useProjectStore.getState().recording.recording || !notes.length });
}

export function velocitySteps(commands: Actions) {
  const disabled = useProjectStore.getState().recording.recording;
  return [
    commandItem(ArrowUp, tr("shortcuts.velocityUp"), commands, "piano.velocityUp", { disabled }),
    commandItem(ArrowDown, tr("shortcuts.velocityDown"), commands, "piano.velocityDown", { disabled }),
  ];
}

export function noteGroups(hit: SemanticNote, notes: SemanticNote[], actions: {
  trackId: string; clipId: string; clipStart: number;
  minPitch: number; maxPitch: number; splitBeat: number;
  commands: Actions; patch(notes: SemanticNote[]): void; split(): void;
  audition(): void; pitchAll(): void; articulations?: MenuAction;
}): MenuGroups {
  const locked = useProjectStore.getState().recording.recording;
  const { clipStart, splitBeat, patch, commands } = actions;
  const { start_beat: start, end_beat: end } = boundsOf(notes)!;
  const transpose = (n: number) => {
    const icon = n === 1 ? ArrowUp : n === -1 ? ArrowDown : n > 1 ? ChevronsUp : ChevronsDown;
    const label = n === 1 ? tr("context.upOne") : n === -1 ? tr("context.downOne")
      : n === 12 ? tr("context.upOctave") : tr("context.downOctave");
    const id = n === 1 ? "piano.up" : n === -1 ? "piano.down" : n === 12 ? "piano.octaveUp" : "piano.octaveDown";
    return commandItem(icon, label, commands, id, {
      disabled: notes.some(note => note.pitch + n < actions.minPitch || note.pitch + n > actions.maxPitch),
    });
  };
  return [
    [
      item(Volume2, tr("context.auditionNote") + " · " + midiToNoteName(hit.pitch), actions.audition, {
        command: notes[0].id === hit.id ? "piano.audition" : undefined,
      }),
      item(Piano, tr("context.pitchAll"), actions.pitchAll, {
        command: notes[0].pitch === hit.pitch ? "selection.samePitch" : undefined,
      }),
      item(Repeat, tr("context.loopNotes"), () => setCycle({ start_beat: start + clipStart, end_beat: end + clipStart }),
        { command: "transport.locators", disabled: locked }),
    ],
    [
      commandItem(Scissors, tr("context.cut"), commands, "editor.cut", { disabled: locked }),
      commandItem(Copy, tr("context.copyNotes"), commands, "editor.copy"),
      commandItem(CopyPlus, tr("shortcuts.duplicate"), commands, "editor.duplicateSelection", { disabled: locked }),
      notes.length === 1 && item(SquareSplitHorizontal, tr("context.splitHere"), actions.split, {
        disabled: locked || splitBeat - hit.start_beat <= 0.01 || hit.start_beat + hit.duration_beats - splitBeat <= 0.01,
      }),
      submenu(Music2, tr("context.transpose"), [[transpose(1), transpose(-1)], [transpose(12), transpose(-12)]], { disabled: locked }),
      submenu(MoveHorizontal, tr("context.noteAdjust"), [
        [
          commandItem(ArrowLeft, tr("context.moveLeft"), commands, "piano.left"),
          commandItem(ArrowRight, tr("context.moveRight"), commands, "piano.right"),
          commandItem(ArrowLeft, tr("shortcuts.fineLeft"), commands, "piano.fineLeft"),
          commandItem(ArrowRight, tr("shortcuts.fineRight"), commands, "piano.fineRight"),
        ],
        [
          commandItem(Minus, tr("shortcuts.shorten"), commands, "piano.shorten"),
          commandItem(Plus, tr("shortcuts.lengthen"), commands, "piano.lengthen"),
        ],
        velocitySteps(commands),
      ], { disabled: locked }),
      commandItem(Grid2X2, tr("piano.quantize"), commands, "piano.quantize", { disabled: locked }),
      commandItem(Sliders, tr("shortcuts.grid"), commands, "piano.grid"),
      commandItem(Shuffle, tr("piano.humanize"), commands, "piano.humanize", { disabled: locked }),
    ],
    [velocityAction(notes, patch), actions.articulations],
    noteTools({ track_id: actions.trackId, clip_id: actions.clipId, clipStart, notes }),
    [commandItem(Pin, tr("context.pin"), commands, "agent.pin")],
    [commandItem(Trash2, tr("piano.delete"), commands, "piano.delete", { danger: true, disabled: locked })],
  ];
}
