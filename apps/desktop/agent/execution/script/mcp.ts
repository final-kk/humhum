import { createInterface } from "node:readline";
import { generate, specialize } from "../../composition/registry.ts";
import { agentSpec, fromHost, toHost } from "../../composition/shared/musicContract.ts";
import type { Snapshot, ToolSpec } from "../../protocol.ts";
import { camel, snake, transform, type Row } from "../../runtime/receipts/data.ts";
import { Executor } from "../../runtime/scripting/executor.ts";
import { argumentTypes } from "../../runtime/scripting/schemaTypes.ts";
import { runDraft } from "./draft.ts";
import { hydrate, type Call } from "./project.ts";
import { describe, extras, methods } from "./types.ts";

const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
const lines = input[Symbol.asyncIterator]();
const send = (frame: Row) => process.stdout.write(JSON.stringify(frame) + "\n");
async function receive() {
  const line = await lines.next();
  if (line.done) throw Error("MCP host disconnected");
  return JSON.parse(line.value) as Row;
}

// One host transaction at a time, including concurrent studio reads in a script.
let tail = Promise.resolve();
function call(tool: string, args: Row) {
  const result = tail.then(async () => {
    send({tool, args});
    const reply = await receive();
    if (reply.error) throw Error(reply.error);
    return reply.result;
  });
  tail = result.then(() => {}, () => {});
  return result;
}

const read = (batch: Call[]) => Promise.all(batch.map(q => call(q.name, q.input)));
const executor = new Executor(__dirname);
async function main() {
  const request = await receive();
  const { name, args } = request;
  const snapshot: Snapshot = request.snapshot;
  const specs = (request.specs as ToolSpec[])
    .filter(t => snapshot.composition || t.name !== "edit_composition")
    .map(t => agentSpec(specialize(t, snapshot.composition)));
  if (name === "run_generator") {
    return generate(args, snapshot, await hydrate(read), async (method, data) => {
      if (method === "reads") return read(data.calls);
      if (method !== "tool" || data.input.steps[0].tool !== "publish_program")
        throw Error("Invalid generator operation");
      return call("publish_program", data.input.steps[0].args);
    }, executor);
  }
  const extensions = {transaction: extras.transaction, review: "Measure the current mix with renderAndAnalyze."};
  if (name === "inspect_api") {
    const query = args.query.trim();
    if (query.toLowerCase() === "studio") return [...Object.keys(methods(specs)), ...Object.keys(extensions)];
    return describe(query, specs, extensions);
  }

  const api = methods(specs);
  const view = args.mode === "check" ? {} : await hydrate(read);
  const actions: Row[] = [];
  const {response, steps} = await runDraft(
    executor, view, specs, argumentTypes(specs, "mcp"), [...Object.keys(api), ...Object.keys(extensions)],
    async (method, params) => {
      const spec = api[method === "transaction" ? "applyProjectEdits" : method === "review" ? "renderAndAnalyze" : method];
      if (!spec) throw Error("Unknown studio method " + method);
      const fields = toHost(method, transform(params, snake), spec, specs);
      const output = await call(spec.name, fields);
      if (output?.committed_version) actions.push({tool:spec.name, version:output.committed_version});
      return transform(fromHost(spec.name, output), camel);
    },
    args.code, args.mode === "check", args.seed,
  );
  if (response.checked) return {checked:true};
  if (steps.length && actions.length)
    throw Error("Studio edits already committed. Draft discarded. Refresh before continuing.");
  let edit;
  if (steps.length) {
    edit = await call("apply_project_edits", {
      steps, summary: args.summary ?? "Script", preview: args.mode === "preview",
      operation_id: args.operation_id,
    });
  }
  return {mode:args.mode, seed:response.seed, printed:response.printed, steps:steps.length,
    version:snapshot.version, actions, edit};
}

main().then(result => send({result}), error => send({error:String(error)})).finally(() => {
  executor.close();
  input.close();
  process.stdin.pause();
});
