import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import midiModule from "@tonejs/midi";
import { zipSync } from "fflate";
import { capabilityKey, documentedSearch, loadCapabilities, verifyCapabilities } from "./providers/modelCapabilities.ts";
import { fixture } from "./fixtures.ts";
import type { AgentSettings, ToolSpec } from "./protocol.ts";
import { browsePublic, browserAvailable } from "./references/browser.ts";
import { isPublicAddress, publicUrl } from "./references/publicWeb.ts";
import { readers } from "./references/readers.ts";
import { ReferenceStore } from "./references/store.ts";
import { discoverSources } from "./references/search.ts";
import { imageDimensions, imageTiles, loadCanvas } from "./references/images.ts";
import { ReferenceTools, referenceTools, sourceResultForModel } from "./references/tools.ts";

const pdfViews = new Set(["content", "text", "note_events", "notation"] as const);
const midi = Buffer.from("4d546864000000060000000100604d54726b0000000c00903c4060803c4000ff2f00", "hex");

test("compatible endpoints start with only confirmed capabilities and no vision tools", async () => {
  const model = fixture("gpt-6.2-sol");
  const transport = { baseUrl: "https://compatible.example/v1", apiKey: "test", fetch: globalThis.fetch };
  const settings = { proxyMode: "direct", noProxy: "" } as AgentSettings;
  const result = await loadCapabilities(undefined, model, settings, transport);
  assert.deepEqual(result, { connectionVerified: false, images: false });
  assert.equal(documentedSearch(model, transport.baseUrl), undefined);
  assert.equal(documentedSearch(model, "https://api.openai.com/v1"), "openai");
  const schema = { name: "read_source", description: "", inputSchema: { type: "object", properties: { view: { type: "string" } } } } as ToolSpec;
  const plan = referenceTools([schema], true, result);
  assert.deepEqual([...plan.views], [...pdfViews]);
  assert(!JSON.stringify(plan.tools).includes("page_image"));
});

test("public readers reject private network addresses and embedded credentials", () => {
  for (const address of ["127.0.0.1", "100.64.1.1", "169.254.169.254", "192.168.1.1", "::1", "::ffff:127.0.0.1", "fc00::1"]) {
    assert(!isPublicAddress(address));
  }
  assert.throws(() => publicUrl("https://127.1/path"));
  assert.throws(() => publicUrl("https://user:password@example.com/"));
  assert.throws(() => publicUrl("file:///"));
  assert.equal(publicUrl("https://example.com/#a").href, "https://example.com/");
});

test("text readers keep emoji intact across page boundaries and old offsets", async () => {
  const base = {
    bytes: 0, source_id: "s_example", sha256: "", url: "https://example.com/score",
    candidate: { candidate_id: "c_example", title: "Score", found_by: "direct" },
  } as const;
  for (const format of ["html", "text"] as const) {
    const limit = format === "html" ? 1800 : 2200;
    const prefix = "x".repeat(limit - 1);
    const title = "x".repeat(199) + "🎸" + "more";
    const label = "x".repeat(159) + "🎵" + "more";
    const body = prefix + "🎸" + " rest";
    const input = format === "html"
      ? `<title>${title}</title><main>${body}<a href="/tabs.pdf" aria-label="tabs">${label}</a></main>`
      : body;
    const source = { ...base, format, media_type: format === "html" ? "text/html" : "text/plain" } as const;
    const read = (range: Record<string, number>) => readers[format].read(source, Buffer.from(input),
      format === "html" ? "content" : "text", range);
    const first = await read({});
    assert.equal(first.record.payload?.text, prefix + "🎸");
    assert.equal(first.record.next_range?.offset, limit + 1);
    assert.equal((await read(first.record.next_range!)).record.payload?.text, " rest" + (format === "html" ? label : ""));
    assert.equal((await read({ offset: limit })).record.range.offset, limit - 1);
    if (format === "html") {
      assert.equal(first.record.payload?.title, title.slice(0, 201));
      assert.equal(first.links?.[0]?.title, label.slice(0, 161));
    }
  }
});

test("MIDI evidence remains readable across turns and retains note tails", async () => {
  const root = await mkdtemp(join(tmpdir(), "humhum-references-"));
  try {
    const staging = new ReferenceStore(root);
    const candidate = await staging.candidate({ attachment: "attachment-1", title: "exercise.mid", found_by: "attachment" }, midi);
    const store = new ReferenceStore(root);
    const { source, bytes } = await store.acquire(candidate.candidate_id);
    assert.equal(source.format, "midi");
    const { record } = await readers.midi.read(source, bytes, "note_events", { track: 0, start_beat: 0, end_beat: 0.5 });
    assert.equal(record.notes?.[0]?.pitch, 60);
    assert.equal(record.notes[0]!.duration_beats, 1);
    const evidence = await store.saveEvidence(source, { ...record, view: "note_events" });
    assert.equal((await store.readEvidence(evidence.evidence_id)).notes?.length, 1);
    await assert.rejects(store.open("../other"));
  } finally { await rm(root, { recursive: true, force: true }); }
});

