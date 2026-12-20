import test from "node:test";
import assert from "node:assert/strict";
import { prefixDiagnostics, streamWatchdog } from "./runtime/telemetry/requestProgress.ts";

test("stream timeout follows real progress for arbitrarily long responses", t => {
  t.mock.timers.enable({apis:["setTimeout"]});
  const clock = streamWatchdog(240000,120000);
  t.mock.timers.tick(239999);
  for(let i=0; i<12; i++) {
    clock.progress();
    t.mock.timers.tick(110000);
    assert.equal(clock.signal.aborted, false);
  }
  t.mock.timers.tick(10001);
  assert.equal(clock.signal.reason.name, "TimeoutError");
  const silent = streamWatchdog();
  t.mock.timers.tick(240000);
  assert.equal(silent.signal.aborted, true);
  const done = streamWatchdog();
  done.close();
  t.mock.timers.tick(240000);
  assert.equal(done.signal.aborted, false);
});

test("prefix diagnostics measures only matching serialized messages and stores no body", () => {
  const check = prefixDiagnostics();
  const request = (input: string[], tools = ["listen"]) =>
    check(JSON.stringify({ tools, input, instructions:"secret" }));
  request(["a", "b"]);
  assert.equal(request(["a", "b", "c"])?.prefixMessages, 2);
  assert.equal(request(["a", "different"])?.prefixMessages, 1);
  const changed = request(["a", "different"], []);
  assert.equal(changed?.prefixMessages, 0);
  assert.ok(!JSON.stringify(changed).includes("secret"));
});
