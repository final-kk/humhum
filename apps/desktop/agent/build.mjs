import { build } from "esbuild";
import { cp, mkdir, readdir, readFile, writeFile } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = dirname(dirname(fileURLToPath(import.meta.url)));
const output = resolve(app, "../../target/humhum-agent");
await mkdir(output, { recursive: true });
const main = resolve(output, "main.cjs");
await build({
  entryPoints: [resolve(app, "agent/main.ts")],
  outfile: main,
  platform: "node",
  bundle: true,
  format: "cjs",
  target: "node26",
  logLevel: "warning",
});

const runtime = resolve(output,"agent-readers/script");
await mkdir(runtime,{recursive:true});
await build({entryPoints:[resolve(app,"agent/execution/script/worker.ts")],outfile:resolve(runtime,"worker.cjs"),
  platform:"node",bundle:true,format:"cjs",target:"node26",external:["typescript"]});
await build({entryPoints:[resolve(app,"agent/execution/script/mcp.ts")],outfile:resolve(runtime,"mcp.cjs"),
  platform:"node",bundle:true,format:"cjs",target:"node26"});
await cp(process.execPath,resolve(output,"agent-readers",process.platform==="win32"?"node.exe":"node"));
const scripts = await Promise.all(["environment", "standard"].map(name =>
  readFile(resolve(app, "agent/execution/script", name + ".js"), "utf8")));
await writeFile(resolve(runtime, "environment.js"), scripts.join("\n"));
const compiler=resolve(app,"node_modules/typescript/lib");
await mkdir(resolve(runtime,"node_modules/typescript"),{recursive:true});
await cp(resolve(compiler,"typescript.js"),resolve(runtime,"node_modules/typescript/index.js"));
for(const name of await readdir(compiler)) if(name.startsWith("lib.")&&name.endsWith(".d.ts"))
  await cp(resolve(compiler,name),resolve(runtime,name));
if (process.argv.includes("--portable")) {
  const executable = resolve(output, process.platform === "win32" ? "humhum-agent.exe" : "humhum-agent");
  const config = resolve(output, "sea.json");
  await writeFile(config, JSON.stringify({
    main,
    mainFormat: "commonjs",
    output: executable,
    disableExperimentalSEAWarning: true,
    execArgv: ["--use-system-ca"],
    execArgvExtension: "none",
  }));
  execFileSync(process.execPath, [`--build-sea=${config}`], { stdio: "inherit" });
  const modules = resolve(app, "node_modules");
  const readers = resolve(output, "agent-readers/node_modules");
  const native = (await readdir(resolve(modules, "@napi-rs"))).filter(name => name.startsWith("canvas-"));
  for (const name of ["pdfjs-dist", "playwright-core", "@napi-rs/canvas", ...native.map(name => "@napi-rs/" + name)]) {
    await cp(resolve(modules, name), resolve(readers, name), { recursive: true });
  }
  console.log(executable);
}
