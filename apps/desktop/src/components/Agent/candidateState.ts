import type { ProjectVersion } from "../../types/schema.ts";
import type { Trace, Turn } from "./agentStore.ts";
import { questionBatches } from "./questionState.ts";
import { questionAudioId } from "./renderAudioState.ts";

export type CandidateEntry = {
  name: string;
  audio_id: string | null;
  error?: string | null;
  lufs: number | null;
  seconds?: number | null;
  audition_only?: boolean;
  patches: { note_id: string }[];
  trial?: { mix?: unknown[] } | null;
};

export type CandidateAdoption = { version: ProjectVersion; parts: [number, string[]][] };

export type CandidateGroup = {
  id: string;
  base: ProjectVersion;
  created: number;
  rebuilt_from?: string | null;
  parent?: { candidate_id: string; index: number } | null;
  parent_name?: string | null;
  track_name?: string | null;
  bar_start?: number | null;
  bar_end?: number | null;
  solo: boolean;
  shared_mix?: boolean;
  selection: {
    track_id: string;
    clip_id: string;
    note_ids: string[];
    range: { start_beat: number; end_beat: number };
  };
  entries: CandidateEntry[];
  adoptions: CandidateAdoption[];
};

function validId(id: unknown): id is string {
  return typeof id === "string" && id.length > 0;
}

export function fromCandidateTool({ name, result }: Pick<Trace, "name" | "result">): string[] {
  if (name !== "create_note_candidates" && name !== "execute_script") return [];
  const data = result as {
    candidate_id?: string;
    candidateGroups?: string[];
    actions?: { tool?: string; error?: unknown; candidateId?: string }[];
  } | undefined;
  if (Array.isArray(data?.candidateGroups)) return data.candidateGroups.filter(validId);
  if (name === "create_note_candidates") return validId(data?.candidate_id) ? [data.candidate_id] : [];
  if (!Array.isArray(data?.actions)) return [];
  return data.actions.flatMap(action => action?.tool === "create_note_candidates" &&
    !action.error && validId(action.candidateId) ? [action.candidateId] : []);
}

// Keep the same card mounted as a tool result turns into a pending question and then history.
export function turnCandidates(trace: Trace[], context = trace) {
  const ids = new Set(trace.flatMap(fromCandidateTool));
  for (const batch of questionBatches(trace)) {
    for (const q of batch.questions) {
      if (validId(q.candidate_id) && !questionAudioId(q, context)) ids.add(q.candidate_id);
    }
  }
  return [...ids];
}

// A feedback turn is staged before the host validates the recording. If it is
// rejected, the original comparison must retain its editor and marked draft.
export function candidateReadOnly(
  turnId: string,
  turns: readonly Pick<Turn, "id" | "trace" | "candidateFeedback">[],
  groups: readonly Pick<CandidateGroup, "id" | "rebuilt_from" | "adoptions">[],
  startingRun?: string,
) {
  const last = turns.at(-1);
  const current = last?.candidateFeedback && last.id === startingRun ? turns.at(-2) : last;
  if (current?.id !== turnId || groups.some(group => group.adoptions.length > 0)) return true;
  return questionBatches(current.trace).some(batch => !batch.pending && !batch.timedOut &&
    batch.questions.some(q => q.candidate_id && !questionAudioId(q, current.trace) &&
      groups.some(group => group.id === q.candidate_id || group.rebuilt_from === q.candidate_id) &&
      batch.responses.some(response => response.id === q.id)));
}

export function isPlayable(entry: CandidateEntry) {
  return !!entry.audio_id && !entry.error && entry.lufs != null && Number.isFinite(entry.lufs) && entry.lufs > -69.9;
}

export function adoptionParts(
  group: Pick<CandidateGroup, "entries" | "selection" | "parent">, index: number,
): CandidateAdoption["parts"] {
  const entry = group.entries[index];
  if (!entry || !isPlayable(entry) || !entry.patches.length) return [];
  // Older groups flagged any temporary mix. New mix-only children can inherit the parent's patches.
  if (group.parent ? entry.audition_only : index === 0) return [];
  return [[index, group.selection.note_ids]];
}

export function matchedGain(entries: CandidateEntry[], entry: CandidateEntry) {
  if (!isPlayable(entry)) return 0;
  const quietest = Math.min(...entries.filter(isPlayable).map(e => e.lufs!));
  return Math.min(1, 10 ** ((quietest - entry.lufs!) / 20));
}
