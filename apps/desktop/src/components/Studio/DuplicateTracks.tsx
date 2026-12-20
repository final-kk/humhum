import { useState } from "react";
import { currentLocale, tr } from "../../i18n";
import { bridge } from "../../services/bridge";
import { confirmAction, dialogs } from "../../services/dialogs";
import { action, versionKey, type Actions } from "../../shortcuts/commands";
import { mayHavePluginEdits, useProjectStore } from "../../store/projectStore";
import { newUuid, type DuplicateContents, type DuplicatePlacement, type DuplicatePreferences } from "../../types/schema";
import { openMenuForm } from "./menuActions";
import { Switch } from "./Switch";

const full: DuplicateContents = {
  clips: true, source: true, effects: true, mixer: true, routing: true, automation: true, input: false, takes: false,
};
const empty = { ...full, clips: false, automation: false };
const dry = { ...full, effects: false, mixer: false, routing: false, automation: false };
const presets = {
  dupFull: full, dupSettings: empty, dupDry: dry, dupFx: { ...dry, clips: false, source: false, effects: true },
};
const fields = {
  clips: "context.dupClips", source: "context.dupSource", effects: "context.dupEffects", mixer: "context.dupMixer",
  routing: "context.dupRouting", automation: "context.dupAutomation", input: "context.dupInput", takes: "context.dupTakes",
} as const;
const keys = Object.keys(fields) as (keyof DuplicateContents)[];
const choices = Object.keys(presets) as (keyof typeof presets)[];
export const defaultDuplication: DuplicatePreferences = {
  contents: full, single: "each", multiple: "group", select_copies: true, show_options: false,
};

function Contents({ value, change }: { value: DuplicateContents; change: (value: DuplicateContents) => void }) {
  const preset = choices.find(p => keys.every(k => presets[p][k] === value[k]));
  const [expanded, expand] = useState(!preset);
  const [custom, customize] = useState<DuplicateContents>();
  return <>
    <label className="set-row">{tr("context.dupContents")}
      <select className="input-box" data-initial-focus name="preset" value={custom === value ? "custom" : preset ?? "custom"}
        onChange={e => {
          const key = e.target.value as keyof typeof presets | "custom";
          customize(key === "custom" ? value : undefined);
          if (key === "custom") expand(true);
          else change(presets[key]);
        }}>
        {choices.map(p => <option key={p} value={p}>{tr(`context.${p}`)}</option>)}
        <option value="custom">{tr("context.dupCustom")}</option>
      </select>
    </label>
    <details className="dup-details" open={expanded} onToggle={e => expand(e.currentTarget.open)}>
      <summary>{tr("context.dupDetails")}</summary>
      <div className="dup-grid">
        {keys.map(k => <label key={k}>
          <input name={k} type="checkbox" checked={value[k]} onChange={e => { customize(undefined); change({ ...value, [k]: e.target.checked }); }}/>
          {tr(fields[k])}
        </label>)}
      </div>
      <small className="ui-text-3">{tr("context.dupRelated")}</small>
    </details>
  </>;
}

function Placement({ multiple, value, change, title }: {
  multiple: boolean; value: DuplicatePlacement; change: (v: DuplicatePlacement) => void; title: string;
}) {
  return <label className="set-row">{title}
    <select className="input-box" name={multiple ? "multiple" : "single"} value={value}
      onChange={e => change(e.target.value as DuplicatePlacement)}>
      <option value="each">{tr(multiple ? "context.dupEach" : "context.dupBelow")}</option>
      {multiple && <option value="group">{tr("context.dupGroup")}</option>}
      <option value="end">{tr("context.dupEnd")}</option>
    </select>
  </label>;
}

export function DuplicationSettings({ value, change }: {
  value: DuplicatePreferences; change: (prefs: DuplicatePreferences) => void;
}) {
  return <div className="set-group dup-settings">
    <div className="set-row"><strong className="text-xs">{tr("context.dupTitle")}</strong>
      <button className="pill-btn" type="button" onClick={() => change(defaultDuplication)}>{tr("context.dupReset")}</button>
    </div>
    <Contents value={value.contents} change={contents => change({ ...value, contents })}/>
    <Placement multiple={false} title={tr("context.dupSingle")} value={value.single}
      change={single => { if (single !== "group") change({ ...value, single }); }}/>
    <Placement multiple title={tr("context.dupMultiple")} value={value.multiple}
      change={multiple => change({ ...value, multiple })}/>
    {(["select_copies", "show_options"] as const).map(key => {
      const name = tr(key === "select_copies" ? "context.dupSelect" : "context.dupShow");
      return <div key={key} className="set-row">{name}
        <Switch checked={value[key]} onChange={checked => change({ ...value, [key]: checked })} aria-label={name}/>
      </div>;
    })}
  </div>;
}

