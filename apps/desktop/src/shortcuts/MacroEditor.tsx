import { Plus, Trash2, X } from "lucide-react";
import { tr } from "../i18n";
import type { ShortcutMacro } from "../types/schema";
import { commandIds, commandTitle, definitions, type ActionId, type Keymap } from "./keymap";

export const macroSteps = commandIds.filter((id) => definitions[id].macro);

export function MacroEditor({
  macro,
  map,
  update,
  remove,
}: {
  macro: ShortcutMacro;
  map: Keymap;
  update: (macro: ShortcutMacro) => void;
  remove: () => void;
}) {
  const { commands } = macro;
  return (
    <div className="shortcut-macro">
      <label>
        {tr("shortcuts.macroName")}
        <input
          className="input-box"
          type="text"
          value={macro.name}
          maxLength={64}
          onChange={(e) => update({ ...macro, name: e.currentTarget.value })}
        />
      </label>
      {commands.map((id, i) => (
        <div key={i}>
          <span>{i + 1}</span>
          <select
            className="input-box"
            value={id}
            aria-label={tr("shortcuts.step", { index: i + 1 })}
            onChange={(e) =>
              update({ ...macro, commands: commands.map((c, j) => (i === j ? e.currentTarget.value : c)) })
            }
          >
            {macroSteps.map((step) => (
              <option key={step} value={step}>
                {commandTitle(map.get(step as ActionId)!)}
              </option>
            ))}
          </select>
          <button
            className="icon-btn"
            type="button"
            disabled={commands.length <= 1}
            onClick={() => update({ ...macro, commands: commands.filter((_, j) => i !== j) })}
            aria-label={tr("shortcuts.deleteStep")}
          >
            <X size={13} />
          </button>
        </div>
      ))}
      <div>
        <button
          type="button"
          className="pill-btn compact"
          disabled={commands.length >= 16}
          onClick={() => update({ ...macro, commands: [...commands, macroSteps[0]] })}
        >
          <Plus size={12} />
          {tr("shortcuts.addStep")}
        </button>
        <button type="button" className="pill-btn compact" onClick={remove}>
          <Trash2 size={12} />
          {tr("shortcuts.deleteMacro")}
        </button>
      </div>
      <small>{tr("shortcuts.macroHint")}</small>
    </div>
  );
}
