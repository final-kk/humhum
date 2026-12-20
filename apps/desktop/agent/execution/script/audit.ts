import { tempoAt } from "../../../src/types/tempo.ts";
import type { Hearing } from "../../media/listen.ts";
import type { Row } from "../../runtime/receipts/data.ts";

// Only the desktop event receives this projection. No media, credentials or full snapshots.
export function actionAudit(
  tool: string,
  args: Row,
  out: Row,
  before: Row | undefined,
  decode: (id: string) => string,
) {
  const version = out.committed_version;
  const changes = Array.isArray(out.diffs)
    ? out.diffs.map((d: Row) => ({
        kind: d.kind,
        summary: d.summary,
        track: d.affected_track_id ?? undefined,
        clip: d.affected_clip_id ?? undefined,
      }))
    : [];
  const groups: Row[] = tool === "apply_project_edits" && Array.isArray(args.groups) ? args.groups : [];
  const accepted = groups.filter((_, i) => !out.accepted_groups || out.accepted_groups.includes(i));
  const steps: Row[] = groups.length
    ? accepted.flatMap((g) => g.steps ?? [])
    : tool === "apply_project_edits" && Array.isArray(args.steps)
      ? args.steps
      : tool === "load_instruments" && Array.isArray(args.assignments)
        ? args.assignments.map((a: Row, i: number) => ({
            tool: "set_track_source", args: a, reply: out.instruments?.[i],
          }))
        : [{ tool, args }];
  const aliases = new Map<string, Row>();
  function resolve(id: string | undefined, field: string) {
    if (!id?.startsWith?.("$")) return id;
    const [name, key] = id.split(".");
    return aliases.get(name)?.[key ?? field];
  }
  const entities = steps.map((step, i) => {
    const a = step.args ?? {},
      reply = step.reply ?? out.steps?.[i] ?? out;
    if (step.as) aliases.set("$" + step.as, reply);
    const t =
      a.track_id ??
      a.destination?.track_id ??
      a.lane?.track_id ??
      (typeof a.target === "string" && a.target !== "master" ? a.target : undefined);
    const c = a.clip_id ?? a.destination?.clip_id;
    const track = reply.track_id ?? resolve(t, "track_id");
    const clip = reply.clip_id ?? resolve(c, "clip_id");
    const old = before?.tracks?.find((v: Row) => decode(v.id) === track);
    const prior = old?.clips.find((v: Row) => decode(v.id) === clip);
    const notes = a.notes ?? a.patches;
    const section = a.section ?? before?.sections?.find((s: Row) => decode(s.id) === a.section_id);
    const start =
      section?.start_beat ??
      section?.start ??
      a.clip_start_beat ??
      a.start_beat ??
      a.range?.start_beat ??
      prior?.start;
    const dur =
      section?.duration_beats ??
      section?.duration ??
      a.clip_duration_beats ??
      a.duration_beats ??
      prior?.duration;
    const end = a.end_beat ?? a.range?.end_beat ?? (start != null && dur != null ? start + dur : undefined);
    const kind = step.tool === "edit_arrangement" ? a.type : step.tool;
    const points = a.lane?.points ?? a.points;
    const mix = a.mixer ?? a;
    const controls = Object.fromEntries(
      ["volume_db", "pan", "mute", "solo", "output_bus_id"].filter((k) => mix[k] != null).map((k) => [k, mix[k]]),
    );
    return {
      kind,
      track,
      clip,
      start,
      end,
      trackName: old?.name ?? (kind === "add_track" ? a.name : a.target === "master" ? "主输出" : undefined),
      title: section?.name ?? a.name ?? a.clip_name,
      unconfirmed: !version && !args.preview && !!(out.error || out.stale || out.denied || out.deferred),
      tempo: a.tempo_map?.map((p: Row) => p.bpm),
      clipName: prior?.name ?? a.clip_name,
      source: reply.plugin_name ? [reply.plugin_name, reply.name].filter(Boolean).join(" · ") : a.preset ?? a.source?.id ?? a.instrument_id,
      plugin: a.instance_id ?? a.target?.instance_id,
      parameter: a.param_id ?? a.target?.param_id,
      lane: (a.target ?? a.lane?.target)?.type,
      controls: Object.keys(controls).length ? controls : undefined,
      lyrics: a.lyrics?.text ?? a.lyrics?.syllables?.map((s: Row) => s.text).join(""),
      noteCount: notes?.length ?? a.note_ids?.length,
      removed: kind === "delete_clip" || kind === "delete_track",
      notes: Array.isArray(notes)
        ? notes.slice(0, 64).map((n: Row) => {
            if (Array.isArray(n)) return { pitch: n[0], start: n[1], duration: n[2], velocity: n[3] };
            const was = prior?.notes.find((v: Row) => decode(v.id) === n.note_id);
            return {
              id: n.note_id,
              pitch: n.pitch ?? was?.pitch,
              start: n.start_beat ?? was?.start,
              duration: n.duration_beats ?? was?.duration,
              velocity: n.velocity == null ? undefined : Math.round(n.velocity * 127),
              before: was
                ? { pitch: was.pitch, duration: was.duration, velocity: was.velocity, start: was.start }
                : undefined,
            };
          })
        : undefined,
      points: Array.isArray(points)
        ? points
            .filter((_: unknown, j: number) => j % Math.ceil(points.length / 64) === 0)
            .map((x: Row) => [x.beat, x.value])
        : undefined,
      events: a.events?.length,
      count: reply.render_summary,
      from: prior ? { start: prior.start, duration: prior.duration } : undefined,
    };
  });
  const tel = out.telemetry;
  const audio = out.audio_render;
  const obs = out.observed_parameter;
  const mismatch =
    obs?.value != null && args.normalized_value != null && Math.abs(obs.value - args.normalized_value) > 0.0001;
  return {
    version,
    skippedGroups: version && groups.length ? groups.length - accepted.length : undefined,
    entities,
    changes,
    preview: args.preview === true || out.preview === true,
    pending: out.render_scheduled === true,
    checkpoint: out.checkpoint,
    persisted: out.persisted,
    asset: audio?.id ?? out.audio_id,
    parameter: obs
      ? { name: obs.name, requested: args.normalized_value, actual: obs.value, text: obs.text, mismatch }
      : undefined,
    render: tel
      ? {
          duration: tel.duration_sec,
          lufs: tel.integrated_lufs,
          peak: tel.true_peak_dbtp,
          tracks: tel.track_metrics?.length,
          silent: tel.track_metrics?.filter((t: Row) => t.peak_dbfs <= -92).map((t: Row) => t.track_name),
          wave: tel.waveform_peaks?.filter(
            (_: unknown, i: number) => i % Math.max(1, Math.ceil(tel.waveform_peaks.length / 128)) === 0,
          ),
        }
      : undefined,
    listen:
      tool === "listen"
        ? {
            samples: args.samples?.map((s: Row) => ({
              id: s.id,
              label: s.label,
              start: s.start_seconds,
              end: s.end_seconds,
            })),
            text: out.text,
          }
        : undefined,
    links: (out.result?.candidates ?? out.candidates)
      ?.slice?.(0, 8)
      .map((s: Row) => ({ title: s.title, url: s.url })),
  };
}

