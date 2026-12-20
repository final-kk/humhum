import { tr } from "../../i18n/index.ts";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { createContext, useContext, useLayoutEffect, useRef, useState, type ComponentProps, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";

// undefined is the docked layout. A detached window waits for its header ref
// before mounting controls so inputs and recorder state never move between roots.
export const WindowToolbarTarget = createContext<HTMLDivElement | null | undefined>(undefined);

export function ToolbarHeading({ children }: { children: ReactNode }) {
  return useContext(WindowToolbarTarget) === undefined ? children : null;
}

export function WindowToolbar({ children, className = "", onSubmit }: {
  children: ReactNode;
  className?: string;
  onSubmit?: ComponentProps<"form">["onSubmit"];
}) {
  const target = useContext(WindowToolbarTarget);
  const classes = `win-toolbar ${className}`.trim();
  const toolbar = onSubmit
    ? <form className={classes} onSubmit={onSubmit}>{children}</form>
    : <div className={classes}>{children}</div>;
  if (target === undefined) return toolbar;
  return target && createPortal(<ToolbarStrip>{toolbar}</ToolbarStrip>, target);
}

export function ToolbarStrip({ children, viewportRef }: {
  children: ReactNode;
  viewportRef?: RefObject<HTMLDivElement | null>;
}) {
  const localRef = useRef<HTMLDivElement>(null);
  const viewport = viewportRef ?? localRef;
  const [edges, setEdges] = useState({ overflow: false, left: false, right: false });
  useLayoutEffect(() => {
    const view = viewport.current;
    const content = view?.firstElementChild;
    const strip = view?.parentElement;
    if (!view || !content || !strip) return;
    const update = () => {
      // Measure against the full strip, independent of the space the arrows take.
      const overflow = content.scrollWidth > strip.clientWidth;
      const left = view.scrollLeft > 0.5;
      const right = view.scrollWidth - view.clientWidth - view.scrollLeft > 0.5;
      setEdges((old) => old.overflow === overflow && old.left === left && old.right === right
        ? old : { overflow, left, right });
    };
    const observer = new ResizeObserver(update);
    observer.observe(strip);
    observer.observe(view);
    observer.observe(content);
    view.addEventListener("scroll", update);
    update();
    return () => {
      observer.disconnect();
      view.removeEventListener("scroll", update);
    };
  }, [viewport]);

  function page(direction: number) {
    const view = viewport.current;
    if (view) view.scrollBy({ left: direction * view.clientWidth * 0.8, behavior: "smooth" });
  }

  return (
    <div className="window-toolbar-strip">
      {edges.overflow && (
        <button type="button" className="icon-btn xs" aria-label={tr("common.scrollLeft")} disabled={!edges.left} onClick={() => page(-1)}>
          <ChevronLeft size={14} />
        </button>
      )}
      <div className="window-toolbar-viewport" ref={viewport}>{children}</div>
      {edges.overflow && (
        <button type="button" className="icon-btn xs" aria-label={tr("common.scrollRight")} disabled={!edges.right} onClick={() => page(1)}>
          <ChevronRight size={14} />
        </button>
      )}
    </div>
  );
}
