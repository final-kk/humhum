import { Copy, X } from "lucide-react";
import { copyText, item, openMenu } from "../Studio/menuActions";
import { currentLocale, tr, type MessageKey } from "../../i18n/index.ts";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BlindAudition, type AuditionEntry } from "../Agent/BlindAudition";
import { ServiceTotals } from "../Agent/PersonalTools";
import { Switch } from "../Studio/Switch";
import { request, label, useLab, setLab, type Snapshot, type Row, type Detail } from "./client";
import type { Service } from "../../../agent/runtime/telemetry/cost";
const fields: Record<string, string> = {
  get changed() { return tr("labMetrics.changed"); },
  get tracks() { return tr("common.track"); },
  get sections() { return tr("common.section"); },
  get occurrences() { return tr("labMetrics.occurrences"); },
  get links() { return tr("common.link"); },
  get layers() { return tr("labMetrics.layers"); },
  get programs() { return tr("labMetrics.programs"); },
  get resolved_notes() { return tr("labMetrics.resolved"); },
  get tracks_above_minus_90() { return tr("labMetrics.signal"); },
  get input() { return tr("labMetrics.input"); },
  get cached() { return tr("labMetrics.cached"); },
  get output() { return tr("labMetrics.output"); },
  get calls() { return tr("models.toolCalls"); },
  get failures() { return tr("labMetrics.failures"); },
  get tool_in() { return tr("labMetrics.toolInput"); },
  get tool_out() { return tr("labMetrics.toolOutput"); },
  get retries() { return tr("common.retry"); },
  get last_note_end_beat() { return tr("labMetrics.lastBeat"); },
  get sounding_tracks() { return tr("labMetrics.active"); },
  get notes() { return tr("common.note"); },
};
const checks: Record<string, string> = {
  get history() { return tr("labMetrics.restorable"); },
  get undo() { return tr("labMetrics.undo"); },
  get export() { return tr("labMetrics.export"); },
  get expression() { return tr("labMetrics.expression"); },
  get tracks() { return tr("labMetrics.trackTarget"); },
  get notes() { return tr("labMetrics.noteTarget"); },
  get fill_ends_verse() { return tr("labMetrics.fillVerse"); },
  get start_beat() { return tr("labMetrics.onset"); },
  get duration_beats() { return tr("labMetrics.duration"); },
  get velocity() { return tr("common.velocity"); },
  get articulation() { return tr("labMetrics.articulation"); },
  get performance() { return tr("common.expression"); },
  get humanize_offset_ms() { return tr("labMetrics.offset"); },
  get channel() { return tr("common.channel"); },
  get added() { return tr("common.add"); },
  get removed() { return tr("common.remove"); },
  get pitch() { return tr("common.pitch"); },
  get keys_every_onset() { return tr("labMetrics.triads"); },
  get bass_roots() { return tr("labMetrics.bassRoots"); },
  get third_augmented() { return tr("labMetrics.augmented"); },
  get third_a_major() { return tr("labMetrics.aMajor"); },
  get manual_id_retained() { return tr("labMetrics.manualId"); },
  get manual_preserved() { return tr("labMetrics.manualValues"); },
  get hook_untouched() { return tr("labMetrics.hook"); },
  get fill_untouched() { return tr("labMetrics.fill"); },
  get bass_unrelated() { return tr("labMetrics.otherBass"); },
  get keys_unrelated() { return tr("labMetrics.otherKeys"); },
  get bass_timing_expression() { return tr("labMetrics.bassTiming"); },
  get keys_timing_expression() { return tr("labMetrics.keysTiming"); },
  get keys_harmony() { return tr("labMetrics.keysHarmony"); },
  get bass_harmony() { return tr("labMetrics.bassHarmony"); },
  get enough_measured_tracks() { return tr("labMetrics.signalGoal"); },
  get active_midi_tracks() { return tr("labMetrics.midiGoal"); },
  get end_window() { return tr("labMetrics.lastBar"); },
  get section_count() { return tr("labMetrics.sectionCount"); },
  get hook_moved_intact() { return tr("labMetrics.hookMove"); },
  get inserted_am() { return tr("labMetrics.addedAm"); },
  get transition_scored() { return tr("labMetrics.transition"); },
  get chorus_moved() { return tr("labMetrics.chorus"); },
  get fill_introduces_chorus() { return tr("labMetrics.leadIn"); },
};
export const display = (n: unknown) =>
  typeof n === "number"
    ? n.toLocaleString(currentLocale(), { maximumFractionDigits: 3 })
    : n === true
      ? tr("labMetrics.pass")
      : n === false
        ? tr("labMetrics.fail")
        : n == null
          ? "—"
          : String(n);

