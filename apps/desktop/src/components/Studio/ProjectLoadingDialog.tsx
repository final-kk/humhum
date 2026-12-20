import { tr, type MessageKey } from "../../i18n/index.ts";
import { useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useProjectLoadProgress } from "../../store/projectStore";
import type { DaemonStatus, ProjectLoadStage } from "../../types/schema";

const stages: Record<ProjectLoadStage["type"], [number, MessageKey]> = {
  reading_project: [1, "loading.read"],
  restoring_history: [1, "loading.history"],
  waiting_for_engine: [2, "loading.wait"],
  preparing_plugins: [2, "loading.plugins"],
  compiling_playback: [3, "loading.compile"],
  preparing_media: [4, "loading.media"],
  activating_project: [5, "loading.switch"],
};

type LoadingProps = { filePath: string; startedAt: number } | { startup: DaemonStatus };

export function ProjectLoadingDialog(props: LoadingProps) {
  const startup = "startup" in props ? props.startup : undefined;
  const filePath = "filePath" in props ? props.filePath : undefined;
  const startedAt = "startedAt" in props ? props.startedAt : undefined;
  const panelRef = useRef<HTMLDivElement>(null);
  const title = useId();
  const [elapsed, setElapsed] = useState(0);
  const switchStage = useProjectLoadProgress((s) => s.progress?.stage);
  const stage = startup ? startup.startup?.progress.stage : switchStage;
  const stageType = stage?.type ?? (startup?.connected ? "activating_project" : undefined);
  const [step, stageKey] = stageType ? stages[stageType] : startup ? [0, "loading.engine"] as const : stages.reading_project;
  const label = tr(startup && stageType === "activating_project" ? "loading.activate" : stageKey);
  const project = startup?.startup?.project ?? (filePath?.split(/[\\/]/).filter(Boolean).at(-1) ?? filePath);
  const elapsedSeconds = startup?.elapsed_seconds ?? elapsed;
  const work = stage && "total" in stage && stage.total > 0 ? stage : undefined;
  const percent = work ? Math.max(0, Math.min(100, (work.completed / work.total) * 100)) : undefined;

  useEffect(() => {
    panelRef.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    if (startedAt === undefined) return;
    const tick = () => setElapsed(Math.floor((performance.now() - startedAt) / 1000));
    tick();
    const timer = window.setInterval(tick, 1000);
    return () => window.clearInterval(timer);
  }, [startedAt]);

  return createPortal(
    <div className="project-loading-backdrop">
      <div
        ref={panelRef}
        tabIndex={-1}
        className="project-loading-dialog glass-surface"
        role="dialog"
        aria-modal="true"
        aria-labelledby={title}
        onKeyDown={(event) => {
          if (event.key === "Tab" || event.key === "Escape") event.preventDefault();
          event.stopPropagation();
        }}
      >
        <h2 id={title}>{startup ? tr("loading.start") : tr("loading.open")}</h2>
        {project && (
          <p className="project-loading-name" title={filePath ?? project}>
            {project}
          </p>
        )}
        <div className="project-loading-meta" aria-live="polite">
          <strong>{label}</strong>
          {step > 0 && <span className="mono">{tr("loading.step", { step })}</span>}
        </div>
        <div
          className="project-loading-track"
          role="progressbar"
          aria-label={label}
          aria-valuemin={0}
          aria-valuemax={work?.total ?? 100}
          aria-valuenow={work ? work.completed : undefined}
        >
          <div
            className={`project-loading-fill ${percent === undefined ? "indeterminate" : ""}`}
            style={percent === undefined ? undefined : { width: `${percent}%` }}
          />
        </div>
        <div className="project-loading-meta project-loading-detail">
          {work && (
            <span className="mono">
              {tr("loading.work", { completed: work.completed, total: work.total, unit: work.type === "restoring_history" ? tr("loading.revisions") : tr("loading.pluginUnits") })}
            </span>
          )}
          <span className="mono">{tr("loading.elapsed", { seconds: elapsedSeconds })}</span>
        </div>
        {elapsedSeconds >= 15 && (
          <div className="studio-notice studio-mt-3" data-tone="info">
            {tr("loading.waitHint")}
          </div>
        )}
      </div>
    </div>,
    document.body
  );
}
