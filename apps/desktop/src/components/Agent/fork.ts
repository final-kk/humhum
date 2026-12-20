import { tr } from "../../i18n/index.ts";
import type { Session, Turn } from "./agentStore";
import type { ProjectVersion } from "../../types/schema";
import { stripNodeMarkers } from "./turnDocument.ts";

export function endpoint(turn: Turn) {
  return turn.progress?.version ?? turn.steps?.at(-1)?.version;
}
export function forkSession(
  source: Session,
  until: string,
  now: number,
  id: string,
  current: ProjectVersion,
  diff: string,
) {
  const at = source.turns.findIndex((t) => t.id === until);
  if (at < 0 || source.turns[at].lifecycle === "running") throw Error(tr("fork.completed"));
  const origin = endpoint(source.turns[at]);
  const turns: Turn[] = source.turns.slice(0, at + 1).map((t, i) => {
    const feedback = t.trace.filter((x) => x.questionAnswer).map((x) => JSON.stringify(x.questionAnswer));
    const changes = t.trace
      .filter((x) => x.summary && x.result && x.state === "complete")
      .map((x) => x.summary)
      .slice(-8);
    const text = [stripNodeMarkers(t.markdown), ...feedback, ...changes, i === at ? diff : ""]
      .filter(Boolean)
      .join("\n");
    return {
      id: crypto.randomUUID(),
      createdAt: t.createdAt,
      completedAt: t.completedAt,
      user: t.user,
      markdown: text || tr("fork.original"),
      references: [],
      nodes: {},
      usage: [],
      trace: [],
      lifecycle: "done",
      inherited: true,
      steps: t.steps?.slice(-1).map((s) => ({ step: s.step, version: s.version })),
    };
  });
  const session: Session = {
    id,
    title: (tr("fork.namePrefix") + source.title).slice(0, 64),
    archived: false,
    createdAt: now,
    lastActivityAt: now,
    mode: source.mode,
    chatModel: source.chatModel,
    reasoning: source.reasoning,
    projectId: source.projectId,
    projectName: source.projectName,
    fork: { session: source.id, turn: until, origin, current, diff },
    turns,
    history: {
      schema: 3,
      turns: turns.map((t) => ({
        id: t.id,
        request: t.user,
        replies: [{ role: "assistant", content: t.markdown }],
      })),
    },
  };
  return session;
}
