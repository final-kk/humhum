import test from "node:test";
import assert from "node:assert/strict";
import { availableLanes, takeScopes } from "./vocalLanes.ts";
import type { VocalVoiceInfo, VocalCapabilities } from "../../types/schema.ts";
test("missing, frozen and single color models do not offer unavailable tuning lanes", () => {
  const c = { speakers: [], pitch: false, pitch_retake: false, variance_retake: true } as unknown as VocalCapabilities;
  const voice = { parameters: ["gain_db", "pitch_expression", "speaker_mix", "pitch_cents"] } as VocalVoiceInfo;
  assert.deepEqual(availableLanes(voice), []);
  voice.capabilities = c;
  assert.deepEqual(availableLanes(voice), ["gain_db", "pitch_cents"]);
  assert.deepEqual(takeScopes(c, {}), ["variance"]);
  c.speakers = ["A", "B"];
  c.pitch = true;
  c.pitch_retake = true;
  assert.deepEqual(availableLanes(voice, { score_pitch: true }), ["gain_db", "speaker_mix", "pitch_cents"]);
  assert.deepEqual(takeScopes(c, { manual_variance: true }), ["pitch"]);
  assert.deepEqual(takeScopes(c, { manual_variance: true, score_pitch: true }), []);
});
