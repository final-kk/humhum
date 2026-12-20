import { tr } from "../../i18n/index.ts";
import { useEffect, useState } from "react";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { DeviceCatalog, Track, TrackInput } from "../../types/schema";
import { MonitorPathDetails } from "./MonitorPathDetails";
import { Select } from "./Select";
import { Switch } from "./Switch";

function formatInputKeyFallback(key: string): string {
  if (key === "default") return tr("routing.default");
  if (key.startsWith("midi-")) return tr("routing.midi", { channel: key.slice(5) });
  if (key.startsWith("mono-")) return tr("routing.mono", { channel: key.slice(5) });
  if (key.startsWith("stereo-")) {
    const parts = key.slice(7).split("-");
    return tr("routing.stereo", { left: parts[0], right: parts[1] });
  }
  return key;
}

export function TrackInputRouting({ track }: { track: Track }) {
  const execute = useProjectStore((state) => state.executeCommand);
  const recording = useProjectStore((state) => state.recording);
  const control = useProjectStore((state) => state.controlRecording);
  const settings = useProjectStore((state) => state.settingsSnapshot?.settings.preferences.audio);
  const [catalog, setCatalog] = useState<DeviceCatalog>();
  const [error, setError] = useState("");
  const backend = settings?.backend ?? "system";

  useEffect(() => {
    let active = true;
    setError("");
    void bridge
      .listAudioDevices(backend)
      .then((result) => {
        if (active) setCatalog(result);
      })
      .catch((reason) => {
        if (active) setError(String(reason));
      });
    return () => {
      active = false;
    };
  }, [backend]);

  const choices: { label: string; input: TrackInput | null }[] = [{ label: tr("routing.default"), input: null }];
  if (track.kind === "instrument") {
    choices[0].label = tr("routing.allMidi");
    for (let channel = 1; channel <= 16; channel++) {
      choices.push({ label: tr("routing.midi", { channel }), input: { type: "midi", channel } });
    }
  } else {
    const selected = catalog?.inputs.find((input) => input.id === settings?.input_device) ?? catalog?.inputs[0];
    const channels = selected?.channels ?? 2;
    for (let channel = 1; channel <= channels; channel++) {
      choices.push({ label: tr("routing.mono", { channel }), input: { type: "audio", channels: { type: "mono", channel } } });
      if (channel % 2 === 1 && channel < channels) {
        choices.push({
          label: tr("routing.stereo", { left: channel, right: channel + 1 }),
          input: { type: "audio", channels: { type: "stereo", left: channel, right: channel + 1 } },
        });
      }
    }
  }

  function key(input: TrackInput | null | undefined) {
    if (!input) return "default";
    if (input.type === "midi") return input.channel ? `midi-${input.channel}` : "default";
    const route = input.channels;
    if (route.type === "mono") return `mono-${route.channel}`;
    return route.type === "device" ? "default" : `stereo-${route.left}-${route.right}`;
  }

  const current = key(track.input);
  const monitored = recording.monitored_track_ids?.includes(track.id) ?? false;
  const stats = recording.monitoring;
  const peak = stats?.input_peaks.find((row) => row.track_id === track.id)?.peak;
  const peakDb = peak !== undefined && peak > 0 ? 20 * Math.log10(peak) : -Infinity;
  const peakPct = Number.isFinite(peakDb) ? Math.max(0, Math.min(100, ((peakDb + 60) / 60) * 100)) : 0;
  const clipping = peakDb >= -0.1;
  const latencyMs = stats?.sample_rate ? ((stats.graph_latency_samples / stats.sample_rate) * 1000).toFixed(1) : "0.0";

  const options = choices.map(({ label, input }) => ({ label, value: key(input) }));
  if (!options.some((option) => option.value === current)) {
    options.push({ label: formatInputKeyFallback(current), value: current });
  }

  const activeInputName =
    track.kind === "instrument"
      ? catalog?.midi_inputs.find((d) => d.id === settings?.midi_device)?.name ?? catalog?.midi_inputs[0]?.name
      : catalog?.inputs.find((d) => d.id === settings?.input_device)?.name ?? catalog?.inputs[0]?.name;

  return (
    <div className="ui-col">
      <div className="set-row">
        <div>
          <span className="ui-text-2">{tr("routing.record")}</span>
          {activeInputName && (
            <div className="input-device-sub ui-fs-2xs ui-text-3 ui-truncate" title={activeInputName}>
              {activeInputName}
            </div>
          )}
        </div>
        <Select
          label={tr("routing.trackInput")}
          variant="compact"
          width="164px"
          value={current}
          options={options}
          onChange={(value) => {
            const choice = choices.find((item) => key(item.input) === value);
            if (choice) void execute({ type: "set_track_input", track_id: track.id, input: choice.input });
          }}
        />
      </div>

      <div className="set-row">
        <div className="studio-inline-row">
          <span className="ui-text-2">{tr("routing.monitor")}</span>
          {monitored && <span className="badge badge-accent">{tr("routing.monitoring")}</span>}
        </div>
        <Switch
          aria-label={tr("routing.monitor")}
          checked={monitored}
          onChange={(enabled) => void control({ type: "monitor", track_id: track.id, enabled })}
        />
      </div>

      {monitored && stats && (
        <div className="monitor-stats-box mono" role="status">
          {peak !== undefined && (
            <div className="ui-row-tight">
              <div className="input-peak-track">
                <div
                  className="input-peak-fill"
                  data-level={clipping ? "clip" : peakDb > -6 ? "hot" : "normal"}
                  style={{ width: `${peakPct}%` }}
                />
              </div>
              <span className={clipping ? "input-peak-readout ui-text-danger" : "input-peak-readout ui-text-1"}>
                {Number.isFinite(peakDb) ? `${peakDb.toFixed(1)} dBFS` : "−∞ dBFS"}
              </span>
            </div>
          )}
          <div>
            {tr("routing.latency", { queue: stats.queued_frames, buffer: stats.output_buffer_frames, samples: stats.graph_latency_samples, ms: latencyMs })}
          </div>
          {(stats.dropped_audio_frames > 0 || stats.dropped_midi_events > 0 || stats.underrun_frames > 0) && (
            <div className="ui-text-warn">
              {tr("routing.drops", { audio: stats.dropped_audio_frames, midi: stats.dropped_midi_events, underruns: stats.underrun_frames })}
            </div>
          )}
        </div>
      )}

      <MonitorPathDetails trackId={track.id} />

      {recording.input_error && (
        <div className="studio-notice" data-tone="danger" role="alert">
          {recording.input_error}
        </div>
      )}
      {error && (
        <div className="studio-notice" data-tone="warn" role="status">
          {error}
        </div>
      )}
    </div>
  );
}
