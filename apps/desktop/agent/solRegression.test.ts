import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm, readdir, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { archiveReceipt, scriptResult } from "./runtime/receipts/toolResults.ts";
import {
  reviewHearing,
  observe,
  listeningContext,
  registerHearing,
  verification,
  type Verification,
} from "./media/verification.ts";
import { listeningPool } from "./media/listen.ts";
import { ReferenceStore, InvalidPage } from "./references/store.ts";
import { fingerprintForm } from "./composition/shared/form.ts";
import { library } from "./execution/script/library.ts";
import { Executor } from "./runtime/scripting/executor.ts";
import { probe } from "./media/review.ts";
import { soundEvidence } from "./media/soundCards.ts";
import type { Row } from "./runtime/receipts/data.ts";
import type { Snapshot } from "./protocol.ts";

const base = fileURLToPath(new URL("../../../target/humhum-agent/agent-readers/script", import.meta.url));
const snapshot = {
  project_id: "project",
  version: { revision: 40, branch: "main", sequence: 40, session_id: "session", head_commit: "head" },
} as Snapshot;

test("Sol full explicit range with PDC, blind listening boundaries and different export heads", () => {
  const state: Verification = { measurements: [], vocal: {} };
  const range = { start_beat: 0, end_beat: 312 };
  const version = snapshot.version;
  const telemetry = { duration_sec: 173.34, sample_rate: 48000, skipped_plugins: ["unavailable"] };
  const coverage = {
    content_complete: true,
    tail_complete: true,
    aligned: false,
    latency_samples: 288,
    end_sample: 8320000,
    output_samples: 8320288,
    project_end_sample: 8320000,
    start_sample: 0,
  };
  observe(
    state,
    snapshot,
    "render_and_analyze",
    range,
    { version, telemetry, analysis: { coverage }, audio_render: { id: "sol", range, seconds: 173.34 } },
    "r1",
  );
  const samples = [
    { index: 1, id: "sol", start: 0, end: 48, wav: "" },
    { index: 2, id: "sol", start: 135, end: 173.34, wav: "" },
    { index: 3, id: "stem", start: 0, end: 48, wav: "" },
  ];
  const ctx = listeningContext(state, { query: "check", samples });
  assert.equal(ctx.samples[0].boundary?.isSongEnd, false);
  assert.equal(ctx.samples[0].boundary?.isSongStart, true);
  assert.equal(ctx.samples[1].boundary?.isSongEnd, true);
  assert.equal(ctx.samples[1].boundary?.projectStartSeconds, 134.994);
  assert.equal(ctx.samples[2].boundary, undefined);
  assert.doesNotMatch(JSON.stringify(ctx.samples[1].boundary), /sol|head|project_id/);
  registerHearing(
    state,
    [{ index: 1, id: "sol", start: 0, end: 173.34, batch: 1, total: 1, status: "heard" }],
    "r2",
  );
  observe(state, snapshot, "export_audio", {}, { version, telemetry, path: "out.wav" }, "r3");
  reviewHearing(state, snapshot, "r2", "open", "check phrase");
  const v = verification(state, snapshot);
  assert.equal(v.openListeningCount, 1);
  assert.equal(v.latest?.renderedFraction, 1);
  assert.equal(v.latest?.scoreFraction, 1);
  reviewHearing(state, snapshot, "r2", "resolved", "confirmed on stem");
  assert.equal(verification(state, snapshot).openListeningCount, 0);
  assert.ok(v.wholeMeasured && v.wholeHeard && !v.wholeWithoutSkippedPlugins);
  assert.equal(v.latest?.lastObservations?.[0].receipt, "r2");
  assert.equal(v.delivery?.matchesMeasuredVersion, true);
  const newer = verification(state, { ...snapshot, version: { ...version, head_commit: "next" } });
  assert.ok(!newer.delivery?.current && !newer.wholeMeasured);
});

test("solved errors and failed phrases remain readable as business data", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "sol-results-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const result = { complete: false, failures: [{ error: "voice missing" }] };
  const { receiptId } = await archiveReceipt(dir, "vocal_status", result);
  assert.deepEqual((await scriptResult(dir, receiptId, "vocal_status")).failures, result.failures);
  await assert.rejects(scriptResult(dir, receiptId, "export_audio"), /Expected/);
  const bad = await archiveReceipt(dir, "vocal_status", { error: "transport stopped" });
  await assert.rejects(scriptResult(dir, bad.receiptId, "vocal_status"), /failed/);
  const solved = await archiveReceipt(dir, "memory", { ok: true, issue: { error: "earlier" } });
  assert.deepEqual(solved.reportedFailures, []);
});

