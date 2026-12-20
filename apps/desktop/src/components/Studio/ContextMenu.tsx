import { hint, textEditHint } from "../../shortcuts/keymap";
import { hintCommand, useKeymap } from "../../shortcuts/commands";
import { Check, ChevronRight, Copy, Link } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { tr, useLocale } from "../../i18n";
import { textEditGroups } from "./textEditGroups";
import { useProjectStore } from "../../store/projectStore";
import { DialogSurface } from "./DialogSurface";
import {
  closeMenu, copyText, currentMenu, dismissMenus, item, menuPosition, runMenuAction, showMenu, subscribeMenu, visibleGroups,
  type MenuEntry, type MenuGroups, type MenuRequest,
} from "./menuActions";

function textMenu(event: MouseEvent) {
  const target = event.target;
  if (!(target instanceof Element) || target.closest(".hh-context-menu")) return;
  const input = target.closest<HTMLInputElement | HTMLTextAreaElement>("input,textarea");
  if (input?.hasAttribute("data-custom-edit-menu")) return;
  if (input && !input.disabled && !["button","checkbox","color","file","radio","range","submit"].includes(input.type)) {
    event.stopPropagation();
    showMenu(input, event.clientX, event.clientY, textEditGroups(input));
    return;
  }
  const selection = window.getSelection();
  const selected = selection && !selection.isCollapsed && selection.containsNode(target, true)
    ? selection.toString() : "";
  const link = target.closest<HTMLAnchorElement>("a[href]");
  const url = link?.getAttribute("href") ? link.href : "";
  if (!selected && !url) return;
  event.stopPropagation();
  showMenu(target, event.clientX, event.clientY, [[
    !!selected && item(Copy, tr("context.copySelection"), () => copyText(selected), { textEdit: "copy" }),
    !!url && item(Link, tr("context.copyLink"), () => copyText(url)),
  ]]);
}

