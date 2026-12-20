import { Check, ListOrdered, Music2, Palette, Pipette } from "lucide-react";
import { useState, type CSSProperties } from "react";
import { chooseOnColor, hexToRgb } from "../../design/oklch";
import { tr } from "../../i18n";
import { useProjectStore } from "../../store/projectStore";
import type { Command, TrackId } from "../../types/schema";
import { item, openMenuForm, runMenuAction, submenu, type MenuGroups } from "./menuActions";

const SWATCHES = [
  "#ef4444", "#f97316", "#eab308", "#22c55e", "#06b6d4", "#3b82f6", "#a855f7", "#ec4899",
  "#fb7185", "#ffae74", "#fcd34d", "#10b981", "#2dd4bf", "#60a5fa", "#818cf8", "#94a3b8",
];

function CustomColor({ initial }: { initial?: string }) {
  const [hex, setHex] = useState(() => initial?.match(/^#[a-f\d]{3}$/i)
    ? initial.replace(/[a-f\d]/gi, digit => digit + digit)
    : initial ?? SWATCHES[5]);
  const valid = /^#[a-f\d]{6}$/i.test(hex);
  return <div className="hh-custom-color">
    <input type="color" aria-label={tr("context.chooseColor")} value={valid ? hex : SWATCHES[5]}
      onChange={e => setHex(e.target.value)} />
    <label>{tr("context.colorHex")}
      <input className="input-box mono" name="color" value={hex} pattern="#[a-fA-F0-9]{6}" required data-initial-focus
        onChange={e => setHex(e.target.value)} onFocus={e => e.target.select()} />
    </label>
  </div>;
}

export function colorChoices(current: string | undefined, apply: (hex: string) => unknown): MenuGroups {
  return [
    [{ render: () => <div className="hh-color-grid">
      {SWATCHES.map(hex => {
        const active = current?.toLowerCase() === hex;
        return <button type="button" key={hex} className="hh-color-swatch" title={hex.toUpperCase()}
          role="menuitemradio" aria-checked={active} aria-label={hex}
          style={{ "--swatch-bg": hex, "--swatch-fg": chooseOnColor(hexToRgb(hex)!).hex } as CSSProperties}
          onClick={() => runMenuAction(() => apply(hex))}>{active && <Check size={13}/>}</button>;
      })}
    </div> }],
    [item(Pipette, tr("context.customColor"), () => openMenuForm({
      title: tr("context.chooseColor"), content: <CustomColor initial={current}/>,
      submit: data => apply(String(data.get("color"))),
    }))],
  ];
}

export function organizeColors() {
  const { executeCommand, projectVersion, trackIds, recording } = useProjectStore.getState();
  return item(Palette, tr("context.colors"), () => openMenuForm({
    title: tr("context.colors").replace(/…$/, ""),
    content: <>
      <label>{tr("context.colorMode")}
        <select className="input-box" name="rule" defaultValue="instrument" data-initial-focus>
          <option value="instrument">{tr("context.byInstrument")}</option>
          <option value="order">{tr("context.byOrder")}</option>
        </select>
      </label>
      <label><input type="checkbox" name="preserve" defaultChecked/>{tr("context.keepManual")}</label>
      <p className="ui-text-muted">{tr("context.keepHint")}</p>
    </>,
    submit: data => executeCommand({
      type: "assign_track_colors", track_ids: trackIds,
      by_order: data.get("rule") === "order", preserve_manual: data.has("preserve"),
    }, projectVersion ?? undefined),
  }), { disabled: recording.recording || !trackIds.length });
}

export function trackColorGroups(ids: TrackId[]): MenuGroups {
  const { executeCommand, projectVersion, trackMetaById } = useProjectStore.getState();
  const tracks = ids.map(id => trackMetaById[id]);
  const current = tracks.every(t => t.color === tracks[0]?.color) ? tracks[0]?.color : undefined;
  const commit = (command: Command) => executeCommand(command, projectVersion ?? undefined);
  const apply = (color: string) => {
    const commands: Command[] = ids.map(track_id => ({ type: "update_track_meta", track_id, color, name: null }));
    return commit(commands.length === 1 ? commands[0] : { type: "batch", commands });
  };
  const assign = (by_order: boolean) => commit({
    type: "assign_track_colors", track_ids: ids, by_order, preserve_manual: false,
  });
  return [
    ...colorChoices(current, apply),
    [
      item(Music2, tr("context.byInstrument"), () => assign(false), { checked: tracks.every(t => t.color_mode === "instrument") }),
      item(ListOrdered, tr("context.byOrder"), () => assign(true), { checked: tracks.every(t => t.color_mode === "order") }),
    ],
    [organizeColors()],
  ];
}

export function colorSubmenu(ids: TrackId[]) {
  return submenu(Palette, ids.length > 1 ? tr("context.multiColor", { n: ids.length }) : tr("context.color"),
    trackColorGroups(ids), { disabled: useProjectStore.getState().recording.recording });
}
