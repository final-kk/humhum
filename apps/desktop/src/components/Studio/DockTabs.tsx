import { tr } from "../../i18n/index.ts";
import { ArrowLeft, ArrowRight, PanelBottom, PanelRightClose, PanelsTopLeft, X } from "lucide-react";
import { item, openMenu, type MenuGroup } from "./menuActions";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { BottomTab } from "../../store/projectStore";
import { ToolbarStrip } from "./WindowToolbar";
import { dockCommands, useKeymap, withHint } from "../../shortcuts/commands";

type Insertion = { tab: BottomTab; side: "before" | "after" };

export function DockTabs({
  tabs,
  labels,
  icons,
  active,
  showTab,
  closeTab,
  closeTabs,
  windowActions,
  reorder,
}: {
  tabs: BottomTab[];
  labels: Record<BottomTab, string>;
  icons: Partial<Record<BottomTab, ReactNode>>;
  active?: BottomTab;
  showTab(tab: BottomTab): void;
  closeTab(tab: BottomTab): void;
  closeTabs(tabs: BottomTab[]): void;
  windowActions(tab: BottomTab): MenuGroup;
  reorder(tabs: BottomTab[]): void;
}) {
  const keymap = useKeymap();
  const strip = useRef<HTMLDivElement>(null);
  const nodes = useRef(new Map<BottomTab, HTMLDivElement>());
  const gesture = useRef<{ tab: BottomTab; pointer: number; startX: number } | undefined>(undefined);
  const suppressClick = useRef(false);
  const [draggingTab, setDraggingTab] = useState<BottomTab>();
  const [marker, setMarker] = useState<Insertion>();

  useLayoutEffect(() => {
    const row = strip.current;
    const selected = active && nodes.current.get(active);
    if (!row || !selected) return;
    const reveal = () => selected.scrollIntoView({ block: "nearest", inline: "nearest" });
    reveal();
    const resize = new ResizeObserver(reveal);
    resize.observe(row);
    resize.observe(selected);
    return () => resize.disconnect();
  }, [active, tabs]);

  function insertion(dragged: BottomTab, x: number, y: number): Insertion | undefined {
    const rect = strip.current?.getBoundingClientRect();
    if (!rect || x < rect.left - 12 || x > rect.right + 12 || y < rect.top - 18 || y > rect.bottom + 18) return;
    let last: BottomTab | undefined;
    for (const tab of tabs) {
      if (tab === dragged) continue;
      const bounds = nodes.current.get(tab)?.getBoundingClientRect();
      if (!bounds) continue;
      if (x < bounds.left + bounds.width / 2) return { tab, side: "before" };
      last = tab;
    }
    return last ? { tab: last, side: "after" } : undefined;
  }

  function move(tab: BottomTab, target: Insertion) {
    const next = tabs.filter((current) => current !== tab);
    next.splice(next.indexOf(target.tab) + (target.side === "after" ? 1 : 0), 0, tab);
    reorder(next);
  }

  const content = (
    <div
      className="chrome-tabs-strip"
      role="group"
      aria-label={tr("dock.openTabs")}
      onWheel={(event) => {
        if (event.ctrlKey || event.shiftKey || event.deltaX || !strip.current) return;
        strip.current.scrollLeft += event.deltaY;
      }}
    >
      {tabs.map((tab, index) => {
        const isActive = active === tab;
        const dropClass = marker?.tab === tab ? `drop-${marker.side}` : "";
        return (
          <div
            className={`chrome-tab ${isActive ? "active" : ""} ${draggingTab === tab ? "dragging" : ""} ${dropClass}`}
            key={tab}
            data-active={isActive}
            onContextMenu={event => {
              const right = tabs.slice(index + 1);
              openMenu(event, [
                [
                  !isActive && item(PanelBottom, tr("context.showPanel"), () => showTab(tab), { command: dockCommands[tab] }),
                  ...windowActions(tab),
                ],
                [
                  item(ArrowLeft, tr("context.moveLeft"), () => move(tab, { tab: tabs[index - 1], side: "before" }), { disabled: index === 0 }),
                  item(ArrowRight, tr("context.moveRight"), () => move(tab, { tab: tabs[index + 1], side: "after" }), { disabled: !right.length }),
                ],
                [
                  item(X, tr("context.closeTab"), () => closeTab(tab)),
                  item(PanelsTopLeft, tr("context.closeOther"), () => closeTabs(tabs.filter(k => k !== tab)), { disabled: tabs.length === 1 }),
                  item(PanelRightClose, tr("context.closeRight"), () => closeTabs(right), { disabled: !right.length }),
                ],
              ]);
            }}
            ref={(element) => {
              if (element) nodes.current.set(tab, element);
              else nodes.current.delete(tab);
            }}
          >
            <button
              type="button"
              className="chrome-tab-handle"
              aria-pressed={isActive}
              title={withHint(keymap, dockCommands[tab], labels[tab])}
              onClick={(event) => {
                if (!suppressClick.current || event.detail === 0) showTab(tab);
                suppressClick.current = false;
              }}
              onPointerDown={(event) => {
                if (event.button !== 0 || !event.isPrimary) return;
                gesture.current = { tab, pointer: event.pointerId, startX: event.clientX };
                suppressClick.current = false;
                event.currentTarget.setPointerCapture(event.pointerId);
              }}
              onPointerMove={(event) => {
                const drag = gesture.current;
                if (drag?.pointer !== event.pointerId || (!suppressClick.current && Math.abs(event.clientX - drag.startX) <= 5)) return;
                suppressClick.current = true;
                setDraggingTab(drag.tab);
                setMarker(insertion(drag.tab, event.clientX, event.clientY));
              }}
              onPointerUp={(event) => {
                if (gesture.current?.pointer !== event.pointerId) return;
                const target = suppressClick.current ? insertion(tab, event.clientX, event.clientY) : undefined;
                if (target) move(tab, target);
                gesture.current = undefined;
                setDraggingTab(undefined);
                setMarker(undefined);
              }}
              onLostPointerCapture={() => {
                gesture.current = undefined;
                setDraggingTab(undefined);
                setMarker(undefined);
              }}
              onKeyDown={(event) => {
                if (!event.altKey || event.ctrlKey || event.metaKey) return;
                if (event.key === "ArrowLeft" && index > 0) {
                  event.preventDefault();
                  move(tab, { tab: tabs[index - 1], side: "before" });
                } else if (event.key === "ArrowRight" && index < tabs.length - 1) {
                  event.preventDefault();
                  move(tab, { tab: tabs[index + 1], side: "after" });
                }
              }}
            >
              <span className="chrome-tab-icon">{icons[tab]}</span>
              <span className="chrome-tab-label">{labels[tab]}</span>
            </button>
            <button
              type="button"
              className="chrome-tab-close"
              aria-label={tr("dock.closeTab", { tab: labels[tab] })}
              title={tr("dock.closeTab", { tab: labels[tab] })}
              onClick={() => closeTab(tab)}
            >
              <X size={11} />
            </button>
          </div>
        );
      })}
    </div>
  );
  return <ToolbarStrip viewportRef={strip}>{content}</ToolbarStrip>;
}
