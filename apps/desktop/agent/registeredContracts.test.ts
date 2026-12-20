import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import test from "node:test";
import { agentSpec, toHost } from "./composition/shared/musicContract.ts";
import { argumentTypes } from "./runtime/scripting/schemaTypes.ts";
import { Executor } from "./runtime/scripting/executor.ts";
import { plan } from "./execution/script/project.ts";
import { camel, snake, transform, type Row } from "./runtime/receipts/data.ts";
import type { ToolSpec } from "./protocol.ts";

import {specialize} from "./composition/registry.ts";
test("registered Rust contracts reach both modes, including flattened VST selectors", async () => {
  const base = fileURLToPath(new URL("../../../target/humhum-agent/agent-readers/script", import.meta.url));
  const registry: ToolSpec[] = JSON.parse(
    execFileSync("cargo", ["run", "--quiet", "-p", "humhum-mcp", "--example", "agent_contracts"], {
      cwd: fileURLToPath(new URL("../../../", import.meta.url)),
      encoding: "utf8",
      maxBuffer: 8000000,
    }),
  ).map(agentSpec);
  const original=registry.find(t=>t.name==="edit_composition")!;
  for(const model of ["score","linked","procedural","layered","merge"] as const){
    const spec=specialize(original,{model,intent:"context"});
    const schema=JSON.stringify(spec.inputSchema);
    assert.equal(schema.includes('"record_layer"'),model==="layered");
    assert.equal(schema.includes('"bind"'),model==="linked");
    assert.equal(schema.includes('"transform"'),model==="score");
    assert.equal(schema.includes('"rebase"'),["layered","merge"].includes(model));
  }
  const check = (tool: string, args: Row) =>
    toHost(tool, args, registry.find((t) => t.name === tool)!, registry);
  assert.deepEqual(check("get_clip",{track_id:"t",clip_id:"c",fields:["id","start","duration","notes"]}).fields,
    ["id","start_beat","duration_beats","notes"]);
  const effect = { type: "external_vst3", plugin_id: "p_replika" };
  const args = { action: "insert", target: "master", effect };
  const tool = "edit_effect_chain";
  assert.deepEqual(check(tool, args), args);
  assert.throws(() => check(tool, { ...args, effect: { plugin_id: "p" } }), /type/);
  assert.throws(() => check(tool, { ...args, effect: { ...effect, bogus: true } }), /bogus/);
  assert.throws(() => check("find_vocal_voices", { voice_type: "female" }), /available/);
  check("find_vocal_voices", { language: "zh" });
  check("find_vocal_voices", { scope: "available", voice_type: "female" });
  const view = { tracks: [], sections: [] };
  assert.deepEqual(plan(view, view, [{ kind: "edit", tool, args: transform(args, camel) }], registry), [
    { tool, args },
  ]);
  const exec = new Executor(base);
  const calls: Row[] = [];
  const signatures = argumentTypes(registry);
  assert.doesNotMatch(signatures.definitions, /\bundefined\b/);
  const run = (code: string) =>
    exec.run(
      code,
      registry.map((t) => camel(t.name)),
      view,
      async (method, args) => {
        calls.push(check(snake(method), transform(args, snake)));
        return {};
      },
      false,
      1,
      signatures,
    );
  try {
    await run("await studio.editEffectChain(" + JSON.stringify(transform(args, camel)) + ")");
    assert.deepEqual(calls, [args]);
    await assert.rejects(
      run("await studio.editEffectChain({target:'master',action:'insert',effect:{pluginId:'p'}})"),
      /TS\d+/,
    );
    await assert.rejects(run("await studio.findVocalVoices({voiceType:'female'})"), /TS\d+/);
    await assert.rejects(run("print((await studio.renderAndAnalyze({})).scoreReview?.flaggedClips.length)"), /TS2339/);
    await assert.rejects(run("print((await studio.exportAudio({path:'mix.wav',format:'wav24',sampleRate:48000,stems:false})).durationSeconds)"),/TS2339/);
    assert.equal(calls.length, 1);
  } finally {
    exec.close();
  }
});