function MenuPanel({ groups, x, y, parent, keyboard, back }: {
  groups: MenuEntry[][]; x: number; y: number; parent?: HTMLButtonElement;
  keyboard: boolean; back?: () => void;
}) {
  const keymap = useKeymap();
  const ref = useRef<HTMLDivElement>(null);
  const [child, setChild] = useState<{ button: HTMLButtonElement; groups: MenuEntry[][]; keyboard: boolean }>();
  const timer = useRef<number>(0);
  const clear = () => window.clearTimeout(timer.current);
  useLayoutEffect(() => {
    const element = ref.current!;
    const position = () => {
      const { left, top } = menuPosition(x, y, element.offsetWidth, element.offsetHeight,
        innerWidth, innerHeight, parent?.getBoundingClientRect().left);
      element.style.left = left + "px";
      element.style.top = top + "px";
    };
    position();
    if (keyboard) element.querySelector<HTMLButtonElement>("button:enabled")?.focus({ preventScroll: true });
    const observer = new ResizeObserver(position);
    observer.observe(element);
    return () => { clear(); observer.disconnect(); };
  }, [x, y, keyboard, parent]);

  const showChild = (button: HTMLButtonElement, nested?: MenuGroups, byKey = false) => {
    clear();
    if (!nested) setChild(undefined);
    else setChild({ button, groups: visibleGroups(nested), keyboard: byKey });
  };
  const rect = child?.button.getBoundingClientRect();
  return <>
    <div ref={ref} role="menu" className="hh-context-menu arrangement-context glass-surface"
      aria-label={parent?.innerText ?? tr("context.menu")}
      onPointerDown={e => { e.stopPropagation(); if (e.pointerType === "mouse") e.preventDefault(); }}
      onContextMenu={e => { e.stopPropagation(); e.preventDefault(); }}
      onClick={e => e.stopPropagation()}
      onPointerLeave={clear}
      onScroll={() => { clear(); setChild(undefined); }}
      onKeyDown={e => {
        e.stopPropagation();
        const button = (e.target as Element).closest("button");
        if (e.key === "ArrowLeft" && parent) {
          e.preventDefault();
          back?.();
          parent.focus({ preventScroll: true });
        } else if (e.key === "ArrowRight" && button?.getAttribute("aria-haspopup") === "menu") {
          e.preventDefault();
          button.click();
        } else if (["ArrowUp", "ArrowDown", "Home", "End"].includes(e.key)) {
          e.preventDefault();
          const buttons = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled"));
          const index = button ? buttons.indexOf(button) : -1;
          const next = e.key === "Home" ? 0 : e.key === "End" ? buttons.length - 1
            : (index + (e.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
          clear();
          setChild(undefined);
          buttons[next]?.focus();
        }
      }}>
      {groups.map((group, i) => <div role="group" key={i}>
        {group.map((entry, j) => {
          if ("render" in entry) return <div key={j} onPointerEnter={() => { clear(); setChild(undefined); }}>{entry.render(closeMenu)}</div>;
          const Icon = entry.icon;
          const command = entry.command && hintCommand(keymap, entry.command);
          const shortcut = entry.textEdit ? textEditHint(entry.textEdit) : command && hint(keymap, command);
          const expanded = child?.button.dataset.item === i + "-" + j;
          return <button key={j} type="button" className="cmd-item" data-item={i + "-" + j} data-command={command}
            role={entry.checked === undefined ? "menuitem" : "menuitemcheckbox"} aria-checked={entry.checked}
            aria-haspopup={entry.groups ? "menu" : undefined} aria-expanded={entry.groups ? expanded : undefined}
            aria-description={shortcut || undefined} disabled={entry.disabled} data-danger={entry.danger || undefined}
            onPointerEnter={e => {
              if (e.pointerType !== "mouse") return;
              clear();
              const button = e.currentTarget;
              if (!expanded) timer.current = window.setTimeout(() => showChild(button, !entry.disabled ? entry.groups : undefined), 145);
            }}
            onClick={e => {
              if (entry.groups) showChild(e.currentTarget, entry.groups, e.detail === 0);
              else if (entry.run) runMenuAction(entry.run);
            }}>
            <Icon aria-hidden size={15} />
            <span>{entry.label}</span>
            <span className="hh-menu-shortcut" aria-hidden>
              {entry.checked && <Check size={14} />}
              {shortcut && <span>{shortcut}</span>}
              {entry.groups && <ChevronRight size={14} />}
            </span>
          </button>;
        })}
      </div>)}
    </div>
    {child && rect && <MenuPanel groups={child.groups} parent={child.button} x={rect.right - 2} y={rect.top - 6}
      keyboard={child.keyboard} back={() => setChild(undefined)} />}
  </>;
}

function Popup({ request }: { request: MenuRequest }) {
  const { anchor, x, y, keyboard, groups } = request;
  useLayoutEffect(() => {
    const dismiss = () => closeMenu();
    const outside = (event: Event) => {
      if (!(event.target instanceof Element && event.target.closest(".hh-context-menu"))) dismiss();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Tab") {
        e.stopImmediatePropagation();
        if (e.key === "Escape") e.preventDefault();
        dismiss();
        if (anchor instanceof HTMLElement) anchor.focus({ preventScroll: true });
      } else if (e.target instanceof Element && !e.target.closest(".hh-context-menu")) {
        if (["ArrowUp","ArrowDown"].includes(e.key)) {
          e.preventDefault();
          e.stopImmediatePropagation();
          const buttons = document.querySelectorAll<HTMLButtonElement>(".hh-context-menu button:enabled");
          buttons[e.key === "ArrowDown" ? 0 : buttons.length - 1]?.focus();
        } else { e.stopImmediatePropagation(); dismiss(); }
      }
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", key, true);
    // A focus change can scroll a track into view after contextmenu. Only user input should dismiss it.
    window.addEventListener("wheel", outside, { capture: true, passive: true });
    window.addEventListener("touchmove", outside, { capture: true, passive: true });
    window.addEventListener("resize", dismiss);
    window.addEventListener("blur", dismiss);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("wheel", outside, true);
      window.removeEventListener("touchmove", outside, true);
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("blur", dismiss);
    };
  }, [anchor]);
  return createPortal(<MenuPanel x={x} y={y} groups={groups} keyboard={keyboard}/>, anchor.closest("dialog[open]") ?? document.body);
}

export function ContextMenuHost() {
  const request = useSyncExternalStore(subscribeMenu, currentMenu);
  const locale = useLocale();
  useEffect(() => {
    const capture = (e: MouseEvent) => {
      e.preventDefault();
      textMenu(e);
    };
    document.addEventListener("contextmenu", capture, true);
    return () => document.removeEventListener("contextmenu", capture, true);
  }, []);
  useLayoutEffect(() => {
    if (!request) return;
    const unsubscribe = useProjectStore.subscribe((next, prev) => {
      if (next.activeProject?.instance_id !== prev.activeProject?.instance_id ||
          next.projectVersion?.session_id !== prev.projectVersion?.session_id ||
          next.projectVersion?.branch !== prev.projectVersion?.branch ||
          next.projectVersion?.sequence !== prev.projectVersion?.sequence ||
          next.projectVersion?.revision !== prev.projectVersion?.revision ||
          next.recording.recording !== prev.recording.recording) dismissMenus();
    });
    return () => {
      unsubscribe();
      if (currentMenu() === request) dismissMenus();
    };
  }, [request, locale]);
  if (!request) return null;
  const form = request.type === "form" ? request : request.form;
  return <>
    {form && <DialogSurface title={form.title} description="" close={dismissMenus} footer={<>
    <button type="button" className="pill-btn" onClick={dismissMenus}>{tr("common.cancel")}</button>
    <button type="submit" form="context-form" className="pill-btn cta">{form.apply ?? tr("common.apply")}</button>
  </>}>
    <form className="set-stack" id="context-form" onSubmit={event => {
      event.preventDefault();
      const data = new FormData(event.currentTarget);
      runMenuAction(() => form.submit(data));
    }}>{form.content}</form>
    </DialogSurface>}
    {request.type === "menu" && <Popup key={request.serial} request={request}/>}
  </>;
}
