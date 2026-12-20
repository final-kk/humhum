import type { ModelMessage, jsonSchema } from "ai";

export type AgentExecution = "tools" | "script";
export const DEFAULT_EXECUTION: AgentExecution = "script";

export interface ProjectVersion {
  session_id: string;
  branch: string;
  revision: number;
  sequence: number;
  head_commit?: string;
}

export interface ToolSpec {
  name: string;
  description: string;
  inputSchema: Parameters<typeof jsonSchema>[0];
  batchable?: boolean;
  parallelRead?: boolean;
}

export interface Network {
  proxyMode: "system" | "direct" | "http" | "socks5";
  proxyUrl: string;
  noProxy: string;
}
export interface AgentSettings extends Network {
  search?: import("./modelCatalog.ts").SearchSettings | null;
  searchKeys?: Record<string,string>;
  chat: import("./modelCatalog.ts").ModelEntry | null;
  listen: import("./modelCatalog.ts").ModelEntry | null;
  nativeListen?: boolean;
  promptScript: string;
}

export interface SourceAttachment {
  id: string;
  name: string;
  mediaType: "image/png" | "image/jpeg" | "image/webp" | "application/pdf" | "audio/midi" | "audio/wav" | "audio/mpeg" | "audio/flac" | "audio/mp4"
    | "video/mp4" | "video/webm" | "video/x-matroska"
    | "application/vnd.recordare.musicxml+xml" | "application/vnd.recordare.musicxml";
  bytes: number;
  sha256: string;
  durationSeconds?: number;
  hasAudio: boolean;
}

export interface SourcePin {
  source_id: string;
  scope: "once" | "turn" | "session";
  view: "image" | "page_image" | "frame" | "audio";
  range: Record<string, number>;
}

export interface AudioGeneration {
  artifact_id:string; provider_id:string; model:string; protocol:string; generated_at_unix:number;
  source_sha256:string; continuation_id?:string; parent_continuation_id?:string;
}
export interface AudioArtifact {
  generation?:AudioGeneration;
  id: string;
  kind: "speech" | "reference" | "music" | "vocal" | "history" | "audition";
  model: string;
  title: string;
  seconds: number;
  waveform: number[];
  placement?: { sessionId: string; branch: string; trackId?: string; beat: number };
  insertedRevision?: number;
  placementError?: string;
}

export interface ConversationTurn {
  mode?: AgentExecution;
  handoffFacts?: Record<string, unknown>[];
  id?: string;
  request: string;
  model?: string;
  attachments?: SourceAttachment[];
  references?: Record<string, unknown>[];
  replies: ModelMessage[];
  interruption?: TurnInterruption;
}

export interface TurnInterruption {
  kind: "cancelled" | "failed" | "disconnected";
  partialReply?: string;
  receipts: {
    callId: string;
    tool: string;
    stage?: "approval" | "validating" | "executing";
    outcome: "complete" | "failed" | "denied" | "stale" | "unsubmitted" | "unknown";
    preview?: { summary?: string; changes?: string[]; version: ProjectVersion };
    result?: unknown;
  }[];
}

export interface Conversation {
  sourcePins?: SourcePin[];
  memoryScope?:string;
  schema: 3;
  work?: Record<string, string>;
  memory?: { summary: string; facts: Record<string, unknown>[]; coveredTurns: number };
  turns: ConversationTurn[];
}

export interface StartRequest {
  /** Validated local audition data. Playback and note identities are resolved by the desktop host. */
  audition?: {
    candidate_id: string;
    target: { index: number; name: string; audio_id: string };
    marks: { offset_utf16: number; index: number; seconds: number; project_beat: number }[];
  };
  persistent?: boolean;
  liveMedia?: boolean;
  labScript?:boolean;
  verifyGenerators?:boolean;
  limits?:import("./runtime/telemetry/limits.ts").Limits;
  parallelInstruments?: boolean;
  kind: "run";
  mode?: AgentExecution;
  searchAsTools?: boolean;
  turnId?: string;
  settings: AgentSettings;
  history: Conversation;
  compact?: boolean;
  prompt: string;
  attachments?: SourceAttachment[];
  library?: SourceAttachment[];
  attachmentDirectory?: string;
  resultDirectory?: string;
  capabilityDirectory?: string;
  context: unknown;
  tools: ToolSpec[];
}

export type MemoScope = "user"|"project"|"branch"|"section"|"candidate";
export interface Memo {
  scope: MemoScope;
  target?:string;
  key:string;
  value:string;
  expires_at?:number;
  pinned:boolean;
}
export interface Ledger {
  action:string;
  generation:string;
  revision:string;
  entries:{note:Memo;branch?:string;source:string;updated_at:number}[];
}
export interface Snapshot {
  activeSections?: string[];
  creativeMemory?: Ledger;
  composition?: {
    model: "score" | "linked" | "procedural" | "layered" | "merge";
    intent: "off" | "context" | "active";
  } | null;
  pauseRequested?:boolean;
  edit_scope?:unknown;
  experiments?:unknown;
  user_answers?: (
    | {question_id:string; status?: "answered"; responses:{id:string;question:string;answer:string|null;skipped:boolean}[]}
    | {question_id:string; status:"unanswered"; approval:"full"; responses:[]}
  )[];
  requestedMode?: AgentExecution;
  version: ProjectVersion;
  project_id: string;
  project_name: string;
  listenAssets: { id: string; name: string }[];
  references: Record<string, unknown>[];
  transport: { playing: boolean; loop: boolean; beat: number; metronome: boolean; generation: number };
}