export type AudioOrigin = { start: number; tempo: Row[]; track?: string; clip?: string };
export function locateHearing(
  h: Hearing,
  origins: Map<string, AudioOrigin>,
  view: Row | undefined,
  decode: (s: string) => string,
) {
  if (!h.id || h.start == null || h.end == null || h.status === "failed") return;
  let origin = origins.get(h.id);
  if (!origin && view) {
    const track = view.tracks.find(
      (t: Row) => decode(t.id) === h.id || t.clips.some((c: Row) => decode(c.id) === h.id),
    );
    const clip = track?.clips.find((c: Row) => decode(c.id) === h.id);
    const section = view.sections.find((s: Row) => decode(s.id) === h.id);
    const start =
      h.range?.start_beat ??
      clip?.start ??
      section?.start ??
      (track
        ? Math.min(...track.clips.filter((c: Row) => !c.muted).map((c: Row) => c.start))
        : decode(view.id) === h.id
          ? 0
          : undefined);
    if (start != null && Number.isFinite(start))
      origin = { start, tempo: view.tempoMap, track: track && decode(track.id), clip: clip && h.id };
  }
  if (!origin) return;
  const tempo = origin.tempo as { beat: number; bpm: number }[];
  const t = tempoAt(tempo, origin.start, false);
  return {
    track: origin.track,
    clip: origin.clip,
    start: tempoAt(tempo, t + h.start, true),
    end: tempoAt(tempo, t + h.end, true),
  };
}
