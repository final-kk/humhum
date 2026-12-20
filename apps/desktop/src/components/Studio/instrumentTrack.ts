import { tr } from "../../i18n/index.ts";
import { newUuid, PRESET_DEFAULTS, PRESET_LABELS, type Command, type NativeSynthPreset } from "../../types/schema";

export function addNativeTrack(preset: NativeSynthPreset, trackNumber: number): Command {
  const trackId = newUuid();
  return {
    type: "batch",
    commands: [
      {
        type: "add_track",
        track_id: trackId,
        name: `${PRESET_LABELS[preset]} ${trackNumber}`,
        color: null,
        kind: "instrument",
        source: { type: "native_synth", ...PRESET_DEFAULTS[preset] },
        profile_id: preset === "warm_pad" || preset === "jazz_brass" ? "native_strings_demo" : "native_keys",
      },
      {
        type: "add_clip",
        track_id: trackId,
        clip: {
          id: newUuid(),
          name: tr("arrangement.clip"),
          start_beat: 0,
          duration_beats: 4,
          content: { type: "symbolic", notes: [], expression_lanes: [] },
        },
      },
    ],
  };
}