test("reads a MIDI attachment directly and keeps the provenance for editing", async () => {
  const root = await mkdtemp(join(tmpdir(), "humhum-direct-source-"));
  try {
    const tools = new ReferenceTools(root, { views: pdfViews, searchBackends: [] });
    const staging = new ReferenceStore(root);
    const file = await staging.candidate({ attachment: "file", title: "phrase.mid", found_by: "attachment" }, midi);
    const { result } = await tools.call("read_source", { candidate_id: file.candidate_id }, () => {});
    assert.equal(result.note_count, 1);
    const evidence = await staging.readEvidence(String(result.evidence_id));
    assert.equal(evidence.notes?.[0]?.pitch, 60);
    assert.equal(evidence.source_id, result.source_id);
  } finally { await rm(root, { recursive: true, force: true }); }
});

test("later MIDI evidence includes the active and changed timing for its own range", async () => {
  const midi = new midiModule.Midi();
  const ppq = midi.header.ppq;
  midi.header.tempos = [{ ticks: 0, bpm: 60 }, { ticks: 2 * ppq, bpm: 120 }, { ticks: 4 * ppq, bpm: 240 }];
  midi.header.timeSignatures = [{ ticks: 0, timeSignature: [4, 4] }, { ticks: 4 * ppq, timeSignature: [3, 4] }];
  midi.header.update();
  midi.addTrack().addNote({ midi: 60, ticks: 3 * ppq, durationTicks: 3 * ppq });
  const bytes = Buffer.from(midi.toArray());
  const source = {
    format: "midi", media_type: "audio/midi", bytes: bytes.length, source_id: "s_example", sha256: "",
    candidate: { candidate_id: "c_example", title: "MIDI", found_by: "attachment" },
  } as const;
  const { record } = await readers.midi.read(source, bytes, "note_events", { track: 0, start_beat: 3, end_beat: 6 });
  assert.deepEqual(record.payload?.tempo, [{ beat: 2, bpm: 120, micros_per_quarter: 500000 }, { beat: 4, bpm: 240, micros_per_quarter: 250000 }]);
  assert.deepEqual(record.payload?.meter, [{ beat: 0, signature: [4, 4] }, { beat: 4, signature: [3, 4] }]);
});

test("MIDI inspection suggests a first range with notes even when the track opens with rests", () => {
  const midi = new midiModule.Midi();
  const ppq = midi.header.ppq;
  midi.addTrack().addNote({ midi: 86, ticks: 34.5 * ppq, durationTicks: 0.5 * ppq });
  const bytes = Buffer.from(midi.toArray());
  const source = {
    format: "midi", media_type: "audio/midi", bytes: bytes.length, source_id: "s_example", sha256: "",
    candidate: { candidate_id: "c_example", title: "Orchestra", found_by: "attachment" },
  } as const;
  assert.deepEqual(readers.midi.inspect(source, bytes, pdfViews), {
    tracks: [{ track: 0, name: "", instrument: "acoustic grand piano", channel: 0, notes: 1, first_note_beat: 34.5 }],
    duration_beats: 35, suggested_read: { view: "note_events", range: { track: 0, start_beat: 32, end_beat: 35 } },
  });
});

test("portable browser discovers and downloads a script-generated MIDI file", { skip: !browserAvailable() }, async () => {
  const url = "https://humhum-fixture.example/";
  const bytes = Buffer.from(`<!doctype html><title>Fixture</title><div id="panel"></div>
    <button hidden>Download hidden</button><button disabled>Download disabled</button>
    <button>Download duplicate</button><button>Download duplicate</button>
    <script>
      const link = document.createElement('a');
      link.href = URL.createObjectURL(new Blob([Uint8Array.from([${Array.from(midi)}])],{type:'audio/midi'}));
      link.download = 'score.mid';
      link.textContent = 'Download MIDI';
      document.getElementById('panel').append(link);
    </script>`);
  const acquire = async () => ({ url, bytes, contentType: "text/html" });
  const rendered = await browsePublic(url, undefined, acquire);
  assert.deepEqual(rendered.browserActions, ["Download MIDI"]);
  const download = await browsePublic(url, "Download MIDI", acquire);
  assert.deepEqual(download.bytes, midi);
});

