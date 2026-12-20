import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { useEffect, useState } from "react";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { AppSettings, DeviceCatalog } from "../../types/schema";
import { DuplicationSettings, defaultDuplication } from "./DuplicateTracks";
import { Switch } from "./Switch";
import { openMenu } from "./menuActions";
import { valueGroups } from "./valueMenus";

const sliders = [
  { key: "audition_duration_ms", get label() { return tr("settings.previewDuration"); }, min: 40, max: 4000, step: 20, format: (value: number) => `${value} ms` },
  { key: "audition_velocity", get label() { return tr("settings.previewVelocity"); }, min: 0.05, max: 1, step: 0.05, format: (value: number) => `${Math.round(value * 100)}%` },
  { key: "default_arrangement_zoom", get label() { return tr("settings.arrangementZoom"); }, min: 8, max: 64, step: 1, format: (value: number) => tr("settings.pixelsPerBeat", { value }) },
  { key: "default_piano_roll_zoom", get label() { return tr("settings.pianoZoom"); }, min: 24, max: 120, step: 2, format: (value: number) => tr("settings.pixelsPerBeat", { value }) },
] as const;
type EditorSettings = Pick<AppSettings["preferences"], "follow_playhead" | "track_duplication" | typeof sliders[number]["key"]>;

export function EditorPreferences() {
  const saved = useProjectStore((state) => state.settingsSnapshot?.settings.preferences);
  const [draft, setDraft] = useState<EditorSettings>();
  const [midi, setMidi] = useState<DeviceCatalog["midi_inputs"]>();
  const [deviceError, setDeviceError] = useState("");
  const [status, setStatus] = useMessage();
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!saved) return;
    const { follow_playhead, audition_duration_ms, audition_velocity, default_arrangement_zoom, default_piano_roll_zoom } = saved;
    setDraft({ track_duplication: saved.track_duplication, follow_playhead, audition_duration_ms, audition_velocity, default_arrangement_zoom, default_piano_roll_zoom });
  }, [saved]);
  useEffect(() => {
    let active = true;
    void bridge.listAudioDevices("system").then((catalog) => { if (active) setMidi(catalog.midi_inputs); })
      .catch((error: unknown) => { if (active) setDeviceError(String(error)); });
    return () => { active = false; };
  }, []);

  const patch = (change: Partial<EditorSettings>) => {
    setDraft((current) => current && { ...current, ...change });
    setStatus("");
  };
  async function save() {
    const base = useProjectStore.getState().settingsSnapshot?.settings;
    if (!base || !draft) return;
    setSaving(true);
    try {
      const settingsSnapshot = await bridge.updateSettings({ ...base, preferences: { ...base.preferences, ...draft } });
      useProjectStore.setState({ settingsSnapshot });
      setStatus(() => tr("settings.editorSaved"));
    } catch (error) { setStatus(String(error)); }
    finally { setSaving(false); }
  }

  if (!draft) return <p className="studio-empty">{tr("settings.loadingEditor")}</p>;
  return <div className="set-stack">
    <div className="set-group">
      <div className="text-xs font-semibold">{tr("settings.editing")}</div>
      <div className="set-row">
        <div>
          <div className="text-xs font-medium">{tr("settings.follow")}</div>
          <div className="ui-fs-xs ui-text-3">{tr("settings.followHint")}</div>
        </div>
        <Switch checked={draft.follow_playhead} onChange={(follow_playhead) => patch({ follow_playhead })} aria-label={tr("settings.follow")} />
      </div>
      {sliders.map(({ key, label, min, max, step, format }) => <div className="set-row" key={key}>
        <span>{label}</span>
        <div className="flex items-center gap-3 w-[230px]">
          <input className="sleek-range flex-1" type="range" aria-label={label} min={min} max={max} step={step} value={draft[key]}
            onContextMenu={event => openMenu(event, valueGroups({
              value: draft[key], min, max, step, label, apply: n => patch({ [key]: n }),
            }))}
            onChange={(event) => patch({ [key]: Number(event.target.value) })} />
          <output className="mono ui-fs-xs w-16 text-right ui-text-2">{format(draft[key])}</output>
        </div>
      </div>)}
    </div>

    <DuplicationSettings value={draft.track_duplication ?? defaultDuplication} change={track_duplication => patch({ track_duplication })}/>
    <div className="set-group">
      <div className="set-row">
        <strong className="text-xs">{tr("settings.hardwareMidi")}</strong>
        {!midi?.length && <span className="ui-fs-xs ui-text-3">{deviceError || (midi ? tr("settings.noDevices") : tr("settings.detecting"))}</span>}
      </div>
      {midi?.map((device) => <div className="set-row" key={device.id}>
        <span className="text-xs">{device.name}</span>
        {device.id === saved?.audio?.midi_device && <span className="badge ok">{tr("common.selected")}</span>}
      </div>)}
    </div>

    <div className="flex items-center gap-3">
      <button type="button" className="pill-btn cta" disabled={saving} onClick={() => void save()}>{tr("settings.saveEditor")}</button>
      {status && <span className="ui-fs-xs ui-text-2" role="status">{status}</span>}
    </div>
  </div>;
}
