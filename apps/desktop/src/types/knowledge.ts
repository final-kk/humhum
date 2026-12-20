export interface KnowledgePack {
  id: string;
  version: string;
  entries: number;
  model: string;
  revision: string;
  dimensions: number;
}
export interface KnowledgeStatus {
  packs: KnowledgePack[];
  edited: number;
  bound: number;
  sounds: number;
  vectors: number;
  manual_bindings: number;
  model_installed: boolean;
  db_bytes: number;
  notice: string | null;
}
export interface KnowledgeText {
  title: string;
  category?: string;
  tags?: string[];
  aliases?: string[];
  roles?: string[];
  description?: string;
}
export interface KnowledgeHit extends KnowledgeText {
  id: string;
  kind: string;
  source: string;
  plugin?: string;
  library?: string;
  profile_hint?: string;
  edited?: boolean;
}
export interface KnowledgeDetail {
  hit: KnowledgeHit;
  retired: boolean;
  original: KnowledgeText;
  current: KnowledgeText;
  pack: string;
  version: string;
  observed_version: string | null;
  library_version: string | null;
  vendor_id: string | null;
  parent: string | null;
  revision: string;
  sounds: string[];
  manual: string[];
}
export type Resolution = "local" | "incoming";
export interface KnowledgeConflict {
  id: string;
  title: string;
  field: string;
  base: unknown;
  local: unknown;
  incoming: unknown;
}
export interface KnowledgePreview {
  pack: KnowledgePack;
  ticket: string;
  added: number;
  changed: number;
  removed: number;
  retained: number;
  matched: number;
  conflicts: KnowledgeConflict[];
}
interface Query {
  query: string;
  kind?: string;
  role?: string;
  limit?: number;
}
export type KnowledgeAction =
  | { action: "status" | "remove_model" }
  | { action: "preview" | "export_edits"; path: string }
  | { action: "import"; path: string; ticket: string; resolution?: Resolution; choices: Record<string, Resolution> }
  | { action: "install_model"; directory: string }
  | { action: "remove_pack"; pack: string; version: string }
  | { action: "browse"; args: Query; edited_only: boolean; unbound_only: boolean; offset: number }
  | { action: "detail"; id: string }
  | { action: "edit"; id: string; revision: string; text: KnowledgeText }
  | { action: "bind"; id: string | null; sound: string };

export type KnowledgeResponse =
  | { type: "status"; data: KnowledgeStatus }
  | { type: "preview"; data: KnowledgePreview }
  | { type: "detail"; data: KnowledgeDetail }
  | { type: "results"; data: { hits: KnowledgeHit[]; notice?: string } };
