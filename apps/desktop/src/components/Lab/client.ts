import { failureText } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { useAgentStore } from "../Agent/agentStore";
import { useProjectStore } from "../../store/projectStore";
import type { CompositionModel, Intent } from "../../types/schema";
import type { ModelRef } from "../../../agent/modelCatalog";
import type { Service } from "../../../agent/runtime/telemetry/cost";
export const routes: Record<CompositionModel, [string, string]> = {
  get score(): [string, string] { return [tr("labRoutes.score"), tr("labRoutes.scoreHelp")]; },
  get linked(): [string, string] { return [tr("labRoutes.linked"), tr("labRoutes.linkedHelp")]; },
  get procedural(): [string, string] { return [tr("labRoutes.procedural"), tr("labRoutes.proceduralHelp")]; },
  get layered(): [string, string] { return [tr("labRoutes.layered"), tr("labRoutes.layeredHelp")]; },
  get merge(): [string, string] { return [tr("labRoutes.merge"), tr("labRoutes.mergeHelp")]; },
};
export const routeOptions = () => Object.entries(routes).map(([value, [label, description]]) => ({
  value,
  label,
  description,
}));
export const intentNames = { get off() { return tr("labRoutes.off"); }, get context() { return tr("labRoutes.on"); }, get active() { return tr("labRoutes.review"); } };
export const statusNames = {
  get queued() { return tr("labRoutes.queued"); },
  get running() { return tr("labRoutes.running"); },
  get paused() { return tr("labRoutes.paused"); },
  get manual() { return tr("labRoutes.manual"); },
  get review() { return tr("labRoutes.feedback"); },
  get stopped() { return tr("agent.stopped"); },
  get interrupted() { return tr("inspector.interrupted"); },
  get failed() { return tr("common.failed"); },
  get done() { return tr("lab.complete"); },
};
export type Source = { project: string; name: string; commit: string };
export type Stage =
  | { kind: "agent"; prompt: string }
  | { kind: "model"; model: ModelRef }
  | { kind: "manual" | "review"; instruction: string }
  | { kind: "render" }
  | { kind: "checkpoint"; name: string }
  | { kind: "script"; source: string }
  | { kind: "verify"; min_tracks: number; min_notes: number; preserve_expression: boolean };
export type Start =
  | { kind: "empty" }
  | { kind: "template"; scenario: string }
  | { kind: "project"; path: string; commit?: string }
  | { kind: "trial"; id: string }
  | { kind: "base"; group: string };
export type Condition = {
  route: CompositionModel;
  model: ModelRef | null;
  execution: "script" | "tools";
  intent: Intent;
};
export type Study = {
  id: string;
  name: string;
  question: string;
  base: Source;
  origin: Source;
  folder: string;
  parent?: string;
  scenario?: string;
  stages: Stage[];
  created: number;
};
export type Trial = {
  project:string;
  id: string;
  folder: string;
  group: string;
  stage: number;
  status: keyof typeof statusNames;
  created: number;
  updated: number;
  condition: Condition;
  repetition: number;
  retry_of?: string;
  head: string;
  initial: string;
  elapsed_ms: number;
  build: string;
  error?: string;
};
export type Legacy = { id: string; title: string; collection_folder: string; project: string; head: string };
export type Limits = {
  workers: number;
  instruments: number;
  renders: number;
  vocals: number;
  models: number;
};
export type Row = Record<string, any>;
export type Snapshot = {
  instance: string;
  root: string;
  book: { name: string; id: string; resources: Limits; trials: Trial[]; studies: Study[]; imports: Legacy[] };
  progress: Record<string, Row>;
  requested: Record<string, string>;
  queuePaused: boolean;
  running: number;
  fault?: string;
  reports: Row[];
  votes: Row[];
  notes: Row[];
  build: string;
};
export type Detail = {
  trial?: string;
  music: Row;
  events?: Row[];
  import?: Row;
  audio: boolean | number | null;
  stages?: Array<{ turn?: { services: Service[] } & Row } & Row>;
};
export const stageNames = {
  get agent() { return tr("labRoutes.agent"); },
  get script() { return tr("labRoutes.script"); },
  get manual() { return tr("labRoutes.edit"); },
  get model() { return tr("labRoutes.model"); },
  get checkpoint() { return tr("labRoutes.checkpoint"); },
  get render() { return tr("lab.render"); },
  get verify() { return tr("labRoutes.verify"); },
  get review() { return tr("labRoutes.rate"); },
};
export const pages = [
  "lab.overview",
  "lab.design",
  "lab.jobs",
  "lab.projects",
  "lab.results",
  "lab.blind",
  "lab.notebook",
  "lab.settings",
] as const;
export type Page = (typeof pages)[number];
export const request = <T = Snapshot>(type: string, data: Row = {}, workspace?: string) =>
  invoke<T>("lab_action", { action: { type, ...data }, workspace });
