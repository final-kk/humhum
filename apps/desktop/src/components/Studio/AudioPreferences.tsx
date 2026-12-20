import { Diagnostics } from "./ProjectNotice";
import { useMessage } from "../../i18n/useMessage.ts";
import { currentLocale, tr } from "../../i18n/index.ts";
import { useEffect, useState } from "react";
import { Check, Loader2, Plug, RefreshCw, Volume2 } from "lucide-react";
import { item, openMenu } from "./menuActions";
import { useShallow } from "zustand/react/shallow";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { AudioBackend, AudioSettings, DeviceCatalog } from "../../types/schema";
import { Select } from "./Select";
import { Switch } from "./Switch";
import { PulseCalibration } from "./PulseCalibration";

const initial: AudioSettings = {
  backend: "system",
  output_device: null,
  input_device: null,
  midi_device: null,
  sample_rate: null,
  buffer_size: null,
  pdc_enabled: true,
};

const backends: Record<AudioBackend, string> = {
  get system() { return tr("audio.systemDefault"); },
  get wasapi_shared() { return tr("audio.shared"); },
  get wasapi_exclusive() { return tr("audio.exclusive"); },
  asio: "ASIO",
  core_audio: "CoreAudio",
  get headless() { return tr("audio.headless"); },
};

const defaultValue = { value: "", get label() { return tr("audio.systemDefault"); } };

