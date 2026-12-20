import { host } from "./host.mjs";
import { dirname, relative, resolve, sep } from "node:path";
import { hydrate } from "../../apps/desktop/agent/execution/script/project.ts";

const collection = dirname(resolve(process.argv[2]));
const h = await host({ collection });
try {
  for (const path of process.argv.slice(2)) {
    const opened = await h.call("open_project", { file_path: relative(collection, resolve(path)).split(sep).join("/") });
    if (!opened.project_id) throw Error(opened.error ?? "Open failed");
    const p = await hydrate((batch) => Promise.all(batch.map((c) => h.call(c.name, c.input))));
    if (p.timeSignatures.some((m) => m.numerator !== 4 || m.denominator !== 4))
      throw Error("Pattern comparison expects 4/4");
    const tracks = p.tracks.map((t) => {
      const notes = t.clips.flatMap((c) => c.notes.map((n) => ({ ...n, start: c.start + n.start })));
      const bars = Array.from({ length: 32 }, (_, i) =>
        notes
          .filter((n) => n.start >= 4 * i && n.start < 4 * (i + 1))
          .map((n) => [n.pitch, Math.round((n.start - 4 * i) * 4)])
          .sort(),
      ).filter((b) => b.length);
      return {
        name: t.name,
        activeBars: bars.length,
        patterns: new Set(bars.map((b) => JSON.stringify(b))).size,
        velocities: new Set(notes.map((n) => n.velocity)).size,
        notes: notes.length,
      };
    });
    console.log(JSON.stringify({ project: path, sections: p.sections.map((s) => s.name), tracks }));
    await h.call("close_project");
  }
} finally {
  await h.stop();
}
