import { Activity, Clock, Copy } from "lucide-react";
import { useKeymap, withHint } from "../../shortcuts/commands";
import { copyText, item, openMenu } from "./menuActions";
import { currentLocale, tr } from "../../i18n/index.ts";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { useProjectStore } from "../../store/projectStore";
import { useAgentStore } from "../Agent/agentStore";
import { actions, label } from "../Agent/receipt";
import { isTauriRuntime } from "../../services/bridge";
import { telemetryBus } from "../../store/telemetryBus";
import { studio, useStudio, openPanel, type ResourcePoint } from "../../store/studioLink";

const latest = create<{ point?: ResourcePoint; error?: string }>(() => ({}));
const mib = (n?: number) => (n == null ? "—" : (n / 1048576).toFixed(0) + " MiB");
const gib = (n?: number) => (n == null ? "—" : (n / 1073741824).toFixed(1) + " GiB");
const pct = (f?: number) => (f == null ? "—" : Math.round(f * 100) + "%");
export function usePerformanceMonitor() {
  const instance = useProjectStore((s) => s.activeProject?.instance_id);
  const history = useRef<ResourcePoint[]>([]);
  useStudio("request", (q) => {
    if (q === "performance") studio("samples", history.current);
  });
  useEffect(() => {
    history.current = [];
    latest.setState({ point: undefined, error: undefined });
    let active = true,
      busy = false,
      loads: number[] = [],
      events: string[] = [],
      last = telemetryBus.getLatest().xrun_count;
    const off = telemetryBus.subscribe((f) => {
      if (Number.isFinite(f.cpu_load)) loads.push(f.cpu_load);
    });
    const agent = useAgentStore.subscribe((s, previous) => {
      const task = s.run ?? previous.run;
      if (!task) return;
      const t = s.sessions.find((a) => a.id === task.sessionId)?.turns.find((a) => a.id === task.id);
      const old = previous.sessions.find((a) => a.id === task.sessionId)?.turns.find((a) => a.id === task.id);
      if (!t || t.trace === old?.trace) return;
      for (const item of t.trace) {
        if (item === old?.trace.find((a) => a.callId === item.callId)) continue;
        if (item.state === "running" && item.summary) events.push(item.summary.slice(0, 96));
        for (const a of actions(item)) {
          if (a.resources || a.error || /render_and_analyze|listen|source|vst3/.test(a.tool))
            events.push(
              label(a.tool) +
                " " +
                (a.audit?.entities?.[0]?.trackName ?? "") +
                (a.error ? " · " + a.error.slice(0, 120) : ""),
            );
        }
      }
    });
    const sample = async () => {
      if (busy) return;
      busy = true;
      try {
        let reading: Partial<ResourcePoint> = {},
          error: string | undefined;
        if (isTauriRuntime()) {
          try {
            reading = await invoke("studio_performance");
          } catch (e) {
            error = String(e);
          }
        } else error = tr("performance.browser");
        if (!active) return;
        const telemetry = telemetryBus.getLatest();
        const xruns = telemetry.xrun_count;
        const sorted = loads.sort((a, b) => a - b);
        const point: ResourcePoint = {
          ...reading,
          error,
          time: Date.now(),
          dsp: sorted.length ? sorted.reduce((x, y) => x + y, 0) / sorted.length : telemetry.cpu_load,
          peak: sorted.at(-1) ?? telemetry.cpu_load,
          p99: sorted[Math.max(0, Math.ceil(sorted.length * 0.99) - 1)] ?? telemetry.cpu_load,
          xruns,
          delta: Math.max(0, xruns - last),
          frames: useProjectStore.getState().daemonStatus.buffer_frames,
          incidents: [...new Set(events)],
        };
        loads = [];
        events = [];
        last = xruns;
        latest.setState({ point, error });
        if (history.current.length)
          history.current[history.current.length - 1] = {
            ...history.current[history.current.length - 1],
            workers: undefined,
          };
        history.current.push(point);
        if (history.current.length > 14400) history.current.shift();
        studio("samples", [point]);
      } finally {
        busy = false;
      }
    };
    void sample();
    const timer = setInterval(() => void sample(), 1000);
    return () => {
      active = false;
      off();
      agent();
      clearInterval(timer);
    };
  }, [instance]);
}
export function ResourceMeter() {
  const keymap = useKeymap();
  const p = latest((s) => s.point);
  return (
    <button
      className={
        "ux-meter" +
        (p && (p.delta || p.peak >= 1 || (p.available != null && p.available < 2 * 1073741824))
          ? " ux-warning"
          : "")
      }
      onContextMenu={event => {
        const metrics = event.currentTarget.innerText;
        openMenu(event, [
        [item(Activity, tr("dock.performance"), () => openPanel("performance"), { command: "workspace.performance" })],
        [item(Copy, tr("context.copyInfo"), () => copyText(metrics))],
        ]);
      }}
      onClick={() => openPanel("performance")}
      title={withHint(keymap, "workspace.performance", tr("performance.hint"))}
    >
      <span>CPU <span>{pct(p?.cpu)}</span></span>
      <span>RAM <span>{pct(p?.total && p.available != null ? 1 - p.available / p.total : undefined)}</span></span>
      <span>DSP <span>{pct(p?.peak)}</span></span>
      <span>{tr("performance.xruns")}<span>+{p?.delta ?? 0}</span></span>
    </button>
  );
}