test("a session entry depends on meter only and restores its original fingerprint", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "sol-deps-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const view = { tempoMap: [90], timeSignatures: [4] };
  const book = { scripts: {} };
  const save = (a: Row) =>
    library(book, dir, { key: "groove", ...a }, (keys) => Promise.resolve(fingerprintForm(view, keys)));
  await save({ value: "const groove=1", dependsOn: ["meter"] });
  view.tempoMap = [110];
  assert.deepEqual((await save({})).changed, []);
  view.timeSignatures = [3];
  assert.deepEqual((await save({})).changed, ["meter"]);
  await save({ value: "const groove=2", dependsOn: [] });
  await save({ restore: 1 });
  assert.deepEqual((await save({})).changed, ["meter"]);
  await assert.rejects(save({ value: "x", dependsOn: ["fake"] }), /dependsOn/);
});

test("native probe never bounces project, historical capabilities preserve tested pairs", async () => {
  const result = await probe(
    async (name, args) => {
      assert.equal(name, "probe_instrument");
      assert.deepEqual(args.pitches, [36, 60, 72]);
      return { responses: [{ status: "signal" }] };
    },
    ["t"],
  );
  assert.equal(result[0].status, "signal");
  const book = {};
  const out: Row = {
    instrument_id: "i",
    sound_key: "s1",
    channel: 1,
    controls: [[1, 80]],
    version: snapshot.version,
    responses: [
      { pitch: 36, velocity: 96, status: "signal" },
      { pitch: 37, velocity: 96, status: "signal" },
      { pitch: 41, velocity: 96, status: "quiet" },
      { pitch: 36, velocity: 48, status: "inconclusive" },
    ],
  };
  soundEvidence(book, "probe_instrument", out);
  assert.equal(out.capability.tests[0].signal, "36-37");
  assert.equal(out.capability.tests[1].inconclusive, "36");
  assert.equal(out.capability.role, "unknown");
  const hits: Row = { instruments: [{ id: "i" }, { id: "other" }] };
  soundEvidence(book, "search_instruments", hits);
  assert.equal(hits.instruments[0].previous_tests[0].sound_key, "s1");
  assert.equal(hits.instruments[1].previous_tests, undefined);
});

test("Sol challenge cannot enter source cache, stored pages are rechecked before evidence", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "sol-fetch-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = new ReferenceStore(dir);
  const url = "https://example.org/a";
  const c = await store.candidate({ url, title: "Article", found_by: "direct" });
  const get = (body: string) =>
    store.acquire(c.candidate_id, async () => ({ url, contentType: "text/html", bytes: Buffer.from(body) }));
  const challenge =
    "<html><title>Client Challenge</title><body>A required part of this site couldn’t load.</body></html>";
  for (const page of [
    challenge,
    "<html><body><input type=password>Sign in</body></html>",
    "<html><script>boot()</script></html>",
  ])
    await assert.rejects(get(page), InvalidPage);
  assert.ok(!(await readdir(dir)).includes("sources"));
  const { source } = await get("<html><main>Listen to the syncopated piano.</main></html>");
  const folder = join(dir, "blobs");
  await writeFile(join(folder, (await readdir(folder))[0]), challenge);
  await assert.rejects(store.open(source.source_id), InvalidPage);
});

test("independent requests share three slots, released even on rejection", async () => {
  const pool = listeningPool();
  let active = 0,
    peak = 0;
  const results = await Promise.allSettled(
    Array.from({ length: 9 }, (_, i) =>
      pool(async () => {
        peak = Math.max(peak, ++active);
        await new Promise((resolve) => setTimeout(resolve, 3));
        active--;
        if (i === 1) throw Error("failed");
        return String(i);
      }),
    ),
  );
  assert.equal(peak, 3);
  assert.equal(results.filter((r) => r.status === "rejected").length, 1);
});

