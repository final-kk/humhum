import { executionFailure } from "../runtime/recovery/outcome.ts";
import type { ProjectVersion, Snapshot } from "../protocol.ts";
import type { Hearing, ListenInput } from "./listen.ts";
import type { Row } from "../runtime/receipts/data.ts";

type Span = [number, number];
type Observation = {
  question?:string;transcription?:boolean;
  receipt: string;
  startSeconds: number;
  endSeconds: number;
  review?: "open" | "resolved" | "bypassed";
  note?: string;
};
type Measurement = {
  version: ProjectVersion;
  project: string;
  receipt: string;
  asset?: string;
  stems?: string[];
  range?: { start_beat: number; end_beat: number };
  seconds: number;
  exact: boolean;
  coverage?: {
    start_sample: number;
    end_sample: number;
    project_end_sample: number;
    content_complete: boolean;
    tail_complete: boolean;
    aligned: boolean;
    latency_samples: number;
    output_samples: number;
  };
  sampleRate: number;
  observations?: Observation[];
  skipped: number;
  integratedLufs?: number;
  truePeakDbtp?: number;
  heard: Span[];
  failed: Span[];
};
export type Verification = {
  measurements: Measurement[];
  candidates?: Record<string,{group:string;version:ProjectVersion;project:string;index:number}>;
  excerpts?: (Observation & {source:"candidate"|"stem"|"live"|"unbound";group?:string;alternative?:number;asset:string;project:string;version:ProjectVersion;range?:Hearing["range"]})[];
  delivery?: {
    project: string;
    version: ProjectVersion;
    receipt: string;
    whole: boolean;
    skipped: number;
    seconds: number;
  };
  vocalSnapshot?: { project: string; version: ProjectVersion; receipt: string; complete: boolean };
  vocal: Record<
    string,
    { project: string; version: ProjectVersion; ready: number; pending: number; failed: number }
  >;
};

export function sameHead(a: ProjectVersion, b: ProjectVersion) {
  if (a.branch !== b.branch) return false;
  if (a.head_commit || b.head_commit) return !!a.head_commit && a.head_commit === b.head_commit;
  return a.session_id === b.session_id && a.sequence === b.sequence && a.revision === b.revision;
}

