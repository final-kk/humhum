import { tr, type MessageKey } from "../../i18n/index.ts";
import { midiToNoteName, type TimeSignaturePoint } from "../../types/schema.ts";
import { buildMeterMap, musicalPosition } from "../../types/meter.ts";

const globalLabels = {
  project_name: "common.projectName", constraints: "common.constraints", takes: "proposals.reviewTakes",
  frozen_outputs: "proposals.reviewFrozen", composition: "proposals.reviewComposition",
  sample_rate: "audio.sampleRate", tempo: "create.tempo", meter: "proposals.reviewMeter",
  key: "proposals.reviewKey", sections: "common.section", loop_region: "proposals.reviewLoop",
  project_end: "proposals.reviewEnd",
} satisfies Record<string, MessageKey>;

export function globalNames(review: ApprovalReview) {
  return review.global.map(key => tr(globalLabels[key]));
}

type Counts = {
  total: number; added: number; removed: number;
  pitch: number; velocity: number; timing: number; expression: number;
};
type Change = "added" | "removed" | "updated";
type Note = { beat: number; duration: number; pitch: number; velocity: number; channel: number };
type NoteEdit = { before: Note | null; after: Note | null; expression: boolean };
type ClipReview = {
  name: string; change: Change; start_beat: number; notes: Counts; edits: NoteEdit[];
  vocal: boolean; lost_bindings: number; controllers: boolean; structure: boolean;
};
export type TrackReview = {
  name: string; change: Change; notes: Counts; clips: ClipReview[];
  mixer: boolean; effects: boolean; source: boolean; routing: boolean; structure: boolean;
};
export type ApprovalReview = {
  track_count: number; tracks: TrackReview[]; notes: Counts;
  removed_tracks: number; added_tracks: number; clip_count: number; removed_clips: number; added_clips: number;
  lyric_clips: number; lost_bindings: number; controllers: number; sources: number; mixers: number;
  effects: number; routing: boolean; automation: boolean; master: boolean;
  shared: boolean; shared_buses: string[]; removed_expression: number; removed_automation: number;
  chords: { before: string | null; after: string | null; beat: number }[]; chord_count: number;
  meter: TimeSignaturePoint[]; global: (keyof typeof globalLabels)[]; structure: boolean; truncated: boolean;
  played: {
    added: number; removed: number; pitches: number; onsets: number; durations: number;
    velocities: number; expression: number;
  };
};

export const join = (...values: (string | false | undefined)[]) => values.filter(Boolean).join(" · ");
const amount = (key: MessageKey, n: number) => n ? tr(key, { n }) : "";
export const changeLabel = (change: Change) => tr(change === "added" ? "proposals.reviewAdded"
  : change === "removed" ? "proposals.reviewRemoved" : "proposals.reviewUpdated");

export function noteCounts(n: Counts) {
  return join(amount("proposals.reviewPitch", n.pitch), amount("proposals.reviewTiming", n.timing),
    amount("proposals.reviewVelocity", n.velocity), amount("proposals.reviewStyle", n.expression),
    amount("proposals.reviewAdd", n.added), amount("proposals.reviewRemove", n.removed))
    || amount("proposals.reviewNotesTotal", n.total);
}

export function playedCounts(n: ApprovalReview["played"]) {
  return join(amount("proposals.reviewPitch", n.pitches), amount("proposals.reviewStarts", n.onsets),
    amount("proposals.reviewLength", n.durations), amount("proposals.reviewVelocity", n.velocities),
    amount("proposals.reviewStyle", n.expression), amount("proposals.reviewAdd", n.added),
    amount("proposals.reviewRemove", n.removed));
}

export function risks(r: ApprovalReview) {
  return [
    join(amount("proposals.reviewRiskTrack", r.removed_tracks), amount("proposals.reviewRiskClip", r.removed_clips),
      amount("proposals.reviewRiskSource", r.sources)),
    join(amount("proposals.reviewLost", r.lost_bindings), amount("proposals.reviewLostExpression", r.removed_expression),
      amount("proposals.reviewLostAutomation", r.removed_automation)),
    r.shared ? tr("proposals.reviewShared") : "",
  ].filter(Boolean);
}

export function soundChanges(t: TrackReview) {
  return join(t.mixer && tr("proposals.reviewMix"), t.effects && tr("proposals.reviewEffects"),
    t.source && tr("proposals.reviewSource"), t.routing && tr("proposals.reviewRouting"),
    t.clips.some(c => c.controllers) && tr("proposals.reviewController"));
}

export function categories(r: ApprovalReview) {
  const globals = globalNames(r);
  const sound = join(r.mixers > 0 && tr("proposals.reviewMix"), r.effects > 0 && tr("proposals.reviewEffects"),
    r.sources > 0 && tr("proposals.reviewSource"), r.routing && tr("proposals.reviewRouting"),
    r.controllers > 0 && tr("proposals.reviewController"), r.master && tr("proposals.reviewMaster"),
    r.automation && tr("proposals.reviewAutomation"));
  const structure = join(r.added_tracks + r.removed_tracks > 0 && join(tr("proposals.reviewTrack"),
    amount("proposals.reviewAdd", r.added_tracks), amount("proposals.reviewRemove", r.removed_tracks)),
    r.added_clips + r.removed_clips > 0 && join(tr("proposals.reviewClips", { n: r.clip_count }),
      amount("proposals.reviewAdd", r.added_clips), amount("proposals.reviewRemove", r.removed_clips)));
  return [
    { kind: "notes", label: tr("proposals.reviewNotes"), summary: noteCounts(r.notes) },
    { kind: "voice", label: tr("proposals.reviewVoice"), summary: amount("proposals.reviewLyrics", r.lyric_clips) },
    { kind: "chords", label: tr("proposals.reviewChords"), summary: amount("proposals.reviewChordCount", r.chord_count) },
    { kind: "sound", label: tr("proposals.reviewSound"), summary: sound },
    { kind: "structure", label: tr("proposals.reviewStructure"), summary: structure || (r.structure && tr("proposals.reviewUpdated")) },
    { kind: "global", label: tr("proposals.reviewSettings"), summary: join(...globals.slice(0, 2),
      globals.length > 2 && tr("proposals.reviewExtra", { n: globals.length - 2 })) },
  ].filter(item => item.summary);
}

export function positionLabel(meter: ReturnType<typeof buildMeterMap>, beat: number) {
  return tr("proposals.reviewPosition", musicalPosition(meter, beat));
}

const round = (x: number) => Number(x.toFixed(5));
export function describeNote(edit: NoteEdit, meter: ReturnType<typeof buildMeterMap>) {
  const a = edit.before, b = edit.after;
  const n = a ?? b!;
  const position = positionLabel(meter, n.beat);
  const pitch = midiToNoteName(n.pitch);
  if (!a || !b) return { position, text: join(changeLabel(a ? "removed" : "added"), pitch,
    tr("proposals.reviewDuration", { n: round(n.duration) })) };
  return {
    position,
    text: join(a.pitch === b.pitch ? pitch : pitch + " → " + midiToNoteName(b.pitch),
      a.beat !== b.beat && "→ " + positionLabel(meter, b.beat),
      a.duration !== b.duration && tr("proposals.reviewDuration", { n: round(a.duration) + " → " + round(b.duration) }),
      a.velocity !== b.velocity && tr("proposals.reviewVelocity", { n: round(a.velocity) + " → " + round(b.velocity) }),
      a.channel !== b.channel && tr("common.channel") + " " + a.channel + " → " + b.channel,
      edit.expression && tr("proposals.reviewExpression")),
  };
}
