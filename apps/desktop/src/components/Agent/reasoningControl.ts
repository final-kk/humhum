import { supportedLevels, type ModelSpec, type Reasoning } from "../../../agent/modelCatalog.ts";

export function reasoningControl(spec: ModelSpec | undefined, override?: Reasoning) {
  // Only undefined follows the model setting. Both "default" and null mappings omit the parameter.
  const selected = override ?? spec?.reasoning ?? "default";
  const isDefault = selected === "default" || spec?.reasoningMap[selected] === null;
  const levels = spec ? supportedLevels(spec).filter(level =>
    level !== "default" && spec.reasoningMap[level] != null
  ) : [];
  const index = isDefault ? -1 : levels.indexOf(selected);
  return { levels, index, isDefault };
}
