import test from "node:test";
import assert from "node:assert/strict";
import { estimate, costs, groupServices, type Service } from "./runtime/telemetry/cost.ts";
import { measureCalls, recordServices } from "./runtime/telemetry/services.ts";
import { fixture } from "./fixtures.ts";

test("cache is part of input, unknown work is flagged, retries and currencies remain distinct", async () => {
  const m = fixture("gpt-6.2-sol");
  const rows: Service[] = [];
  await recordServices(
    m,
    (s) => rows.push(s),
    async () => {
      const hear = measureCalls("listen", {
        ...m,
        rates: { currency: "CNY", input: 2, cached: 1, output: 4, call: 0.1 },
      });
      await assert.rejects(
        hear(async () => {
          throw Error("offline");
        }),
      );
      await hear(async (capture) =>
        capture({
          inputTokens: 1000000,
          inputTokenDetails: { cacheReadTokens: 400000 },
          outputTokens: 500000,
        }),
      );
      await measureCalls("summary")(async (capture) => capture({ inputTokens: 0, outputTokens: 0 }));
      await measureCalls("search", "other")(async () => {});
    },
  );
  assert.equal(rows.length, 4);
  assert.equal(rows[0].ok, false);
  assert.equal(estimate(rows[0]).partial, true);
  assert.equal(estimate(rows[1]).cost, 3.7);
  assert.equal(groupServices(rows)[0].retries, 1);
  assert.equal(groupServices(rows)[0].input, undefined);
  assert.equal(groupServices(rows)[1].input, 0);
  assert.equal(costs(rows).unpriced, 2);
  const { totals } = costs([...rows, { ...rows[1], rates: { ...rows[1].rates!, currency: "USD" } }]);
  assert.equal(totals.size, 2);
  assert.ok(Math.abs(totals.get("CNY")! - 3.8) < 1e-9);
  assert.equal(totals.get("USD"), 3.7);
});
