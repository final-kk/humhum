import { createRequire } from "node:module";
import { runInNewContext } from "node:vm";
import { performance } from "node:perf_hooks";
import assert from "node:assert/strict";

// QuickJS is only a benchmark dependency. Pass a package root with quickjs-emscripten installed.
const { getQuickJS } = createRequire(import.meta.url)(requireFrom(process.argv[2], "quickjs-emscripten"));
function requireFrom(path, name) {
  return createRequire(import.meta.url).resolve(name, { paths: [path || process.cwd()] });
}
const wasm = await getQuickJS();
const runs = [];
for (const count of [300, 8000, 50000]) {
  const tracks = Array.from({ length: 10 }, (_, i) => ({
    name: "Part " + i,
    notes: Array.from({ length: count / 10 }, (_, j) => ({
      pitch: 40 + (j % 39),
      start: j * 0.25,
      duration: 0.23,
      velocity: 80 + i,
    })),
  }));
  const input = JSON.stringify(tracks);
  for (const [task, body] of Object.entries({
    read: "return tracks.map(t=>t.notes.reduce((a,n)=>a+n.velocity,0))",
    edit: "for(const t of tracks) for(const n of t.notes){n.pitch+=5;n.velocity+=Math.round(4*Math.sin(n.start))}return tracks",
    generate: "return Array.from({length:" + count + "},(_,i)=>[i/4,48+(i%12),0.25,60+(i%37)])",
  })) {
    const code = "JSON.stringify((tracks=>{" + body + "})(JSON.parse(" + JSON.stringify(input) + ")))";
    let expected;
    for (const [engine, exec] of Object.entries({
      vm: () =>
        runInNewContext(code, Object.create(null), {
          timeout: 5000,
          contextCodeGeneration: { strings: false, wasm: false },
        }),
      quickjs: () => wasm.evalCode(code, { memoryLimitBytes: 192 * 1024 * 1024 }),
    })) {
      const samples = [];
      for (let i = 0; i < 9; i++) {
        const start = performance.now();
        const result = exec();
        if (i > 1) samples.push(performance.now() - start);
        expected ??= result;
        assert.ok(result === expected, "engine disagreement");
      }
      runs.push({
        count,
        task,
        engine,
        medianMs: +samples.sort((a, b) => a - b)[3].toFixed(2),
        bytes: expected.length,
      });
    }
  }
}
console.log(JSON.stringify({ node: process.version, runs }, null, 2));
