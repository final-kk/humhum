import assert from "node:assert/strict";
import test from "node:test";
import type { Vst3PluginDescriptor } from "../types/schema.ts";
import { adapterState, catalogStatus, categoriesOf, emptyFilters, matchesFilters, scanThreadCount, validThreadCount } from "../components/Studio/vstCatalog.ts";

const plugin: Vst3PluginDescriptor = {
  plugin_id: "example", plugin_uid: "abc", name: "Example Plate",
  vendor: "Test Audio", path: "VST3/Example.vst3", category: "Fx|Reverb|Delay",
  version: "1.0", is_instrument: false, num_inputs: 2, num_outputs: 2,
  can_refresh_sounds: true, adapter_id: "example.plate", installation_id: "example-install",
};

test("sound indexing is independent from an effect's live adapter binding", () => {
  assert.equal(adapterState(plugin), "supported");
  assert.equal(catalogStatus(plugin), "unindexed");
  const standard = { ...plugin, can_refresh_sounds: false, adapter_id: undefined };
  assert.equal(adapterState(standard), "unsupported");
  assert.equal(catalogStatus(standard), "standard");
  const blocked = { ...standard, adapter_error: "ambiguous" };
  assert.equal(adapterState(blocked), "unavailable");
  assert.equal(catalogStatus(blocked), "failed");
  assert.equal(catalogStatus({ ...plugin, catalog: { instruments: 0, presets: 0, notice: "Browser" } }), "ready");
});

test("filtering combines tags, role, vendor, text, adapter and warning severity during refresh", () => {
  const partial = { ...plugin, catalog: { instruments: 0, presets: 8, skipped: 1, warning: "sample unavailable" } };
  const filters = { text: "EXAMPLE.PLATE", vendor: "Test Audio", category: "reverb", type: "effect", adapter: "supported", status: "issues" } as const;
  assert.deepEqual(categoriesOf(plugin), ["reverb", "delay"]);
  assert.deepEqual(categoriesOf({ ...plugin, category: "Instrument|Special" }), ["special"]);
  assert.deepEqual(categoriesOf({ ...plugin, category: "Fx" }), ["other"]);
  assert.equal(catalogStatus(partial), "partial");
  assert(matchesFilters(partial, "partial", filters));
  assert(matchesFilters(partial, "running", filters));
  assert(matchesFilters(partial, "running", { ...emptyFilters, status: "running" }));
  assert(!matchesFilters(partial, "partial", { ...filters, status: "failed" }));
  assert(!matchesFilters(partial, "partial", { ...filters, type: "instrument" }));
  assert(!matchesFilters(partial, "partial", { ...filters, category: "eq" }));
  assert(!matchesFilters(partial, "partial", { ...filters, adapter: "unsupported" }));
  assert(!matchesFilters(partial, "partial", { ...filters, vendor: "Other" }));
  assert(!matchesFilters(partial, "partial", { ...filters, text: "missing" }));
  const failed = { ...partial, scan_error: "worker failed" };
  assert.equal(catalogStatus(failed), "failed");
  assert(matchesFilters(failed, "failed", filters));
  assert.equal(catalogStatus(partial, "cancelled"), "partial");
});

test("thread choices follow the current daemon core limit", () => {
  for (const [cores, half] of [[1, 1], [3, 1], [7, 3], [16, 8]]) {
    assert.equal(scanThreadCount({ mode: "auto" }, cores), half);
    assert.equal(scanThreadCount({ mode: "all" }, cores), cores);
    assert.equal(scanThreadCount({ mode: "manual", threads: 5 }, cores), Math.min(cores, 5));
  }
  for (const invalid of ["", "1.5", "-1", "0", "NaN", "17", "2e0"]) assert(!validThreadCount(invalid, 16));
  assert(validThreadCount("16", 16));
  assert(validThreadCount("1", 1));
});
