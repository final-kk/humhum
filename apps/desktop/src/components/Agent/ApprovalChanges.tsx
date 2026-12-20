import { ChevronRight, TriangleAlert } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { tr } from "../../i18n/index.ts";
import { buildMeterMap } from "../../types/meter.ts";
import type { Trace } from "./agentStore";
import {
  categories, changeLabel, describeNote, globalNames, join, noteCounts, playedCounts, positionLabel, risks, soundChanges,
  type ApprovalReview, type TrackReview,
} from "./approvalReview";

type Changes = Pick<Trace, "review" | "diffs" | "name">;
type Meter = ReturnType<typeof buildMeterMap>;

function matches(track: TrackReview, kind: string) {
  switch (kind) {
    case "notes": return track.notes.total > 0;
    case "voice": return track.clips.some(c => c.vocal || c.lost_bindings);
    case "sound": return Boolean(soundChanges(track));
    case "structure": return track.structure;
    default: return true;
  }
}

function TrackChanges({ track, kind, meter, first }: { track: TrackReview; kind: string; meter: Meter; first: boolean }) {
  const [open, setOpen] = useState(first);
  const clips = track.clips.filter(c => {
    switch (kind) {
      case "notes": return c.notes.total > 0;
      case "voice": return c.vocal || c.lost_bindings;
      case "sound": return c.controllers;
      case "structure": return c.structure;
      default: return true;
    }
  });
  const label = kind === "notes" ? tr("proposals.reviewNotesTotal", { n: track.notes.total })
    : kind === "sound" ? soundChanges(track)
    : kind === "structure" ? changeLabel(track.change) : tr("proposals.reviewClips", { n: clips.length });
  return <div>
    <button type="button" className="review-track" disabled={!clips.length} aria-expanded={clips.length ? open : undefined} onClick={() => setOpen(!open)}>
      {clips.length ? <ChevronRight size={13} /> : <span />}<strong>{track.name}</strong><span>{label}</span>
    </button>
    {open && clips.map((clip, index) => {
      const title = join(clip.name, positionLabel(meter, clip.start_beat));
      if (kind !== "notes") return <div className="review-line" key={index}>
        <span>{title}</span>
        <span>{kind === "voice" ? (clip.lost_bindings ? tr("proposals.reviewLost", { n: clip.lost_bindings }) : tr("proposals.reviewLyric"))
          : kind === "sound" ? tr("proposals.reviewController") : changeLabel(clip.change)}</span>
      </div>;
      return <details className="review-clip" key={index} open={index === 0}>
        <summary>{title}<span>{noteCounts(clip.notes)}</span></summary>
        {clip.edits.map((edit, i) => {
          const { position, text } = describeNote(edit, meter);
          return <div className="review-line" key={i}><span>{position}</span><span>{text}</span></div>;
        })}
      </details>;
    })}
  </div>;
}

function Breakdown({ review, kind }: { review: ApprovalReview; kind: string }) {
  const meter = buildMeterMap(review.meter);
  if (kind === "global") return globalNames(review).map(name => <div className="review-line" key={name}>
    <span>{name}</span><span>{tr("proposals.reviewUpdated")}</span></div>);
  if (kind === "chords") return review.chords.map((chord, i) =>
    <div className="review-line" key={i}><span>{positionLabel(meter, chord.beat)}</span>
      <span>{chord.before ?? "—"} → {chord.after ?? "—"}</span></div>);
  const tracks = review.tracks.filter(t => matches(t, kind));
  const global = kind === "sound" && join(review.master && tr("proposals.reviewMaster"),
    review.automation && tr("proposals.reviewAutomation"), review.routing && tr("proposals.reviewRouting"),
    ...review.shared_buses);
  return <>
    {global && <div>{global}</div>}
    {tracks.map((track, i) => <TrackChanges key={i} first={i === 0} track={track} meter={meter} kind={kind} />)}
    {!global && !tracks.length && <div>{tr("proposals.reviewNoDetails")}</div>}
  </>;
}

function TechnicalChanges({ review, diffs, description }: Pick<Changes, "review" | "diffs"> & { description?: string }) {
  const played = review && playedCounts(review.played);
  return <>
    {description && <div className="review-intent-full">{description}</div>}
    {played && <div><strong>{tr("proposals.reviewPlayed")}</strong><div>{played}</div></div>}
    {!!diffs?.length && <ol>{diffs.map((d, index) => <li key={index}>{d.summary}</li>)}</ol>}
  </>;
}

export function ApprovalChanges({ tool, description, warnings = [] }: {
  tool: Changes; description?: string; warnings?: string[];
}) {
  const [open, setOpen] = useState<string>();
  const id = useId();
  const { review, diffs, name } = tool;
  const notices = [...warnings, ...(review ? risks(review) : [])];
  const items = review ? categories(review) : [];
  const send = name === "judge_audio" || name === "listen";
  const parameters = name === "set_vst3_parameter" || name === "set_vst3_parameters";
  const intent = useRef<HTMLDivElement>(null);
  const [clipped, setClipped] = useState(false);
  useLayoutEffect(() => {
    const el = intent.current;
    if (!el) return;
    const measure = () => setClipped(el.scrollHeight > el.clientHeight + 1);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [description]);
  const technical = review || (diffs?.length && !warnings.includes(diffs[0].summary)) || (description && clipped);
  const scope = review && join(review.track_count > 0 && tr("proposals.reviewTracks", { n: review.track_count }),
    review.clip_count > 0 && tr("proposals.reviewClips", { n: review.clip_count }));
  if (technical) {
    const label = send ? tr("proposals.reviewAudio") : parameters ? tr("proposals.reviewParams")
      : !review && !diffs?.length ? tr("proposals.reviewIntentMore") : tr("proposals.reviewMore");
    items.push({ kind: "technical", label, summary: !review && diffs?.length ? tr("proposals.reviewCount", { n: diffs.length }) : "" });
  }
  if (!items.length && !description && !notices.length) return null;
  return <div className="review-body">
    {description && <div ref={intent} className="review-description" title={clipped ? description : undefined}>{description}</div>}
    {scope && <div className="review-scope">{scope}</div>}
    {notices.length > 0 && <div className="review-risks">
      <TriangleAlert size={13} aria-hidden /><div>{notices.map((warning, i) => <div key={i}>{warning}</div>)}</div>
    </div>}
    {items.map(item => {
      const active = open === item.kind;
      const raw = item.kind === "technical";
      return <div key={item.kind}>
        <button type="button" className={"review-category" + (raw ? " review-technical" : "")}
          data-kind={item.kind} aria-expanded={active} aria-controls={active ? id : undefined}
          onClick={() => setOpen(active ? undefined : item.kind)}>
          <strong>{item.label}</strong><span>{item.summary}</span><ChevronRight size={13} />
        </button>
        {active && <div id={id} className="review-scroll" role="region" tabIndex={0} aria-label={item.label}>
          {review?.truncated && !raw && <div className="review-limit">{tr("proposals.reviewDetailLimit")}</div>}
          {raw ? <TechnicalChanges review={review} diffs={diffs} description={clipped ? description : undefined} />
            : review && <Breakdown review={review} kind={item.kind} />}
        </div>}
      </div>;
    })}
  </div>;
}
