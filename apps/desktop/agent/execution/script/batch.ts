import { batches } from "../../runtime/scheduling/schedule.ts";
import type { Invoke, Row } from "../../runtime/receipts/data.ts";
import type { ToolSpec } from "../../protocol.ts";

interface Job {
  call: { name: string; input: Row; callId: string };
  onStart?: () => void;
  resolve: (v: Row) => void;
  reject: (e: unknown) => void;
}

// Calls released by the same Promise.all share a host round trip. Awaited calls
// naturally begin a new batch and can observe the previous commit.
export function dispatcher(host: Invoke, tools: ToolSpec[]) {
  const specs = new Map(tools.map((s) => [s.name, s]));
  let queue: Job[] = [];
  function lane({ call: { name, input } }: Job) {
    const s = specs.get(name);
    if (name === "set_track_source" && input.source?.type === "instrument" && specs.has("load_instruments"))
      return "instruments";
    if (name === "set_vst3_parameter" && specs.has("set_vst3_parameters")) return "parameters";
    if (name === "render_vocal") return "prepares";
    if (s?.parallelRead) return "reads";
    if (
      s?.batchable &&
      name !== "apply_project_edits" &&
      !(name === "set_track_source" && input.source?.type === "instrument")
    )
      return "edits";
    return "single";
  }
  async function flush() {
    const jobs = queue;
    queue = [];
    for (const { kind, batch } of batches(jobs, lane, (first, next) =>
      first.call.name !== "set_vst3_parameter" || first.call.input.instance_id === next.call.input.instance_id)) {
      batch.forEach(job => job.onStart?.());
      try {
        if (kind === "parameters" && batch.length > 1) {
          const first = batch[0].call;
          const parameters = batch.map(({call:{input}}) => ({
            param_id: input.param_id, normalized_value: input.normalized_value,
          }));
          if (new Set(parameters.map(p => p.param_id)).size !== batch.length ||
              parameters.some(p => !Number.isInteger(p.param_id) || !Number.isFinite(p.normalized_value)
                || p.normalized_value < 0 || p.normalized_value > 1)) {
            // A repeated control is order-sensitive. Preserve individual receipts.
            for (const job of batch) {
              try { job.resolve(await host("tool", job.call)); }
              catch (error) { job.reject(error); }
            }
            continue;
          }
          const instance_id = first.input.instance_id;
          const reply = await host("tool", {
            name:"set_vst3_parameters", input:{instance_id, parameters}, callId:first.callId,
          });
          if (!reply.ok) {
            batch.forEach(job => job.resolve({...reply,batch_call_id:first.callId}));
            continue;
          }
          batch.forEach((job,i) => {
            const {param_id, normalized_value} = parameters[i];
            const observed = reply.observed_parameters?.find((p: Row) => p.param_id === param_id);
            job.resolve({ ok: !!observed, instance_id, param_id, committed_version: reply.committed_version,
              observed_parameter: observed, requested_normalized_value: normalized_value,
              ...(!observed && { error: "Missing parameter readback. Inspect the committed version before retrying." }),
              ...(i === 0 && {resources: reply.resources, resource_warning: reply.resource_warning}),
            });
          });
          continue;
        }
        if (kind === "instruments" && batch.length > 1) {
          const assignments = batch.map(({ call: { input } }) => ({
            track_id: input.track_id,
            instrument_id: input.source.id,
          }));
          const reply = await host("tool", {
            name: "load_instruments",
            input: { assignments },
            callId: batch[0].call.callId,
          });
          if (!reply.instruments && (reply.error || reply.denied || reply.stale || reply.deferred)) {
            batch.forEach((job) => job.resolve({ ...reply, batch_call_id: batch[0].call.callId }));
          } else {
            if (reply.instruments?.length !== batch.length) throw Error("Incomplete instrument receipts");
            batch.forEach((job, index) => job.resolve({
              ...reply.instruments[index],
              ...(index === 0 && reply.resources && { resources: reply.resources }),
              ...(index === 0 && reply.resource_warning && { resource_warning: reply.resource_warning }),
            }));
          }
          continue;
        }
        const values =
          batch.length === 1
            ? [await host("tool", batch[0].call)]
            : await host(kind, { calls: batch.map((job) => job.call) });
        if (!Array.isArray(values) || values.length !== batch.length)
          throw Error("Incomplete batch receipts");
        batch.forEach((job, index) => job.resolve(values[index]));
      } catch (error) {
        for (const job of batch) job.reject(error);
      }
    }
  }
  return (name: string, input: Row, callId: string, onStart?: () => void) =>
    new Promise<Row>((resolve, reject) => {
      queue.push({ call: { name, input, callId }, onStart, resolve, reject });
      if (queue.length === 1) queueMicrotask(() => void flush());
    });
}
