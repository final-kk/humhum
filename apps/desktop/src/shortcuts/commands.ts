import { useLayoutEffect, useMemo, type RefObject } from "react";
import { tr } from "../i18n/index.ts";
import { useProjectStore, type BottomTab, type CreationTool } from "../store/projectStore";
import { studio } from "../store/studioLink";
import { currentMenu } from "../components/Studio/menuActions";
import { dialogs } from "../services/dialogs";
import {
  activeProfile,
  buildKeymap,
  commandTitle,
  hint,
  inScope,
  scopeTitle,
  type ActionId,
  type CommandId,
  type Binding,
  type Keymap,
  type Panel,
} from "./keymap.ts";
import type { AgentReference } from "../components/Agent/agentStore";
import type { BeatRange, ShortcutMacro } from "../types/schema";

export interface Action {
  run: (steps: number) => unknown;
  reason?: string;
  preview?: (steps: number) => void;
}
export type Actions = Partial<Record<ActionId, Action>>;

export const dockCommands = {
  "piano-roll": "workspace.piano-roll",
  overview: "workspace.overview",
  inspector: "workspace.inspector",
  performance: "workspace.performance",
  creation: "workspace.creation",
  mixer: "workspace.mixer",
  telemetry: "workspace.telemetry",
  "sound-library": "workspace.sound-library",
  constraints: "workspace.constraints",
  automation: "automation.panel",
  history: "history.panel",
  "export-master": "file.exportMix",
} as const satisfies Record<BottomTab, CommandId>;

export const creationCommands = {
  humming: "workspace.humming",
  drum: "workspace.drum",
  arrangement: "workspace.variations",
  jam: "workspace.jam",
  sampler: "workspace.sampler",
  warp: "workspace.warp",
} as const satisfies Record<CreationTool, CommandId>;

export function panelActions<T extends string>(commands: Record<T, CommandId>, show: (panel: T) => void) {
  const actions: Actions = {};
  for (const panel in commands) actions[commands[panel]] = action(() => show(panel));
  return actions;
}

export function action(run: Action["run"], disabled?: boolean | string, preview?: Action["preview"]): Action {
  return {
    run,
    reason: disabled ? (typeof disabled === "string" ? disabled : tr("shortcuts.unavailable")) : undefined,
    preview,
  };
}
export function draftAction(references?: AgentReference[]): Action {
  const version = useProjectStore.getState().projectVersion;
  return action(() => {
    if (version) studio("draftFocus", { version: version.sequence, references: references ?? [] });
  }, references?.length === 0 && tr("shortcuts.needSelection"));
}

export interface PanelCommands {
  panel: Panel;
  target: string;
  actions: Actions;
  range?: BeatRange;
  track?: string;
  macro?: (macro: ShortcutMacro) => Action;
  busy?: boolean;
}
export interface Source {
  root?: HTMLElement;
  local?: PanelCommands;
  version: string;
}
const owners = new WeakMap<HTMLElement, () => PanelCommands>();
export function useCommandScope(root: RefObject<HTMLElement | null>, get: () => PanelCommands) {
  // Publish only committed renders. Suspended renders must not leak their selection.
  useLayoutEffect(() => {
    const element = root.current;
    if (!element) return;
    owners.set(element, get);
    return () => {
      owners.delete(element);
    };
  });
}
export function versionKey(state = useProjectStore.getState()) {
  const v = state.projectVersion;
  return JSON.stringify([
    state.activeProject?.instance_id,
    v?.session_id,
    v?.branch,
    v?.sequence,
    v?.revision,
    v?.head_commit,
  ]);
}
export function sourceAt(node: EventTarget | null): Source {
  const version = versionKey();
  for (let el = node instanceof Element ? node : null; el; el = el.parentElement) {
    if (!(el instanceof HTMLElement)) continue;
    const owner = owners.get(el);
    if (owner) return { root: el, local: owner(), version };
  }
  return { version };
}
export function refreshSource(source: Source): Source | undefined {
  const { root, version, local } = source;
  if (version !== versionKey()) return;
  if (!root) return source;
  if (!root.isConnected) return;
  const next = owners.get(root)?.();
  if (next && next.panel === local?.panel && next.target === local.target) return { root, version, local: next };
}
export function stillCurrent(source: Source) {
  return !!refreshSource(source);
}
const keymaps = new WeakMap<object, Keymap>();
const defaults = buildKeymap(activeProfile());
export function useKeymap() {
  const prefs = useProjectStore((s) => s.settingsSnapshot?.settings.preferences);
  return useMemo(() => {
    if (!prefs) return defaults;
    const cached = keymaps.get(prefs);
    if (cached) return cached;
    const map = buildKeymap(activeProfile(prefs));
    keymaps.set(prefs, map);
    return map;
  }, [prefs]);
}
export function describeAction(binding: Binding, source: Source, shared: Actions): Action {
  const { local } = source;
  const state = useProjectStore.getState();
  const { scope, risk } = binding.definition;
  const unavailable = (reason: string) => action(() => {}, reason);
  if (scope !== "app" && (!state.activeProject || !state.projectVersion))
    return unavailable(tr("shortcuts.needProject"));
  if (!inScope(scope, local?.panel)) return unavailable(tr("shortcuts.noScope", { scope: scopeTitle(scope) }));
  if (risk === "edit" && state.recording.recording) return unavailable(tr("shortcuts.recording"));
  if (local?.busy && binding.id !== "selection.clear") return unavailable(tr("shortcuts.unavailable"));
  const command = binding.macro
    ? local?.macro?.(binding.macro)
    : (local?.actions[binding.id] ?? shared[binding.id]);
  return (
    command ??
    unavailable(tr(scope === "app" || scope === "project" ? "shortcuts.mainOnly" : "shortcuts.unavailable"))
  );
}