function Changes({ rows }: { rows: Row[] }) {
  return (
    <>
      {" "}
      {rows.map((c: Row) =>
        c.deleted ? (
          <p key={c.id}>
            {tr("labMetrics.deleted", { track: c.track, clip: c.clip, count: c.removed })}
          </p>
        ) : (
          <details key={c.id}>
            <summary>
              {tr("labMetrics.details", { track: c.track, clip: c.clip, status: c.metadata ? tr("labMetrics.metadata") : tr("labMetrics.noMetadata"), pitch: c.pitch })}{" "}
              {tr("labMetrics.noteChanges", { onset: c.onset, duration: c.duration, velocity: c.velocity, added: c.added, removed: c.removed })}
            </summary>
            <p>
              {tr("labMetrics.links")}{c.links?.map((l: Row) => l.follow).join(" / ") || tr("common.none")}{tr("labMetrics.activeLayers")}{" "}
              {tr("labMetrics.programVersion", { layers: c.layers?.join(" / ") || tr("common.none"), version: c.program ?? tr("common.none") })}{" "}
              {c.baseChanged ? tr("labMetrics.yes") : tr("labMetrics.no")}
            </p>
            <pre>{JSON.stringify(c.links, null, 2)}</pre>
          </details>
        ),
      )}
    </>
  );
}
function edits(events: Row[]) {
  return events.flatMap((e) => {
    if (e.kind !== "tool_result" || !e.input) return [];
    const head = e.result?.committed_version?.head_commit as string | undefined;
    const batch = e.name === "apply_project_edits";
    if (!batch && !head && !["edit_composition", "publish_program"].includes(e.name)) return [];
    const steps: Row[] =
      batch && Array.isArray(e.input.steps) ? e.input.steps : [{ tool: e.name, args: e.input }];
    const mechanism = steps.filter((x) => x?.tool === "edit_composition" || x?.tool === "publish_program");
    const names = [...new Set(steps.map((x) => x?.args?.operation?.action ?? x?.tool))].join(tr("common.listSeparator"));
    const status: MessageKey = e.result?.error
      ? "common.failed"
      : e.result?.replayed
        ? "labMetrics.replayed"
        : e.input.preview
          ? "actions.preview"
          : e.result?.denied
            ? "common.unauthorized"
            : head
              ? "actions.committed"
              : "labMetrics.uncommitted";
    return [{ e, head, names, mechanism, status }];
  });
}
function Commit({ trial, head }: { trial: string; head: string }) {
  const workspace = useLab((s) => s.snapshot?.instance);
  const [result, show] = useState<Row>();
  const [busy, pending] = useState(false);
  const [error, fail] = useState("");
  const inspect = async () => {
    pending(true);
    fail("");
    try {
      show(await request<Row>("inspect_commit", { id: trial, head }, workspace));
    } catch (e) {
      fail(String(e));
    } finally {
      pending(false);
    }
  };
  return result ? (
    <>
      <p>
        {tr("labMetrics.diff", { from: result.parent.slice(0, 8), to: head.slice(0, 8), count: result.changes.length })}
      </p>
      <details>
        <summary>{tr("labMetrics.originalSummary")}</summary>
        <pre>{result.summary}</pre>
      </details>
      {result.changes.length ? <Changes rows={result.changes} /> : <small>{tr("labMetrics.noChange")}</small>}
    </>
  ) : (
    <>
      <button className="pill-btn compact" disabled={busy} onClick={() => void inspect()}>
        {tr("labMetrics.verify")}
      </button>
      {error && <p role="alert">{error}</p>}
    </>
  );
}
export function Process({ data }: { data: Detail }) {
  const original = data.import;
  const logs = edits(data.events ?? []);
  const stages = data.stages ?? [];
  const turns = stages.flatMap((v) => (v.turn ? [v.turn] : []));
  const services = turns.flatMap((v) => v.services ?? []);
  return (
    <>
      {original && (
        <section>
          <h3>{tr("labMetrics.report")}</h3>
          <p>{original.spec.prompt}</p>
          <p>
            {tr("labMetrics.original", { mode: original.spec.execution, intent: original.spec.intent, result: original.turn?.terminal ?? tr("labMetrics.manual"), seconds: display(original.render?.seconds), lufs: display(original.render?.lufs) })}
          </p>
          <p>{tr("labMetrics.reopened", { state: display(original.reopen_equal) })}</p>
          <p>{original.turn?.answer ?? original.turn?.error}</p>
          <details>
            <summary>{tr("labMetrics.raw")}</summary>
            <pre>{JSON.stringify(original, null, 2)}</pre>
          </details>
        </section>
      )}
      {services.length > 0 && (
        <section>
          <ServiceTotals services={services} />
        </section>
      )}
      {data.events?.some((e) => e.kind === "text") && (
        <details>
          <summary>{tr("labMetrics.fullOutput")}</summary>
          <p>
            {data.events
              .filter((e) => e.kind === "text")
              .map((e) => e.text)
              .join("")}
          </p>
        </details>
      )}
      {logs.length > 0 && (
        <details>
          <summary>{tr("labMetrics.log", { count: logs.length })}</summary>
          <small>{tr("labMetrics.logHint")}</small>
          {logs.map(({ e, head, names, mechanism, status }, i) => (
            <details key={e.labStage + ":" + e.callId + ":" + i}>
              <summary>
                {tr("labMetrics.stageInfo", { stage: e.labStage, type: mechanism.length ? tr("labMetrics.organization") : tr("labMetrics.standard"), names, status: tr(status) })}{" "}
                {head?.slice(0, 8)}
              </summary>
              {e.result?.error && <p role="alert">{e.result.error}</p>}
              {head && data.trial && status === "actions.committed" && (
                <Commit key={head} trial={data.trial} head={head} />
              )}
              <details>
                <summary>{tr("labMetrics.target")}</summary>
                <pre>{JSON.stringify({ input: e.input, result: e.result }, null, 2)}</pre>
              </details>
            </details>
          ))}
        </details>
      )}
      {stages.map((v, i) => (
        <section key={i}>
          <b>
            {tr("labMetrics.stageIndex", { stage: i + 1 })}{v.elapsed_ms != null ? display(v.elapsed_ms / 1000) + tr("common.seconds") : tr("labMetrics.manualStep")}　
            {v.head?.slice(0, 8)}
          </b>
          {v.turn && (
            <p>
              {tr("labMetrics.tokens", { model: v.turn.model, input: display(v.turn.input), cached: display(v.turn.cached) })}{" "}
              {tr("labMetrics.retries", { output: display(v.turn.output), retries: v.turn.retries })}
              <br />
              {v.turn.answer}
            </p>
          )}
          {v.error && <p role="alert">{v.error}</p>}
          {v.comment && <p>{v.comment}</p>}
          {v.render && (
            <p>
              {tr("labMetrics.audio", { seconds: display(v.render.seconds), lufs: display(v.render.lufs) })}{" "}
              {display(v.render.peak)} dBFS
            </p>
          )}
          {v.changes?.length > 0 && (
            <div className="lab-report">
              <b>{tr("labMetrics.stageChanges")}</b>
              <Changes rows={v.changes} />
              <small>{tr("labMetrics.stageHint")}</small>
            </div>
          )}
          {v.retention && (
            <p>
              {tr("labMetrics.preserved")}　
              {Object.entries(v.retention)
                .map(([k, a]) => (checks[k] ?? k) + " " + (a as number[]).join("/"))
                .join(" · ") || tr("labMetrics.noNoteChanges")}
            </p>
          )}
          {v.scenario && (
            <details>
              <summary>{tr("labMetrics.scenarioResults")}</summary>
              <small>{tr("labMetrics.scenarioHint")}</small>
              <p>
                {Object.entries(v.scenario)
                  .map(([k, n]) => (fields[k] ?? checks[k] ?? k) + " " + display(n))
                  .join(" · ")}
              </p>
            </details>
          )}
          {v.checks && (
            <p>
              {Object.entries(v.checks)
                .map(([k, v]) => (checks[k] ?? fields[k] ?? k) + " " + display(v))
                .join(" · ")}
            </p>
          )}
          <details>
            <summary>{tr("labMetrics.stageDetails")}</summary>
            <pre>{JSON.stringify(v, null, 2)}</pre>
          </details>
        </section>
      ))}
      {!!data.events?.length && (
        <details>
          <summary>{tr("labMetrics.events", { count: data.events.length })}</summary>
          {data.events.map((e, i) => (
            <details key={i}>
              <summary>
                {e.step ? tr("labMetrics.steps", { step: e.step }) : ""}
                {e.name ?? e.kind}　{e.name ? e.kind : ""} {e.result?.error && tr("labMetrics.errors")}
              </summary>
              <pre>{JSON.stringify(e, null, 2)}</pre>
            </details>
          ))}
        </details>
      )}
    </>
  );
}
// Report keys are stored on disk. Resolve labels and group membership only when displaying them.
const metrics: Record<string, [number, MessageKey]> = {
  notes: [0, "labMetrics.notes"],
  tracks: [0, "labMetrics.tracks"],
  changedTracks: [0, "labMetrics.changedTracks"],
  noteDiff: [0, "labMetrics.noteDiff"],
  pitches: [0, "labMetrics.pitches"],
  onsets: [0, "labMetrics.onsets"],
  durations: [0, "labMetrics.durations"],
  velocities: [0, "labMetrics.velocities"],
  unresolved: [0, "labMetrics.unresolved"],
  automation: [0, "labMetrics.automation"],
  edits: [1, "labMetrics.edits"],
  organizationEdits: [1, "labMetrics.organizationEdits"],
  clips: [1, "labMetrics.clips"],
  linkCount: [1, "labMetrics.linkCount"],
  layerCount: [1, "labMetrics.layerCount"],
  generators: [1, "labMetrics.generators"],
  input: [2, "labMetrics.input"],
  output: [2, "labMetrics.output"],
  cacheRate: [2, "labMetrics.cacheRate"],
  calls: [2, "labMetrics.calls"],
  receipts: [2, "labMetrics.receipts"],
  repeatErrors: [2, "labMetrics.repeatErrors"],
  toolOutput: [2, "labMetrics.toolOutput"],
  retryCount: [2, "labMetrics.retryCount"],
  firstTool: [2, "labMetrics.firstTool"],
  firstApi: [2, "labMetrics.firstApi"],
  recovery: [2, "labMetrics.recovery"],
  noRecovery: [2, "labMetrics.noRecovery"],
  questions: [2, "labMetrics.questions"],
  api: [2, "labMetrics.api"],
  operations: [2, "labMetrics.operations"],
  renderSeconds: [3, "labMetrics.renderSeconds"],
  loudness: [3, "labMetrics.loudness"],
  peak: [3, "labMetrics.peak"],
  audible: [3, "labMetrics.audible"],
  replayMatch: [3, "labMetrics.replayMatch"],
  reopenMatch: [3, "labMetrics.reopenMatch"],
};

