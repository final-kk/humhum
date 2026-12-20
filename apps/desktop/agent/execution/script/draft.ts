import type { ToolSpec } from "../../protocol.ts";
import type { Invoke, Row } from "../../runtime/receipts/data.ts";
import type { Executor } from "../../runtime/scripting/executor.ts";
import type { argumentTypes } from "../../runtime/scripting/schemaTypes.ts";
import { plan } from "./project.ts";

// Desktop and MCP share the same typed VM and draft-to-command conversion.
// Receipts, reference handling and committing the plan belong to the host.
export async function runDraft(
  executor: Executor,
  view: Row,
  specs: ToolSpec[],
  signatures: ReturnType<typeof argumentTypes>,
  methods: string[],
  invoke: Invoke,
  source: string,
  check: boolean,
  seed?: number,
  scriptAliases?: Row,
  nativeListen?: boolean,
) {
  const response = await executor.run(
    source, methods, {...view, scriptAliases, nativeListen}, invoke, check, seed, signatures,
  );
  const steps = response.checked ? [] : plan(view, response.project, response.queued, specs);
  return {response, steps};
}
