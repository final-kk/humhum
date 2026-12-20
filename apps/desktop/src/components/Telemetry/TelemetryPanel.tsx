import { tr } from "../../i18n/index.ts";
import { useKeymap, withHint } from "../../shortcuts/commands";
import { AlertTriangle, AudioWaveform, Copy, SlidersHorizontal, Sparkles } from "lucide-react";
import { copyText, item as action, openMenu } from "../Studio/menuActions";
import { useEffect, useRef } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import type { MaskingHotspot } from "../../types/schema";
import { useAgentStore } from "../Agent/agentStore";

function LiveMeters() {
  const spectrum = useRef<SVGPathElement>(null);
  const scope = useRef<SVGPolylineElement>(null);
  const corr = useRef<HTMLSpanElement>(null);
  const momentary = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    return telemetryBus.subscribe((frame) => {
      const height = 104;
      const bars = frame.fft_bands_db.map((db, index) => {
        const x = index * 5;
        const value = ((Math.max(-90, Math.min(0, db)) + 90) / 90) * height;
        return `M${x} ${height}v-${value.toFixed(2)}h4v${value.toFixed(2)}z`;
      });
      spectrum.current?.setAttribute("d", bars.join(""));
      const stereo = frame.stereo_scope_lr ?? [];
      const points: string[] = [];
      for (let i = 0; i + 1 < stereo.length; i += 2) {
        const l = stereo[i];
        const r = stereo[i + 1];
        points.push(`${(52 + (l - r) * 25).toFixed(1)},${(52 - (l + r) * 25).toFixed(1)}`);
      }
      scope.current?.setAttribute("points", points.join(" "));
      if (corr.current) corr.current.textContent = frame.stereo_correlation.toFixed(2);
      if (momentary.current) momentary.current.textContent = `${frame.master_lufs_m.toFixed(1)} LUFS`;
    });
  }, []);

  return (
    <div className="tel-live-grid">
      <div className="tel-meter-col">
        <div className="tel-meter-head">
          <strong className="tel-section-title">{tr("telemetry.spectrum")}</strong>
          <span ref={momentary} className="mono ui-text-accent ui-fw-semi">
            −70.0 LUFS
          </span>
        </div>
        <svg viewBox="0 0 320 104" role="img" aria-label={tr("telemetry.bands")} className="tel-meter-canvas">
          {[14, 28, 56, 84].map((y) => (
            <line key={y} x1="0" x2="320" y1={y} y2={y} stroke="var(--grid-beat)" />
          ))}
          <path ref={spectrum} fill="var(--accent)" />
        </svg>
        <div className="mono ui-row-between ui-fs-2xs ui-text-3">
          <span>20 Hz</span>
          <span>100 Hz</span>
          <span>500 Hz</span>
          <span>2 kHz</span>
          <span>20 kHz</span>
        </div>
      </div>

      <div className="tel-meter-col">
        <div className="tel-meter-head">
          <strong className="tel-section-title">{tr("telemetry.stereo")}</strong>
          <span ref={corr} className="mono tel-corr-val">
            1.00
          </span>
        </div>
        <svg viewBox="0 0 104 104" role="img" aria-label={tr("telemetry.scope")} className="tel-meter-canvas">
          <circle cx="52" cy="52" r="46" stroke="var(--grid-bar)" fill="none" />
          <line x1="52" x2="52" y1="4" y2="100" stroke="var(--grid-beat)" />
          <line x1="4" x2="100" y1="52" y2="52" stroke="var(--grid-beat)" />
          <polyline ref={scope} fill="none" stroke="var(--secondary)" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
        </svg>
      </div>
    </div>
  );
}

