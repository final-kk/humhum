import type { Conversation, Snapshot, Ledger } from "../../protocol.ts";
import type { Row } from "../receipts/data.ts";

export function scopeOf(s: Snapshot) {
  return JSON.stringify([
    s.project_id,
    s.version.branch,
    s.composition?.intent ?? "context",
    s.creativeMemory?.generation,
  ]);
}

// Chat transcripts and undo history stay intact. Never summarize a prior generation
// into a fresh prompt, including after switching models or forking a conversation.
export function currentHistory(history: Conversation, s: Snapshot): Conversation {
  const memoryScope = scopeOf(s);
  if (
    s.composition?.intent === "off" ||
    (history.memoryScope && history.memoryScope !== memoryScope) ||
    (!history.memoryScope && s.creativeMemory && s.creativeMemory.generation !== "0/0")
  )
    return { schema: 3, turns: [], memoryScope };
  return { ...history, memoryScope };
}

export function retrieve(s: Snapshot) {
  if (!s.creativeMemory || s.composition?.intent === "off") return [];
  const targets = new Set([...(s.activeSections ?? []), ...s.references.flatMap((r) => [r.id, r.clip_id])]);
  const candidates = new Set(Array.isArray(s.experiments) ? s.experiments.map((r) => r.id) : []);
  const relevant = s.creativeMemory.entries.filter(
    ({ note, branch }) =>
      (!branch || branch === s.version.branch) &&
      (!note.target || (note.scope === "candidate" ? candidates : targets).has(note.target)),
  );
  const rank = ({ note }: Ledger["entries"][number]) => Number(note.pinned) * 2 + Number(!!note.target);
  relevant.sort((a, b) => rank(b) - rank(a) || b.updated_at - a.updated_at);
  const selected = [];
  let available = 3200;
  for (const { note, source } of relevant) {
    const row = { ...note, source };
    const size = JSON.stringify(row).length;
    if (size > available) continue;
    available -= size;
    selected.push(row);
  }
  return selected;
}

// Only matched, current, selection-specific evidence can suggest a choice.
// A disagreement is an explicit request for review, never an inferred lock.
export function review(s: Snapshot) {
  if (s.composition?.intent !== "active" || !Array.isArray(s.experiments)) return;
  return s.experiments.flatMap((trial: Row) => {
    const votes: Row[] = trial.preferences_only_for_this_selection ?? [];
    if (!votes.length) return [];
    const choices = [...new Set(votes.filter((v) => v.matched).map((v) => v.choice))];
    const current =
      !!s.version.head_commit &&
      trial.base?.head_commit === s.version.head_commit &&
      trial.base?.branch === s.version.branch;
    const clear = current && choices.length === 1 && votes.every((v) => v.matched);
    return [
      {
        candidate: trial.id,
        clip: trial.clip_id,
        range: trial.range,
        status: !current ? "recheck" : clear ? "preview_preference" : "compare_or_ask",
        ...(clear ? { choice: choices[0] } : {}),
        approval: false,
      },
    ];
  });
}
export function visible(s: Snapshot) {
  const { creativeMemory: _ledger, activeSections: _sections, ...state } = s;
  return {
    ...state,
    experiments: s.composition?.intent === "off" ? undefined : s.experiments,
    review: review(s),
  };
}