export function PerformancePanel() {
  const instance = useProjectStore((s) => s.activeProject?.instance_id);
  const sampleRate = useProjectStore((s) => s.daemonStatus.sample_rate);
  const pdc = useProjectStore((s) => s.pdcSamples);
  const [history, set] = useState<ResourcePoint[]>([]);
  const [seconds, windowSize] = useState(60);
  const [at, hover] = useState<number>();
  useStudio("samples", (points) =>
    set((prev) =>
      points.length === 1 && prev.at(-1)?.time !== points[0].time
        ? [...prev.slice(-14399), ...points]
        : points.length === 1 && prev.length
          ? prev
          : points,
    ),
  );
  useEffect(() => {
    set([]);
    studio("request", "performance");
  }, [instance]);
  const now = history.at(-1);
  const issues = now?.error ?? (now?.partial ? tr("performance.incomplete") : undefined);
  if (!now) return <p>{tr("performance.waiting")}</p>;
  const list = seconds ? history.filter((p) => p.time >= now.time - 1000 * seconds) : history;
  const selected = at == null ? now : list[Math.min(list.length - 1, Math.floor(at * list.length))];
  const x = (i: number) => (i * 1000) / Math.max(list.length - 1, 1);
  const ram = (p: ResourcePoint) => (p.total && p.available != null ? 1 - p.available / p.total : undefined);
  const budget = selected.frames && sampleRate ? (1000 * selected.frames) / sampleRate : undefined;
  const lines: [string, string, (p: ResourcePoint) => number | undefined][] = [
    ["CPU", "#65aedc", (p) => p.cpu],
    [tr("performance.memory"), "#d6a36c", ram],
    [tr("performance.peak"), "#63d3b1", (p) => p.peak],
  ];
  return (
    <div className="ux-perf" onContextMenu={event => openMenu(event, [
      [60, 300, 0].map(n => item(Clock, n ? n / 60 + tr("performance.minutes") : tr("performance.project"),
        () => windowSize(n), { checked: seconds === n })),
      [item(Copy, tr("context.copyInfo"), () => copyText(lines.map(([name, , get]) => name + " " + pct(get(selected))).join("\n")))],
    ])}>
      <div className="ux-line">
        <strong>{tr("dock.performance")}</strong>
        {[60, 300, 0].map((n) => (
          <button data-on={seconds === n} key={n} onClick={() => windowSize(n)}>
            {n ? n / 60 + tr("performance.minutes") : tr("performance.project")}
          </button>
        ))}
        <span>{new Date(selected.time).toLocaleTimeString(currentLocale())}</span>
      </div>
      <div className="ux-line">
        {lines.map(([title, color, get]) => (
          <b key={title} style={{ color }}>
            {title} {pct(get(selected))}
          </b>
        ))}
        　{tr("performance.stats", { average: pct(selected.dsp), percentile: pct(selected.p99), delta: selected.delta, total: selected.xruns })}
      </div>
      <svg
        viewBox="0 0 1000 160"
        preserveAspectRatio="none"
        aria-label={tr("performance.chart")}
        onMouseMove={(e) => {
          const b = e.currentTarget.getBoundingClientRect();
          hover(Math.max(0, (e.clientX - b.left) / b.width));
        }}
        onMouseLeave={() => hover(undefined)}
      >
        <line x1="0" x2="1000" y1="58" y2="58" stroke="currentColor" opacity=".4" strokeDasharray="3 3" />
        {lines.map(([key, color, get]) => (
          <polyline
            key={key}
            stroke={color}
            fill="none"
            vectorEffect="non-scaling-stroke"
            strokeWidth="1.5"
            points={list
              .flatMap((p, i) => {
                const y = get(p);
                return y == null ? [] : [x(i) + "," + (158 - y * 100)];
              })
              .join(" ")}
          />
        ))}
        {list.map((p, i) =>
          p.delta || p.incidents?.length ? (
            <line
              key={p.time}
              x1={x(i)}
              x2={x(i)}
              y1="0"
              y2="160"
              stroke={p.delta ? "#ee6354" : "currentColor"}
              opacity={p.delta ? 0.9 : 0.2}
            />
          ) : null,
        )}
        {at != null && <line x1={at * 1000} x2={at * 1000} y1="0" y2="160" stroke="currentColor" />}
      </svg>
      <small>{tr("performance.chartHint")}</small>
      <p>
        {tr("performance.block", { frames: selected.frames ?? "—", rate: sampleRate, pdc: pdc ?? "—", budget: budget?.toFixed(2) ?? "—" })}{" "}
        {tr("performance.capacity", { free: gib(selected.available), total: gib(selected.total), committed: gib(selected.committed) })}{" "}
        {tr("performance.group", { limit: gib(selected.limit), privateBytes: gib(selected.privateBytes), io: mib(selected.diskBps) })}
      </p>
      {issues && <p className="ux-warning">{issues}</p>}
      <div className="ux-perf-columns">
        <div>
          <b>{tr("performance.events")}</b>
          {list
            .filter((p) => p.delta || p.incidents?.length || p.peak >= 1)
            .reverse()
            .slice(0, 150)
            .map((p) => (
              <div key={p.time}>
                <small>{new Date(p.time).toLocaleTimeString(currentLocale())}</small>　
                {p.delta > 0 && <span className="ux-warning">{tr("performance.delta", { total: p.delta })}</span>}{tr("performance.peakValue", { peak: pct(p.peak) })}{" "}
                {p.incidents?.join(" · ")}
              </div>
            ))}
        </div>
        <div>
          <b>{tr("performance.private")}</b>
          {now.workers?.map((w) => (
            <div key={w.pid}>
              {w.name} · {w.pid}　{mib(w.bytes)}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
