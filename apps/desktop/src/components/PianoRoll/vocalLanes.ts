import type { VocalVoiceInfo, VocalSetup, VocalTake, VocalCapabilities } from "../../types/schema.ts";

export function availableLanes(voice: VocalVoiceInfo, setup?: VocalSetup) {
  const c = voice.capabilities;
  if (!c) return [];
  return voice.parameters.filter((p) => {
    if (p === "speaker_mix") return c.speakers.length > 1;
    if (p === "pitch_expression") return c.pitch && !setup?.score_pitch;
    return true;
  });
}
export function takeScopes(c: VocalCapabilities, setup: VocalSetup) {
  const out: VocalTake["scope"][] = [];
  if (c.pitch_retake && !setup.score_pitch) out.push("pitch");
  if (c.variance_retake && !setup.manual_variance) out.push("variance");
  if (out.length === 2) out.push("both");
  return out;
}
