import type { TurnStatus } from "./turnStatus.ts";
import type { CandidateFeedback } from "./candidateFeedback";
import { questionBatch, questionBatches, type Answers, type QuestionDraft } from "./questionState.ts";
import { markEvent, rewindProse, toolGroup } from "./turnTimeline.ts";
import { tr } from "../../i18n/index.ts";
import type { AgentExecution } from "../../../agent/protocol.ts";
import { defaultExecution } from "./executionMode";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { forkSession } from "./fork";
import { isTauriRuntime } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import type { AudioArtifact, Conversation, SourceAttachment, SourcePin } from "../../../agent/protocol.ts";
import { type AgentConfig, type ModelRef, type Reasoning } from "../../../agent/modelCatalog.ts";
import type { BeatRange, ProjectState, ProjectVersion, VocalRenderSummary } from "../../types/schema";
import type { AudioCardMessage } from "./AudioCard";
import { interruptTurn, persistentToolResult } from "./interruptedTurn";
import { deliverListening, finishListening, recordListening, type ListeningDelivery } from "./listeningState";
import { labelSourceCalls, type SourceLabel } from "./sourceLabels";
import { composeReferences, referenceKey } from "./agentReferences";
import { appendNodeMarker, makeNodeMarker, finalizeThinkingNodes, sanitizeNodeId, type ChatNode } from "./turnDocument";

export type ApprovalMode = "proposal" | "session" | "full";


export const DRAFT_SESSION_KEY = "__draft__";
export function sessionDraftKey(activeId: string | null) {
  return activeId ?? DRAFT_SESSION_KEY;
}

export interface AgentReference {
  kind: string;
  id: string;
  label: string;
  track_id?: string;
  clip_id?: string;
  start_beat?: number;
  end_beat?: number;
  details?: Record<string, unknown>;
  available?: boolean;
}

export interface SettingsView { settings: AgentConfig; credentials: Record<string,string> }
interface ProposalReview { range: BeatRange; groups: string[] }
export type AuditionSide = "a" | "b";
export interface ProposalExcerpt { id: string; lufs: number; seconds: number; tempo_changed?: boolean }
export interface ProposalComparison { a?: ProposalExcerpt; b?: ProposalExcerpt; a_error?: string; b_error?: string }
interface ProposalPreview { selection: number[]; loading?: boolean; error?: string; comparison?: ProposalComparison }

export interface Trace {
  questionAnswer?: unknown;
  queuedAt?: number;
  startedAt?: number;
  finishedAt?: number;
  bytes?: { raw: number; model: number };
  callId: string;
  name: string;
  input?: unknown;
  result?: unknown;
  sourceLabel?: SourceLabel;
  diffs?: { summary: string; movement?: { branch: string; from: string; to: string } }[];
  review?: import("./approvalReview").ApprovalReview;
  reviewSelection?: number[];
  approvalId?: number;
  proposal?: ProposalReview;
  proposalPreview?: ProposalPreview;
  savedProposalId?: string;
  proposalSaveError?: string;
  savingProposal?: boolean;
  reviewedVersion?: ProjectVersion;
  summary?: string;
  targets?:import("../../store/studioLink").Target[];
  hearing?:import("../../../agent/media/listen").Hearing[];
  listening?: ListeningDelivery;
  state: "pending" | "running" | "complete" | "partial" | "failed" | "denied" | "stale" | "deferred" | "cancelled" | "unconfirmed";
  phase?: "queued" | "validating" | "executing";
  decisionRequested?: "approved" | "denied";
  step?: number;
}

export interface AgentStep {
  harnessMode?: AgentExecution;
  step: number;
  version?: ProjectVersion;
  injected?: boolean;
  referenceCount?: number;
  estimatedInput?: number;
  budget?: number;
  firstVisibleMs?: number;
}

interface StepBoundary {
  step: number;
  markdownLength: number;
  nodeIds: string[];
}

export interface ModelAttempt {
  step: number;
  attempt: number;
  status: "running" | "complete" | "failed" | "cancelled" | "disconnected";
  startedAt: number;
  lastProgressAt?: number;
  elapsedMs?: number;
  firstVisibleMs?: number;
  firstTextMs?: number;
  characters?: number;
  message?: string;
  draft?: string;
  estimatedInput?: number;
  inputTokens?: number;
  outputTokens?: number;
  cachedTokens?: number;
  delayMs?: number;
  wire?: { tools: string; system: string; cacheKey: string; messages: number; prefixMessages: number; prefixBytes: number; requestBytes: number };
}
type WireUsage = Pick<AgentEvent, "wireCommon" | "wirePrevious" | "wireReason" | "wireBytes" | "wireKey" | "wireGapMs">;

interface ActionStatus {callId:string;tool:string;revision?:number;reason?:string;current?:boolean}
interface Progress {version?:ProjectVersion;steps:number;calls:number;ms:number;cost?:number;warning?:string;recovery?:{recent:ActionStatus[];failed:ActionStatus[];pending:ActionStatus[]}}
import type {Service} from "../../../agent/runtime/telemetry/cost";
export interface Turn {
  memoryKeys?:string[];
  services?:Service[];
  inherited?:boolean;
  progress?:Progress;
  id: string;
  user: string;
  candidateFeedback?: CandidateFeedback;
  createdAt: number;
  completedAt?: number;
  markdown: string;
  nodes: Record<string, ChatNode>;
  references: AgentReference[];
  trace: Trace[];
  attempts?: ModelAttempt[];
  usage: ({ input: number; cached: number; output: number; ms: number; step?: number; thinking?: number; commonMessages?: number; breakReason?: string; attempt?: number } & WireUsage)[];
  retries?: {step?: number; message?: string; draft: string; uncommitted?: boolean}[];
  steps?: AgentStep[];
  status?: TurnStatus;
  error?: string;
  lifecycle?: "running" | "done" | "cancelled" | "failed" | "disconnected";
  compression?: { before: number; after: number; mode?: string; covered?: number };
  model?: string;
  effort?: Reasoning | "persistent";
  promptVersion?: number;
  attachments?: SourceAttachment[];
  stepBoundary?: StepBoundary;
}

export interface Session {
  fork?:{session:string;turn:string;origin?:ProjectVersion;current:ProjectVersion;diff:string};
  mode?: AgentExecution;
  id: string;
  title: string;
  projectId: string | null;
  projectName?: string;
  archived: boolean;
  createdAt?: number;
  lastActivityAt?: number;
  history: Conversation;
  turns: Turn[];
  pins?: AgentReference[];
  excludedReferences?: string[];
  chatModel?: ModelRef;
  reasoning?: Reasoning;
  approval?: ApprovalMode;
}

export interface DraftSessionMeta {
  mode?: AgentExecution;
  pins: AgentReference[];
  excludedReferences: string[];
  chatModel?: ModelRef;
  reasoning?: Reasoning;
  approval: ApprovalMode;
}

const DEFAULT_DRAFT_META: DraftSessionMeta = {
  pins: [],
  excludedReferences: [],
  approval: "proposal",
};

interface AgentEvent {
  characters?: number;
  keys?:string[];
  service?:Service;
  progress?:Progress;
  harnessMode?: AgentExecution;
  continued?: boolean;
  delayMs?: number;
  metrics?: ModelAttempt;
  bytes?: { raw: number; model: number };
  kind: string;
  text?: string;
  message?: string;
  detail?: string;
  model?: string;
  callId?: string;
  name?: string;
  input?: unknown;
  result?: unknown;
  diffs?: Trace["diffs"];
  review?: Trace["review"];
  approvalId?: number;
  proposal?: ProposalReview;
  selection?: number[];
  comparison?: ProposalComparison;
  error?: string;
  loading?: boolean;
  savedProposalId?: string;
  summary?: string;
  targets?:import("../../store/studioLink").Target[];
  hearing?:import("../../../agent/media/listen").Hearing[];
  inputTokens?: number;
  outputTokens?: number;
  inputTokenDetails?: { cacheReadTokens?: number };
  outputTokenDetails?: { reasoningTokens?: number };
  firstVisibleMs?: number;
  elapsedMs?: number;
  before?: number;
  after?: number;
  history?: Conversation;
  chart?: AudioCardMessage;
  audio?: AudioArtifact;
  step?: number;
  referenceCount?: number;
  version?: ProjectVersion;
  injected?: boolean;
  estimatedInput?: number;
  budget?: number;
  effort?: Reasoning | "persistent";
  promptVersion?: number;
  commonMessages?: number;
  wireCommon?: number;
  wirePrevious?: number;
  wireReason?: string;
  wireBytes?: number;
  wireKey?: boolean;
  wireGapMs?: number;
  breakReason?: string;
  attempt?: number;
  mode?: string;
  covered?: number;
  phase?: Trace["phase"];
  segment?: string;
  retry?: number;
  maxRetries?: number;
}

