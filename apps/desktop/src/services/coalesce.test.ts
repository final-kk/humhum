import assert from "node:assert/strict";
import test from "node:test";
import {
  createRafLatest,
  createSingleFlightLatest,
  createTrailingThrottle,
} from "./coalesce.ts";

test("createSingleFlightLatest drops intermediates, drains latest, and handles rejections", async () => {
  const calls: Array<{ key: string; value: number }> = [];
  const resolvers: Array<{ resolve: () => void; reject: (err: Error) => void }> = [];

  const dispatcher = createSingleFlightLatest<string, number>((key, value) => {
    calls.push({ key, value });
    return new Promise<void>((resolve, reject) => {
      resolvers.push({ resolve, reject });
    });
  });

  // First call starts immediately
  dispatcher.schedule("a", 1);
  assert.deepEqual(calls, [{ key: "a", value: 1 }]);

  // Subsequent calls while in-flight overwrite pending
  dispatcher.schedule("a", 2);
  dispatcher.schedule("a", 3);
  dispatcher.schedule("a", 4);
  assert.equal(calls.length, 1);

  // Distinct key runs concurrently
  dispatcher.schedule("b", 10);
  assert.deepEqual(calls, [
    { key: "a", value: 1 },
    { key: "b", value: 10 },
  ]);

  // Complete first "a" call -> should reject and still drain 4
  resolvers[0].reject(new Error("boom"));
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(calls, [
    { key: "a", value: 1 },
    { key: "b", value: 10 },
    { key: "a", value: 4 },
  ]);

  // cancelPending drops queued unsent value
  dispatcher.schedule("a", 5);
  dispatcher.cancelPending("a");
  resolvers[2].resolve();
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(calls.length, 3);

  // Clean up key "b"
  resolvers[1].resolve();
  await new Promise((r) => setTimeout(r, 10));
});

test("createTrailingThrottle delivers leading and collapsed trailing latest, and supports flush", async () => {
  const delivered: number[] = [];
  const throttle = createTrailingThrottle<number>((val) => delivered.push(val), 40);

  throttle.schedule(1); // leading
  assert.deepEqual(delivered, [1]);

  throttle.schedule(2);
  throttle.schedule(3);
  throttle.schedule(4);
  assert.deepEqual(delivered, [1]);

  await new Promise((r) => setTimeout(r, 60));
  assert.deepEqual(delivered, [1, 4]);

  // Immediate flush with override
  throttle.schedule(5);
  throttle.flush(99);
  assert.deepEqual(delivered, [1, 4, 99]);

  // Timer was cancelled so 5 does not fire later
  await new Promise((r) => setTimeout(r, 60));
  assert.deepEqual(delivered, [1, 4, 99]);
});

test("createRafLatest collapses multiple calls, supports flush and cancel", async () => {
  const seen: number[] = [];
  const raf = createRafLatest<number>((val) => seen.push(val));

  raf.schedule(10);
  raf.schedule(20);
  raf.schedule(30);
  assert.deepEqual(seen, []);

  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(seen, [30]);

  // flush runs synchronously
  raf.schedule(40);
  raf.schedule(50);
  raf.flush();
  assert.deepEqual(seen, [30, 50]);

  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(seen, [30, 50]);

  // cancel drops pending
  raf.schedule(60);
  raf.cancel();
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(seen, [30, 50]);
});
