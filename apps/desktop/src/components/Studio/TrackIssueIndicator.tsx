import { tr } from "../../i18n/index.ts";
import { useId, useState } from "react";
import { createPortal } from "react-dom";
import { CircleAlert, Copy, Loader2, Moon } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { useProjectStore } from "../../store/projectStore";
import type { TrackId, TrackIssue } from "../../types/schema";

const EMPTY_ISSUES: TrackIssue[] = [];

type IndicatorTone = "danger" | "loading" | "dormant";

function resolveTone(issues: TrackIssue[]): IndicatorTone {
  if (issues.some((i) => i.code !== "vst3_loading" && i.code !== "vst3_dormant")) {
    return "danger";
  }
  if (issues.some((i) => i.code === "vst3_loading")) {
    return "loading";
  }
  return "dormant";
}

export function TrackIssueIndicator({ trackId }: { trackId: TrackId | null }) {
  const key = trackId ?? "__master__";
  const issues = useProjectStore((s) => s.trackIssuesByTrackId[key] ?? EMPTY_ISSUES);
  const id = useId();
  const [anchor, setAnchor] = useState<DOMRect>();
  if (issues.length === 0) return null;
  const tone = resolveTone(issues);
  const ariaLabel =
    tone === "danger"
      ? tr("routing.issues", { count: issues.length })
      : tone === "loading"
        ? tr("routing.loading")
        : tr("routing.sleeping");
  const show = (target: HTMLElement) => setAnchor(target.getBoundingClientRect());
  const hide = () => setAnchor(undefined);
  const above = anchor && anchor.top > window.innerHeight / 2;

  return (
    <span
      className="track-issue-indicator"
      data-tone={tone}
      role="img"
      aria-label={ariaLabel}
      aria-describedby={anchor ? id : undefined}
      tabIndex={0}
      onContextMenu={event => {
        hide();
        openMenu(event, [[item(Copy, tr("context.copyInfo"),
          () => copyText(issues.map(issue => issue.label + " · " + issue.message).join("\n")))]]);
      }}
      onMouseEnter={(event) => show(event.currentTarget)}
      onMouseLeave={hide}
      onFocus={(event) => show(event.currentTarget)}
      onBlur={hide}
      onKeyDown={(event) => {
        if (event.key === "Escape" && anchor) {
          event.stopPropagation();
          hide();
        }
      }}
    >
      {tone === "danger" ? (
        <CircleAlert size={14} aria-hidden />
      ) : tone === "loading" ? (
        <Loader2 size={13} className="hh-spin" aria-hidden />
      ) : (
        <Moon size={13} aria-hidden />
      )}
      {anchor &&
        createPortal(
          <div
            className="track-issue-tooltip"
            data-tone={tone}
            id={id}
            role="tooltip"
            style={{
              left: Math.max(8, Math.min(anchor.left, window.innerWidth - 344)),
              top: above ? undefined : anchor.bottom + 6,
              bottom: above ? window.innerHeight - anchor.top + 6 : undefined,
            }}
          >
            {issues.map((issue) => (
              <div key={JSON.stringify([issue.code, issue.label, issue.message])}>
                <strong>{issue.label}</strong>
                <div>{issue.message}</div>
              </div>
            ))}
          </div>,
          document.body
        )}
    </span>
  );
}