interface AgentStore {
  sessions: Session[];
  sessionsReady: boolean;
  activeId: string | null;
  activeProjectId: string | null;
  activeProjectSessionId: string | null;
  draftMeta: DraftSessionMeta;
  run: { id: string; sessionId: string; mode?: AgentExecution; ready?: boolean; cancelRequested?: boolean } | null;
  settings: SettingsView | null;
  settingsOpen: boolean;
  settingsError: string | null;
  activeSettingsTab: "model" | "proxy" | "hooks";
  drafts: Record<string, string>;
  questionDrafts: Record<string, QuestionDraft>;
  attachmentDrafts: Record<string, SourceAttachment[]>;
  focused: Record<string, AgentReference>;
  compactNext: boolean;
  initialize(): Promise<() => void>;
  initializeSettingsOnly(): Promise<() => void>;
  openSettings(tab?: AgentStore["activeSettingsTab"]): void;
  closeSettings(): void;
  createSession(): void;
  activateProject(projectId: string | null, projectSessionId?: string): void;
  flushForSwitch(): Promise<void>;
  forkAt(turn:string,version:ProjectVersion,diff:string):void;
  selectSession(id: string): void;
  renameSession(id: string, title: string): void;
  archiveSession(id: string): void;
  deleteSession(id: string): Promise<void>;
  setMode(mode: AgentExecution): void;
  setApproval(mode: ApprovalMode): void;
  setChatModel(model: ModelRef | undefined): void;
  setReasoning(reasoning: Reasoning | undefined): void;
  setFocus(reference?: AgentReference, kind?: string): void;
  setCompact(value: boolean): void;
  setDraft(id: string, text: string): void;
  setAttachments(id: string, attachments: SourceAttachment[]): void;
  setSourcePin(id: string, pin?: SourcePin): void;
  pinReference(reference: AgentReference): void;
  togglePin(reference: AgentReference): void;
  removeReference(reference: AgentReference): void;
  send(text: string, persistentModel?: ModelRef, feedback?: CandidateFeedback): Promise<void>;
  sendFeedback(text: string, feedback: CandidateFeedback, signal?: AbortSignal): Promise<void>;
  recordAnswer(runId: string, questionId: string, answers: Answers): void;
  cancel(): Promise<void>;
  previewProposal(callId: string, approvalId: number, selection: number[], regenerate?: AuditionSide): Promise<void>;
  updateProposalExcerpt(callId: string, side: AuditionSide, excerpt: ProposalExcerpt): void;
  saveProposal(callId: string, approvalId: number, selection: number[]): Promise<void>;
  decide(id: number, allowed: boolean, selection?: number[]): Promise<void>;
}

function persistedSession(session: Session): Session {
  const { approval: _approval, ...data } = session;
  return {
    ...data,
    turns: session.turns.map(({ stepBoundary: _sb, status, ...turn }) => ({
      ...turn,
      status: typeof status === "string" ? status : undefined,
      trace: turn.trace.map((trace) => ({
        ...trace,
        result: persistentToolResult(trace.result, trace.name),
      })),
    })),
  };
}

function recoverSession(session: Session): Session {
  if (!session.turns.some((turn) => turn.lifecycle === "running")) return session;
  let history = session.history;
  const turns = session.turns.map((turn) => {
    if (turn.lifecycle !== "running") return turn;
    const recovered = interruptTurn(history, turn, "disconnected", tr("agent.shutdown"));
    history = recovered.history;
    return recovered.turn;
  });
  return { ...session, history, turns };
}

function cleanSessionTitle(prompt: string, attachments: SourceAttachment[]): string {
  const singleLine = prompt.replace(/\s+/g, " ").trim();
  if (singleLine) return singleLine.slice(0, 48);
  return attachments[0]?.name.slice(0, 48) || tr("agent.imageChat");
}

export function selectionReferences(): AgentReference[] {
  const state = useProjectStore.getState();
  const track = state.project?.tracks.find((item) => item.id === state.selectedTrackId);
  const clip = track?.clips.find((item) => item.id === state.selectedClipId);
  return [
    ...(state.project
      ? [
          {
            kind: "branch",
            id: state.activeBranch,
            label: `${state.activeBranch} · r${state.revision}`,
            details: {
              revision: state.revision,
              tempo: state.project.global.tempo_map[0]?.bpm,
              key: state.project.global.key_signature,
            },
          },
        ]
      : []),
    ...(track
      ? [
          {
            kind: "track",
            id: track.id,
            label: track.name,
            track_id: track.id,
            details: { volume_db: track.mixer.volume_db, pan: track.mixer.pan },
          },
        ]
      : []),
    ...(clip
      ? [
          {
            kind: "clip",
            id: clip.id,
            label: clip.name,
            track_id: track?.id,
            clip_id: clip.id,
            start_beat: clip.start_beat,
            end_beat: clip.start_beat + clip.duration_beats,
            details: {
              content: clip.content.type,
              note_count: clip.content.type === "symbolic" ? clip.content.notes.length : undefined,
            },
          },
        ]
      : []),
  ];
}

export function activeReferences(
  state: Pick<AgentStore, "settings" | "focused">,
  session: Pick<Session, "pins" | "excludedReferences"> | undefined,
  live: AgentReference[],
  project: ProjectState | null,
  branch: string
) {
  const automatic = state.settings?.settings.behavior.autoAttachSelection
    ? [...live, ...Object.values(state.focused)]
    : live.filter((item) => item.kind === "branch");
  return composeReferences(session?.pins ?? [], session?.excludedReferences ?? [], automatic, project, branch);
}

export function canUseSession(
  session: Pick<Session, "archived" | "projectId"> | undefined,
  projectId: string | undefined
) {
  return Boolean(session && !session.archived && projectId && session.projectId === projectId);
}

function nextProjectSessionId(sessions: Session[], projectId: string | null | undefined, excludeId?: string): string | null {
  if (!projectId) return null;
  const match = sessions
    .filter((item) => item.id !== excludeId && canUseSession(item, projectId))
    .sort((a, b) => (b.lastActivityAt ?? b.createdAt ?? 0) - (a.lastActivityAt ?? a.createdAt ?? 0))[0];
  return match?.id ?? null;
}