function Options({ ids, defaults, hasVst }: {
  ids: string[]; defaults: DuplicatePreferences; hasVst: (contents: DuplicateContents) => boolean;
}) {
  const [contents, change] = useState(defaults.contents);
  const [copies, setCopies] = useState("1");
  const multiple = ids.length > 1;
  const [placement, place] = useState(multiple ? defaults.multiple : defaults.single);
  const tracks = useProjectStore.getState().trackMetaById;
  return <div className="set-stack dup-options">
    <Contents value={contents} change={change}/>
    {!contents.source && ids.some(id => tracks[id]?.kind === "instrument") &&
      <small className="ui-text-2">{tr("context.dupSilent")}</small>}
    {hasVst(contents) && <small className="ui-text-2">{tr("context.dupVst")}</small>}
    <Placement multiple={multiple} value={placement} change={place} title={tr("context.dupPlacement")}/>
    <label className="set-row">{tr("context.dupCount")}
      <input name="copies" type="number" className="input-box mono" min={1} max={32} required
        value={copies} onChange={e => setCopies(e.target.value)}/>
    </label>
    <div className="set-row">
      <label><input type="checkbox" name="remember"/>{tr("context.dupSave")}</label>
      <output aria-live="polite">{tr("context.dupPreview", { n: ids.length * Number(copies) })}</output>
    </div>
  </div>;
}

export type SelectCopies = (ids: string[]) => void;
export function duplicationActions(ids: string[], select?: SelectCopies): Actions {
  const state = useProjectStore.getState();
  const version = versionKey(state);
  const { projectVersion, trackMetaById, dspByTrackId, settingsSnapshot } = state;
  const prefs = settingsSnapshot?.settings.preferences.track_duplication ?? defaultDuplication;
  const placementKey = ids.length > 1 ? "multiple" : "single";
  const disabled = !ids.length || !projectVersion || state.recording.recording;
  const hasVst = (c: DuplicateContents, editedOnly = false) => ids.some(id => {
    const source = trackMetaById[id]?.source;
    return (c.source && source?.type === "external_vst3" && (!editedOnly || mayHavePluginEdits(source.instance_id))) ||
      (c.effects && dspByTrackId[id]?.some(({ kind }) =>
        kind.type === "external_vst3" && (!editedOnly || mayHavePluginEdits(kind.instance_id))));
  });
  async function copy(contents: DuplicateContents, form?: FormData) {
    if (!projectVersion || disabled) return;
    if (!contents.source && contents.clips && ids.some(id => trackMetaById[id]?.source.type === "vocal" &&
      state.clipsByTrackId[id]?.some(cid => {
        const content = state.clipById[cid]?.content;
        return content?.type === "symbolic" && content.vocal;
      }))) return dialogs.notifyError(() => tr("context.dupVocal"));
    if (!form && hasVst(contents, true) && !await confirmAction(() => ({
      title: tr("context.dupTrack"), message: tr("context.dupVst"), confirmLabel: tr("context.dupGo"),
    }))) return;
    if (version !== versionKey() || useProjectStore.getState().recording.recording)
      return dialogs.notifyError(() => tr("context.dupStale"));
    const placement = form ? form.get(placementKey) as DuplicatePlacement : prefs[placementKey];
    const copies = form ? Number(form.get("copies")) : 1;
    const changed = await state.executeCommand({
      type: "duplicate_tracks", operation_id: newUuid(),
      edit: { track_ids: ids, contents, placement, copies, label: currentLocale() === "zh-CN" ? "zh" : "copy" },
    }, projectVersion, diffs => {
      if (!prefs.select_copies) return;
      const added = diffs.flatMap(d => d.kind === "add_track" && d.affected_track_id ? [d.affected_track_id] : []);
      if (added.length) {
        state.selectTrack(added[0]);
        select?.(added);
      }
    });
    if (!changed || !form?.has("remember") || !settingsSnapshot) return;
    try {
      const base = settingsSnapshot.settings;
      const track_duplication = { ...prefs, contents, [placementKey]: placement };
      const snapshot = await bridge.updateSettings({ ...base, preferences: { ...base.preferences, track_duplication } });
      useProjectStore.setState({ settingsSnapshot: snapshot });
    } catch (error) {
      dialogs.notifyError(() => tr("context.dupFailed") + " " + String(error));
    }
  }
  const options = () => openMenuForm({
    title: tr("context.dupTitle"), apply: tr("context.dupGo"),
    content: <Options ids={ids} defaults={prefs} hasVst={hasVst}/>,
    submit: form => copy(Object.fromEntries(keys.map(key => [key, form.has(key)])) as DuplicateContents, form),
  });
  return {
    "editor.duplicateSelection": action(() => prefs.show_options ? options() : copy(prefs.contents), disabled),
    "track.duplicateEmpty": action(() => copy(empty), disabled),
    "track.duplicateOptions": action(options, disabled),
  };
}
