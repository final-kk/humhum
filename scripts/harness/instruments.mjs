import { host, root, lab } from "./host.mjs";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import assert from "node:assert/strict";
const scanFixture = process.env.HUMHUM_TEST_SCAN_FIXTURE;
const plugin = process.env.HUMHUM_TEST_INSTRUMENT ?? join(root, "target/test-assets", "vst3", "Dexed.vst3");
const h = await host({ scanFixture, plugins: [plugin] });
const name = "instruments-" + randomUUID();
const call = async (name, args) => {
  const r = await h.call(name, args);
  if (r.error) throw Error(name + " " + r.error);
  return r;
};
try {
  await call("new_project", { name, directory: name });
  if (!scanFixture) await call("scan_vst3_plugins", {});
  const r = await call("search_instruments", {
    plugin: process.env.HUMHUM_TEST_PLUGIN_NAME ?? "Dexed",
    limit: 4,
  });
  assert.ok(r.instruments?.length, JSON.stringify(r).slice(0, 480));
  const get = () => call("get_project_overview");
  const assignments = [];
  for (let i = 0; i < 2; i++) {
    const t = await call("add_track", { kind: "instrument", name: "Layer " + i, preset: "electric_piano" });
    assignments.push({ track_id: t.track_id, instrument_id: r.instruments[i % r.instruments.length].id });
  }
  const initial = await get();
  const failed = await h.call("load_instruments", {
    assignments: [assignments[0], { ...assignments[1], instrument_id: "invalid" }],
  });
  assert.ok(failed.error);
  assert.equal((await get()).revision, initial.revision);
  const start = performance.now();
  const saved = await call("load_instruments", { assignments });
  assert.equal(saved.instruments.length, 2);
  assert.ok(saved.instruments.every(i => ["measured", "no_signal"].includes(i.probe?.status)), JSON.stringify(saved.instruments.map(i => i.probe)));
  assert.equal(saved.committed_version.revision, initial.revision + 1);
  assert.deepEqual(
    saved.instruments.map((i) => i.track_id),
    assignments.map((i) => i.track_id),
  );
  assert.ok(
    saved.instruments.every((i) => i.committed_version.head_commit === saved.committed_version.head_commit),
  );
  console.log(
    "Batch",
    Math.round(performance.now() - start),
    "ms",
    saved.instruments.map((i) => i.name),
  );
  const instance_id = saved.instruments[0].instance_id;
  const list = () => call("list_vst3_parameters", { instance_id, automatable_only: true });
  const before = (await list()).parameters
    .filter((p) => p.param_id != null && !/bypass|program/i.test(p.name))
    .slice(0, 2);
  assert.equal(before.length, 2);
  const parameters = before.map((p) => ({
    param_id: p.param_id,
    normalized_value: p.value < 0.4 ? 0.9 : 0.1,
  }));
  const invalid = await h.call("set_vst3_parameters", {
    instance_id,
    parameters: [...parameters, parameters[0]],
  });
  assert.ok(invalid.error);
  assert.equal((await get()).version.head_commit, saved.committed_version.head_commit);
  const result = await call("set_vst3_parameters", { instance_id, parameters });
  assert.equal(result.committed_version.revision, saved.committed_version.revision + 1);
  assert.equal(result.observed_parameters.length, 2);
  const after = await list();
  for (const [i, p] of result.observed_parameters.entries()) {
    assert.notEqual(p.value, before[i].value);
    assert.equal(p.value, after.parameters.find((q) => q.param_id === p.param_id).value);
  }
  await call("undo");
  assert.equal((await get()).version.head_commit, saved.committed_version.head_commit);
  console.log("PASS duplicate rejection, two durable parameters, one undo");
  await call("undo");
  assert.equal((await get()).version.head_commit, initial.version.head_commit);
  console.log("PASS invalid batch rollback, two real instruments, one commit and one undo");
} finally {
  await h.stop();
}
