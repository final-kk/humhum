import { BatchRepair } from "./runtime/recovery/batchRepair.ts";
import assert from "node:assert/strict";
import test from "node:test";
import { mkdtemp, rm } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { randomUUID } from "node:crypto";
import { estimateTokens } from "./runtime/context/tokens.ts";
import { modelToolResult, readToolResult } from "./runtime/receipts/toolResults.ts";
import { ShortIds } from "./runtime/receipts/shortIds.ts";

test("compact notes use the same MIDI scale in receipts, and aliases expand only in ID fields", async () => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-projection-"));
  try {
    const ids = await ShortIds.open(dir);
    const hash="a".repeat(64);
    const ref=ids.short({head_commit:hash}).head_commit;
    assert.deepEqual(ids.convert({from:{type:"commit",hash:ref}},true),{from:{type:"commit",hash}});
    assert.deepEqual(ids.convert({from:{type:"checkpoint",name:ref}},true),{from:{type:"checkpoint",name:ref}});
    const notes = Array.from({ length: 80 }, (_, i) => ({
      id: randomUUID(), start_beat: i / 3, duration_beats: 0.65, pitch: 64, velocity: 0.7900000214576721,
    }));
    const raw = { id: randomUUID(), track_id: randomUUID(), notes };
    const result = await modelToolResult(dir, "get_clip", raw, 1300, ids) as {
      receipt_id: string; id: string; notes: { rows: unknown[][]; columns: string[] };
    };
    assert.ok(estimateTokens(result) <= 1300);
    assert.ok(estimateTokens(result) < estimateTokens(raw) / 2);
    assert.deepEqual(result.notes.columns, ["id","start","pitch","duration","velocity"]);
    assert.equal(result.notes.rows[0][4], 100);
    await ids.save();
    const reopened = await ShortIds.open(dir);
    const short = result.notes.rows[0][0];
    const coded=reopened.convert({track_id:raw.track_id},false) as {track_id:string};
    assert.deepEqual(reopened.convert({tracks:[coded.track_id]},true),{tracks:[raw.track_id]});
    assert.deepEqual(reopened.convert({ name: short, args: { note_ids: [short], clip_id: result.id } }, true),
      { name: short, args: { note_ids: [notes[0].id], clip_id: raw.id } });
    const paths = ["/result/notes/0/velocity", "/result/notes/0/bad"];
    const page = await readToolResult(dir, { receipt_id: result.receipt_id, paths });
    assert.ok("values" in page && page.values);
    assert.deepEqual(page.values[0], { path: paths[0], value: 100 });
    assert.ok("missing" in page.values[1]);
    const subset = await readToolResult(dir, { receipt_id: result.receipt_id, path: "/result/notes", fields: ["id","pitch"] });
    assert.ok("rows" in subset && subset.rows);
    assert.deepEqual(subset.rows[0], [notes[0].id,64]);
  } finally { await rm(dir, { recursive: true, force: true }); }
});

test("small listening results, failures and quiet stems remain discoverable", async () => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-review-"));
  try {
    await modelToolResult(dir, "listen", "tail fades naturally", 300);
    await modelToolResult(dir, "listen", { error: "transport" }, 300);
    for (const status of ["complete", "failed"]) {
      const listing = await readToolResult(dir, { tool_name: "listen", status });
      assert.ok("receipts" in listing && listing.receipts?.length === 1);
      const detail = await readToolResult(dir, { receipt_id: listing.receipts[0].receipt_id, path: "/result" });
      if (status === "complete") assert.ok("value" in detail && detail.value === "tail fades naturally");
    }
    const result = await modelToolResult(dir, "render_and_analyze", {
      telemetry: { waveform_peaks: new Array(5000).fill(0.22), integrated_lufs: -16.012345,
        track_metrics: [{ track_id: "gtr", peak_dbfs: -100 }] },
    }, 600) as Record<string, unknown>;
    assert.deepEqual(result.master, { integrated_lufs: -16.012 });
    assert.deepEqual(result.quiet_tracks, [{id:"gtr",peak_dbfs:-100}]);
  } finally { await rm(dir, { recursive: true, force: true }); }
});

test("repair retains siblings, fails invalid indexes and never replays a committed batch", () => {
  const repairs = new BatchRepair();
  const steps = [{tool:"add_track",as:"keys",args:{name:"Keys"}},{tool:"write_notes",args:{}}];
  const batch = {steps};
  assert.equal(repairs.remember(batch,{receipt_id:"ok",step:2,committed_version:{revision:9}}),undefined);
  repairs.remember(batch,{receipt_id:"bad",step:2,error:"missing track_id"});
  assert.ok(repairs.resolve({retry_batch:"bad", replace_steps:[{index:3,args:{}}]}).error);
  const repair = {retry_batch:"bad",replace_steps:[{index:2,args:{track_id:"$keys"}}]};
  assert.deepEqual(repairs.resolve(repair).input, {steps:[steps[0], {tool:"write_notes",args:{track_id:"$keys"}}]});
  assert.ok(repairs.resolve(repair).error);
});

test("large nested note queries show a playable page and preserve exact archive fields", async () => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-nested-"));
  try {
    const ids = await ShortIds.open(dir);
    const notes = Array.from({length: 256}, (_,i) => ({id:randomUUID(), pitch:64, start_beat:i, duration_beats:.5, velocity:.71, global_start_beat:32+i}));
    const track_id = randomUUID(), clip_id = randomUUID();
    const raw = {tracks:[{track_id, clips:[{clip_id, clip_start_beat:32, notes}]}]};
    const result = await modelToolResult(dir,"query_notes",raw,640,ids) as any;
    assert.ok(result.notes.rows.length > 0 && result.notes.rows.length < notes.length);
    assert.ok(estimateTokens(result) <= 640);
    const path = "/result/tracks/0/clips/0/notes";
    const page = await readToolResult(dir,{receipt_id:result.receipt_id,path,fields:["id","pitch"]});
    const projected = ids.page(page) as any;
    assert.equal(projected.rows[0][0],result.notes.rows[0][0]);
    const missing = await readToolResult(dir,{receipt_id:result.receipt_id,path,fields:["bogus"]});
    assert.ok("error_code" in missing && missing.error_code === "receipt_field_not_found");
  } finally { await rm(dir,{recursive:true,force:true}); }
});

test("vocal status highlights measured onset, detailed notes are opt-in, wait can round-trip", async () => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-vocal-"));
  try {
    const ids = await ShortIds.open(dir);
    const notes = [0, 1, 2].map(i => ({id:randomUUID(),pitch:60+i,start_beat:i,velocity:.8,duration_beats:1}));
    const wait = { track_id:randomUUID(), wait_for:["a".repeat(64)] };
    const raw = {clip:{content:{notes}}, wait, phrases:[{measurements:{pronunciations:[
      {first_note_id: notes[1].id, vowel_onset_ms:-56},{first_note_id:notes[2].id,vowel_onset_ms:12}]}}]};
    const brief = await modelToolResult(dir,"get_vocal_clip",raw,1500,ids) as any;
    assert.equal(brief.notes,undefined);
    assert.equal(brief.phrases[0].max_abs_onset.vowel_onset_ms,-56);
    assert.deepEqual(brief.wait,wait);
    const full = await modelToolResult(dir,"get_vocal_clip",raw,1500,ids,{fields:["clip"]}) as any;
    assert.equal(full.notes.rows.length,3);
  } finally { await rm(dir,{recursive:true,force:true}); }
});