function union(spans: Span[]): Span[] {
  const result: Span[] = [];
  for (const [start, end] of spans.sort((a, b) => a[0] - b[0])) {
    const last = result.at(-1);
    if (last && start <= last[1]) last[1] = Math.max(last[1], end);
    else result.push([start, end]);
  }
  return result;
}
export function observe(
  state: Verification,
  snapshot: Snapshot,
  tool: string,
  args: Row,
  out: Row,
  receipt: string,
) {
  if (!out || executionFailure(out) || out.changed === true) return;
  const version = out.version ?? out.committed_version;
  const project = snapshot.project_id;
  if(tool==="create_note_candidates" && out.base && out.candidate_id && Array.isArray(out.entries)){
    const files=state.candidates??={};
    for(const [index,e] of out.entries.entries()){
      if(typeof e.audio_id==="string") files[e.audio_id]={project,version:out.base,group:out.candidate_id,index};
    }
    for(const key of Object.keys(files).slice(0,-128))delete files[key];
  }
  if (tool === "vocal_status" && version && Array.isArray(out.clips)) {
    state.vocal = {};
    for (const c of out.clips) state.vocal[c.clip_id] = { project, version, ...c.summary };
    state.vocalSnapshot = { project, version, receipt, complete: out.complete };
  }
  if (tool === "render_vocal" && out.render_summary && args.clip_id && version) {
    state.vocalSnapshot = undefined;
    const { ready, pending, failed } = out.render_summary;
    state.vocal[args.clip_id] = { project, version, ready, pending, failed };
  }
  if (tool === "export_audio" && out.path && version && out.telemetry) {
    state.delivery = {
      project,
      version,
      receipt,
      whole: !args.range,
      skipped: out.telemetry.skipped_plugins?.length ?? 0,
      seconds: out.telemetry.duration_sec,
    };
    return;
  }
  if (tool !== "render_and_analyze" || !out.telemetry || !version) return;
  const t = out.telemetry;
  const seconds = out.audio_render?.seconds ?? t.duration_sec;
  if (!Number.isFinite(seconds) || seconds <= 0) return;
  const range = out.audio_render?.range ?? out.range;
  if (!range && (args.bars || args.start_beat != null || args.end_beat != null)) return;
  state.measurements.push({
    project,
    version,
    receipt,
    seconds,
    range,
    asset: out.audio_render?.id,
    stems: out.audio_render?.stems?.map((s: Row) => s.id),
    exact: args.exact === true,
    sampleRate: t.sample_rate,
    coverage: out.analysis?.coverage,
    skipped: t.skipped_plugins?.length ?? 0,
    integratedLufs: t.integrated_lufs,
    truePeakDbtp: t.true_peak_dbtp,
    heard: [],
    failed: [],
  });
  if (state.measurements.length > 64) state.measurements.shift();
}
// Only host-recorded sample bounds may establish the real song boundary.
// Unknown assets (uploads and isolated stems) never inherit master metadata.
export function listeningContext(state: Verification, input: ListenInput): ListenInput {
  return {
    ...input,
    samples: input.samples.map((sample) => {
      const m = sample.id && [...state.measurements].reverse().find((x) => x.asset === sample.id);
      if (!m || !m.coverage || !m.sampleRate || sample.start == null || sample.end == null) return sample;
      const c = m.coverage;
      const fromSample = Math.round(sample.start * m.sampleRate),
        toSample = Math.round(sample.end * m.sampleRate);
      const songStart = c.start_sample === 0 && fromSample === 0;
      const songEnd = c.tail_complete && toSample >= c.output_samples;
      const origin = (c.start_sample - (c.aligned ? 0 : c.latency_samples)) / m.sampleRate;
      return {
        ...sample,
        boundary: {
          isSongStart: songStart,
          isSongEnd: songEnd,
          projectStartSeconds: Math.max(0, origin + sample.start),
          projectEndSeconds: Math.max(0, origin + sample.end),
          projectDurationSeconds: c.project_end_sample / m.sampleRate,
        },
      };
    }),
  };
}
export function registerHearing(state: Verification, windows: Hearing[], receipt?: string, snapshot?: Snapshot) {
  for (const w of windows) {
    if (w.status === "queued") continue;
    if (!w.id || w.start == null || w.end == null) continue;
    const m = [...state.measurements].reverse().find((x) => x.asset === w.id);
    if (!m) {
      // A local audition is reviewable, but cannot certify coverage of a captured master.
      if (receipt && snapshot && w.status !== "failed" && w.start < w.end) {
        const source = [...state.measurements].reverse().find(x=>x.stems?.includes(w.id!));
        const candidate=state.candidates?.[w.id];
        (state.excerpts ??= []).push({receipt,question:w.question,transcription:w.transcription, asset:w.id, startSeconds:w.start,endSeconds:w.end,range:w.range,
          source:w.liveProject?"live":source?"stem":candidate?"candidate":"unbound",group:candidate?.group,alternative:candidate?.index,
          project:source?.project ?? candidate?.project ?? snapshot.project_id, version:source?.version ?? candidate?.version ?? snapshot.version});
        if(state.excerpts.length>256)state.excerpts.shift();
      }
      continue;
    }
    const from = Math.max(0, w.start),
      to = Math.min(m.seconds, w.end);
    if (!(to > from)) continue;
    const field = w.status === "failed" ? "failed" : "heard";
    if (receipt && field === "heard")
      (m.observations ??= []).push({ receipt,question:w.question,transcription:w.transcription, startSeconds: from, endSeconds: to });
    m[field] = union([...m[field], [from, to]]);
  }
}

