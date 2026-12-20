import { ClipboardPaste, Copy, Pencil, RotateCcw } from "lucide-react";
import { tr } from "../../i18n";
import { dialogs } from "../../services/dialogs";
import { useProjectStore } from "../../store/projectStore";
import { copyText, item, openMenuForm, type MenuGroups } from "./menuActions";

export function renameItem(current: string, save: (name: string) => unknown, disabled = false) {
  return item(Pencil, tr("context.rename"), () => openMenuForm({
    title: tr("context.rename"),
    content: <label>{tr("context.nameField")}
      <input className="input-box" name="name" defaultValue={current} data-initial-focus required pattern=".*\S.*"
        onFocus={e => e.target.select()}/>
    </label>,
    submit: data => {
      const name = String(data.get("name")).trim();
      if (name && name !== current) return save(name);
    },
  }), { disabled });
}

type ValueOptions = {
  value: number;
  min: number;
  max: number;
  defaultValue?: number;
  reset?: () => unknown;
  label?: string;
  step?: number;
  apply: (value: number) => unknown;
  active?: () => boolean;
};

export function parseParameter(text: string, min: number, max: number) {
  const raw = text.trim();
  if (!/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i.test(raw)) return;
  const n = Number(raw);
  if (Number.isFinite(n) && n >= min && n <= max) return n;
}

export function numberField({ label, min, max, step, value }: Omit<ValueOptions, "apply">, name = "value") {
  return <label>{label ?? tr("context.valueLabel")}
    <input className="input-box mono" name={name} type="number" required min={min} max={max} step={step ?? "any"}
      data-initial-focus={name === "value" || undefined} onFocus={e => e.target.select()} defaultValue={value}/>
  </label>;
}

export function valueGroups(options: ValueOptions): MenuGroups {
  const { value, min, max, defaultValue, active } = options;
  const state = useProjectStore.getState();
  const apply = (n: number | undefined) => {
    const next = useProjectStore.getState();
    if ((active && !active()) || next.activeProject?.instance_id !== state.activeProject?.instance_id ||
        next.projectVersion?.session_id !== state.projectVersion?.session_id ||
        next.projectVersion?.sequence !== state.projectVersion?.sequence ||
        next.projectVersion?.branch !== state.projectVersion?.branch ||
        next.projectVersion?.revision !== state.projectVersion?.revision ||
        next.recording.recording !== state.recording.recording) return dialogs.notifyError(() => tr("context.stale"));
    if (n === undefined) return dialogs.notifyError(() => tr("context.badValue"));
    if (options.step && n !== defaultValue) {
      const steps = (n - min) / options.step;
      if (Math.abs(steps - Math.round(steps)) > 1e-7) return dialogs.notifyError(() => tr("context.badValue"));
    }
    return options.apply(n);
  };
  return [
    [
      item(Pencil, tr("context.value"), () => openMenuForm({
        title: tr("context.value").replace(/…$/, ""),
        content: numberField(options),
        submit: data => apply(parseParameter(String(data.get("value")), min, max)),
      })),
      options.reset ? item(RotateCcw, tr("context.reset"), options.reset)
        : defaultValue !== undefined && item(RotateCcw, tr("context.reset"), () => apply(defaultValue), { disabled: defaultValue === value }),
    ],
    [
      item(Copy, tr("context.copyValue"), () => copyText(String(value))),
      item(ClipboardPaste, tr("context.pasteValue"), async () => {
        let text: string;
        try { text = await navigator.clipboard.readText(); }
        catch { return dialogs.notifyError(() => tr("context.clipboard")); }
        return apply(parseParameter(text, min, max));
      }),
    ],
  ];
}