test("parallel listening retries only holes, section comparisons use measured offsets and LUFS", async (t) => {
  const exec = new Executor(base);
  t.after(() => exec.close());
  const view = { tracks: [], sections: [], revision: 40 };
  const calls: Row[] = [];
  let inFlight = 0,
    peak = 0;
  const run = (code: string) =>
    exec.run(code, ["listen", "vocalStatus", "result"], view, async (method, args) => {
      if (method === "vocalStatus")
        return { version: snapshot.version, summary: { pending: 0, ready: 23 }, complete: true };
      if (method === "result") return { scoreReview: { flaggedClips: 3 } };
      calls.push(args);
      peak = Math.max(++inFlight, peak);
      await new Promise((resolve) => setTimeout(resolve, args.samples[0].startSeconds === 0 ? 20 : 2));
      inFlight--;
      if (args.samples[0].startSeconds === 45 && calls.length === 3) throw Error("disconnect");
      return { text: "heard", receiptId: "ok" };
    });
  const sample = {
    master: { integratedLufs: -12, sampleRate: 48000 },
    audioRender: { id: "a", seconds: 140 },
  };
  const code = "const review=" + JSON.stringify(sample) + "; ";
  const r = (await run(code + "print(await audio.reviewFull({review}))")).printed[0];
  assert.equal(peak, 3);
  assert.deepEqual(
    r.windows.map((w: Row) => w.index),
    [1, 3],
  );
  assert.match(calls[0].query, /1\/4/);
  const retry = (
    await run(code + "print(await audio.reviewFull({review,retryWindows:" + JSON.stringify(r.missing) + "}))")
  ).printed[0];
  assert.deepEqual(
    retry.windows.map((w: Row) => w.index),
    [2, 4],
  );
  assert.equal(calls.length, 5);
  const section = (startSeconds: number, lufs: number) => ({
    ...sample,
    analysis: {
      windows: [
        {
          range: { start: 32, end: 48 },
          seconds: 10,
          startSeconds,
          endSeconds: startSeconds + 10,
          integratedLufs: lufs,
        },
      ],
    },
  });
  const ab = (
    await run(
      "print(await audio.compare(" +
        JSON.stringify(section(16, -18)) +
        "," +
        JSON.stringify(section(18, -15)) +
        ",undefined,{start:32,end:48}))",
    )
  ).printed[0];
  assert.equal(ab.estimatedGainDb[ab.order.indexOf(1)], -3);
  assert.equal(calls.at(-1)!.samples[ab.order.indexOf(1)].startSeconds, 18);
  const status = await run(
    "const m=await studio.result({receiptId:'r',tool:'renderAndAnalyze'});print(m.scoreReview?.flaggedClips,(await project.vocals.waitUntilReady()).summary.ready)",
  );
  assert.deepEqual(status.printed, [[3, 23]]);
});

test("reviewing a stem or project excerpt does not certify a whole master",()=>{
  const state:Verification={measurements:[],vocal:{}};
  registerHearing(state,[{index:1,batch:1,total:1,id:"lead",status:"heard",start:1,end:9}],"r3",snapshot);
  reviewHearing(state,snapshot,"r3","open","sibilance");
  const v=verification(state,snapshot);
  assert.equal(v.openListeningCount,1);
  assert.equal(v.wholeHeard,false);
  assert.throws(()=>reviewHearing(state,{...snapshot,version:{...snapshot.version,branch:"other"}},"r3","resolved","ok"));
});

test("failed receipts are typed data when explicitly requested",async(t)=>{
  const dir=await mkdtemp(join(tmpdir(),"hh-failed-"));
  t.after(()=>rm(dir,{recursive:true,force:true}));
  const {receiptId}=await archiveReceipt(dir,"apply_project_edits",{error:"bad pitch",step:4});
  const result=await scriptResult(dir,receiptId,"apply_project_edits",true);
  assert.equal(result.status,"failed");
  assert.equal(result.failures[0].step,4);
});

test("a candidate or unknown file can be discussed but cannot certify an adopted version",()=>{
 const state:Verification={measurements:[],vocal:{}};
 observe(state,snapshot,"create_note_candidates",{}, {base:snapshot.version,candidate_id:"set",entries:[{audio_id:"choice"}]},"create");
 const heard={index:1,batch:1,total:1,status:"heard" as const,start:0,end:2};
 registerHearing(state,[{...heard,id:"choice"},{...heard,id:"reference"}],"listen1",snapshot);
 assert.equal(reviewHearing(state,snapshot,"choice","open","check").hearing,"listen1");
 assert.equal(verification(state,snapshot).recentExcerpts[0].group,"set");
 assert.throws(()=>reviewHearing(state,snapshot,"listen1","resolved","done"),/unbound/);
 registerHearing(state,[{...heard,id:"choice"}],"listen2",snapshot);
 assert.throws(()=>reviewHearing(state,snapshot,"choice","open","check"),/Several/);
});