export function TelemetryPanel() {
  const keymap = useKeymap();
  const project = useProjectStore(
    useShallow((s) => ({
      latestBounce: s.latestBounce,
      isRendering: s.isRendering,
      lastRenderMs: s.lastRenderMs,
      renderAndAnalyze: s.renderAndAnalyze,
      selectTrack: s.selectTrack,
      openBottomTab: s.openBottomTab,
    }))
  );
  const setFocus = useAgentStore((state) => state.setFocus);
  const bounce = project.latestBounce;

  function focus(hotspot: MaskingHotspot) {
    setFocus({
      kind: "masking",
      id: `${hotspot.track_a_id}:${hotspot.track_b_id}:${hotspot.freq_low_hz}`,
      label: `${hotspot.track_a_name} × ${hotspot.track_b_name}`,
      track_id: hotspot.track_b_id,
      details: { ...hotspot },
    });
  }

  const analyze = () => action(AudioWaveform, tr(bounce ? "telemetry.analyze" : "telemetry.startAnalysis"),
    () => project.renderAndAnalyze(), { disabled: project.isRendering });

  function openMixer(id: string) {
    project.selectTrack(id);
    project.openBottomTab("mixer");
  }

  function ask(hotspot: MaskingHotspot) {
    focus(hotspot);
    window.dispatchEvent(new Event("humhum:agent-focus"));
  }

  return (
    <div className="tel-layout" onContextMenu={event => openMenu(event, [[analyze()]])}>
      <section className="tel-panel">
        <LiveMeters />

        <div className="tel-divider-head">
          <strong className="tel-heading">
            <AudioWaveform size={14} className="ui-text-accent" />
            <span>{tr("telemetry.loudness")}</span>
          </strong>
          <button
            type="button"
            className="pill-btn active tel-action-btn"
            onClick={() => void project.renderAndAnalyze()}
            disabled={project.isRendering}
          >
            {project.isRendering ? tr("telemetry.analyzing") : bounce ? tr("telemetry.analyze") : tr("telemetry.startAnalysis")}
          </button>
        </div>

        {bounce ? (
          <>
            <div className="tel-metric-grid">
              {[
                { name: tr("telemetry.integrated"), value: `${bounce.integrated_lufs.toFixed(1)} LUFS`, toneClass: "ui-text-accent" },
                { name: tr("telemetry.peak"), value: `${bounce.true_peak_dbtp.toFixed(1)} dBTP`, toneClass: "ui-text-warn" },
                { name: tr("telemetry.range"), value: `${bounce.dynamic_range_lu.toFixed(1)} LU`, toneClass: "tel-text-sec" },
                { name: tr("telemetry.correlation"), value: bounce.stereo_correlation?.toFixed(3) ?? tr("telemetry.invalid"), toneClass: "ui-text-1" },
                { name: tr("telemetry.duration"), value: `${project.lastRenderMs ?? 0} ms`, toneClass: "ui-text-1" },
              ].map((item) => (
                <div key={item.name} className="tel-metric-card"
                    onContextMenu={event => openMenu(event, [
                      [action(Copy, tr("context.copyValue"), () => copyText(item.value))],
                      [analyze()],
                    ])}>
                  <div className="ui-fs-2xs ui-text-3">{item.name}</div>
                  <div className={`mono ui-fw-bold ${item.toneClass}`}>{item.value}</div>
                </div>
              ))}
            </div>

            {!!bounce.skipped_plugins?.length && <p>{tr("telemetry.skipped", { plugins: bounce.skipped_plugins.join(tr("common.listSeparator")) })}</p>}
            {bounce.track_metrics.length > 0 && (
              <div className="tel-track-list">
                {bounce.track_metrics.map((item) => (
                  <div key={item.track_id} className="tel-track-row"
                      onContextMenu={event => openMenu(event, [
                      [action(SlidersHorizontal, tr("context.openMixer"), () => openMixer(item.track_id), { command: "workspace.mixer" })],
                        [action(Copy, tr("context.copyValue"), () => copyText(item.integrated_lufs.toFixed(1) + " LUFS"))],
                      ])}>
                    <span>{item.track_name}</span>
                    <span className="mono ui-text-2">{item.integrated_lufs.toFixed(1)} LUFS</span>
                  </div>
                ))}
              </div>
            )}
          </>
        ) : (
          <div className="studio-empty">{tr("telemetry.analyzeHint")}</div>
        )}
      </section>

      <section className="tel-panel">
        <div className="ui-row-between">
          <strong className="tel-heading ui-fs-md ui-text-warn">
            <AlertTriangle size={14} />
            <span>{tr("telemetry.masking")}</span>
          </strong>
          {bounce && <span className="badge badge-warn">{tr("telemetry.conflicts", { count: bounce.masking_hotspots.length })}</span>}
        </div>

        {!bounce ? (
          <div className="studio-empty">{tr("telemetry.autoDetect")}</div>
        ) : !bounce.masking_hotspots.length ? (
          <div className="studio-empty">{tr("telemetry.clear")}</div>
        ) : (
          <div className="ui-col ui-scroll-y">
            {bounce.masking_hotspots.map((item, index) => (
              <div key={index} className="tel-hotspot-card"
                onContextMenu={event => openMenu(event, [
                  [
                    action(SlidersHorizontal, item.track_a_name, () => { focus(item); openMixer(item.track_a_id); }),
                    action(SlidersHorizontal, item.track_b_name, () => { focus(item); openMixer(item.track_b_id); }),
                  ],
                  [
                    action(Sparkles, tr("telemetry.ask"), () => ask(item)),
                    action(Copy, tr("context.copySummary"), () => copyText(item.suggestion)),
                  ],
                ])}>
                <div className="ui-row-between ui-fw-semi ui-fs-sm">
                  <button type="button" className="ui-fw-bold ui-text-1" onClick={() => focus(item)}>
                    {item.track_a_name} × {item.track_b_name}
                  </button>
                  <span className="mono ui-text-warn">
                    {Math.round(item.freq_low_hz)}–{Math.round(item.freq_high_hz)} Hz
                  </span>
                </div>
                <div className="tel-hotspot-desc">{item.suggestion}</div>
                <div className="ui-row-end">
                  <button
                    type="button"
                    className="pill-btn tel-action-btn"
                    title={withHint(keymap, "workspace.mixer", tr("telemetry.mixer"))}
                    onClick={() => { focus(item); openMixer(item.track_b_id); }}
                  >
                    {tr("telemetry.mixer")}
                  </button>
                  <button
                    type="button"
                    className="pill-btn active-ai tel-action-btn"
                    onClick={() => ask(item)}
                  >
                    {tr("telemetry.ask")}
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
