import type { AgentConfig } from "../../../agent/modelCatalog.ts";
import { DEFAULT_EXECUTION, type AgentExecution } from "../../../agent/protocol.ts";
import { tr } from "../../i18n/index.ts";

export function defaultExecution(behavior?: AgentConfig["behavior"]): AgentExecution {
  if (behavior?.scriptMode === undefined) return DEFAULT_EXECUTION;
  return behavior.scriptMode ? "script" : "tools";
}

export function executionModes() {
  return [
    { value: "script", label: tr("agent.script") },
    { value: "tools", label: tr("agent.tools") },
  ] as const;
}