export function overlayOpen() {
  return !!(
    currentMenu() ||
    dialogs.current() ||
    document.querySelector(
      'dialog[open], [aria-modal="true"], [role="menu"], [role="listbox"], [data-shortcut-overlay], .track-routing-backdrop, .snap-popover, .popover-menu, details.agent-more[open]' +
        (CSS.supports("selector(:popover-open)") ? ", [popover]:popover-open" : "")
    )
  );
}
export function protectInput(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || event.keyCode === 229 || event.key === "Process") return true;
  const el = event.target;
  if (!(el instanceof Element)) return false;
  if (
    el.closest(
      "textarea,input,select,audio,video,[role=searchbox],[role=spinbutton],[contenteditable]:not([contenteditable=false]),[role=textbox],[role=combobox],[role=menu],[data-keyboard-owner]"
    )
  )
    return true;
  if (
    el.closest("button,a,summary,[role=button],[role=tab],[role=switch],[role=slider]") &&
    [
      " ",
      "Enter",
      "ArrowUp",
      "ArrowDown",
      "ArrowLeft",
      "ArrowRight",
      "Home",
      "End",
      "PageUp",
      "PageDown",
      "Delete",
      "Backspace",
    ].includes(event.key)
  )
    return true;
  return (
    !!(event.ctrlKey || event.metaKey) &&
    ["c", "x"].includes(event.key.toLowerCase()) &&
    !!window.getSelection()?.toString()
  );
}

type Tool = "select" | "range" | "draw" | "split" | "erase" | "mute";
export function toolActions<T extends Tool>(
  items: readonly { id: T }[],
  tool: T,
  set: (next: T) => void,
  snap: () => void
): Actions {
  const cycle = (d: number) =>
    set(items[(items.findIndex((t) => t.id === tool) + d + items.length) % items.length].id);
  const result: Actions = {
    "tool.snap": action(snap),
    "tool.next": action(() => cycle(1)),
    "tool.previous": action(() => cycle(-1)),
    "tool.toggleDraw": action(() => set((tool === "draw" ? "select" : "draw") as T)),
  };
  for (const { id } of items) result[`tool.${id}`] = action(() => set(id));
  return result;
}
// A preset may only bind the draw toggle. Resolve it at render time even for an open menu.
export function hintCommand(map: Keymap, id: CommandId): CommandId {
  return id === "tool.draw" && !map.get(id)?.keys.length && map.get("tool.toggleDraw")?.keys.length
    ? "tool.toggleDraw"
    : id;
}
export function withHint(map: Keymap, id: ActionId, label: string) {
  const keys = hint(map, id);
  return keys ? `${label}  ·  ${keys}` : label;
}

// Compound controls need a verb for each binding, e.g. zoom in vs. zoom out.
export function withActionHints(map: Keymap, label: string, ...ids: CommandId[]) {
  const lines = [label];
  for (const id of ids) {
    const binding = map.get(id);
    if (binding?.keys.length) lines.push(withHint(map, id, commandTitle(binding)));
  }
  return lines.join("\n");
}
