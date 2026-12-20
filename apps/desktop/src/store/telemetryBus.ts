import type { TelemetryPayload } from "../types/schema";

type TelemetryListener = (frame: TelemetryPayload) => void;

const EMPTY_FRAME: TelemetryPayload = {
  playhead_beat: 0,
  playhead_sec: 0,
  is_playing: false,
  loop_enabled: true,
  metronome_enabled: false,
  master_peak_l: 0,
  master_peak_r: 0,
  master_rms_l: 0,
  master_rms_r: 0,
  master_lufs_m: -70,
  stereo_correlation: 1,
  cpu_load: 0,
  xrun_count: 0,
  fft_bands_db: new Array(64).fill(-90),
  tracks: [],
};

/**
 * Publish SVG meter updates on animation frames outside the React render cycle.
 */
class TelemetryBus {
  private latest: TelemetryPayload = EMPTY_FRAME;
  private listeners = new Set<TelemetryListener>();
  private rafPending = false;

  publish(frame: TelemetryPayload) {
    this.latest = frame;
    if (!this.rafPending) {
      this.rafPending = true;
      requestAnimationFrame(() => {
        this.rafPending = false;
        for (const fn of this.listeners) {
          fn(this.latest);
        }
      });
    }
  }

  getLatest(): TelemetryPayload {
    return this.latest;
  }

  subscribe(fn: TelemetryListener): () => void {
    this.listeners.add(fn);
    fn(this.latest);
    return () => {
      this.listeners.delete(fn);
    };
  }
}

export const telemetryBus = new TelemetryBus();
