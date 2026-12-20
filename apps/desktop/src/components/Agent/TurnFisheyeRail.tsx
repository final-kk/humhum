import { memo, useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { tr, useLocale } from "../../i18n/index.ts";
import type { Turn } from "./agentStore";
import { fisheyeWeight, pickActiveTurnIndex, turnSnippet } from "./fisheye.ts";
import type { useConversationScroll } from "./useConversationScroll";

const ROW_HEIGHT = 12;

function formatClock(ts?: number): string {
  if (!ts) return "";
  const date = new Date(ts);
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

function clampPreviewTop(centerY: number, railHeight: number): number {
  const estimatedHeight = 56;
  const maxTop = Math.max(0, railHeight - estimatedHeight);
  return Math.max(0, Math.min(maxTop, centerY - estimatedHeight / 2));
}

export const TurnFisheyeRail = memo(function TurnFisheyeRail({
  turns,
  runId,
  scroll,
}: {
  turns: readonly Turn[];
  runId: string | null;
  scroll: ReturnType<typeof useConversationScroll>;
}) {
  useLocale();
  const railRef = useRef<HTMLElement>(null);
  const trackRef = useRef<HTMLDivElement>(null);
  const [activeTurnId, setActiveTurnId] = useState<string | null>(() => turns.at(-1)?.id ?? null);
  const [focusPos, setFocusPos] = useState<number | null>(null);
  const [hoveredIndex, setHoveredIndex] = useState<number | null>(null);
  const [previewTop, setPreviewTop] = useState(0);

  const measureActive = useCallback(() => {
    const vp = scroll.viewport.current;
    if (!vp || turns.length === 0) return;
    const vpRect = vp.getBoundingClientRect();
    const tops: number[] = [];
    const ids: string[] = [];
    for (const turn of turns) {
      const el = vp.querySelector<HTMLElement>(`[data-turn-id="${CSS.escape(turn.id)}"]`);
      if (!el) continue;
      tops.push(el.getBoundingClientRect().top - vpRect.top + vp.scrollTop);
      ids.push(turn.id);
    }
    const idx = pickActiveTurnIndex(tops, vp.scrollTop, vp.clientHeight, vp.scrollHeight);
    if (idx >= 0 && ids[idx]) {
      setActiveTurnId((prev) => (prev === ids[idx] ? prev : ids[idx]));
    }
  }, [scroll.viewport, turns]);

  useEffect(() => {
    const vp = scroll.viewport.current;
    const content = scroll.content.current;
    if (!vp) return;
    let rafId: number | null = null;
    const schedule = () => {
      if (rafId !== null) return;
      rafId = requestAnimationFrame(() => {
        rafId = null;
        measureActive();
      });
    };
    measureActive();
    vp.addEventListener("scroll", schedule, { passive: true });
    const observer = new ResizeObserver(schedule);
    observer.observe(vp);
    if (content) observer.observe(content);
    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      vp.removeEventListener("scroll", schedule);
      observer.disconnect();
    };
  }, [measureActive, scroll.viewport, scroll.content]);

  useEffect(() => {
    if (hoveredIndex !== null && hoveredIndex >= turns.length) {
      setHoveredIndex(null);
      setFocusPos(null);
    }
  }, [hoveredIndex, turns.length]);

  const jumpTo = useCallback(
    (turnId: string) => {
      const vp = scroll.viewport.current;
      if (!vp) return;
      scroll.pause();
      const el = vp.querySelector<HTMLElement>(`[data-turn-id="${CSS.escape(turnId)}"]`);
      if (!el) return;
      const vpRect = vp.getBoundingClientRect();
      const elRect = el.getBoundingClientRect();
      const targetTop = Math.max(0, vp.scrollTop + (elRect.top - vpRect.top) - 16);
      const reduced = document.documentElement.dataset.motion === "reduced";
      vp.scrollTo({ top: targetTop, behavior: reduced ? "auto" : "smooth" });
      setActiveTurnId(turnId);
    },
    [scroll],
  );

  if (turns.length === 0) return null;

  const hoveredTurn = hoveredIndex !== null ? turns[hoveredIndex] : undefined;

  return (
    <nav
      ref={railRef}
      className="agent-fisheye"
      aria-label={tr("agent.turnNav")}
      onPointerLeave={() => {
        setFocusPos(null);
        setHoveredIndex(null);
      }}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          setFocusPos(null);
          setHoveredIndex(null);
        }
      }}
    >
      <div
        ref={trackRef}
        className="agent-fisheye-track"
        onPointerMove={(event) => {
          const track = trackRef.current;
          const rail = railRef.current;
          if (!track || !rail) return;
          const trackRect = track.getBoundingClientRect();
          const railRect = rail.getBoundingClientRect();
          const padTop = Number.parseFloat(getComputedStyle(track).paddingTop) || 0;
          const rawPos = (event.clientY - trackRect.top + track.scrollTop - padTop) / ROW_HEIGHT - 0.5;
          const clampedPos = Math.max(0, Math.min(turns.length - 1, rawPos));
          setFocusPos(clampedPos);
          setHoveredIndex(Math.round(clampedPos));
          setPreviewTop(clampPreviewTop(event.clientY - railRect.top, railRect.height));
        }}
      >
        {turns.map((turn, index) => {
          const isActive = turn.id === activeTurnId;
          const status =
            runId === turn.id
              ? "running"
              : turn.lifecycle === "failed"
                ? "failed"
                : turn.lifecycle === "cancelled" || turn.lifecycle === "disconnected"
                  ? "interrupted"
                  : "done";
          const weight = fisheyeWeight(index, focusPos);
          return (
            <button
              key={turn.id}
              type="button"
              className="agent-fisheye-tick"
              data-active={isActive}
              data-status={status}
              aria-current={isActive ? "true" : undefined}
              aria-label={tr("agent.jumpToTurn", { index: index + 1 })}
              style={{ "--fish": weight } as CSSProperties}
              onFocus={(event) => {
                const rail = railRef.current;
                const btnRect = event.currentTarget.getBoundingClientRect();
                setFocusPos(index);
                setHoveredIndex(index);
                if (rail) {
                  const railRect = rail.getBoundingClientRect();
                  setPreviewTop(clampPreviewTop(btnRect.top + btnRect.height / 2 - railRect.top, railRect.height));
                }
              }}
              onClick={() => jumpTo(turn.id)}
            >
              <i aria-hidden="true" />
            </button>
          );
        })}
      </div>

      {hoveredTurn && hoveredIndex !== null && (
        <div
          className="agent-fisheye-preview glass-surface"
          style={{ top: `${previewTop}px` }}
          aria-hidden="true"
        >
          <div className="agent-fisheye-preview-head">
            <span className="mono">{tr("agent.turnIndex", { index: hoveredIndex + 1 })}</span>
            {hoveredTurn.createdAt ? <span className="mono">{formatClock(hoveredTurn.createdAt)}</span> : null}
          </div>
          <p>
            {turnSnippet(
              hoveredTurn.user,
              hoveredTurn.attachments?.length
                ? tr("agent.imageChat")
                : tr("agent.turnIndex", { index: hoveredIndex + 1 }),
            )}
          </p>
        </div>
      )}
    </nav>
  );
});
