import type { Actions } from "../../shortcuts/commands";
import type { CommandId, TextEdit } from "../../shortcuts/keymap";
import { ArrowLeft, ArrowRight, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { tr } from "../../i18n/index.ts";
import { dialogs } from "../../services/dialogs.ts";

type Options = { command?: CommandId; textEdit?: TextEdit; disabled?: boolean; danger?: boolean; checked?: boolean };
export type MenuAction = Options & {
  icon: LucideIcon;
  label: string;
  run?: () => unknown;
  groups?: MenuGroups;
};
export type MenuWidget = { render: (close: () => void) => ReactNode };
export type MenuEntry = MenuAction | MenuWidget;
export type MenuGroup = (MenuEntry | false | null | undefined)[];
export type MenuGroups = MenuGroup[];

export function item(icon: LucideIcon, label: string, run: () => unknown, options?: Options): MenuAction {
  return { icon, label, run, ...options };
}
// A context click supplies its own selection and cursor to the same editor action.
export function commandItem(icon: LucideIcon, label: string, actions: Actions, command: CommandId, options?: Omit<Options, "command" | "textEdit">): MenuAction {
  const action = actions[command];
  return item(icon, label, () => action?.run(1), {
    ...options, command, disabled: options?.disabled || !action || !!action.reason,
  });
}
export function submenu(icon: LucideIcon, label: string, groups: MenuGroups, options?: Options): MenuAction {
  return { icon, label, groups, ...options };
}

export function toolSteps(actions: Actions): MenuGroup {
  return [
    commandItem(ArrowLeft, tr("shortcuts.previousTool"), actions, "tool.previous"),
    commandItem(ArrowRight, tr("shortcuts.nextTool"), actions, "tool.next"),
  ];
}

export function visibleGroups(groups: MenuGroups): MenuEntry[][] {
  return groups.map(group => group.filter((entry): entry is MenuEntry =>
    !!entry && (!("groups" in entry) || !entry.groups || visibleGroups(entry.groups).length > 0)
  )).filter(group => group.length > 0);
}

type Anchor = { clientX: number; clientY: number; currentTarget: EventTarget; preventDefault(): void; stopPropagation(): void };
export type MenuRequest = {
  serial: number; form?: FormRequest;
  type: "menu"; anchor: Element; x: number; y: number; keyboard: boolean; groups: MenuEntry[][];
};
export type FormRequest = {
  type: "form"; title: string; content: ReactNode; apply?: string;
  submit: (data: FormData) => unknown;
};
type Request = MenuRequest | FormRequest;
let active: Request | undefined;
let serial = 0;
const listeners = new Set<() => void>();
export function subscribeMenu(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export const currentMenu = () => active;

function publish(next?: Request) {
  active = next;
  for (const listener of listeners) listener();
}

export function closeMenu() { publish(active?.type === "menu" ? active.form : undefined); }
export function dismissMenus() { publish(); }

export function openMenu(event: Anchor, groups: MenuGroups) {
  event.preventDefault();
  event.stopPropagation();
  if (event.currentTarget instanceof Element) {
    showMenu(event.currentTarget, event.clientX, event.clientY, groups);
  }
}

export function showMenu(anchor: Element, x: number, y: number, groups: MenuGroups) {
  const visible = visibleGroups(groups);
  if (!visible.length) return closeMenu();
  const keyboard = !x && !y;
  if (keyboard) {
    const rect = anchor.getBoundingClientRect();
    x = rect.left;
    y = rect.bottom;
  }
  const form = active?.type === "form" ? active : active?.form;
  publish({ type: "menu", serial: ++serial, form, anchor, x, y, keyboard, groups: visible });
}

export function openMenuForm(options: Omit<FormRequest, "type">) {
  publish({ ...options, type: "form" });
}

export function runMenuAction(action: () => unknown) {
  closeMenu();
  const report = (e: unknown) => dialogs.notifyError(() => tr("context.error") + " · " + String(e));
  try {
    void Promise.resolve(action()).catch(report);
  } catch (e) { report(e); }
}

export async function copyText(text: string) {
  try { await navigator.clipboard.writeText(text); }
  catch { dialogs.notifyError(() => tr("common.clipboardError")); }
}

export function menuPosition(
  x: number, y: number, width: number, height: number, viewportWidth: number, viewportHeight: number, parentLeft?: number,
) {
  const gap = 6;
  if (parentLeft !== undefined && x + width + gap > viewportWidth) x = parentLeft - width + 2;
  return {
    left: Math.max(gap, Math.min(x, viewportWidth - width - gap)),
    top: Math.max(gap, Math.min(y, viewportHeight - height - gap)),
  };
}
