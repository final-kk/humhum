import type { Row } from "../runtime/receipts/data.ts";

type Card = {
  sound_key: string;
  instrument_id?: string;
  revision: number;
  channel: number;
  controls: number[][];
  duration_ms: number;
  gap_ms: number;
  tests: { midi_velocity: number; signal: string; quiet: string; inconclusive: string }[];
  articulation: "unknown";
  drum_map: "unknown";
  role: "unknown";
  keyswitches: "unknown";
  controller_mapping: "unknown";
};
export type SoundBook = { sounds?: Card[] };
function ranges(notes: number[]) {
  const result: string[] = [];
  const sorted = [...new Set(notes)].sort((a, b) => a - b);
  for (let i = 0; i < sorted.length; i++) {
    const start = sorted[i];
    while (sorted[i + 1] === sorted[i] + 1) i++;
    result.push(start === sorted[i] ? String(start) : start + "-" + sorted[i]);
  }
  return result.join(",");
}

// Group only observed pairs. A positive attack does not establish a drum map,
// melodic transposition, keyswitch, or controller function.
export function soundEvidence(book: SoundBook, tool: string, out: Row) {
  if (
    ["load_instruments", "set_track_source", "call_adapter_capability", "apply_project_edits"].includes(tool)
  ) {
    const rows = out.instruments ?? out.steps;
    for (const row of Array.isArray(rows) ? rows : [out]) {
      const probe = row?.probe;
      if (probe?.status === "unavailable" && /is still initializing after/.test(probe.error))
        probe.status = "not_ready";
    }
  }
  if (tool === "probe_instrument" && out.sound_key && Array.isArray(out.responses)) {
    const { sound_key, instrument_id, channel, controls, duration_ms, gap_ms } = out;
    const tests = [...new Set<number>(out.responses.map((r: Row) => r.velocity))].map((midi_velocity) => {
      const pitches = (status: string) =>
        ranges(
          out.responses
            .filter((r: Row) => r.velocity === midi_velocity && r.status === status)
            .map((r: Row) => r.pitch),
        );
      return {
        midi_velocity,
        signal: pitches("signal"),
        quiet: pitches("quiet"),
        inconclusive: pitches("inconclusive"),
      };
    });
    const card: Card = {
      sound_key,
      instrument_id,
      channel,
      controls,
      duration_ms,
      gap_ms,
      tests,
      revision: out.version.revision,
      articulation: "unknown",
      drum_map: "unknown",
      role: "unknown",
      keyswitches: "unknown",
      controller_mapping: "unknown",
    };
    const previous = book.sounds ?? [];
    const entry = JSON.stringify(card);
    book.sounds = [...previous.filter((c) => JSON.stringify(c) !== entry).slice(-63), card];
    out.capability = card;
  }
  if (tool === "search_instruments" && book.sounds && Array.isArray(out.instruments)) {
    for (const hit of out.instruments) {
      const history = book.sounds.filter((s) => s.instrument_id && s.instrument_id === hit.id).slice(-2);
      if (history.length) hit.previous_tests = history;
    }
  }
}