test("configuration verification reuses a matched record without another provider request", async () => {
  const root = await mkdtemp(join(tmpdir(), "humhum-capability-"));
  try {
    const model = fixture("gemini-4-hydrogen");
    const settings = { proxyMode: "direct", noProxy: "" } as AgentSettings;
    let requests = 0;
    const transport = { baseUrl: "https://generativelanguage.googleapis.com/v1beta", apiKey: "isolated-test",
      fetch: async () => { requests++; throw new Error("unexpected network"); } };
    const key = capabilityKey(model, settings, transport);
    const profile = { connectionVerified: true, images: false, nativeSearch: "google", urlContext: true };
    await writeFile(join(root, key + ".json"), JSON.stringify(profile));
    for (let step = 0; step < 5; step++) assert.deepEqual(await verifyCapabilities(root, model, settings, transport), profile);
    const customModel = fixture("gpt-6.2-sol");
    const compatible = { ...transport, baseUrl: "https://compatible.example/v1" };
    const visionProfile = { connectionVerified: true, images: true, nativeSearch: undefined, urlContext: false };
    await writeFile(join(root, capabilityKey(customModel, settings, compatible) + ".json"), JSON.stringify(visionProfile));
    assert.deepEqual(await loadCapabilities(root, customModel, settings, compatible), visionProfile);
    assert.equal(requests, 0);
    assert.notEqual(capabilityKey(model, settings, { ...transport, apiKey: "rotated-test" }), key);
  } finally { await rm(root, { recursive: true, force: true }); }
});

test("MXL notation preserves tie continuations without retriggering the note", async () => {
  const root = await mkdtemp(join(tmpdir(), "humhum-score-"));
  try {
    const score = `<score-partwise version="4.0"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
      <part id="P1"><measure number="1"><attributes><divisions>2</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
      <note><pitch><step>C</step><octave>4</octave></pitch><duration>8</duration><tie type="start"/></note></measure>
      <measure number="2"><note><pitch><step>C</step><octave>4</octave></pitch><duration>2</duration><tie type="stop"/></note>
      <note><pitch><step>D</step><octave>4</octave></pitch><duration>6</duration></note></measure></part></score-partwise>`;
    const archive = zipSync({
      "META-INF/container.xml": Buffer.from('<container><rootfiles><rootfile full-path="score.xml"/></rootfiles></container>'),
      "score.xml": Buffer.from(score),
    });
    const store = new ReferenceStore(root);
    const attached = await store.candidate({ attachment: "sheet", title: "exercise.mxl", found_by: "attachment" }, Buffer.from(archive));
    const { source, bytes } = await store.acquire(attached.candidate_id);
    const first = (await readers.mxl.read(source, bytes, "notation", { part: 0, start_measure: 1, count: 1 })).record;
    assert.equal(first.notes?.[0]?.duration_beats, 5);
    const second = (await readers.mxl.read(source, bytes, "notation", first.next_range!)).record;
    assert.deepEqual(second.notes?.map(({ pitch, start_beat }) => [pitch, start_beat]), [[62, 1]]);
  } finally { await rm(root, { recursive: true, force: true }); }
});
test("an explicitly selected provider returns candidates with links kept out of long model payloads", async () => {
  const signed = "https://example.org/music.pdf?token=" + "abcdef".repeat(70);
  const result = await discoverSources({ id: "backup", search: async () => [{ url: signed, title: "Score" }] }, { query: "sample" });
  assert.equal(result.backend, "backup");
  const raw = { result: { candidates: [{ candidate_id: "c_sample", ...result.hits[0], found_by: "backup" }] } };
  assert.deepEqual(sourceResultForModel(raw), { result: { candidates: [
    { candidate_id: "c_sample", title: "Score", domain: "example.org", file: "pdf" },
  ] } });
  assert.equal(raw.result.candidates[0]!.url, signed);
});

test("long score images expose page-like tiles instead of sending an unreadable whole image", async () => {
  const canvas = loadCanvas().createCanvas(800, 4500);
  const bytes = canvas.toBuffer("image/png");
  const source = {
    format: "image", media_type: "image/png", bytes: bytes.length, source_id: "s_example", sha256: "",
    candidate: { candidate_id: "c_example", title: "Score image", found_by: "attachment" },
  } as const;
  const tiles = imageTiles(imageDimensions(bytes, source.media_type));
  assert(tiles.length > 2);
  const second = await readers.image.read(source, bytes, "image", { tile: 2 });
  assert.deepEqual(second.record.next_range, { tile: 3 });
  assert.deepEqual(second.record.payload?.region, tiles[1]);
  assert(Array.isArray(second.media) && second.media[0]?.type === "file" && second.media[0].mediaType === "image/jpeg");
});

test("transparent score images retain dark notation against a readable background", async () => {
  const canvas = loadCanvas();
  const original = canvas.createCanvas(64, 64);
  const ink = original.getContext("2d");
  ink.fillRect(12, 28, 40, 8);
  const bytes = original.toBuffer("image/png");
  const source = {
    format: "image", media_type: "image/png", bytes: bytes.length, source_id: "s_example", sha256: "",
    candidate: { candidate_id: "c_example", title: "Score image", found_by: "attachment" },
  } as const;
  const result = await readers.image.read(source, bytes, "image", {});
  const file = Array.isArray(result.media) && result.media[0];
  assert(file && file.type === "file" && file.data instanceof Uint8Array);
  const preview = canvas.createCanvas(64, 64).getContext("2d");
  preview.drawImage(await canvas.loadImage(Buffer.from(file.data)), 0, 0);
  assert(preview.getImageData(8, 8, 1, 1).data[0]! > 240);
  assert(preview.getImageData(32, 32, 1, 1).data[0]! < 16);
});
