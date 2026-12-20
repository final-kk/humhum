import { tr } from "../../i18n";
import { action, draftAction, type Actions, type PanelCommands } from "../../shortcuts/commands";
import { atomic, boundsOf, cloneClips, copiedClips, copyClips, type ClipItem } from "../../shortcuts/edits";
import { useProjectStore } from "../../store/projectStore";
import { studio } from "../../store/studioLink";
import { telemetryBus } from "../../store/telemetryBus";
import { newUuid, type BeatRange, type Command } from "../../types/schema";
import type { AgentReference } from "../Agent/agentStore";

export function arrangementScope(state = useProjectStore.getState()) {
  return JSON.stringify([
    state.activeProject?.instance_id,
    state.projectVersion?.session_id,
    state.projectVersion?.branch,
  ]);
}
export function clipActions(opts: {
  selected: Set<string>;
  context?: { trackId: string; beat: number };
  headers: string[];
  range?: BeatRange;
  busy: boolean;
  select: (ids: string[]) => void;
  other: Actions;
  editAudio: (target: { trackId: string; clipId: string }) => void;
  selectRange: (range: BeatRange) => void;
}): PanelCommands {
  const state = useProjectStore.getState();
  const { projectVersion, trackIds, trackMetaById, selectedTrackId, selectClip, executeCommand } = state;
  const scope = arrangementScope(state);
  const trackId = opts.context?.trackId ?? selectedTrackId;
  const track = trackId ? trackMetaById[trackId] : undefined;
  const all = () => trackIds.flatMap((id) => state.clipsByTrackId[id] ?? []);
  const items: ClipItem[] = [];
  if (opts.selected.size)
    for (const trackId of trackIds) {
      for (const id of state.clipsByTrackId[trackId] ?? []) {
        if (opts.selected.has(id) && state.clipById[id]) items.push({ trackId, clip: state.clipById[id] });
      }
    }
  const single = items.length === 1 ? items[0] : undefined;
  const span = boundsOf(items.map((i) => i.clip));
  const range = opts.range ?? span;
  const cursor = opts.context?.beat ?? opts.range?.start_beat ?? state.timelineFocus?.beat;
  const playhead = telemetryBus.getLatest().playhead_beat;
  const needsClip = !items.length && tr("shortcuts.needClip");
  const one = !single && tr("shortcuts.needClip");
  const source = copiedClips(scope, track, trackMetaById);
  const commit = (commands: Command[]) =>
    projectVersion && commands.length ? executeCommand(atomic(commands), projectVersion) : false;
  const remove = async (cut: boolean) => {
    const changed = await commit(
      items.map(({ trackId, clip }) => ({ type: "delete_clip", track_id: trackId, clip_id: clip.id }))
    );
    if (changed && scope === arrangementScope()) {
      if (cut) copyClips(scope, items);
      opts.select([]);
    }
  };
  const insert = async (clips: ClipItem[], at: number) => {
    const copies = cloneClips(clips, at);
    const changed = await commit(
      copies.map(({ trackId, clip }) => ({ type: "add_clip", track_id: trackId, clip }))
    );
    if (changed && scope === arrangementScope()) {
      selectClip(copies[0].trackId, copies[0].clip.id);
      opts.select(copies.map(({ clip }) => clip.id));
    }
  };
  const split = (at: () => number) => {
    const hits = (beat: number) => items.filter(
      ({ clip }) => beat > clip.start_beat && beat < clip.start_beat + clip.duration_beats
    );
    return action(
      () => {
        // Playback may advance while the context menu is open.
        const beat = at();
        return commit(
          hits(beat).map(({ trackId, clip }) => ({
            type: "split_clip",
            track_id: trackId,
            clip_id: clip.id,
            split_beat: beat,
            right_clip_id: newUuid(),
          }))
        );
      },
      needsClip || (!hits(at()).length && tr("shortcuts.splitOutside"))
    );
  };
  const references: AgentReference[] = opts.range
    ? [
        {
          ...opts.range,
          kind: "range",
          id: `${opts.range.start_beat}-${opts.range.end_beat}`,
          label: tr("common.beatRange", { start: opts.range.start_beat, end: opts.range.end_beat }),
        },
      ]
    : items.map(({ trackId, clip }) => ({
        kind: "clip",
        id: clip.id,
        clip_id: clip.id,
        track_id: trackId,
        label: clip.name,
        start_beat: clip.start_beat,
        end_beat: clip.start_beat + clip.duration_beats,
      }));
  if (!items.length || opts.range)
    for (const id of opts.headers) {
      if (trackMetaById[id]) references.push({ kind: "track", id, track_id: id, label: trackMetaById[id].name });
    }
  return {
    panel: "arrangement",
    track: track?.id,
    range,
    busy: opts.busy,
    target: JSON.stringify([
      selectedTrackId,
      opts.headers,
      items.map((i) => i.clip.id),
      range,
      state.timelineFocus?.seq,
    ]),
    actions: {
      ...opts.other,
      "agent.pin": draftAction(references),
      "selection.all": action(() => opts.select(all()), !trackIds.length),
      "selection.invert": action(
        () => opts.select(all().filter((id) => !opts.selected.has(id))),
        !trackIds.length
      ),
      "selection.clip": action(() => opts.selectRange(span!), needsClip),
      "editor.copy": action(() => copyClips(scope, items), needsClip),
      "editor.cut": action(() => remove(true), needsClip),
      "editor.paste": action(() => insert(source, cursor ?? playhead), !source.length && tr("shortcuts.noPaste")),
      "editor.duplicateSelection": action(() => insert(items, span!.end_beat), needsClip),
      "arrangement.delete": action(() => remove(false), needsClip),
      "arrangement.splitAtCursor":
        cursor == null ? action(() => {}, needsClip || tr("shortcuts.needCursor")) : split(() => cursor),
      "arrangement.splitAtPlayhead": split(() => telemetryBus.getLatest().playhead_beat),
      "arrangement.toggleMute": action(
        () =>
          commit(
            items.map(({ trackId, clip }) => ({
              type: "set_clip_muted",
              track_id: trackId,
              clip_id: clip.id,
              muted: !clip.muted,
            }))
          ),
        needsClip
      ),
      "arrangement.open": action(() => {
        if (!single) return;
        const { trackId, clip } = single;
        if (clip.content.type === "audio") opts.editAudio({ trackId, clipId: clip.id });
        else {
          selectClip(trackId, clip.id);
          studio("show", { tab: "piano-roll", detach: false, focus: true });
        }
      }, one),
    },
  };
}