export function AudioPreferences() {
  const project = useProjectStore(
    useShallow((s) => ({
      settingsSnapshot: s.settingsSnapshot,
      recording: s.recording,
      daemonStatus: s.daemonStatus,
      pdcSamples: s.pdcSamples,
      controlTransport: s.controlTransport,
      syncFromDaemon: s.syncFromDaemon,
    }))
  );
  const saved = project.settingsSnapshot?.settings.preferences.audio;
  const [draft, setDraft] = useState<AudioSettings>(saved ?? initial);
  const [catalog, setCatalog] = useState<DeviceCatalog>();
  const [loading, setLoading] = useState(false);
  const [refreshingDevices, setRefreshingDevices] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [status, setStatus] = useMessage();
  const [error, setError] = useState("");
  const appliedOffset = project.recording.recording_offset_samples ?? 0;
  const [offset, setOffset] = useState(String(appliedOffset));

  useEffect(() => setOffset(String(appliedOffset)), [appliedOffset]);
  useEffect(() => setDraft(saved ?? initial), [saved]);

  useEffect(() => {
    let active = true;
    setRefreshingDevices(true);
    void bridge
      .listAudioDevices(draft.backend)
      .then((value) => {
        if (active) {
          setCatalog(value);
          setError("");
        }
      })
      .catch((failure: unknown) => {
        if (active) setError(String(failure));
      })
      .finally(() => {
        if (active) setRefreshingDevices(false);
      });
    return () => {
      active = false;
    };
  }, [draft.backend, refresh]);

  const selected = catalog?.outputs.find((item) => item.id === draft.output_device);
  const rates = selected?.sample_rates.length ? selected.sample_rates : [44_100, 48_000, 88_200, 96_000];
  const supported = [64, 128, 256, 512, 1024].filter(
    (size) => (!selected?.buffer_min || selected.buffer_min <= size) && (!selected?.buffer_max || size <= selected.buffer_max)
  );

  const baseline = saved ?? initial;
  const dirty =
    draft.backend !== baseline.backend ||
    draft.output_device !== baseline.output_device ||
    draft.input_device !== baseline.input_device ||
    draft.midi_device !== baseline.midi_device ||
    draft.sample_rate !== baseline.sample_rate ||
    draft.buffer_size !== baseline.buffer_size ||
    (draft.pdc_enabled ?? true) !== (baseline.pdc_enabled ?? true);

  async function save() {
    if (!project.settingsSnapshot) return;
    setLoading(true);
    setStatus("");
    setError("");
    try {
      const settings = await bridge.updateSettings({ ...project.settingsSnapshot.settings, preferences: { ...project.settingsSnapshot.settings.preferences, audio: draft } });
      useProjectStore.setState({ settingsSnapshot: settings });
      await project.syncFromDaemon();
      setStatus(() => tr("audio.applied"));
    } catch (failure) {
      setError(String(failure));
    } finally {
      setLoading(false);
    }
  }

  const set = (values: Partial<AudioSettings>) => {
    setDraft((current) => ({ ...current, ...values }));
    setStatus("");
    setError("");
  };

  const sampleRate = Math.max(1, project.daemonStatus.sample_rate || 48000);
  const buffer = project.daemonStatus.buffer_frames ?? 0;
  const pdcMs = ((project.pdcSamples / sampleRate) * 1000).toFixed(1);
  const offsetNum = Number(offset);
  const offsetValid = offset.trim() !== "" && Number.isSafeInteger(offsetNum);
  const offsetMs = offsetValid ? ((offsetNum / sampleRate) * 1000).toFixed(1) : undefined;
  const offsetReason = project.recording.recording
    ? tr("audio.recording")
    : !offsetValid
      ? tr("audio.integerOffset")
      : undefined;

  function playTestTone() {
    setError("");
    void project.controlTransport({ type: "test_tone", duration_ms: 500 }).catch(failure => setError(String(failure)));
  }

  return (
    <div className="set-stack"
      onContextMenu={event => openMenu(event, [
        [
          item(Check, tr("audio.apply"), save, { disabled: loading || !project.settingsSnapshot }),
          item(RefreshCw, tr("audio.refresh"), () => setRefresh(n => n + 1), { disabled: refreshingDevices }),
        ],
        [
          item(Volume2, tr("audio.test"), playTestTone, { disabled: project.daemonStatus.headless }),
          item(Plug, tr("shell.reconnect"), project.syncFromDaemon),
        ],
      ])}>
      <div className="set-group">
        <div className="set-row">
          <strong className="set-group-title">{tr("audio.routing")}</strong>
          {dirty && <span className="badge badge-warn">{tr("audio.unapplied")}</span>}
        </div>
        <div className="set-grid-2">
          <div className="set-row">
            <span>{tr("audio.backend")}</span>
            <Select
              variant="compact"
              width="172px"
              label={tr("audio.backend")}
              value={draft.backend}
              options={(catalog?.backends ?? (["system", "headless"] as AudioBackend[])).map((value) => ({
                value,
                label: backends[value],
              }))}
              onChange={(backend) => set({ backend, input_device: null, output_device: null, sample_rate: null, buffer_size: null })}
            />
          </div>
          <div className="set-row">
            <span>{tr("shell.outputDevice")}</span>
            <Select
              variant="compact"
              width="172px"
              label={tr("shell.outputDevice")}
              value={draft.output_device ?? ""}
              options={[defaultValue, ...(catalog?.outputs ?? []).map((device) => ({ value: device.id, label: device.name }))]}
              disabled={draft.backend === "headless"}
              onChange={(value) => set({ output_device: value || null, sample_rate: null, buffer_size: null })}
            />
          </div>
          <div className="set-row">
            <span>{tr("audio.input")}</span>
            <Select
              variant="compact"
              width="172px"
              label={tr("audio.input")}
              value={draft.input_device ?? ""}
              options={[defaultValue, ...(catalog?.inputs ?? []).map((device) => ({ value: device.id, label: device.name }))]}
              onChange={(value) => set({ input_device: value || null })}
            />
          </div>
          <div className="set-row">
            <span>{tr("audio.midi")}</span>
            <Select
              variant="compact"
              width="172px"
              label={tr("audio.midi")}
              value={draft.midi_device ?? ""}
              options={[{ value: "", label: tr("audio.firstInput") }, ...(catalog?.midi_inputs ?? []).map((device) => ({ value: device.id, label: device.name }))]}
              onChange={(value) => set({ midi_device: value || null })}
            />
          </div>
          <div className="set-row">
            <span>{tr("audio.sampleRate")}</span>
            <Select
              variant="compact"
              width="172px"
              label={tr("audio.deviceRate")}
              value={draft.sample_rate?.toString() ?? ""}
              options={[{ value: "", label: tr("audio.projectRate") }, ...rates.map((value) => ({ value: String(value), label: `${value / 1000} kHz` }))]}
              onChange={(value) => set({ sample_rate: value ? +value : null })}
            />
          </div>
          <div className="set-row">
            <span>{tr("audio.buffer")}</span>
            <Select
              variant="compact"
              width="172px"
              label={tr("audio.deviceBuffer")}
              value={draft.buffer_size?.toString() ?? ""}
              options={[defaultValue, ...supported.map((value) => ({ value: String(value), label: tr("common.samples", { count: value }) }))]}
              onChange={(value) => set({ buffer_size: value ? +value : null })}
            />
          </div>
        </div>
        <div className="set-row">
          <div>
            <div className="ui-fw-medium">{tr("audio.pdc")}</div>
            <div className="ui-fs-2xs ui-text-3">{tr("audio.pdcHint")}</div>
          </div>
          <Switch checked={draft.pdc_enabled ?? true} onChange={(pdc_enabled) => set({ pdc_enabled })} aria-label={tr("audio.precise")} />
        </div>
      </div>

      <div className="set-group">
        <strong className="set-group-title">{tr("audio.telemetry")}</strong>
        <div className="set-row">
          <span className="ui-text-2 ui-shrink-0">{tr("audio.output")}</span>
          <span className="mono ui-fs-2xs studio-text-right">
            {project.daemonStatus.audio_device || "—"} · {sampleRate.toLocaleString(currentLocale())} Hz
            {buffer ? tr("audio.latency", { samples: buffer, ms: ((2000 * buffer) / sampleRate).toFixed(1) }) : ""}
          </span>
        </div>
        <div className="set-row">
          <span className="ui-text-2">{tr("audio.globalPdc")}</span>
          <span className="badge mono">
            {tr("audio.pdcTime", { samples: project.pdcSamples.toLocaleString(currentLocale()), ms: pdcMs })}
          </span>
        </div>
        <div className="set-row">
          <label htmlFor="record-offset">{tr("audio.recordOffset")}</label>
          <div className="studio-inline-row">
            <input
              id="record-offset"
              className="input-box mono studio-field-num studio-field-num-wide no-spin"
              type="number"
              step="1"
              value={offset}
              onChange={(event) => setOffset(event.target.value)}
            />
            {offsetMs !== undefined && (
              <span className="mono ui-fs-2xs ui-text-3">
                ≈ {offsetMs} ms
              </span>
            )}
            <button
              type="button"
              className="pill-btn compact"
              disabled={Boolean(offsetReason)}
              title={offsetReason}
              onClick={async () => {
                setStatus("");
                setError("");
                try {
                  const recording = await bridge.controlRecording({ type: "set_calibration", offset_samples: Number(offset) });
                  const settingsSnapshot = await bridge.getSettings();
                  useProjectStore.setState({ recording, settingsSnapshot });
                  setStatus(() => tr("audio.offsetSaved"));
                } catch (failure) {
                  setError(String(failure));
                }
              }}
            >
              {tr("audio.saveOffset")}
            </button>
          </div>
        </div>
        {dirty && (
          <div className="studio-notice" data-tone="warn">
            {tr("audio.offsetWarning")}
          </div>
        )}
        <PulseCalibration measured={(samples) => setOffset(String(samples))} />
        <div className="ui-row-wrap set-action-row">
          <button type="button" className="pill-btn cta" disabled={loading || !project.settingsSnapshot} onClick={() => void save()}>
            {loading && <Loader2 size={13} className="vocal-spin" />}
            <span>{loading ? tr("audio.applying") : tr("audio.apply")}</span>
          </button>
          <button type="button" className="pill-btn" disabled={refreshingDevices} onClick={() => setRefresh((value) => value + 1)}>
            <RefreshCw size={13} className={refreshingDevices ? "vocal-spin" : undefined} />
            <span>{refreshingDevices ? tr("common.refreshing") : tr("audio.refresh")}</span>
          </button>
          <button
            type="button"
            className="pill-btn"
            disabled={project.daemonStatus.headless}
            title={project.daemonStatus.headless ? tr("audio.testUnavailable") : tr("audio.testHint")}
            onClick={playTestTone}
          >
            <Volume2 size={13} />
            <span>{tr("audio.test")}</span>
          </button>
          <button type="button" className="pill-btn" onClick={() => void project.syncFromDaemon()}>
            {tr("shell.reconnect")}
          </button>
          {status && (
            <span className="badge badge-sec" role="status">
              {status}
            </span>
          )}
        </div>
        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            <Diagnostics summary="errors.operation" detail={error} />
          </div>
        )}
      </div>
    </div>
  );
}