export const useAgentStore = create<AgentStore>((set, get, api) => {
  let waitingFeedback = false;
  const saved = new Map<string, Session>();
  const queued = new Map<string, Session>();
  let saving: Promise<void> | null = null;
  let writeError: string | null = null;
  let saveStream: ReturnType<typeof setTimeout> | undefined;
  const incoming = new Map<string, { next: number; pending: Map<number, AgentEvent> }>();

  interface BufferedDeltas {
    text: string;
    textStep?: number;
    reasoning: Map<string, { step?: number; segment?: string; text: string }>;
    rafId?: number;
  }
  const deltaBuffers = new Map<string, BufferedDeltas>();

  function persist(sessions: Session[]) {
    const instanceId = get().activeProjectSessionId;
    if (!isTauriRuntime() || !instanceId) return;
    for (const session of sessions) {
      if (saved.get(session.id) !== session) queued.set(session.id, session);
    }
    if (saving || !queued.size) return;
    saving = (async () => {
      writeError = null;
      for (const [id, session] of queued) {
        if (instanceId !== get().activeProjectSessionId) return;
        queued.delete(id);
        try {
          await invoke("save_agent_session", { instanceId, id, session: persistedSession(session) });
          if (instanceId === get().activeProjectSessionId) saved.set(id, session);
        } catch (error) {
          if (instanceId !== get().activeProjectSessionId) return;
          writeError = String(error);
          set({ settingsError: tr("agent.saveError") + writeError });
        }
      }
    })().finally(() => {
      saving = null;
      if (queued.size) persist(get().sessions);
    });
  }

  function applyEvents(runId: string, events: AgentEvent[]) {
    const current = get();
    if (current.run?.id !== runId || !events.length) return;
    let terminal = false;
    let persistTier: "stream" | "soon" | "immediate" = "stream";
    for (const event of events) {
      const isTerminal = event.kind === "failed" || event.kind === "cancelled" || event.kind === "done";
      if (isTerminal) terminal = true;
      if (
        isTerminal ||
        event.kind === "checkpoint" ||
        event.kind === "model_retry" ||
        event.kind === "approval" ||
        event.kind === "question_answered" ||
        event.kind === "chart" ||
        event.kind === "audio" ||
        event.kind === "hook_warning"
      ) {
        persistTier = "immediate";
      } else if ((event.kind === "tool_result" || event.kind === "listening_delivered") && persistTier !== "immediate") {
        persistTier = "soon";
      }
    }
    const sessions = current.sessions.map((session) => {
      if (session.id !== current.run?.sessionId) return session;
      let history = session.history;
      let turns = session.turns;
      for (const event of events) {
        if (["done", "checkpoint"].includes(event.kind) && event.history) {
          history = event.history;
        }
        turns = turns.map((turn) => {
          if (turn.id !== runId) return turn;
          if (event.kind === "failed" || event.kind === "cancelled") {
            const recovered = interruptTurn(
              history,
              turn,
              event.kind,
              event.kind === "cancelled" ? tr("agent.stopped") : event.message ?? tr("agent.runFailed")
            );
            history = recovered.history;
            return recovered.turn;
          }
          return updateTurn(turn, event);
        });
      }
      if (events.some((event) => event.name === "set_track_source")) {
        const project = useProjectStore.getState();
        const bound = current.activeProjectSessionId === project.projectVersion?.session_id;
        turns = labelSourceCalls(turns, bound ? project : undefined, true);
      }
      return {
        ...session,
        turns,
        history,
        lastActivityAt: terminal ? Date.now() : session.lastActivityAt,
      };
    });

    const mode = events.filter(e => e.harnessMode).at(-1)?.harnessMode;
    let questionDrafts: typeof current.questionDrafts = terminal ? {} : current.questionDrafts;
    for (const event of events) {
      if (event.kind !== "question_answered") continue;
      const reply = event.result as { question_id?: string } | undefined;
      if (reply?.question_id) {
        if (questionDrafts === current.questionDrafts) questionDrafts = { ...questionDrafts };
        delete questionDrafts[reply.question_id];
      }
    }
    set({ sessions, questionDrafts, run: terminal ? null : mode ? { ...current.run, mode } : current.run });

    if (persistTier === "immediate") {
      clearTimeout(saveStream);
      saveStream = undefined;
      persist(sessions);
    } else if (persistTier === "soon") {
      clearTimeout(saveStream);
      saveStream = setTimeout(() => {
        saveStream = undefined;
        persist(get().sessions);
      }, 450);
    } else if (!saveStream) {
      saveStream = setTimeout(() => {
        saveStream = undefined;
        persist(get().sessions);
      }, 2500);
    }
  }

  function flushDeltas(runId: string) {
    const buffer = deltaBuffers.get(runId);
    if (!buffer) return;
    if (buffer.rafId !== undefined && typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(buffer.rafId);
    }
    deltaBuffers.delete(runId);

    const batched: AgentEvent[] = [];
    for (const entry of buffer.reasoning.values()) {
      if (entry.text) {
        batched.push({ kind: "reasoning", text: entry.text, step: entry.step, segment: entry.segment });
      }
    }
    if (buffer.text) {
      batched.push({ kind: "text", text: buffer.text, step: buffer.textStep });
    }
    if (batched.length) applyEvents(runId, batched);
  }

  function queueDelta(runId: string, event: AgentEvent) {
    if (!event.text) return;
    const buffer: BufferedDeltas = deltaBuffers.get(runId) ?? {
      text: "",
      reasoning: new Map(),
    };
    if (event.kind === "text") {
      if (buffer.reasoning.size > 0 && buffer.textStep !== undefined && buffer.textStep !== event.step) {
        flushDeltas(runId);
        queueDelta(runId, event);
        return;
      }
      buffer.text += event.text;
      buffer.textStep = event.step ?? buffer.textStep;
    } else if (event.kind === "reasoning") {
      if (buffer.text) {
        flushDeltas(runId);
        queueDelta(runId, event);
        return;
      }
      const key = `${event.step ?? 0}:${event.segment ?? "0"}`;
      const prev = buffer.reasoning.get(key);
      buffer.reasoning.set(key, {
        step: event.step,
        segment: event.segment,
        text: (prev?.text ?? "") + event.text,
      });
    }
    deltaBuffers.set(runId, buffer);
    if (buffer.rafId === undefined) {
      if (typeof requestAnimationFrame === "function") {
        buffer.rafId = requestAnimationFrame(() => flushDeltas(runId));
      } else {
        flushDeltas(runId);
      }
    }
  }

  const update = (runId: string, event: AgentEvent) => {
    const current = get();
    if (current.run?.id !== runId) return;
    if (event.kind === "text" || event.kind === "reasoning") {
      queueDelta(runId, event);
      return;
    }
    flushDeltas(runId);
    applyEvents(runId, [event]);
  };

  // Separate from approval/cancel. Coalesce clicks while the sidecar starts.
  let modeChanges = Promise.resolve();
  function syncMode(runId: string) {
    modeChanges = modeChanges.then(async () => {
      const { run, sessions } = get();
      if (!run?.ready || run.id !== runId || run.cancelRequested) return;
      const mode = sessions.find(s => s.id === run.sessionId)?.mode ?? defaultExecution();
      try {
        await invoke("agent_set_mode", { runId, execution: mode });
      } catch (error) {
        if (get().run?.id === runId) update(runId, { kind: "hook_warning", message: tr("agent.switchPending") + " " + String(error) });
      }
    });
  }

  type References = Pick<DraftSessionMeta, "pins" | "excludedReferences">;

  function updateReferences(change: (current: References) => References | undefined) {
    const { activeId, sessions, draftMeta } = get();
    const projectId = useProjectStore.getState().project?.id;
    if (!projectId) return;
    if (!activeId) {
      const next = change(draftMeta);
      if (next) set({ draftMeta: { ...draftMeta, ...next } });
      return;
    }
    const session = sessions.find(item => item.id === activeId);
    if (!session || !canUseSession(session, projectId)) return;
    const refs = change({ pins: session.pins ?? [], excludedReferences: session.excludedReferences ?? [] });
    if (!refs) return;
    const next = sessions.map(item => item === session ? { ...item, ...refs } : item);
    set({ sessions: next });
    persist(next);
  }

  // Selection changes restore only the newly selected objects in the current conversation.
  function restoreSelection(keys: string[]) {
    if (!keys.length) return;
    updateReferences(({ pins, excludedReferences }) => {
      if (!excludedReferences.some(key => keys.includes(key))) return;
      return { pins, excludedReferences: excludedReferences.filter(key => !keys.includes(key)) };
    });
  }

  function updatePin(reference: AgentReference, toggle: boolean) {
    const key = referenceKey(reference);
    updateReferences(({ pins, excludedReferences }) => {
      const index = pins.findIndex(item => referenceKey(item) === key);
      return {
        pins: index < 0 ? [...pins, reference] : toggle ? pins.filter((_, i) => i !== index) : pins,
        excludedReferences: excludedReferences.filter(excluded => excluded !== key),
      };
    });
  }

  const updateDecision = (
    run: NonNullable<AgentStore["run"]>,
    approvalId: number,
    decision?: Trace["decisionRequested"]
  ) => {
    const sessions = get().sessions.map((item) =>
      item.id !== run.sessionId
        ? item
        : {
            ...item,
            turns: item.turns.map((turn) =>
              turn.id !== run.id
                ? turn
                : {
                    ...turn,
                    trace: turn.trace.map((tool) =>
                      tool.approvalId === approvalId && tool.state === "pending"
                        ? { ...tool, decisionRequested: decision }
                        : tool
                    ),
                  }
            ),
          }
    );
    set({ sessions });
    persist(sessions);
  };

  return {
    sessions: [],
    sessionsReady: !isTauriRuntime(),
    activeId: null,
    activeProjectId: null,
    activeProjectSessionId: null,
    draftMeta: DEFAULT_DRAFT_META,
    run: null,
    settings: null,
    settingsOpen: false,
    settingsError: null,
    activeSettingsTab: "model",
    drafts: {},
    questionDrafts: {},
    attachmentDrafts: {},
    focused: {},
    compactNext: false,

    initialize: async () => {
      const stopSelection = useProjectStore.subscribe((current, previous) => {
        if (current.selectedTrackId === previous.selectedTrackId && current.selectedClipId === previous.selectedClipId) return;
        if (current.project?.id !== get().activeProjectId || current.projectVersion?.session_id !== previous.projectVersion?.session_id) return;
        const keys = [];
        if (current.selectedTrackId && current.selectedTrackId !== previous.selectedTrackId)
          keys.push(referenceKey({ kind: "track", id: current.selectedTrackId }));
        if (current.selectedClipId && current.selectedClipId !== previous.selectedClipId)
          keys.push(referenceKey({ kind: "clip", id: current.selectedClipId }));
        restoreSelection(keys);
      });
      if (!isTauriRuntime()) return stopSelection;
      const unlisten = await listen<{ runId: string; sequence: number; event: AgentEvent }>(
        "humhum://agent",
        ({ payload }) => {
          const { runId, sequence, event } = payload;
          if (runId !== get().run?.id) return;
          const queue = incoming.get(runId) ?? { next: 1, pending: new Map<number, AgentEvent>() };
          if (sequence < queue.next) return;
          queue.pending.set(sequence, event);
          incoming.set(runId, queue);
          for (let next = queue.pending.get(queue.next); next; next = queue.pending.get(queue.next)) {
            queue.pending.delete(queue.next++);
            update(runId, next);
            if (["done", "cancelled", "failed"].includes(next.kind)) {
              incoming.delete(runId);
              break;
            }
          }
        }
      );
      const stopSessionCommands = await listen<{instanceId:string;id:string;action:"archive"|"delete"}>("humhum://session-command",async({payload})=>{
        const {id,instanceId,action}=payload;
        const current=get();
        let error:string|undefined;
        try{
          if(current.activeProjectSessionId!==instanceId||!current.sessions.some(s=>s.id===id))throw new Error(tr("agent.changed"));
          if(current.run?.sessionId===id)throw new Error(tr("agent.wait"));
          if(action==="archive")current.archiveSession(id);
          else if(action==="delete")await current.deleteSession(id);
          while(saving)await saving;
          if(writeError)throw new Error(writeError);
        }catch(e){error=String(e);}
        await emitTo("preferences","humhum://session-result",{instanceId,error});
      });
      const unlistenSettings = await listen<SettingsView>(
        "humhum://agent-settings-updated",
        ({ payload }) => set({ settings: payload })
      );
      void invoke<SettingsView>("agent_settings")
        .then((settings) => set({ settings }))
        .catch((error: unknown) => set({ settingsError: String(error) }));
      const { project, projectVersion } = useProjectStore.getState();
      if (project) get().activateProject(project.id, projectVersion?.session_id);
      return () => {
        stopSelection();
        unlisten();
        stopSessionCommands();
        unlistenSettings();
      };
    },

    initializeSettingsOnly: async () => {
      if (!isTauriRuntime()) return () => {};
      const unlistenSettings = await listen<SettingsView>(
        "humhum://agent-settings-updated",
        ({ payload }) => set({ settings: payload })
      );
      void invoke<SettingsView>("agent_settings")
        .then((settings) => set({ settings }))
        .catch((error: unknown) => set({ settingsError: String(error) }));
      return () => {
        unlistenSettings();
      };
    },

    openSettings: (tab = "model") => {
      set({ settingsOpen: true, activeSettingsTab: tab });
    },
    closeSettings: () => set({ settingsOpen: false }),

    createSession: () => {
      if (!get().sessionsReady) return;
      if (!useProjectStore.getState().project) return;
      if (get().activeId === null) return;
      set({
        activeId: null,
        compactNext: false,
        draftMeta: DEFAULT_DRAFT_META,
      });
    },

    flushForSwitch: async () => {
      if (!isTauriRuntime()) return;
      await invoke("drain_agent");
      const run = get().run;
      if (run) update(run.id, { kind: "cancelled" });
      clearTimeout(saveStream);
      saveStream = undefined;
      persist(get().sessions);
      while (saving) await saving;
      if (writeError) throw new Error(tr("agent.cannotSave") + writeError);
    },

    activateProject: (projectId, projectSessionId) => {
      const instanceId = projectSessionId ?? null;
      if (get().activeProjectId === projectId && get().activeProjectSessionId === instanceId) return;
      clearTimeout(saveStream);
      saveStream = undefined;
      saved.clear();
      queued.clear();
      incoming.clear();
      for (const buffer of deltaBuffers.values()) if (buffer.rafId !== undefined) cancelAnimationFrame(buffer.rafId);
      deltaBuffers.clear();
      writeError = null;
      const load = !!(instanceId && projectId && isTauriRuntime());
      set({ activeProjectId: projectId, activeProjectSessionId: instanceId, sessions: [], run: null, activeId: null,
        sessionsReady: !load, drafts: {}, questionDrafts: {}, attachmentDrafts: {}, draftMeta: DEFAULT_DRAFT_META, focused: {}, compactNext: false });
      if (!load) return;
      void invoke<Session[]>("read_agent_sessions", { instanceId }).then((stored) => {
        if (instanceId !== get().activeProjectSessionId) return;
        const project = useProjectStore.getState();
        const bound = project.projectVersion?.session_id === instanceId;
        const sessions = stored.map((raw) => {
          if (raw.projectId !== projectId) throw new Error(tr("agent.wrongProject"));
          const recovered = recoverSession(raw);
          const turns = labelSourceCalls(recovered.turns, bound ? project : undefined);
          const session = turns === recovered.turns ? recovered : { ...recovered, turns };
          // Deriving display labels alone must never trigger a write on open.
          if (recovered === raw) saved.set(raw.id, session);
          return session;
        }).sort((a, b) => (b.lastActivityAt ?? b.createdAt ?? 0) - (a.lastActivityAt ?? a.createdAt ?? 0));
        set({ sessions, sessionsReady: true, activeId: nextProjectSessionId(sessions, projectId) });
        persist(sessions);
      }).catch((error) => {
        if (instanceId === get().activeProjectSessionId) set({ settingsError: tr("agent.readError") + String(error) });
      });
    },

    forkAt:(turn,version,diff)=>{
      const state=get();
      const source=state.sessions.find(s=>s.id===state.activeId);
      const current=useProjectStore.getState().projectVersion;
      if(!source||state.run||current?.session_id!==version.session_id||current?.sequence!==version.sequence||current?.branch!==version.branch)throw Error(tr("agent.confirmAgain"));
      const session=forkSession(source,turn,Date.now(),crypto.randomUUID(),version,diff);
      const sessions=[session,...state.sessions];
      set({activeId:session.id,sessions,compactNext:false});
      persist(sessions);
    },
    selectSession: (id) => {
      const session = get().sessions.find((item) => item.id === id);
      if (!session || id === get().activeId) return;
      set({ activeId: id, compactNext: false });
    },

    renameSession: (id, title) => {
      const cleaned = title.replace(/\s+/g, " ").trim().slice(0, 64);
      if (!cleaned) return;
      const sessions = get().sessions.map((session) => (session.id === id ? { ...session, title: cleaned } : session));
      set({ sessions });
      persist(sessions);
    },

    archiveSession: (id) => {
      const current = get();
      const target = current.sessions.find((item) => item.id === id);
      if (!target) return;
      const nextArchived = !target.archived;
      const sessions = current.sessions.map((session) =>
        session.id === id ? { ...session, archived: nextArchived } : session
      );
      let nextActiveId = current.activeId;
      if (nextArchived && current.activeId === id) {
        nextActiveId = nextProjectSessionId(sessions, useProjectStore.getState().project?.id, id);
      }
      set({ sessions, activeId: nextActiveId });
      persist(sessions);
    },

    deleteSession: async (id) => {
      const current = get();
      if (current.run?.sessionId === id) return;
      const sessions = current.sessions.filter((session) => session.id !== id);
      saved.delete(id);
      queued.delete(id);
      const { [id]: _draft, ...restDrafts } = current.drafts;
      const { [id]: _att, ...restAttachments } = current.attachmentDrafts;
      const questionDrafts = { ...current.questionDrafts };
      for (const turn of current.sessions.find(s => s.id === id)?.turns ?? []) {
        for (const batch of questionBatches(turn.trace)) delete questionDrafts[batch.id];
      }
      const nextActiveId =
        current.activeId === id
          ? nextProjectSessionId(sessions, useProjectStore.getState().project?.id)
          : current.activeId;
      set({
        sessions,
        activeId: nextActiveId,
        drafts: restDrafts,
        questionDrafts,
        attachmentDrafts: restAttachments,
      });
      if (isTauriRuntime()) {
        try {
          if (saving) await saving;
          await invoke("delete_agent_session", { id, instanceId: current.activeProjectSessionId });
        } catch (error) {
          set({ settingsError: tr("agent.deleteError", { error: String(error) }) });
        }
      }
    },

    setApproval: (mode) => {
      const { activeId, sessions, draftMeta } = get();
      const projectId = useProjectStore.getState().project?.id;
      if (!activeId) {
        if (projectId) set({ draftMeta: { ...draftMeta, approval: mode } });
        return;
      }
      const session = sessions.find((item) => item.id === activeId);
      if (session && canUseSession(session, projectId)) {
        const next = sessions.map((item) =>
          item.id === activeId ? { ...item, approval: mode } : item
        );
        set({ sessions: next });
        persist(next);
      }
    },

    setMode: (mode) => {
      const { activeId, draftMeta, run } = get();
      if (!activeId) return set({ draftMeta: { ...draftMeta, mode } });
      const sessions = get().sessions.map(s => s.id === activeId ? { ...s, mode } : s);
      set({ sessions });
      persist(sessions);
      if (run?.sessionId === activeId) syncMode(run.id);
    },
    setChatModel: (chatModel) => {
      const { activeId, draftMeta } = get();
      if (!activeId) {
        set({ draftMeta: { ...draftMeta, chatModel, reasoning: undefined } });
      } else {
        const sessions = get().sessions.map((session) =>
          session.id === activeId ? { ...session, chatModel, reasoning: undefined } : session
        );
        set({ sessions });
        persist(sessions);
      }
    },

    setReasoning: (reasoning) => {
      const { activeId, draftMeta } = get();
      if (!activeId) {
        set({ draftMeta: { ...draftMeta, reasoning } });
        return;
      }
      const sessions = get().sessions.map((session) =>
        session.id === activeId ? { ...session, reasoning } : session
      );
      set({ sessions });
      persist(sessions);
    },

    setFocus: (reference, kind) => {
      const focused = { ...get().focused };
      if (reference) {
        const previous = focused[reference.kind];
        const key = referenceKey(reference);
        if (!previous || referenceKey(previous) !== key) restoreSelection([key]);
        focused[reference.kind] = reference;
      } else if (kind) delete focused[kind];
      set({ focused });
    },

    setCompact: (compactNext) => set({ compactNext }),
    setDraft: (id, text) => set((current) => ({ drafts: { ...current.drafts, [id]: text } })),
    setAttachments: (id, attachments) =>
      set((current) => ({ attachmentDrafts: { ...current.attachmentDrafts, [id]: attachments } })),
    setSourcePin: (id, pin) => {
      const { sessions, activeId, run } = get();
      if (run || !activeId) return;
      const next = sessions.map(session => {
        if (session.id !== activeId || !session.turns.some(t => t.attachments?.some(a => a.id === id))) return session;
        const sourcePins = (session.history.sourcePins ?? []).filter(p => p.source_id !== id);
        if (pin) sourcePins.push(pin);
        return { ...session, history: { ...session.history, sourcePins } };
      });
      set({ sessions: next });
      persist(next);
    },
    pinReference: (reference) => updatePin(reference, false),
    togglePin: (reference) => updatePin(reference, true),

    removeReference: (reference) => {
      const key = referenceKey(reference);
      const selected = new Set([...selectionReferences(), ...Object.values(get().focused)].map(referenceKey));
      updateReferences(({ pins, excludedReferences }) => ({
        pins: pins.filter(item => referenceKey(item) !== key),
        excludedReferences: [...selected].filter(id => id === key || excludedReferences.includes(id)),
      }));
    },

    recordAnswer(runId, questionId, answers) {
      const state = get();
      if (state.run?.id !== runId) return;
      const turn = state.sessions.find(s => s.id === state.run?.sessionId)?.turns.find(t => t.id === runId);
      const batch = turn && questionBatches(turn.trace).find(q => q.id === questionId && q.pending);
      if (!batch) return;
      // The assistant may read this several steps later. Flush preceding stream
      // deltas and record the accepted reply at the host acknowledgement.
      const responses = batch.questions.map(({ id }) => ({ id, answer: answers[id], skipped: answers[id] == null }));
      update(runId, { kind: "question_answered", callId: batch.callId, result: { question_id: questionId, responses } });
    },

    sendFeedback: async (text, feedback, signal) => {
      const { run, activeId, activeProjectSessionId } = get();
      const version = useProjectStore.getState().projectVersion;
      const changed = () => {
        const live = useProjectStore.getState().projectVersion;
        return signal?.aborted || !version || !live || version.session_id !== activeProjectSessionId ||
          live.session_id !== activeProjectSessionId || version.branch !== live.branch ||
          get().activeProjectSessionId !== activeProjectSessionId || get().activeId !== activeId;
      };
      if (changed() || !text.trim()) throw Error(tr("agent.confirmAgain"));
      if (run) {
        if (waitingFeedback || run.sessionId !== activeId || run.cancelRequested) throw Error(tr("agent.wait"));
        waitingFeedback = true;
        try {
          // A comparison can arrive before the assistant has finished this turn.
          // Start the follow-up only after its final history has been recorded.
          await new Promise<void>((resolve, reject) => {
            const stop = (ok = false) => {
              unwatch();
              unwatchProject();
              signal?.removeEventListener("abort", abort);
              if (ok) resolve();
              else reject(Error(tr("agent.confirmAgain")));
            };
            const abort = () => stop();
            const unwatchProject = useProjectStore.subscribe(() => { if (changed()) stop(); });
            const unwatch = api.subscribe(s => {
              if (changed() || s.run?.cancelRequested) return stop();
              if (s.run?.id === run.id) return;
              const turn = s.sessions.find(item => item.id === activeId)?.turns.find(t => t.id === run.id);
              stop(!s.run && turn?.lifecycle === "done");
            });
            signal?.addEventListener("abort", abort, { once: true });
          });
        } finally {
          waitingFeedback = false;
        }
      }
      const state = get();
      if (!state.settings?.settings.bindings.chat) throw Error(tr("agent.setup"));
      const projectId = useProjectStore.getState().project?.id;
      if (changed() || state.run || !projectId || (activeId &&
        !canUseSession(state.sessions.find(s => s.id === activeId), projectId))) {
        throw Error(tr("agent.confirmAgain"));
      }
      await state.send(text, undefined, feedback);
    },

    send: async (text, persistentModel, feedback) => {
      if (get().run) return;
      const project = useProjectStore.getState();
      if (!project.project || !get().settings?.settings.bindings.chat) return;
      const state = get();
      const draftKey = sessionDraftKey(state.activeId);
      const attachments = feedback ? [] : state.attachmentDrafts[draftKey] ?? [];
      if (!text.trim() && !attachments.length) return;

      let session: Session;
      let baseSessions = state.sessions;
      let nextDrafts = state.drafts;
      let nextAttachmentDrafts = state.attachmentDrafts;
      let nextDraftMeta = state.draftMeta;

      if (state.activeId === null) {
        const now = Date.now();
        session = {
          id: crypto.randomUUID(),
          title: cleanSessionTitle(text, attachments),
          projectId: project.project.id,
          projectName: project.project.name,
          archived: false,
          createdAt: now,
          lastActivityAt: now,
          history: { schema: 3, turns: [] },
          turns: [],
          pins: state.draftMeta.pins,
          excludedReferences: state.draftMeta.excludedReferences,
          chatModel: state.draftMeta.chatModel,
          reasoning: state.draftMeta.reasoning,
          approval: state.draftMeta.approval,
          mode: state.draftMeta.mode ?? defaultExecution(state.settings?.settings.behavior),
        };
        baseSessions = [session, ...state.sessions];
        const { [DRAFT_SESSION_KEY]: _d, ...restDrafts } = state.drafts;
        const { [DRAFT_SESSION_KEY]: _a, ...restAttachments } = state.attachmentDrafts;
        nextDrafts = feedback && _d ? { ...restDrafts, [session.id]: _d } : restDrafts;
        nextAttachmentDrafts = feedback && _a ? { ...restAttachments, [session.id]: _a } : restAttachments;
        nextDraftMeta = DEFAULT_DRAFT_META;
      } else {
        const found = state.sessions.find((item) => item.id === state.activeId);
        if (!found || !canUseSession(found, project.project.id)) return;
        session = found;
        if (!feedback) nextAttachmentDrafts = { ...state.attachmentDrafts, [session.id]: [] };
      }

      const id = crypto.randomUUID();
      const references = activeReferences(
        feedback ? { settings: state.settings, focused: {} } : state,
        session,
        feedback ? [] : selectionReferences(),
        project.project,
        project.activeBranch
      );
      const now = Date.now();
      const turn: Turn = {
        id,
        user: text,
        candidateFeedback: feedback,
        effort: persistentModel ? "persistent" : undefined,
        createdAt: now,
        markdown: "",
        nodes: {},
        references,
        trace: [],
        usage: [],
        attachments,
        status: { phase: "preparing" },
        lifecycle: "running",
      };

      const updatedSessions = baseSessions.map((item) =>
        item.id === session.id
          ? {
              ...item,
              title: item.turns.length ? item.title : cleanSessionTitle(text, attachments),
              projectName: project.project?.name,
              lastActivityAt: now,
              turns: [...item.turns, turn],
            }
          : item
      );

      const execution = session.mode ?? defaultExecution();
      set({
        activeId: session.id,
        run: { id, sessionId: session.id, mode: execution },
        compactNext: false,
        drafts: nextDrafts,
        attachmentDrafts: nextAttachmentDrafts,
        draftMeta: nextDraftMeta,
        sessions: updatedSessions,
      });
      // The host may reject a stale recording. Leave that text in the card only.
      if (!feedback) persist(updatedSessions);

      try {
        if (!isTauriRuntime()) throw new Error(tr("agent.desktop"));
        const frame = telemetryBus.getLatest();
        await invoke("agent_start", {
          request: {
            runId: id,
            sessionId: session.id,
            instanceId: state.activeProjectSessionId,
            prompt: text,
            candidateFeedback: feedback,
            attachments,
            library: session.turns.flatMap(turn => turn.attachments ?? []),
            history: session.history,
            compact: state.compactNext,
            approval: session.approval ?? "proposal",
            execution,
            model: persistentModel ?? session.chatModel,
            persistent: !!persistentModel,
            reasoning: persistentModel ? undefined : session.reasoning,
            context: {
              projectId: project.project?.id ?? null,
              branch: project.activeBranch,
              playheadBeat: frame.playhead_beat,
              loopEnabled: frame.loop_enabled,
              references,
            },
          },
        });
        const active = get().run;
        if (active?.id === id) {
          set({ run: { ...active, ready: true } });
          if (feedback) persist(get().sessions);
          if (get().sessions.find(s => s.id === session.id)?.mode !== session.mode) syncMode(id);
        }
      } catch (error) {
        if (feedback) {
          const live = get();
          if (live.run?.id === id) {
            // A manual preview can start the first chat. Roll that creation back
            // only when nothing else has changed while the host was validating it.
            if (!state.activeId && live.activeId === session.id && live.sessions === updatedSessions &&
                live.drafts === nextDrafts && live.attachmentDrafts === nextAttachmentDrafts) {
              set({ sessions: state.sessions, activeId: null, run: null, compactNext: state.compactNext,
                drafts: state.drafts, attachmentDrafts: state.attachmentDrafts, draftMeta: state.draftMeta });
            } else {
              const sessions = live.sessions.map(s => s.id === session.id ? {
                ...s, turns: s.turns.filter(t => t.id !== id),
                lastActivityAt: session.lastActivityAt,
              } : s);
              set({ sessions, run: null, compactNext: state.compactNext });
              if (state.activeId) persist(sessions);
            }
          }
          throw error;
        }
        update(id, { kind: "failed", message: String(error) });
      }
    },

    cancel: async () => {
      const run = get().run;
      if (!run || run.cancelRequested) return;
      set({ run: { ...run, cancelRequested: true } });
      try {
        await invoke("agent_cancel", { runId: run.id });
      } catch (error) {
        if (get().run?.id !== run.id) return;
        set({ run });
        update(run.id, { kind: "hook_warning", message: String(error) });
      }
    },

    previewProposal: async (callId, approvalId, selection, regenerate) => {
      const run = get().run;
      if (!run || run.cancelRequested) return;
      update(run.id, { kind: "proposal_preview", callId, selection, loading: true });
      try {
        await invoke("agent_preview_proposal", {
          runId: run.id,
          approvalId,
          selection,
          regenerate: regenerate ?? null,
        });
      } catch (error) {
        update(run.id, { kind: "proposal_preview", callId, selection, error: String(error) });
      }
    },

    updateProposalExcerpt: (callId, side, excerpt) => {
      const { activeId, sessions } = get();
      if (!activeId) return;
      const next = sessions.map((session) => {
        if (session.id !== activeId) return session;
        return {
          ...session,
          turns: session.turns.map((turn) => {
            if (!turn.trace.some((tool) => tool.callId === callId)) return turn;
            return {
              ...turn,
              trace: turn.trace.map((tool) => {
                if (tool.callId !== callId) return tool;
                const prevPreview = tool.proposalPreview ?? { selection: [] };
                const prevComparison = prevPreview.comparison ?? {};
                return {
                  ...tool,
                  proposalPreview: {
                    ...prevPreview,
                    error: undefined,
                    comparison: {
                      ...prevComparison,
                      [side]: excerpt,
                      ...(side === "a" ? { a_error: undefined } : { b_error: undefined }),
                    },
                  },
                };
              }),
            };
          }),
        };
      });
      set({ sessions: next });
      persist(next);
    },

    saveProposal: async (callId, approvalId, selection) => {
      const run = get().run;
      if (!run || run.cancelRequested) return;
      update(run.id, { kind: "proposal_saved", callId, loading: true });
      try {
        await invoke("agent_save_proposal", { runId: run.id, approvalId, selection });
      } catch (error) {
        update(run.id, { kind: "proposal_saved", callId, error: String(error) });
      }
    },

    decide: async (approvalId, allowed, selection) => {
      const run = get().run;
      if (!run || run.cancelRequested) return;
      const approval = get()
        .sessions.find((session) => session.id === run.sessionId)
        ?.turns.find((turn) => turn.id === run.id)
        ?.trace.find((tool) => tool.approvalId === approvalId);
      if (approval?.state !== "pending" || approval.decisionRequested) return;
      updateDecision(run, approvalId, allowed ? "approved" : "denied");
      try {
        await invoke("agent_decide", {
          runId: run.id,
          approvalId,
          allowed,
          selection: selection ?? null,
        });
      } catch (error) {
        if (get().run?.id !== run.id) return;
        updateDecision(run, approvalId);
        update(run.id, { kind: "hook_warning", message: String(error) });
      }
    },
  };
});

