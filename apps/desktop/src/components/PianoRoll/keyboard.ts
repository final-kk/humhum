import { tr } from "../../i18n";
import { action, draftAction, type Actions, type PanelCommands } from "../../shortcuts/commands";
import {
  addBeats,
  canPlaceNotes,
  cloneNotes,
  copiedNotes,
  copyNotes,
  patchNotes,
  transformNotes,
  boundsOf,
  type NoteGrid,
} from "../../shortcuts/edits";
import { commandIds, definitions } from "../../shortcuts/keymap";
import { useProjectStore } from "../../store/projectStore";
import { midiToNoteName, type SemanticNote } from "../../types/schema";

export function noteScope() {
  const { activeProject, projectVersion: v } = useProjectStore.getState();
  return JSON.stringify([activeProject?.instance_id, v?.session_id, v?.branch]);
}

export function noteActions(opts: {
  trackId: string;
  clipId: string;
  clipStart: number;
  notes: SemanticNote[];
  selected: SemanticNote[];
  grid: NoteGrid;
  cursor: number;
  preview: (notes: SemanticNote[]) => void;
  select: (notes: SemanticNote[]) => void;
  busy: boolean;
  other: Actions;
}): PanelCommands {
  const { trackId, clipId, clipStart, notes, selected, grid, cursor, select } = opts;
  const { projectVersion, executeCommand } = useProjectStore.getState();
  const scope = noteScope();
  const ids = selected.map((n) => n.id);
  const selectedIds = new Set(ids);
  const span = boundsOf(selected);
  const range = span && {
    start_beat: addBeats(clipStart, span.start_beat),
    end_beat: addBeats(clipStart, span.end_beat),
  };
  const missing = !selected.length && tr("shortcuts.needNotes");
  const source = copiedNotes(scope);
  const current = () => {
    const state = useProjectStore.getState();
    return scope === noteScope() && state.selectedTrackId === trackId && state.selectedClipId === clipId;
  };
  const target = { track_id: trackId, clip_id: clipId };
  const erase = async (cut: boolean) => {
    if (!projectVersion || !ids.length) return;
    if (await executeCommand({ type: "delete_notes", ...target, note_ids: ids }, projectVersion)) {
      if (cut && scope === noteScope()) copyNotes(scope, selected);
      if (current()) select([]);
    }
  };
  const insert = async (items: SemanticNote[], at: number) => {
    if (!projectVersion || !canPlaceNotes(items, at, grid.bounds)) return;
    const copies = cloneNotes(items, at);
    if ((await executeCommand({ type: "upsert_notes", ...target, notes: copies }, projectVersion)) && current())
      select(copies);
  };
  const transform = (steps: string[]) => {
    const calculate = (times: number) => transformNotes(selected, steps, grid, times);
    return action(
      (times) => {
        const patch = patchNotes(trackId, clipId, selected, calculate(times));
        if (patch && projectVersion) return executeCommand(patch, projectVersion);
      },
      missing,
      (count) => opts.preview(count ? calculate(count) : [])
    );
  };
  const actions: Actions = {
    "selection.all": action(() => select(notes), !notes.length),
    "selection.invert": action(() => select(notes.filter((n) => !selectedIds.has(n.id))), !notes.length),
    "selection.samePitch": action(() => select(notes.filter((n) => n.pitch === selected[0]?.pitch)), missing),
    "editor.copy": action(() => copyNotes(scope, selected), missing),
    "editor.cut": action(() => erase(true), missing),
    "piano.delete": action(() => erase(false), missing),
    "editor.paste": action(
      () => insert(source, cursor),
      !canPlaceNotes(source, cursor, grid.bounds) && tr("shortcuts.noPaste")
    ),
    "editor.duplicateSelection": action(
      () => insert(selected, span!.end_beat),
      missing || (!canPlaceNotes(selected, span!.end_beat, grid.bounds) && tr("shortcuts.noRoom"))
    ),
  };
  actions["agent.pin"] = draftAction(
    !range ? [] : selected.length === 1
      ? [{ ...target, ...range, kind: "note", id: selected[0].id, label: midiToNoteName(selected[0].pitch) }]
      : [{ ...target, ...range, kind: "range", id: String(range.start_beat) + "-" + range.end_beat,
        label: tr("common.beatRange", { start: range.start_beat, end: range.end_beat }) }]
  );
  for (const id of commandIds) if (definitions[id].macro) actions[id] = transform([id]);
  return {
    panel: "piano",
    target: JSON.stringify([trackId, clipId, ids, cursor, grid.step]),
    range,
    busy: opts.busy,
    actions: { ...actions, ...opts.other },
    macro: (m) => transform(m.commands),
  };
}
