import { pathToFileURL } from "node:url";
import { join } from "node:path";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import assert from "node:assert/strict";
const start = performance.now();
const lib = (name) => import(pathToFileURL(join(process.argv[2], "packages", name, "dist", "index.js")).href);
const k = await lib("core");
const { JSBackend } = await lib("backend-js");
k.env.setBackend(JSBackend.create());
console.log("Kandle cold import ms", performance.now() - start);
const source = readFileSync(
  new URL("../../apps/desktop/agent/execution/script/environment.js", import.meta.url),
  "utf8",
);
const js = runInNewContext(source + "\naudio.spectrum", {
  __initial: JSON.stringify({ view: {}, methods: [], seed: 0 }),
});
for (const n of [1024, 8192, 32768]) {
  const x = Array.from({ length: n }, (_, i) => 0.6 * Math.sin((2 * Math.PI * 20 * i) / n));
  for (const [method, impl] of Object.entries({
    js,
    kandle: (x) => {
      let values;
      k.tidy(() => {
        values = Array.from(
          k.fft.rfft(k.tensor(x)).abs().dataSync(),
          (v, i) => (v * (i === 0 || i === n / 2 ? 1 : 2)) / n,
        );
      });
      return values;
    },
  })) {
    const samples = [];
    for (let i = 0; i < 15; i++) {
      const t = performance.now(),
        v = impl(x);
      samples.push(performance.now() - t);
      assert.ok(Math.abs(v[20] - 0.6) < 1e-5);
    }
    console.log(
      n,
      method,
      samples
        .slice(4)
        .sort((a, b) => a - b)[5]
        .toFixed(3),
    );
  }
}
