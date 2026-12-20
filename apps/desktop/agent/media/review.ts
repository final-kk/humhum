import type { Row, Invoke } from "../runtime/receipts/data.ts";

export function summary(telemetry: Row) {
  const { spectrumBands, waveformPeaks, trackMetrics = [], maskingHotspots = [], ...master } = telemetry;
  const masking = [...maskingHotspots].sort((a, b) => b.severity - a.severity).slice(0, 3);
  const tracks = trackMetrics.map((m: Row) => ({
    id: m.trackId,
    name: m.trackName,
    peakDbfs: m.peakDbfs,
    rmsDbfs: m.rmsDbfs,
    integratedLufs: m.integratedLufs,
    dominantFreqHz: m.dominantFreqHz,
  }));
  return { master, masking, tracks };
}

export async function compare(invoke: Invoke, args: Row) {
  const range = { start_beat: args.start_beat, end_beat: args.end_beat };
  if (!args.variants?.length) throw Error("Provide at least one edit variant");
  let baseline: Row | undefined;
  let before: ReturnType<typeof summary> | undefined;
  const variants = [];
  for (const variant of args.variants) {
    const result = await invoke("apply_project_edits", {
      summary: variant.name,
      steps: variant.steps,
      preview: true,
      audition_range: range,
    });
    if (!result.telemetry) throw Error("Host lacks preview rendering");
    if (!result.referenceTelemetry) throw Error("Host lacks reference rendering");
    baseline ??= result.version;
    before ??= summary(result.referenceTelemetry);
    if (result.version.sequence !== baseline!.sequence || result.version.sessionId !== baseline!.sessionId)
      throw Error("Baseline changed during A/B measurement");
    const after = summary(result.telemetry);
    variants.push({
      name: variant.name,
      tempoChanged: result.tempoChanged,
      deltaLufs: after.master.integratedLufs - before.master.integratedLufs,
      deltaPeakDb: after.master.peakDbfs - before.master.peakDbfs,
      ...after,
    });
  }
  return { before, variants };
}

// Keep only the final source on each track. A worker probe measures the isolated
// instrument and must not trigger a second full-project bounce.
export class SourceChecks {
  private tracks = new Map<string, Row | undefined>();
  set(id: string, receipt?: Row) {
    this.tracks.set(id, receipt);
  }
  remove(id: string) {
    this.tracks.delete(id);
  }
  get size() {
    return this.tracks.size;
  }
  async results(measure: (ids: string[]) => Promise<Row[]>) {
    const pending = [...this.tracks].filter(([, result]) => !result).map(([id]) => id);
    const measured = pending.length ? await measure(pending) : [];
    return [...this.tracks].map(([id, receipt]) => {
      if (!receipt) return measured.find((r) => r.id === id);
      return {
        id,
        scope: "instrument",
        attempts: receipt.attempts,
        pitches: receipt.pitches,
        velocity: receipt.velocity,
        peakDbfs: receipt.peak_dbfs,
        onsetMs: receipt.onset_ms,
        windowMs: receipt.window_ms,
        status:
          receipt.status === "measured"
            ? "signal"
            : receipt.status === "no_signal"
              ? "quiet"
              : ["inconclusive", "not_ready"].includes(receipt.status)
                ? receipt.status
                : "unmeasured",
        error: receipt.error,
      };
    });
  }
}

export async function probe(invoke: Invoke, targets: string[]) {
  const results: Row[] = [];
  for (const id of targets) {
    try {
      const reply = await invoke("probe_instrument", {
        track_id: id,
        pitches: [36, 60, 72],
        velocities: [96],
      });
      const rows = reply.responses as Row[];
      results.push({
        id,
        scope: "instrument",
        cached: reply.cached,
        responses: rows,
        status: rows.some((r) => r.status === "signal")
          ? "signal"
          : rows.every((r) => r.status === "quiet")
            ? "quiet"
            : "inconclusive",
      });
    } catch (e) {
      results.push({ id, status: "unmeasured", error: String(e) });
    }
  }
  return results;
}
