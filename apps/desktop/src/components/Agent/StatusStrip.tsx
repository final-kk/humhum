import { turnStatus } from "./turnStatus.ts";
import { formatCosts } from "../../i18n/format.ts";
import { tr, useLocale } from "../../i18n/index.ts";
import {costs} from "../../../agent/runtime/telemetry/cost";
import { invoke } from "@tauri-apps/api/core";
import { ArrowUpRight, Check, CircleAlert, Hourglass, Pause } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { inspectStep } from "../../store/studioLink";
import { useAgentStore, type Turn } from "./agentStore";
import { metrics } from "./receipt";
import { MetricRow } from "../Studio/InspectorLayout";

function duration(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  return [Math.floor(s / 60), s % 60].map((n) => String(n).padStart(2, "0")).join(":");
}

export function StatusStrip() {
  const turn = useAgentStore((s) => s.sessions.find((v) => v.id === s.activeId)?.turns.at(-1));
  const active = useAgentStore((s) => s.run?.id === turn?.id);
  return turn ? <TurnStatus key={turn.id} turn={turn} active={active} /> : null;
}

function TurnStatus({ turn, active }: { turn: Turn; active: boolean }) {
  const locale = useLocale();
  const count = useMemo(() => new Intl.NumberFormat(locale, { notation: "compact", maximumFractionDigits: 1 }), [locale]);
  const [now, setNow] = useState(Date.now);
  const [dismissed, dismiss] = useState(false);
  const [pausing, setPausing] = useState(false);
  const [pauseError, setPauseError] = useState("");
  async function pause() {
    setPausing(true);
    setPauseError("");
    try {
      await invoke("agent_pause", { runId: turn.id });
    } catch (error) {
      setPauseError(String(error));
      setPausing(false);
    }
  }
  useEffect(() => {
    if (!active) return;
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, [active]);
  const m = useMemo(() => metrics(turn), [turn.usage, turn.steps]);
  const rate = m.rate == null ? "—" : m.rate.toFixed(1) + "%";
  const last = turn.attempts
    ?.slice()
    .reverse()
    .find((a) => a.status === "complete");
  const streamMs =
    last?.firstVisibleMs != null && last.lastProgressAt != null
      ? last.lastProgressAt - last.startedAt - last.firstVisibleMs
      : 0;
  const speed =
    last?.outputTokens && streamMs > 0
      ? ((1000 * last.outputTokens) / streamMs).toFixed(1) + " token/s"
      : "—";
  const running = active && turn.trace.filter((t) => t.state === "running");
  const status = active
    ? turnStatus(turn.status) || tr("status.running")
    : turn.lifecycle === "done"
      ? tr("status.complete")
      : turn.lifecycle === "failed"
        ? tr("agent.failed")
        : turn.lifecycle === "cancelled"
          ? tr("common.cancelled")
          : tr("status.interrupted");
  const end = turn.completedAt ?? (active ? now : undefined);
  return (
    <div
      className="agent-status-strip"
      onMouseLeave={() => dismiss(false)}
      onBlur={() => dismiss(false)}
      onKeyDown={(e) => {
        if (e.key === "Escape") dismiss(true);
      }}
    >
      <button
        className="agent-status-open"
        data-active={active}
        aria-label={tr("status.view") + status}
        aria-describedby={dismissed ? undefined : "agent-status-info"}
        onClick={() => {
          dismiss(true);
          inspectStep({ turn: turn.id });
        }}
      >
        {active ? <i /> : turn.lifecycle === "done" ? <Check size={13} /> : <CircleAlert size={13} />}
        <span className="agent-state-name">{status}</span>
        <span>{end == null ? "—" : duration(end - turn.createdAt)}</span>
        <span className="agent-state-steps">{tr("status.steps", { count: turn.steps?.length ?? 0 })}</span>
        <span className="agent-state-context">
          <i style={{ "--usage": Math.min(100, m.percent ?? 0) + "%" } as React.CSSProperties} />
          {m.percent == null ? "—" : Math.round(m.percent) + "%"}
        </span>
        <span className="agent-state-cache">{tr("inspector.cached", { tokens: rate })}</span>
        <ArrowUpRight size={13} />
      </button>
      {active && (
        <button
          type="button"
          className="agent-status-pause"
          disabled={pausing}
          onClick={pause}
          title={tr(pausing ? "status.wait" : "status.pause")}
          aria-label={tr(pausing ? "status.wait" : "status.pause")}
        >
          {pausing ? <Hourglass size={13} /> : <Pause size={13} />}
        </button>
      )}
      {pauseError && <span role="alert">{pauseError}</span>}
      {!dismissed && (
        <div id="agent-status-info" role="tooltip">
          <MetricRow label={turn.model?.split("/").at(-1) || tr("models.model")}>
            {[turn.effort === "persistent" ? tr("agent.persistent") : turn.effort, turn.steps?.at(-1)?.harnessMode && (turn.steps.at(-1)?.harnessMode === "tools" ? "Tools" : "Script")]
              .filter(Boolean)
              .join(" · ")}
          </MetricRow>
          <MetricRow label={m.measured ? tr("inspector.measured") : tr("inspector.estimate")}>
            {count.format(m.context)} / {m.budget ? count.format(m.budget) : "—"}
          </MetricRow>
          {!!turn.services?.length && <MetricRow label={tr("status.estimate")}>{formatCosts(costs(turn.services))}</MetricRow>}
          <MetricRow label={tr("status.io")}>
            {count.format(m.input)} / {count.format(m.output)}
          </MetricRow>
          <MetricRow label={tr("status.cached")}>
            {count.format(m.cached)} · {rate}
          </MetricRow>
          <MetricRow label={tr("status.speed")}>{speed}</MetricRow>
          <MetricRow label={tr("status.latency")}>
            {last?.firstVisibleMs == null ? "—" : last.firstVisibleMs + " ms"} /{" "}
            {tr("inspector.count", { total: turn.attempts?.filter((a) => a.attempt > 1).length ?? 0 })}
          </MetricRow>
          {running &&
            running.map((t) => (
              <MetricRow label={t.summary ?? t.name} key={t.callId}>
                {t.startedAt ? duration(now - t.startedAt) : tr("status.running")}
              </MetricRow>
            ))}
        </div>
      )}
    </div>
  );
}