export function reviewHearing(
  state: Verification,
  snapshot: Snapshot,
  receipt: string,
  status: string,
  value: string,
) {
  if (!["open", "resolved", "bypassed"].includes(status) || typeof value !== "string" || !value.trim())
    throw Error("Review a listening receipt with status open, resolved or bypassed and evidence in value");
  const projectReceipts=new Set([
    ...state.measurements.filter(m=>m.project===snapshot.project_id&&m.version.branch===snapshot.version.branch&&m.asset===receipt).flatMap(m=>m.observations??[]),
    ...(state.excerpts??[]).filter(e=>e.asset===receipt&&e.project===snapshot.project_id&&e.version.branch===snapshot.version.branch),
  ].map(o=>o.receipt));
  if(projectReceipts.size>1)throw Error("Several hearings used this audio. Choose a listening receipt: "+[...projectReceipts].join(", "));
  if(projectReceipts.size===1)receipt=[...projectReceipts][0];
  const matches = state.measurements
    .filter((m) => m.project === snapshot.project_id && m.version.branch === snapshot.version.branch)
    .flatMap((m) => m.observations ?? [])
    .filter((o) => o.receipt === receipt);
  matches.push(...(state.excerpts ?? []).filter(o=>o.receipt===receipt && o.project===snapshot.project_id && o.version.branch===snapshot.version.branch));
  if (!matches.length) throw Error("No listening evidence for this receipt on the active branch. Use a successful listen receipt, not an audio or render ID.");
  const related=[...state.measurements.filter(m=>m.observations?.some(o=>o.receipt===receipt)),...(state.excerpts??[]).filter(o=>o.receipt===receipt)];
  if(status==="resolved" && !related.every(o=>o.project===snapshot.project_id&&sameHead(o.version,snapshot.version)&&(!("source" in o)||o.source==="stem"||o.source==="live")))
    throw Error("Historical, candidate or unbound audio cannot certify the current project. Listen to the current render before marking resolved.");
  for (const o of matches) {
    o.review = status as Observation["review"];
    o.note = value.trim().slice(0, 400);
  }
  return { ok: true, hearing: receipt, status, windows: matches.length };
}
export function verification(state: Verification, snapshot: Snapshot) {
  const inProject = (item: { project: string; version: ProjectVersion }) =>
    item.project === snapshot.project_id && item.version.branch === snapshot.version.branch;
  const measurements = state.measurements.filter(inProject);
  const current = measurements.filter((m) => sameHead(m.version, snapshot.version));
  const summarize = (m: Measurement | undefined) => {
    if (!m) return;
    const heard = m.heard.reduce((s, [a, b]) => s + b - a, 0);
    const missing: Span[] = [];
    let pos = 0;
    for (const [a, b] of m.heard) {
      if (a > pos) missing.push([pos, a]);
      pos = b;
    }
    if (pos < m.seconds) missing.push([pos, m.seconds]);
    const c = m.coverage;
    const measured = c && c.output_samples - (c.aligned ? 0 : c.latency_samples);
    const fraction = (end: number) =>
      c && c.project_end_sample > 0
        ? Math.max(0, Math.min(end, c.project_end_sample) - c.start_sample) / c.project_end_sample
        : undefined;
    return {
      receipt: m.receipt,
      scoreFraction: c && fraction(c.end_sample),
      renderedFraction:
        c && measured !== undefined && Number.isFinite(measured)
          ? fraction(c.start_sample + measured)
          : undefined,
      asset: m.asset,
      revision: m.version.revision,
      current: sameHead(m.version, snapshot.version),
      exact: m.exact,
      skipped: m.skipped,
      range: m.range ? { start: m.range.start_beat, end: m.range.end_beat } : "whole project",
      integratedLufs: m.integratedLufs,
      truePeakDbtp: m.truePeakDbtp,
      seconds: m.seconds,
      contentComplete: m.coverage?.content_complete ?? false,
      tailComplete: m.coverage?.tail_complete ?? false,
      lastObservations: m.observations?.slice(-3),
      heardFraction: Math.min(1, heard / m.seconds),
      heardSeconds: heard,
      unheardSeconds: missing.slice(0, 8),
      failedWindows: m.failed.filter(([a, b]) => missing.some(([start, end]) => a < end && b > start)).length,
      fullyHeard: !!m.asset && missing.length === 0,
    };
  };
  const vocal = Object.values(state.vocal).filter(
    (x) => inProject(x) && sameHead(x.version, snapshot.version),
  );
  const whole = [...current].reverse().find((m) => m.coverage?.content_complete && m.coverage.tail_complete);
  const open = measurements.flatMap((m) =>
    (m.observations ?? [])
      .filter((o) => o.review === "open")
      .map((o) => ({
        ...o,
        asset: m.asset,
        revision: m.version.revision,
        current: sameHead(m.version, snapshot.version),
      })),
  );
  const excerpts = (state.excerpts ?? []).filter(inProject).map(({version,project,...o})=>({
    ...o,revision:version.revision,current:(o.source==="stem"||o.source==="live")&&sameHead(version,snapshot.version)
  }));
  open.push(...excerpts.filter(o=>o.review==="open"));
  const delivery = state.delivery;
  const exportMatchesHead = !!delivery && inProject(delivery) && sameHead(delivery.version, snapshot.version);
  return {
    revision: snapshot.version.revision,
    latest: summarize(measurements.at(-1)),
    whole: whole && whole !== measurements.at(-1) ? summarize(whole) : undefined,
    wholeMeasured: !!whole,
    recentExcerpts: excerpts.slice(-5),
    openListeningCount: open.length,
    openListening: open.slice(-5),
    delivery:
      delivery && inProject(delivery)
        ? {
            receipt: delivery.receipt,
            revision: delivery.version.revision,
            current: exportMatchesHead,
            whole: delivery.whole,
            skipped: delivery.skipped,
            seconds: delivery.seconds,
            matchesMeasuredVersion: exportMatchesHead && !!whole,
          }
        : undefined,
    wholeHeard: summarize(whole)?.fullyHeard ?? false,
    wholeWithoutSkippedPlugins: !!whole && whole.skipped === 0,
    vocals:
      state.vocalSnapshot &&
      inProject(state.vocalSnapshot) &&
      sameHead(state.vocalSnapshot.version, snapshot.version)
        ? { complete: state.vocalSnapshot.complete, receipt: state.vocalSnapshot.receipt }
        : undefined,
    vocalChecks: vocal.length
      ? {
          checkedClips: vocal.length,
          pending: vocal.reduce((a, v) => a + v.pending, 0),
          failed: vocal.reduce((a, v) => a + v.failed, 0),
        }
      : undefined,
  };
}
