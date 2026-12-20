import { currentLocale, tr } from "../../i18n/index.ts";
import { ChevronRight, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { MonitorPath } from "../../types/schema";

const label: Record<MonitorPath["stages"][number]["kind"], string> = {
  get audio_input() { return tr("monitor.input"); },
  get instrument() { return tr("monitor.native"); },
  get vst3_instrument() { return tr("monitor.vstInstrument"); },
  get vst3_effect() { return tr("monitor.vstEffect"); },
  get equalizer() { return tr("common.eq"); },
  get compressor() { return tr("monitor.compressor"); },
  get limiter() { return tr("monitor.limiter"); },
  get gain() { return tr("mixer.gain"); },
  get fader() { return tr("monitor.fader"); },
  get send() { return tr("monitor.send"); },
  get reverb() { return tr("common.reverb"); },
  get delay_compensation() { return tr("monitor.delay"); },
  get plugin_aux_output() { return tr("monitor.aux"); },
  get bus() { return tr("monitor.merge"); },
  get master() { return tr("common.master"); },
};

export function MonitorPathDetails({ trackId }: { trackId: string }) {
  const revision = useProjectStore((s) => s.revision);
  const monitored = useProjectStore((s) => s.recording.monitored_track_ids?.includes(trackId) ?? false);
  const [open, setOpen] = useState(false);
  const [path, setPath] = useState<{ trackId: string; data: MonitorPath }>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

  const fetchPath = useCallback(async () => {
    setLoading(true);
    try {
      const value = await bridge.getMonitorPath(trackId);
      setPath({ trackId, data: value });
      setError("");
    } catch (reason) {
      setError(String(reason));
    } finally {
      setLoading(false);
    }
  }, [trackId]);

  useEffect(() => {
    if (!open) return;
    let current = true;
    let timer: ReturnType<typeof setTimeout>;
    async function refresh() {
      try {
        const value = await bridge.getMonitorPath(trackId);
        if (current) {
          setPath({ trackId, data: value });
          setError("");
        }
      } catch (reason) {
        if (current) setError(String(reason));
      }
      if (current && monitored) timer = setTimeout(refresh, 1000);
    }
    void refresh();
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [open, trackId, revision, monitored]);

  const currentPath = path?.trackId === trackId ? path.data : undefined;
  const ms = currentPath?.sample_rate
    ? ((currentPath.graph_latency_samples / currentPath.sample_rate) * 1000).toFixed(1)
    : "0.0";

  return (
    <details className="studio-disclosure" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="studio-disclosure-head">
        <span className="studio-disclosure-title">
          <ChevronRight size={13} className="studio-disclosure-chev" />
          <span>{tr("monitor.view")}</span>
        </span>
        {currentPath && (
          <span className="badge mono">
            {currentPath.graph_latency_samples} smp ({ms} ms)
          </span>
        )}
      </summary>
      <div className="studio-disclosure-body">
        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {error}
          </div>
        )}
        {!currentPath && !error && (
          <div className="ui-fs-xs ui-text-3">{tr("monitor.loading")}</div>
        )}
        {currentPath &&
          (currentPath.input_available ? (
            <>
              <div className="studio-row-between-wrap">
                <div className="mono ui-fs-2xs ui-text-1">
                  {tr("monitor.latency", { samples: currentPath.graph_latency_samples, ms, rate: currentPath.sample_rate.toLocaleString(currentLocale()) })}
                </div>
                <div className="studio-inline-tight">
                  {!currentPath.track_audible && <span className="badge badge-warn">{tr("monitor.muted")}</span>}
                  {!monitored && (
                    <button
                      type="button"
                      className="icon-btn xs"
                      title={tr("monitor.refresh")}
                      disabled={loading}
                      onClick={() => void fetchPath()}
                    >
                      <RefreshCw size={11} className={loading ? "vocal-spin" : undefined} />
                    </button>
                  )}
                </div>
              </div>
              <ul className="monitor-stage-list">
                {currentPath.stages.map((stage) => {
                  const stats = stage.plugin_stats;
                  const hasTimingWarn = stats && (stats.missed_blocks > 0 || stats.late_blocks > 0);
                  const hasFault = stats && stats.worker_faults > 0;
                  return (
                    <li key={stage.node_id} className="monitor-stage-item">
                      <span>
                        {stage.name && `${stage.name} · `}
                        {label[stage.kind]}
                        {stage.kind === "delay_compensation" && tr("monitor.samples", { count: stage.latency_samples })}
                        {stage.cue_output_pair !== undefined && tr("monitor.cue", { pair: stage.cue_output_pair })}
                        {stage.inputs?.some((edge) => edge.input_bus > 0) && tr("monitor.sidechain")}
                      </span>
                      {stats && (
                        <>
                          <span className="mono ui-text-3">
                            {tr("monitor.reported", { samples: stats.reported_latency_samples })}
                          </span>
                          {hasTimingWarn && (
                            <span className="badge badge-warn mono">
                              {tr("monitor.missed", { missing: stats.missed_blocks, late: stats.late_blocks })}
                            </span>
                          )}
                          {hasFault && <span className="badge badge-danger mono">{tr("monitor.faults", { total: stats.worker_faults })}</span>}
                        </>
                      )}
                    </li>
                  );
                })}
              </ul>
            </>
          ) : (
            <div className="ui-fs-xs ui-text-3">
              {tr("monitor.empty")}
            </div>
          ))}
      </div>
    </details>
  );
}
