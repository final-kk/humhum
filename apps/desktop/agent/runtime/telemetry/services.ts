import { AsyncLocalStorage } from "node:async_hooks";
import { modelKey, type EnabledModel } from "../../modelCatalog.ts";
import type { Role, Service } from "./cost.ts";

type Tokens = {
  inputTokens?: number;
  outputTokens?: number;
  inputTokenDetails?: { cacheReadTokens?: number };
};
type Sink = (value: Service) => void;
type Context = { send: Sink; chat: EnabledModel };
const context = new AsyncLocalStorage<Context>();
export const recordServices = <T>(chat: EnabledModel, send: Sink, run: () => T) =>
  context.run({ chat, send }, run);

export function meter(role: Role, model?: EnabledModel | string, attempt = 1) {
  const current = context.getStore(),
    started = Date.now();
  let called = false;
  return (ok: boolean, u?: Tokens) => {
    if (called || !current) return;
    called = true;
    const entry = model ?? current.chat;
    current.send({
      role,
      attempt,
      ok,
      ms: Date.now() - started,
      ...(typeof entry === "string"
        ? { id: entry }
        : {
            id: modelKey(entry.id),
            rates: entry.rates,
            priceFrom: entry.priceFrom ? modelKey(entry.priceFrom) : undefined,
          }),
      input: u?.inputTokens,
      cached: u?.inputTokenDetails?.cacheReadTokens,
      output: u?.outputTokens,
    });
  };
}
export function measureCalls(role: Role, model?: EnabledModel | string) {
  let attempt = 0;
  return async <T>(run: (capture: (usage: Tokens) => void) => Promise<T>) => {
    const complete = meter(role, model, ++attempt);
    let usage: Tokens | undefined;
    try {
      const value = await run((u) => {
        usage = u;
      });
      complete(true, usage);
      return value;
    } catch (e) {
      complete(false, usage);
      throw e;
    }
  };
}
