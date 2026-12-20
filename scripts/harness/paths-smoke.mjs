import assert from "node:assert/strict";
import { mkdtemp, mkdir, readFile, readdir, rename, stat } from "node:fs/promises";
import { join } from "node:path";
import { host, lab } from "./host.mjs";

await mkdir(lab, { recursive: true });
const collection = await mkdtemp(join(lab, "paths-"));
let h = await host({ collection });
const call = async (tool, args) => {
  const reply = await h.call(tool, args);
  assert.ok(!reply.error, tool + " " + reply.error);
  return reply;
};
const batch = /^exports\/\d{8}-\d{4}-\d{3}-[a-f0-9]{8}$/;
try {
  const name = "目录验收";
  const project = join(collection, name);
  await call("new_project", { name });
  assert.equal((await call("get_workspace")).active.root, undefined);
  await call("apply_project_edits", {
    steps: [
      { tool: "add_track", as: "keys", args: { name: "Keys", kind: "instrument" } },
      { tool: "write_notes", args: {
        track_id: "$keys", clip_start_beat: 0, clip_duration_beats: 2,
        notes: [{ pitch: 60, start_beat: 0, duration_beats: 1, velocity: 0.75 }],
      } },
    ],
  });
  await call("render_and_analyze");
  assert.ok(!(await readdir(project)).includes("exports"));
  const audio = { path: "Mix.wav", format: "wav24", sample_rate: 48000, stems: true };
  for (const path of [join(project, "escape.wav"), "../escape.wav", "exports/escape.wav", "NUL.wav"]) {
    assert.ok((await h.call("export_audio", { ...audio, path })).error, path);
  }
  const first = await call("export_audio", audio);
  const again = await call("export_audio", audio);
  assert.notEqual(first.path, again.path);
  assert.equal(first.stems.length, 1);
  assert.ok(first.stems[0].startsWith(first.path.replace(/\.wav$/, ".stems/")));
  const midi = await call("export_midi", { path: "Keys.mid" });
  const daw = await call("dawproject", { operation: "export", destination_path: "Keys.dawproject" });
  const pack = await call("export_handoff", { dry: true });
  assert.match(pack.directory, batch);
  for (const path of [first.path, again.path, ...first.stems, midi.path, daw.destination_path]) {
    assert.match(path.split("/").slice(0, 2).join("/"), batch);
    assert.ok((await stat(join(project, path))).size > 0);
  }
  const manifest = await readFile(join(project, pack.directory, "manifest.json"), "utf8");
  const track = JSON.parse(manifest).tracks[0];
  for (const path of [track.stem, track.dry, "arrangement.mid", "arrangement.dawproject", "reference.wav"]) {
    assert.ok((await stat(join(project, pack.directory, path))).size > 0);
  }
  assert.equal((await readdir(join(project, "exports"))).length, 5);
  assert.ok(!(await readdir(project)).some(p => /\.(wav|stems|mid|dawproject)$/i.test(p)));
  await call("import_media", { paths: [first.path], start_beat: 4 });
  await call("save_project");
  await call("close_project");
  // Verify cold reopening after relocation, with no source handles or in-memory asset cache.
  await h.stop();
  h = undefined;
  await rename(project, join(collection, "moved"));
  h = await host({ collection });
  await call("open_project", { file_path: "moved/project.humhum" });
  await call("render_and_analyze");
  await call("new_project", { name: "导入范围" });
  const input = "moved/" + midi.path;
  assert.ok((await h.call("import_media", { paths: [input], start_beat: 0 })).error);
  await call("import_media", { scope: "import", paths: [input], start_beat: 0 });
  console.log("Verified export batches, stems, handoff, import scopes and relocation in", collection);
} finally {
  await h?.stop();
}
