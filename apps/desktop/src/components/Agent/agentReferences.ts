import { midiToNoteName, type ProjectState } from "../../types/schema.ts";
import type { AgentReference } from "./agentStore.ts";

export function referenceKey(reference: Pick<AgentReference, "kind" | "id" | "clip_id">) {
  const container = reference.kind === "expression" || reference.kind === "note" ? reference.clip_id : undefined;
  return JSON.stringify([reference.kind, container, reference.id]);
}

export function resolveReference(reference: AgentReference, project: ProjectState, branch: string): AgentReference {
  const { kind, id, clip_id: clipId } = reference;
  const live = (change: Partial<AgentReference>): AgentReference => ({ ...reference, ...change, available: true });
  const missing = () => ({ ...reference, available: false });
  if (kind === "branch") return id === branch ? live({}) : missing();
  if (kind === "track") {
    const track = project.tracks.find((entry) => entry.id === id);
    return track ? live({ label: track.name, track_id: track.id, details: { volume_db: track.mixer.volume_db, pan: track.mixer.pan } }) : missing();
  }
  if (kind === "section" || kind === "chord") {
    const section = kind === "section" ? project.global.sections.find((item) => item.id === id) : undefined;
    const chord = kind === "chord" ? project.global.chord_track.find((item) => item.id === id) : undefined;
    const event = section ?? chord;
    return event ? live({ label: section?.name ?? chord?.label ?? reference.label, start_beat: event.start_beat,
      end_beat: event.start_beat + event.duration_beats }) : missing();
  }
  if (kind === "effect") {
    for (const track of project.tracks) {
      const slot = track.dsp_chain.find((item) => item.id === id);
      if (slot) return live({ track_id: track.id, label: slot.kind.type === "external_vst3" ? slot.kind.plugin_name : reference.label,
        details: { ...reference.details, enabled: slot.enabled, effect: slot.kind.type } });
    }
    return missing();
  }
  if (kind === "clip" || kind === "note" || kind === "expression") {
    for (const track of project.tracks) {
      const clip = track.clips.find((item) => item.id === (kind === "clip" ? id : clipId));
      if (!clip) continue;
      const target = { track_id: track.id, clip_id: clip.id };
      if (kind === "clip") return live({ ...target, label: clip.name, start_beat: clip.start_beat,
        end_beat: clip.start_beat + clip.duration_beats, details: { content: clip.content.type,
          ...(clip.content.type === "symbolic" && { note_count: clip.content.notes.length }) } });
      if (clip.content.type !== "symbolic") return missing();
      if (kind === "expression") return live({ ...target, details: { lane: id, point_count: id === "velocity" ? clip.content.notes.length
        : clip.content.expression_lanes.find((lane) => lane.kind === id)?.points.length ?? 0 } });
      const note = clip.content.notes.find((item) => item.id === id);
      if (!note) return missing();
      const start = clip.start_beat + note.start_beat;
      return live({ ...target, label: midiToNoteName(note.pitch), start_beat: start, end_beat: start + note.duration_beats,
        details: { pitch: note.pitch, velocity: note.velocity, articulation: note.articulation } });
    }
    return missing();
  }
  return reference;
}

export function composeReferences(pins: readonly AgentReference[], suppressed: readonly string[], automatic: readonly AgentReference[],
  project: ProjectState | null, branch: string) {
  const references = new Map([...pins, ...automatic].map((reference) => [referenceKey(reference), reference]));
  return [...references].filter(([key]) => !suppressed.includes(key))
    .map(([, reference]) => project ? resolveReference(reference, project, branch) : reference);
}

export function mentionQuery(text: string, caret: number) {
  const match = /(?:^|[\s(（，、：])@([^@\r\n]*)$/.exec(text.slice(0, caret));
  if (!match) return undefined;
  return { start: caret - match[1].length - 1, end: caret, query: match[1].trim().toLowerCase() };
}