function metricGroup(key: string) {
  if (key.startsWith("scenario:")) return 4;
  if (key.startsWith("stage:") || key.startsWith("check:")) return 3;
  return metrics[key]?.[0] ?? 0;
}

export function metricLabel(key: string) {
  if (Object.hasOwn(metrics, key)) return tr(metrics[key][1]);
  if (key.startsWith("check:")) return checks[key.slice(6)] ?? key.slice(6);
  const parts = /^(scenario|stage):(\d+):(.+)$/.exec(key);
  if (!parts) return key;
  const [, kind, index, field] = parts;
  const text = (kind === "scenario" ? fields[field] : undefined) ?? checks[field] ?? field;
  return tr(kind === "scenario" ? "labMetrics.scenario" : "labMetrics.stage", { index }) + " · " + text;
}

function summary(d: Detail): Row {
  const turns = d.stages?.flatMap((v) => (v.turn ? [v.turn] : [])) ?? [];
  const calls = turns.flatMap((t) => t.tools ?? []);
  const metrics = d.import?.metrics;
  const totals = (k: string) => turns.reduce((sum, t) => sum + (t[k] ?? 0), 0);
  const diff = d.music.diff;
  const phrases = Object.values(d.music.composition?.phrases ?? {}) as Row[];
  const render =
    d.import?.render ??
    d.stages
      ?.slice()
      .reverse()
      .find((v) => v.render)?.render;
  const input = metrics?.input ?? totals("input"),
    cached = metrics?.cached ?? totals("cached");
  const events = d.events ?? [];
  const commits = edits(events).filter((e) => e.status === "actions.committed");
  const replays = events.filter((e) => e.kind === "generator_check");
  const errors = calls.filter((t) => t.error);
  const codes = errors.map((t) => t.error_code ?? t.error);
  const timings = events
    .filter((e) => e.kind === "tool_result")
    .map((e) => e.result?.stats)
    .filter(Boolean);
  const attempts = new Map<string, boolean>(),
    recoveries: number[] = [];
  let unresolved = 0;
  for (const turn of turns) {
    const failed = new Map<string, number>();
    for (const tool of turn.tools ?? []) {
      if (!attempts.has(tool.name)) attempts.set(tool.name, !tool.error);
      if (tool.error) {
        if (!failed.has(tool.name)) failed.set(tool.name, tool.elapsed_ms);
      } else if (failed.has(tool.name)) {
        recoveries.push(tool.elapsed_ms - failed.get(tool.name)!);
        failed.delete(tool.name);
      }
    }
    unresolved += failed.size;
  }
  const first = events.flatMap((e) => e.result?.stats?.api?.firstUses?.map(() => !e.result.error) ?? []);
  const ratio = (v: boolean[]) => (v.length ? v.filter(Boolean).length + " / " + v.length : null);
  const verified = d.stages?.filter((v) => v.reopen_equal != null);
  return {
    notes: d.music.notes,
    tracks: d.music.tracks.length,
    changedTracks: d.music.tracks.filter((t: Row) => t.changed).length + d.music.removed.length,
    noteDiff: diff.added + " / " + diff.removed,
    pitches: diff.pitches,
    onsets: diff.onsets,
    durations: diff.durations,
    velocities: diff.velocities,
    unresolved: diff.unresolved,
    automation: d.music.automation,
    edits: events.length ? new Set(commits.map((e) => e.head)).size : null,
    organizationEdits: events.length
      ? new Set(commits.filter((e) => e.mechanism.length).map((e) => e.head)).size
      : null,
    clips: phrases.length,
    linkCount: phrases.reduce((n, p) => n + (p.links?.length ?? 0), 0),
    layerCount: phrases.reduce((n, p) => n + (p.layers?.length ?? 0), 0),
    generators: phrases.filter((p) => p.program).length,
    input: input,
    output: metrics?.output ?? totals("output"),
    cacheRate: input ? ((100 * cached) / input).toFixed(1) + "%" : null,
    calls: metrics?.calls ?? calls.length,
    receipts: metrics?.failures ?? errors.length,
    repeatErrors: d.import ? null : codes.length - new Set(codes).size,
    toolOutput: metrics?.tool_out ?? calls.reduce((n, t) => n + t.result_bytes, 0),
    retryCount: metrics?.retries ?? totals("retries"),
    firstTool: ratio([...attempts.values()]),
    firstApi: ratio(first),
    recovery: recoveries.length
      ? Math.round(recoveries.reduce((a, b) => a + b, 0) / recoveries.length)
      : null,
    noRecovery: turns.length ? unresolved : null,
    questions: turns.length ? calls.filter((t) => t.name === "ask_user").length : null,
    api: d.import
      ? null
      : calls.filter((t) => t.name === "inspect_api" || t.name === "list_agent_tools").length +
        timings.reduce((n, t) => n + (t.api?.inspectionsInSource ?? 0), 0),
    operations: timings.length ? timings.reduce((n, t) => n + (t.operations ?? 0), 0) : null,
    renderSeconds: render?.seconds,
    loudness: render?.lufs,
    peak: render?.peak,
    audible: typeof render?.lufs === "number" ? render.lufs > -70 : null,
    replayMatch: replays.length ? replays.every((e) => e.equal) : null,
    reopenMatch: d.import?.reopen_equal ?? (verified?.length ? verified.every((v) => v.reopen_equal) : null),
    ...Object.fromEntries(Object.entries(d.import?.checks ?? {}).map(([k, v]) => [`check:${k}`, v])),
    ...Object.fromEntries(
      (d.stages ?? []).flatMap((v, i) =>
        Object.entries(v.scenario ?? {}).map(([k, n]) => [
          `scenario:${i + 1}:${k}`,
          n,
        ]),
      ),
    ),
    ...Object.fromEntries(
      (d.stages ?? []).flatMap((v, i) =>
        Object.entries(v.checks ?? {}).map(([k, v]) => [`stage:${i + 1}:${k}`, v]),
      ),
    ),
  };
}
export function Roll({ music, end }: { music: Row; end: number }) {
  return (
    <div className="lab-roll">
      <svg viewBox={`0 0 900 128`} role="img" aria-label={tr("compare.roll")}>
        {Array.from({ length: Math.min(512, Math.ceil(end)) }, (_, i) => (
          <line
            key={i}
            x1={(900 * i) / end}
            x2={(900 * i) / end}
            y2="128"
            stroke="currentColor"
            opacity={i % 4 === 0 ? 0.26 : 0.09}
          />
        ))}
        {music.prior.map(([at, d, p]: number[], i: number) => (
          <rect
            key={"p" + i}
            x={(900 * at) / end}
            width={Math.max(0.7, (900 * d) / end)}
            y={127 - p}
            height="1.6"
            fill="var(--sig-warn)"
          />
        ))}
        {music.tracks.map((t: Row) => (
          <g key={t.id}>
            {t.notes.map(
              ([at, d, p, velocity, kind]: [number, number, number, number, string], i: number) => (
                <rect
                  key={i}
                  x={(900 * at) / end}
                  width={Math.max(0.7, (900 * d) / end)}
                  y={127 - p}
                  height="1.35"
                  opacity={0.42 + velocity / 230}
                  fill={
                    kind === "same" ? "var(--text-3)" : kind === "new" ? "var(--sig-run)" : "var(--accent)"
                  }
                >
                  <title>
                    {tr("compare.note", { track: t.name, beat: at, pitch: p, velocity })}
                  </title>
                </rect>
              ),
            )}
          </g>
        ))}
      </svg>
      <small>{tr("compare.legend", { end: end.toFixed(1) })}</small>
    </div>
  );
}
export function Music({ data, end }: { data: Detail; end?: number }) {
  const m = data.music;
  const chords = (items: Row[]) => items.map((c) => c.label + " @" + c.start_beat).join("　") || tr("compare.noMarker");
  return (
    <>
      <Roll music={m} end={end ?? lengthOf(data)} />
      <p>
        {tr("compare.startChords", { chords: chords(m.initialChords) })}
        <br />
        {tr("compare.chords", { chords: chords(m.chords) })}
      </p>
      {m.tracks.map((t: Row) => (
        <details key={t.id}>
          <summary>
            {t.changed ? "● " : ""}
            {tr("compare.notes", { track: t.name, instrument: t.instrument, count: t.notes.length })}
          </summary>
          <p>{tr("compare.clip")}{t.clips.map((c: Row) => c.name + " @" + c.start).join(" / ")}</p>
          <pre>
            {tr("compare.columns")}{"\n"}
            {t.notes.map((n: unknown[]) => n.map(display).join("　")).join("\n")}
          </pre>
          <details>
            <summary>{tr("compare.score")}</summary>
            <pre>
              {tr("compare.pitchColumns")}{"\n"}
              {t.written.map((n: unknown[]) => n.map(display).join("　")).join("\n")}
            </pre>
          </details>
        </details>
      ))}
      <details>
        <summary>{tr("compare.relationships")}</summary>
        <pre>{JSON.stringify(m.composition, null, 2)}</pre>
      </details>
    </>
  );
}
function lengthOf(d: Detail) {
  let end = 1;
  for (const t of d.music.tracks) for (const n of t.notes) end = Math.max(end, n[0] + n[1]);
  return end;
}
function seconds(music: Row, bar: number) {
  const meters = music.meters as Row[],
    tempos = music.tempo as Row[];
  let beat = 0;
  for (let i = 1; i < bar; i++) {
    const meter = meters.filter((t) => t.beat <= beat).at(-1)!;
    beat += (4 * meter.numerator) / meter.denominator;
  }
  return tempos.reduce(
    (sum, t, i) => sum + (Math.max(0, Math.min(beat, tempos[i + 1]?.beat ?? beat) - t.beat) * 60) / t.bpm,
    0,
  );
}
type Player = { context: AudioContext; entries: AuditionEntry[]; ids: string[]; settings: Row };
function arrangement(d: Detail): Row {
  return typeof d.audio === "number" ? d.stages![d.audio].audio_map : d.music;
}
function Audition({
  s,
  data,
  ids,
  act,
}: {
  s: Snapshot;
  data: Detail[];
  ids: string[];
  act: (type: string, params: Row) => Promise<void>;
}) {
  const [player, play] = useState<Player>(),
    [error, fail] = useState(""),
    [busy, wait] = useState(false);
  const [tracks, choose] = useState<string[]>([]),
    [from, start] = useState(1),
    [to, end] = useState(4),
    [range, crop] = useState(false);
  const names: string[] =
    data.length && !data.some((d) => d.import)
      ? arrangement(data[0])
          .tracks.map((t: Row) => t.name)
          .filter((n: string) =>
            data.every((d) => arrangement(d).tracks.filter((t: Row) => t.name === n).length === 1),
          )
      : [];
  useEffect(
    () => () => {
      void player?.context.close();
    },
    [player],
  );
  async function listen() {
    const context = new AudioContext();
    wait(true);
    fail("");
    try {
      if (
        range &&
        (!Number.isInteger(from) || !Number.isInteger(to) || from < 1 || to < from || to > 1000000)
      )
        throw Error(tr("compare.invalid"));
      const entries: AuditionEntry[] = [];
      const versions: string[] = [];
      for (const [i, d] of data.entries()) {
        if (d.audio == null || d.audio === false) throw Error(tr("compare.missing"));
        const stage = typeof d.audio === "number" ? d.audio : null;
        const head = stage == null ? d.import?.final.head_commit : d.stages?.[stage].head;
        versions.push(head);
        const selection = {
          tracks: tracks.map((n) => arrangement(d).tracks.find((t: Row) => t.name === n).id),
          start: range ? seconds(arrangement(d), from) : 0,
          end: range ? seconds(arrangement(d), to + 1) : null,
        };
        const raw = await invoke<ArrayBuffer>("lab_audio", {
          workspace: s.instance,
          id: ids[i],
          stage,
          selection,
        });
        const lufs = new DataView(raw).getFloat32(0, true);
        if (!Number.isFinite(lufs) || lufs <= -70) throw Error(tr("compare.silent"));
        entries.push({ name: label(s, ids[i]), buffer: await context.decodeAudioData(raw.slice(4)), lufs });
      }
      play({
        context,
        entries,
        ids,
        settings: { range: range ? [from, to] : null, tracks, versions, stages: data.map((d) => d.audio) },
      });
    } catch (e) {
      await context.close();
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  return (
    <section>
      <h3>{tr("compare.blind")}</h3>
      <small>
        {tr("compare.hint")}
      </small>
      <div className="lab-wrap">
        {names.map((n) => (
          <label className="lab-option" key={n}>
            <input
              type="checkbox"
              checked={tracks.includes(n)}
              onChange={() => choose(tracks.includes(n) ? tracks.filter((t) => t !== n) : [...tracks, n])}
            />
            {n}
          </label>
        ))}
      </div>
      <div className="lab-wrap">
        <Switch aria-label={tr("compare.limit")} checked={range} onChange={crop} />
        {tr("compare.limit")}
        {range && (
          <>
            <input
              className="input-box"
              type="number"
              min={1}
              value={from}
              onChange={(e) => start(+e.target.value)}
            />
            {tr("compare.to")}
            <input
              className="input-box"
              type="number"
              min={from}
              value={to}
              onChange={(e) => end(+e.target.value)}
            />
          </>
        )}
        <button className="pill-btn cta" disabled={busy || ids.length < 2} onClick={() => void listen()}>
          {busy ? tr("compare.preparing") : tr("compare.start") + ids.length}
        </button>
      </div>
      {error && <p role="alert">{error}</p>}
      {player && (
        <BlindAudition
          rate
          context={player.context}
          entries={player.entries}
          synchronized
          close={() => play(undefined)}
          recordVote={(v) =>
            act("vote", { ...v, takes: player.ids, ratings: { ...player.settings, values: v.ratings } })
          }
        />
      )}
    </section>
  );
}
export function Compare({
  s,
  blind,
  act,
}: {
  s: Snapshot;
  blind: boolean;
  act: (type: string, params: Row) => Promise<void>;
}) {
  const ids = useLab((l) => l.selected);
  const [rows, set] = useState<Detail[]>([]),
    [error, fail] = useState("");
  const key = ids.map((id) => s.book.trials.find((t) => t.id === id)?.updated).join(",");
  useEffect(() => {
    let live = true;
    set([]);
    fail("");
    Promise.all(ids.map((id) => request<Detail>("detail", { id }, s.instance)))
      .then((d) => {
        if (live) set(d);
      })
      .catch((e) => {
        if (live) fail(String(e));
      });
    return () => {
      live = false;
    };
  }, [ids, s.instance, key]);
  const all = rows.map(summary);
  const keys = Array.from(new Set(all.flatMap(Object.keys)));
  const sections = [tr("compare.music"), tr("compare.organization"), tr("compare.agent"), tr("compare.reliability"), tr("compare.measurements")];
  const ready = rows.length === ids.length && ids.length > 0;
  const max = Math.max(1, ...rows.map(lengthOf));
  const sources = new Set(ids.map((id) => s.book.trials.find((t) => t.id === id)?.group ?? id));
  const services = rows.flatMap((r) => r.stages?.flatMap((v) => v.turn?.services ?? []) ?? []) as Service[];
  return (
    <div className="lab-flow">
      <section>
        <div className="lab-line">
          <b>{tr("compare.selected", { total: ids.length })}</b>
          <button className="pill-btn" onClick={() => setLab({ page: "lab.projects" })}>
            {tr("compare.select")}
          </button>
        </div>
        {ids.map((id) => (
          <div key={id} className="lab-line"
            onContextMenu={event => openMenu(event, [
              [
                item(Copy, tr("context.copyName"), () => copyText(label(s, id))),
                item(Copy, tr("context.copyId"), () => copyText(id)),
              ],
              [item(X, tr("common.remove"), () => setLab({ selected: ids.filter(v => v !== id) }))],
            ])}>
            <span>{label(s, id)}</span>
            <button
              className="pill-btn compact"
              onClick={() => setLab({ selected: ids.filter((v) => v !== id) })}
            >
              {tr("common.remove")}
            </button>
          </div>
        ))}
        <small>
          {sources.size > 1 ? tr("compare.different") : tr("compare.selectHint")}
        </small>
        {error && <p role="alert">{error}</p>}
      </section>
      {ready && blind && <Audition key={ids.join()} s={s} ids={ids} data={rows} act={act} />}
      {blind &&
        s.votes.map((v) => (
          <section key={v.at}>
            <h3>
              {new Date(v.at).toLocaleString(currentLocale())} ·{" "}
              {v.choice === "same"
                ? tr("compare.same")
                : v.choice === "reject"
                  ? tr("compare.neither")
                  : label(s, v.takes[Number(v.choice)])}
            </h3>
            <p>{v.reason}</p>
            <small>
              {tr("compare.heard", { mode: v.matched ? tr("compare.matched") : tr("compare.raw"), heard: v.heard.length, total: v.takes.length })}
            </small>
            {v.takes.map((id: string, i: number) => (
              <div key={id}>
                {label(s, id)}　{v.ratings?.versions?.[i]?.slice(0, 8)}　
                {Object.entries(v.ratings?.values ?? {})
                  .filter(([k]) => k.startsWith(String(i)))
                  .map(([k, n]) => k.slice(1) + " " + n)
                  .join(" · ")}
              </div>
            ))}
          </section>
        ))}
      {ready && !blind && (
        <>
          <section>
            <div className="lab-line">
              <h3>{tr("compare.execution")}</h3>
              <button
                className="pill-btn"
                disabled={ids.length < 2}
                onClick={() =>
                  void act("report", {
                    takes: ids,
                    heads: ids.map(
                      (id) =>
                        s.book.trials.find((t) => t.id === id)?.head ??
                        s.book.imports.find((i) => i.id === id)?.head,
                    ),
                    metrics: all,
                  })
                }
              >
                {tr("compare.save", { total: s.reports.length })}
              </button>
            </div>
            {sections.map((title, n) => {
              const fields = keys.filter((k) => metricGroup(k) === n);
              return fields.length ? (
                <details key={n} open className="lab-report">
                  <summary>{title}</summary>
                  <div className="lab-table">
                    <table>
                      <thead>
                        <tr>
                          <th>{tr("compare.metric")}</th>
                          {ids.map((id) => (
                            <th key={id}>{label(s, id)}</th>
                          ))}
                        </tr>
                      </thead>
                      <tbody>
                        {fields.map((k) => (
                          <tr key={k}>
                            <td>{metricLabel(k)}</td>
                            {all.map((r, i) => (
                              <td key={i} data-failed={r[k] === false}>
                                {display(r[k])}
                              </td>
                            ))}
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </details>
              ) : null;
            })}
            <small>{tr("compare.noteHint")}</small>
          </section>
          {services.length > 0 && (
            <section>
              <ServiceTotals services={services} />
            </section>
          )}
          {rows.map((r, i) => (
            <section key={ids[i]}>
              <h3>{label(s, ids[i])}</h3>
              <Music data={r} end={max} />
              <details>
                <summary>{tr("compare.records", { total: r.stages?.length ?? tr("compare.registered") })}</summary>
                <Process data={r} />
              </details>
            </section>
          ))}
        </>
      )}
    </div>
  );
}
