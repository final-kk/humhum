import { createInterface } from "node:readline";
import { manage, type ManageRequest } from "./manage.ts";
import { decide, type DecisionRequest } from "./media/decision.ts";
import { generateAudio, type AudioRequest } from "./media/audio.ts";
import type { StartRequest } from "./protocol.ts";
import { describeError } from "./runtime/recovery/modelRequests.ts";
import { run } from "./runtime/loop/run.ts";

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
const responses = new Map<number, { resolve: (value: unknown) => void; reject: (reason: Error) => void }>();
let requestId = 0;
let started = false;

function send(value: unknown) {
  process.stdout.write(`${JSON.stringify(value)}\n`);
}

function event(kind: string, payload: Record<string, unknown> = {}) {
  send({ kind: "event", event: { kind, ...payload } });
}

function request<T>(method: string, data: Record<string, unknown> = {}): Promise<T> {
  const id = ++requestId;
  return new Promise<T>((resolve, reject) => {
    responses.set(id, { resolve: (value) => resolve(value as T), reject });
    send({ kind: "request", method, id, ...data });
  });
}

lines.on("line", (line) => {
  try {
    const message = JSON.parse(line) as StartRequest | DecisionRequest | AudioRequest | ManageRequest | { kind: "response"; id: number; result?: unknown; error?: string };
    if (message.kind === "response") {
      const pending = responses.get(message.id);
      responses.delete(message.id);
      if (message.error) pending?.reject(new Error(message.error));
      else pending?.resolve(message.result);
    } else if (!started) {
      started = true;
      const execution = message.kind === "manage" ? manage(message).then(result => event("managed", { result }))
        : message.kind === "decision" ? decide(message).then(result=>event("decision_ready",{result}))
        : message.kind === "audio" ? generateAudio(message).then(result => event("audio_ready",{result}))
        : run(message, {event, request});
      void execution
        .catch((error: unknown) => event("failed", { message: describeError(error) }))
        .finally(() => lines.close());
    }
  } catch (error) {
    event("failed", { message: describeError(error) });
    lines.close();
  }
});
