import { Activity, RotateCcw, X } from "lucide-react";
import { studio } from "../../store/studioLink";
import { item, openMenu } from "./menuActions";
import { tr } from "../../i18n/index.ts";
import { useEffect, useId, useRef, useState } from "react";
import { telemetryBus } from "../../store/telemetryBus";

/**
 * IEC 60268-18 nonlinear meter deflection curve mapping dBFS in [-60, 0] to [0, 1].
 */
export function iecMeterNorm(db: number): number {
  if (!Number.isFinite(db) || db <= -60) return 0;
  if (db >= 0) return 1;
  if (db >= -20) return 0.5 + ((db + 20) / 20) * 0.5;
  if (db >= -40) return 0.2 + ((db + 40) / 20) * 0.3;
  return ((db + 60) / 20) * 0.2;
}

const RELEASE_DB_PER_SEC = 13;
const PEAK_HOLD_MS = 1500;

export function StereoMeter({
  trackId,
  width = 18,
  height = 116,
  className = "",
}: {
  trackId?: string;
  width?: number;
  height?: number;
  className?: string;
}) {
  const gradient = useId();
  const left = useRef<SVGRectElement>(null);
  const right = useRef<SVGRectElement>(null);
  const peakL = useRef<SVGRectElement>(null);
  const peakR = useRef<SVGRectElement>(null);
  const [clipped, setClipped] = useState(false);

  const stateRef = useRef({
    dbL: -60,
    dbR: -60,
    holdL: -60,
    holdR: -60,
    holdTimeL: 0,
    holdTimeR: 0,
    lastTs: 0,
  });

  useEffect(() => {
    return telemetryBus.subscribe((frame) => {
      const now = performance.now();
      const s = stateRef.current;
      const dtSec = s.lastTs > 0 ? Math.min(0.15, Math.max(0.001, (now - s.lastTs) / 1000)) : 0.016;
      s.lastTs = now;

      const track = trackId ? frame.tracks.find((entry) => entry.track_id === trackId) : undefined;
      const ampL = trackId ? track?.peak_l ?? 0 : frame.master_peak_l;
      const ampR = trackId ? track?.peak_r ?? 0 : frame.master_peak_r;

      const targetDbL = ampL <= 0.0005 ? -60 : 20 * Math.log10(ampL);
      const targetDbR = ampR <= 0.0005 ? -60 : 20 * Math.log10(ampR);

      if (ampL >= 1 || ampR >= 1) {
        setClipped(true);
      }

      // Instant attack, 13 dB/s controlled release
      s.dbL = targetDbL >= s.dbL ? targetDbL : Math.max(targetDbL, s.dbL - RELEASE_DB_PER_SEC * dtSec);
      s.dbR = targetDbR >= s.dbR ? targetDbR : Math.max(targetDbR, s.dbR - RELEASE_DB_PER_SEC * dtSec);

      if (s.dbL >= s.holdL || now - s.holdTimeL > PEAK_HOLD_MS) {
        s.holdL = Math.max(s.dbL, s.holdL - RELEASE_DB_PER_SEC * 0.8 * dtSec);
        if (s.dbL >= s.holdL) {
          s.holdL = s.dbL;
          s.holdTimeL = now;
        }
      }
      if (s.dbR >= s.holdR || now - s.holdTimeR > PEAK_HOLD_MS) {
        s.holdR = Math.max(s.dbR, s.holdR - RELEASE_DB_PER_SEC * 0.8 * dtSec);
        if (s.dbR >= s.holdR) {
          s.holdR = s.dbR;
          s.holdTimeR = now;
        }
      }

      const fillL = iecMeterNorm(s.dbL) * 96;
      const fillR = iecMeterNorm(s.dbR) * 96;
      left.current?.setAttribute("y", String(98 - fillL));
      left.current?.setAttribute("height", String(fillL));
      right.current?.setAttribute("y", String(98 - fillR));
      right.current?.setAttribute("height", String(fillR));

      const holdY_L = 98 - iecMeterNorm(s.holdL) * 96;
      const holdY_R = 98 - iecMeterNorm(s.holdR) * 96;
      peakL.current?.setAttribute("y", String(Math.min(96, holdY_L)));
      peakR.current?.setAttribute("y", String(Math.min(96, holdY_R)));
      peakL.current?.setAttribute("opacity", s.holdL > -59 ? "0.88" : "0");
      peakR.current?.setAttribute("opacity", s.holdR > -59 ? "0.88" : "0");
    });
  }, [trackId]);

  return (
    <svg
      width={width}
      height={height}
      viewBox="0 0 18 100"
      preserveAspectRatio="none"
      className={className ? `stereo-meter ${className}` : "stereo-meter"}
      onContextMenu={e => openMenu(e, [
        [
          item(X, tr("context.resetPeak"), () => setClipped(false), { disabled: !clipped }),
          item(RotateCcw, tr("context.peak"), () => {
            const state = stateRef.current;
            state.holdL = state.dbL; state.holdR = state.dbR;
            state.holdTimeL = state.holdTimeR = 0;
          }),
        ],
        [item(Activity, tr("dock.analysis"), () => studio("show", { tab: "telemetry", detach: false }), { command: "workspace.telemetry" })],
      ])}
      onClick={() => setClipped(false)}
      role="img"
      aria-label={clipped ? tr("mixer.clipping") : tr("mixer.meter")}
    >
      <defs>
        <linearGradient id={gradient} gradientUnits="userSpaceOnUse" x1="0" x2="0" y1="98" y2="2">
          <stop offset="0" stopColor="var(--meter-low)" />
          <stop offset="0.45" stopColor="var(--meter-mid)" />
          <stop offset="0.82" stopColor="var(--meter-high)" />
          <stop offset="0.94" stopColor="var(--meter-hot)" />
          <stop offset="1" stopColor="var(--meter-clip)" />
        </linearGradient>
      </defs>
      <rect width="18" height="100" rx="3" fill="var(--meter-track)" />
      <rect x="2.5" width="5.5" rx="2.5" ref={left} fill={`url(#${gradient})`} y="98" height="0" />
      <rect x="10" width="5.5" rx="2.5" ref={right} fill={`url(#${gradient})`} y="98" height="0" />
      <rect x="2.5" width="5.5" height="1.5" rx="0.75" ref={peakL} fill="var(--text-1)" opacity="0" />
      <rect x="10" width="5.5" height="1.5" rx="0.75" ref={peakR} fill="var(--text-1)" opacity="0" />
      {clipped && <rect x="2" y="1" width="14" height="3.5" rx="1.5" fill="var(--meter-clip)" />}
    </svg>
  );
}