function recordStepNode(boundary: StepBoundary | undefined, step: number, nodeId: string): StepBoundary | undefined {
  if (!boundary || boundary.step !== step) return boundary;
  if (boundary.nodeIds.includes(nodeId)) return boundary;
  return { ...boundary, nodeIds: [...boundary.nodeIds, nodeId] };
}

function updateTurn(turn: Turn, event: AgentEvent): Turn {
  const now = Date.now();
  const step = event.step ?? turn.steps?.at(-1)?.step;
  const updateStep = (patch: Partial<AgentStep>) =>
    step === undefined
      ? turn.steps
      : [
          ...(turn.steps ?? []).filter((item) => item.step !== step),
          { ...turn.steps?.find((item) => item.step === step), ...patch, step },
        ].sort((a, b) => a.step - b.step);

  switch (event.kind) {
    case "task_progress":return {...turn,progress:event.progress};
    case "state_sync": {
      const boundary =
        step !== undefined && turn.stepBoundary?.step !== step
          ? { step, markdownLength: turn.markdown.length, nodeIds: [] }
          : turn.stepBoundary;
      return {
        ...turn,
        stepBoundary: boundary,
        steps: updateStep({
          version: event.version,
          harnessMode: event.harnessMode,
          injected: event.injected,
          referenceCount: event.referenceCount,
        }),
      };
    }
    case "compressing":
      return { ...turn, status: { phase: "compressing" } };
    case "thinking": {
      const boundary =
        step !== undefined && turn.stepBoundary?.step !== step
          ? { step, markdownLength: turn.markdown.length, nodeIds: [] }
          : turn.stepBoundary;
      return {
        ...turn,
        stepBoundary: boundary,
        status: { phase: "thinking" },
        steps: updateStep({ estimatedInput: event.estimatedInput, budget: event.budget }),
      };
    }
    case "model_attempt": {
      const entry = event.metrics;
      if (!entry) return turn;
      return { ...turn, attempts: [...(turn.attempts ?? []).filter(a =>
        a.step !== entry.step || a.attempt !== entry.attempt), entry] };
    }
    case "generating_script":
      return { ...turn, status: { phase: "generating", characters: event.characters ?? 0 } };
    case "interrupted_output":
      return {...turn,retries:[...(turn.retries??[]),{step,draft:[event.text,event.detail].filter(Boolean).join("\n"),uncommitted:true}]};
    case "model_retry": {
      const unsubmitted = new Set(
        turn.trace.filter((tool) => tool.step === step && tool.phase === "queued" && !tool.finishedAt).map((tool) => tool.callId)
      );
      let nextMarkdown = turn.markdown;
      const nextNodes = { ...turn.nodes };
      let nextBoundary = turn.stepBoundary;
      if (step !== undefined && turn.stepBoundary?.step === step) {
        if (!event.continued) nextMarkdown = rewindProse(turn, turn.stepBoundary.markdownLength);
        for (const nodeId of turn.stepBoundary.nodeIds) {
          if (event.continued && nextNodes[nodeId]?.kind === "thinking") continue;
          if (event.continued) nextMarkdown = nextMarkdown.replace(makeNodeMarker(nodeId), "");
          delete nextNodes[nodeId];
        }
        nextBoundary = { step, markdownLength: nextMarkdown.length, nodeIds: [] };
      }
      return {
        ...turn,
        attempts: turn.attempts?.map((a, i) => i === turn.attempts!.length - 1 && a.status === "failed"
          ? { ...a, delayMs: event.delayMs, message: event.message ?? a.message } : a),
        markdown: nextMarkdown,
        retries: turn.retries?.at(-1)?.uncommitted
          ? turn.retries.map((r,i)=>i===turn.retries!.length-1?{...r,uncommitted:undefined,message:event.message??tr("common.retry")}:r)
          : [...(turn.retries ?? []), { step, message:event.message, draft:turn.markdown.slice(nextMarkdown.length) }],
        nodes: nextNodes,
        stepBoundary: nextBoundary,
        status: event.retry === undefined || event.maxRetries === undefined
          ? { phase: "requesting" }
          : { phase: "retry", continued: !!event.continued, retry: event.retry, max: event.maxRetries },
        trace: turn.trace.filter((tool) => !unsubmitted.has(tool.callId)),
      };
    }
    case "reasoning": {
      if (!event.text) return turn;
      const thinkStep = step ?? 1;
      const segment = event.segment ?? "0";
      const nodeId = sanitizeNodeId(`think_${thinkStep}_${segment}`);
      const existing = turn.nodes[nodeId];
      if (existing && existing.kind === "thinking") {
        return {
          ...turn,
          status: { phase: "thinking" },
          nodes: {
            ...turn.nodes,
            [nodeId]: {
              ...existing,
              text: existing.text + event.text,
              streaming: true,
              endedAt: undefined,
            },
          },
        };
      }
      const nextNode: ChatNode = {
        kind: "thinking",
        id: nodeId,
        step: thinkStep,
        segment,
        text: event.text,
        streaming: true,
        startedAt: now,
      };
      return {
        ...turn,
        status: { phase: "thinking" },
        markdown: appendNodeMarker(turn.markdown, nodeId),
        nodes: { ...turn.nodes, [nodeId]: nextNode },
        stepBoundary: recordStepNode(turn.stepBoundary, thinkStep, nodeId),
      };
    }
    case "reasoning_end": {
      const thinkStep = step ?? 1;
      if (event.segment) {
        const nodeId = sanitizeNodeId(`think_${thinkStep}_${event.segment}`);
        const existing = turn.nodes[nodeId];
        if (existing?.kind === "thinking" && existing.streaming) {
          return {
            ...turn,
            nodes: {
              ...turn.nodes,
              [nodeId]: { ...existing, streaming: false, endedAt: existing.endedAt ?? now },
            },
          };
        }
        return turn;
      }
      return {
        ...turn,
        nodes: finalizeThinkingNodes(turn.nodes, thinkStep, now),
      };
    }
    case "text": {
      if (!event.text) return turn;
      const nextNodes = finalizeThinkingNodes(turn.nodes, step, now);
      return {
        ...turn,
        nodes: nextNodes,
        markdown: turn.markdown + event.text,
        status: { phase: "replying" },
      };
    }
    case "model":
      return { ...turn, model: event.model, effort: event.effort, promptVersion: event.promptVersion };
    case "compacted":
      return {
        ...turn,
        compression: {
          before: event.before ?? 0,
          after: event.after ?? 0,
          mode: event.mode,
          covered: event.covered,
        },
      };
    case "hook_warning": {
      const nodeId = sanitizeNodeId(`warn_${Object.keys(turn.nodes).length + 1}`);
      const node: ChatNode = { kind: "warning", id: nodeId, text: event.message ?? tr("agent.scriptError") };
      return {
        ...turn,
        markdown: appendNodeMarker(turn.markdown, nodeId),
        nodes: { ...turn.nodes, [nodeId]: node },
      };
    }
    case "chart": {
      if (!event.chart) return turn;
      const baseId = sanitizeNodeId(`chart_${event.callId ?? crypto.randomUUID()}`);
      let nodeId = baseId;
      let idx = 2;
      while (turn.nodes[nodeId] && turn.nodes[nodeId].kind !== "chart") {
        nodeId = `${baseId}_${idx++}`;
      }
      const node: ChatNode = { kind: "chart", id: nodeId, callId: event.callId, chart: event.chart };
      const isNew = !turn.nodes[nodeId];
      return {
        ...turn,
        markdown: isNew ? appendNodeMarker(turn.markdown, nodeId) : turn.markdown,
        nodes: { ...turn.nodes, [nodeId]: node },
        stepBoundary: step !== undefined && isNew ? recordStepNode(turn.stepBoundary, step, nodeId) : turn.stepBoundary,
      };
    }
    case "audio": {
      if (!event.audio) return turn;
      const nodeId = sanitizeNodeId(`audio_${event.audio.id}`);
      const node: ChatNode = { kind: "audio", id: nodeId, callId: event.callId, audio: event.audio };
      const isNew = !turn.nodes[nodeId];
      return {
        ...turn,
        markdown: isNew ? appendNodeMarker(turn.markdown, nodeId) : turn.markdown,
        nodes: { ...turn.nodes, [nodeId]: node },
        stepBoundary: step !== undefined && isNew ? recordStepNode(turn.stepBoundary, step, nodeId) : turn.stepBoundary,
      };
    }
    case "memory_used":return {...turn,memoryKeys:event.keys};
    case "service_usage":
      return event.service?{...turn,services:[...(turn.services??[]),event.service]}:turn;
    case "usage":
      return {
        ...turn,
        steps: updateStep({ firstVisibleMs: event.firstVisibleMs }),
        usage: [
          ...turn.usage,
          {
            input: event.inputTokens ?? 0,
            cached: event.inputTokenDetails?.cacheReadTokens ?? 0,
            output: event.outputTokens ?? 0,
            ms: event.elapsedMs ?? 0,
            step,
            thinking: event.outputTokenDetails?.reasoningTokens,
            commonMessages:event.commonMessages,breakReason:event.breakReason,attempt:event.attempt,
            wireCommon:event.wireCommon,wirePrevious:event.wirePrevious,wireReason:event.wireReason,
            wireBytes:event.wireBytes,wireKey:event.wireKey,wireGapMs:event.wireGapMs,
          },
        ],
      };
    case "tool_size":
      return { ...turn, trace: turn.trace.map(t => t.callId === event.callId ? { ...t, bytes: event.bytes } : t) };
    case "tool_receipt":
      return {
        ...turn,
        trace: turn.trace.map((tool) => {
          if (tool.callId !== event.callId) return tool;
          const fields =
            tool.result && typeof tool.result === "object" && !Array.isArray(tool.result)
              ? tool.result
              : { result: tool.result };
          return { ...tool, result: { ...fields, ...(event.result as Record<string, unknown>) } };
        }),
      };
    case "proposal_preview":
      return {
        ...turn,
        trace: turn.trace.map((tool) => {
          if (tool.callId !== event.callId) return tool;
          const prev = tool.proposalPreview;
          const selection = event.selection ?? prev?.selection ?? [];
          const sameSelection = prev?.selection.join(",") === selection.join(",");
          return {
            ...tool,
            ...(event.review && { review: event.review, reviewSelection: selection, diffs: event.diffs }),
            decisionRequested: undefined,
            proposalPreview: {
              selection,
              loading: event.loading,
              error: event.error,
              comparison: event.comparison ?? (sameSelection ? prev?.comparison : undefined),
            },
          };
        }),
      };
    case "proposal_saved":
      return {
        ...turn,
        trace: turn.trace.map((tool) =>
          tool.callId === event.callId
            ? {
                ...tool,
                savingProposal: event.loading,
                savedProposalId: event.savedProposalId ?? tool.savedProposalId,
                proposalSaveError: event.error,
              }
            : tool
        ),
      };
    case "question_waiting":
      return questionBatches(turn.trace).some(q => q.pending) ? { ...turn, status: { phase: "questions" } } : turn;
    case "question_answered": {
      const id = (event.result as { question_id?: string })?.question_id;
      const tool = turn.trace.find(t => id ? questionBatch(t)?.id === id :
        t.name === "ask_user" && t.callId === event.callId);
      if (!tool || !event.result) return turn;
      const trace = turn.trace.map(t => t === tool ? { ...t, questionAnswer: event.result } : t);
      const waiting = typeof turn.status === "object" && turn.status.phase === "questions";
      return markEvent({
        ...turn,
        trace,
        status: waiting && !questionBatches(trace).some(q => q.pending) ? { phase: "preparing" as const } : turn.status,
      }, tool, "answer");
    }
    case "listening_delivered":
      return event.callId ? { ...turn, trace: deliverListening(turn.trace, event.callId) } : turn;
    case "approval":
    case "tool_queued":
    case "tool_running":
    case "tool_result": {
      const previous = turn.trace.find((tool) => tool.callId === event.callId);
      if(event.callId?.startsWith("script-call:") && !previous && event.kind !== "approval" && !event.proposal) return turn;
      const result = event.result as
        | {
            error?: unknown;
            denied?: unknown;
            stale?: unknown;
            deferred?: unknown;
            committed?: number[];
            render_summary?: VocalRenderSummary;
            pronunciation_summary?: { total: number; failed: number };
          }
        | undefined;
      const counts = result?.render_summary ?? result?.pronunciation_summary;
      const vocalState = counts?.failed ? (counts.failed === counts.total ? "failed" : "partial") : "complete";
      const toolStep = previous?.step ?? step ?? 1;
      const trace: Trace = {
        ...previous,
        queuedAt: previous?.queuedAt ?? now,
        startedAt: previous?.startedAt ?? (event.phase === "executing" ? now : undefined),
        finishedAt: event.kind === "tool_result" ? now : previous?.finishedAt,
        callId: event.callId ?? "",
        name: event.name ?? previous?.name ?? "",
        input: event.input ?? previous?.input,
        diffs: event.diffs ?? previous?.diffs,
        review: event.review ?? previous?.review,
        reviewSelection: event.review ? event.proposal?.groups.map((_, index) => index) : previous?.reviewSelection,
        hearing:event.hearing??previous?.hearing,
        targets:event.kind==="tool_result"?undefined:event.targets??previous?.targets,
        summary: event.summary ?? previous?.summary,
        approvalId: event.approvalId ?? previous?.approvalId,
        proposal: event.proposal ?? previous?.proposal,
        reviewedVersion: event.version ?? previous?.reviewedVersion,
        phase: event.kind === "tool_queued" ? "queued" : event.phase ?? previous?.phase,
        step: toolStep,
        result: event.kind === "tool_result" ? event.result : previous?.result,
        state:
          event.kind === "approval"
            ? "pending"
            : event.kind !== "tool_result"
              ? "running"
              : result?.stale
                ? "stale"
                : result?.error
                  ? result.committed?.length ? "partial" : "failed"
                  : result?.deferred
                    ? "deferred"
                    : result?.denied
                      ? "denied"
                      : vocalState,
      };
      const updated = previous
        ? turn.trace.map((tool) => (tool.callId === event.callId ? trace : tool))
        : [...turn.trace, trace];
      const nextTrace = event.kind === "tool_result" ? recordListening(updated, trace) : updated;

      const stepNodeId = toolGroup(turn, toolStep, trace.callId);
      const existingStepNode = turn.nodes[stepNodeId];
      const existingCallIds =
        existingStepNode?.kind === "step" ? existingStepNode.callIds : [];
      const callIds = existingCallIds.includes(trace.callId)
        ? existingCallIds
        : [...existingCallIds, trace.callId];
      const traceMap = new Map(nextTrace.map((t) => [t.callId, t]));
      const allSettled = callIds.every((id) => {
        const t = traceMap.get(id);
        return t && t.state !== "pending" && t.state !== "running";
      });
      const stepNode: ChatNode =
        existingStepNode?.kind === "step"
          ? {
              ...existingStepNode,
              callIds,
              endedAt: allSettled ? existingStepNode.endedAt ?? now : undefined,
            }
          : {
              kind: "step",
              id: stepNodeId,
              step: toolStep,
              callIds,
              startedAt: now,
              endedAt: allSettled ? now : undefined,
            };

      const isNewStepNode = !existingStepNode;
      const closedThinking = finalizeThinkingNodes(turn.nodes, toolStep, now);
      const next: Turn = {
        ...turn,
        status: { phase: event.kind === "approval" ? "approval" : "tools" },
        markdown: isNewStepNode ? appendNodeMarker(turn.markdown, stepNodeId) : turn.markdown,
        nodes: { ...closedThinking, [stepNodeId]: stepNode },
        trace: nextTrace,
        stepBoundary: isNewStepNode
          ? recordStepNode(turn.stepBoundary, toolStep, stepNodeId)
          : turn.stepBoundary,
      };
      return event.kind === "tool_result" ? markEvent(next, trace, "toolOutput") : next;
    }
    case "done": {
      const closedNodes = finalizeThinkingNodes(turn.nodes, undefined, now);
      const finalNodes: typeof closedNodes = { ...closedNodes };
      for (const [id, node] of Object.entries(finalNodes)) {
        if (node.kind === "step" && node.endedAt === undefined) {
          finalNodes[id] = { ...node, endedAt: now };
        }
      }
      return {
        ...turn,
        nodes: finalNodes,
        trace: turn.trace.map(finishListening),
        completedAt: now,
        status: event.detail || undefined,
        lifecycle: "done",
        stepBoundary: undefined,
      };
    }
    default:
      return turn;
  }
}
