import { tr } from "../../i18n/index.ts";
import type { AgentReference } from "./agentStore.ts";

function arrangementStarter(references: readonly AgentReference[]) {
  const available = references.filter((ref) => ref.available !== false);
  const range = available.find((ref) => ref.kind === "range");
  if (range) return {
    id: "range",
    label: tr("agent.starterRange"),
    prompt: tr("agent.starterRangePrompt", { range: range.label }),
  } as const;
  const clip = available.find((ref) => ref.kind === "clip");
  if (clip) return {
    id: "clip",
    label: tr("agent.starterClip"),
    prompt: tr("agent.starterClipPrompt", { clip: clip.label }),
  } as const;
  const track = available.find((ref) => ref.kind === "track");
  if (track) return {
    id: "track",
    label: tr("agent.starterTrack", { track: track.label }),
    prompt: tr("agent.starterTrackPrompt", { track: track.label }),
  } as const;
  return { id: "layers", label: tr("agent.starterLayers"), prompt: tr("agent.starterLayersPrompt") } as const;
}

export function starterPrompts(empty: boolean, references: readonly AgentReference[]) {
  if (empty) return [
    { id: "song", label: tr("agent.starterSong"), prompt: tr("agent.starterSongPrompt") },
    { id: "melody", label: tr("agent.starterMelody"), prompt: tr("agent.starterMelodyPrompt") },
    { id: "chords", label: tr("agent.starterChords"), prompt: tr("agent.starterChordsPrompt") },
    { id: "drums", label: tr("agent.starterDrums"), prompt: tr("agent.starterDrumsPrompt") },
  ] as const;
  return [
    { id: "structure", label: tr("agent.starterStructure"), prompt: tr("agent.starterStructurePrompt") },
    arrangementStarter(references),
    { id: "masking", label: tr("agent.starterMasking"), prompt: tr("agent.starterMaskingPrompt") },
    { id: "mix", label: tr("agent.starterMix"), prompt: tr("agent.starterMixPrompt") },
  ] as const;
}

export function appendStarter(draft: string, prompt: string) {
  return draft && !draft.endsWith("\n") ? `${draft}\n${prompt}` : draft + prompt;
}