interface State {
  snapshot?: Snapshot;
  showing: boolean;
  group?: string;
  page: Page;
  start?: Start;
  generation?: number;
  hypothesis?: string;
  selected: string[];
  focus?: string;
  error?: string;
}
export const useLab = create<State>(() => ({ showing: false, page: "lab.overview", selected: [] }));
export const setLab = useLab.setState;
export const lab = useLab.getState;
export function enter(snapshot: Snapshot, start?: Start) {
  setLab({
    snapshot,
    hypothesis: undefined,
    showing: true,
    group: snapshot.book.studies.at(-1)?.id,
    page: snapshot.book.studies.length && !start ? "lab.overview" : "lab.design",
    start,
    selected: [],
    error: undefined,
    focus: undefined,
  });
}
export function design(start?: Start, group?: string, hypothesis?: string) {
  setLab({
    start,
    hypothesis,
    generation: (lab().generation ?? 0) + 1,
    page: "lab.design",
    group: group ?? lab().group,
  });
}
export async function saved() {
  const p = useProjectStore.getState();
  if (p.recording.recording || p.projectLoading || useAgentStore.getState().run)
    throw Error(tr("labRoutes.busy"));
  if (p.activeProject && !(await p.quickSaveProject()))
    throw Error(failureText(useProjectStore.getState().errorMessage) ?? tr("labRoutes.saveFailed"));
  const s = useProjectStore.getState();
  if (p.activeProject?.instance_id !== s.activeProject?.instance_id || s.isDirty)
    throw Error(tr("labRoutes.changed"));
  return s;
}
export type Location = { path: string; opened: string | null };

export async function editTrial(instance: string, id: string, close = false) {
  const p = await saved();
  const result = await request<Location>("project_location", { id }, instance);
  if (lab().snapshot?.instance !== instance || p.activeProject?.instance_id !== useProjectStore.getState().activeProject?.instance_id)
    throw Error(tr("labRoutes.switched"));
  const opened = !!result.opened && p.activeProject?.instance_id === result.opened;
  if (close) {
    if (!opened) throw Error(tr("labRoutes.cancel"));
    await p.closeProject();
    if (useProjectStore.getState().activeProject) throw Error(tr("labRoutes.closeFailed"));
    return;
  }
  if (!opened) {
    await p.loadProject(result.path);
    const error = failureText(useProjectStore.getState().errorMessage);
    if (error) throw Error(error);
  }
  setLab({ showing: false });
}

export async function editProject(path: string) {
  const p = await saved();
  await p.loadProject(path);
  const err = failureText(useProjectStore.getState().errorMessage);
  if (err) throw Error(err);
  setLab({ showing: false });
}
export function describe(t: Trial) {
  return [
    routes[t.condition.route][0].split(" · ").at(-1),
    t.condition.model?.slug ?? tr("labRoutes.local"),
    t.repetition,
    "· " + t.id.slice(0, 6),
  ].join(" ");
}
export const label = (s: Snapshot, id: string) => {
  const t = s.book.trials.find((t) => t.id === id);
  return t ? describe(t) : (s.book.imports.find((i) => i.id === id)?.title ?? id.slice(0, 8));
};
