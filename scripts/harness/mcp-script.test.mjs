import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { jsonRpc, withProject } from "./project.mjs";

test("MCP Tools and Script share the daemon and composition contract", async () => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-mcp-script-"));
  try {
    await withProject(dir, async (tools, addr, list) => {
      const names = (await list()).map(t => t.name);
      assert.equal(names.length,84);
      assert(names.includes("start_composition") && names.includes("run_generator"));
      const create = (await list()).find(t=>t.name==="new_project").inputSchema;
      assert(create.properties.model && !create.required.includes("model"));
      assert(!names.includes("execute_script") && !names.includes("pin_source"));
      assert.equal((await tools("inspect_composition")).model, null);
      const source = await tools("add_track", { name: "Keys", kind: "instrument" });
      const duplicate = { type: "duplicate_tracks", track_ids: [source.track_id], placement: "group", copies: 2 };
      const preview = await tools("apply_project_edits", {
        preview: true, steps: [{ tool: "edit_arrangement", args: duplicate }],
      });
      assert.equal(preview.preview, true);
      assert.equal((await tools("get_project_overview")).tracks.length, 1);
      const copied = await tools("edit_arrangement", duplicate);
      assert.equal(copied.duplicates[0].source_track_id, source.track_id);
      assert.equal(new Set(copied.duplicates[0].track_ids).size, 2);
      assert.equal((await tools("get_project_overview")).tracks.length, 3);
      await tools("start_composition", {model:"linked"});
      assert.deepEqual((await tools("inspect_composition")).available_operations, ["bind","refresh","bake"]);
      await assert.rejects(tools("start_composition",{model:"merge"}), /already has/);
      await assert.rejects(tools("new_project",{name:"invalid",model:"invalid"}));
      for (const model of ["score","linked","layered","merge","procedural"]) {
        assert.equal((await tools("new_project",{name:model,model})).model, model);
        const state = await tools("inspect_composition");
        assert.equal(state.model,model);
        assert.equal(state.generator_available,model==="procedural");
      }
      await assert.rejects(tools("publish_program"),/unknown tool/);
      await assert.rejects(tools("apply_project_edits",{steps:[{tool:"publish_program",args:{}}]}), /Internal edit/);

      const child = spawn(resolve(process.env.HUMHUM_SPIKE_BIN ?? "target/debug","humhum-mcp.exe"),
        ["--addr",addr,"--mode","script","--script-runtime",resolve("target/humhum-agent/agent-readers")],
        {windowsHide:true,stdio:['pipe','pipe','inherit']});
      try {
        const rpc = jsonRpc(child);
        await rpc("initialize", {protocolVersion:"2025-11-25"});
        const call = async (name, args = {}) => {
          const result = await rpc("tools/call", {name, arguments:args});
          if (result.isError) throw Error(result.content[0].text);
          return JSON.parse(result.content[0].text);
        };
        const script = (code,mode) => call("execute_script",{code,mode});
        assert.deepEqual((await rpc("tools/list",{})).tools.map(t=>t.name).sort(),
          ["close_project","execute_script","get_workspace","inspect_api","new_project","open_project","run_generator","save_project","start_composition"]);
        await assert.rejects(call("add_track",{name:"Hidden"}),/unknown tool/);
        await call("close_project");
        await call("open_project",{file_path:"procedural"});
        const studio = await call("inspect_api",{query:"studio"});
        assert(studio.includes("editComposition") && !studio.includes("pinSource") && !studio.includes("listen"));
        assert.equal((await call("inspect_api",{query:"composition"})).model,"procedural");
        const code = "project.tracks.push({name:'Keys',preset:'electric_piano',volumeDb:-8,clips:[{name:'A',start:0,duration:4,notes:[{pitch:60,start:0,duration:1,velocity:90}]}]});";
        assert.equal((await script(code,"check")).checked,true);
        await assert.rejects(script("const x:number = 'oops';","check"));
        await assert.rejects(script("await audio.listen({});","check"));
        assert(!JSON.stringify(await call("inspect_api",{query:"Audio"})).includes("listen("));
        const vocal = JSON.stringify(await call("inspect_api",{query:"vocal.paint"}));
        assert(vocal.includes("predictionSteps") && vocal.includes("durationPercent") && !vocal.includes("audition("));
        await assert.rejects(script('await vocal.audition("v","c","p","n",null)',"check"));
        const tuning = 'vocal.paint("v","c",{start:1,end:2,mode:"absolute",parameter:"pitch_cents",points:[{beat:1,value:6400}]});';
        assert.equal((await script(tuning,"check")).checked,true);
        await assert.rejects(script("await studio.addTrack({name:'X',kind:'instrument'});","preview"));
        assert.equal((await script(code,"preview")).edit.preview,true);
        assert.equal((await tools("get_project_overview")).tracks.length,0);
        const created = await script(code,"run");
        assert(created.edit.committed_version);
        const data = await script("print(project.tracks[0].clips[0].id, track('Keys').clips[0].notes[0].velocity);");
        const clip_id = data.printed.flat()[0];
        assert.equal(data.printed.flat()[1],90);
        const inspected = await script("print((await studio.inspectComposition({})).model);");
        assert.equal(inspected.printed.flat()[0],"procedural");
        const rendered = await script("const mix = await audio.render({start:0,end:4}); print(mix.master.peakDbfs);");
        assert(Number.isFinite(rendered.printed.flat()[0]));
        await assert.rejects(script("project.edit('publish_program',{});"));
        const program = {clip_id,code:"return [{key:'lead',pitch:64,start:0,duration:1,velocity:99}];",seed:42,replace_manual:true};
        assert.equal((await call("run_generator",{...program,preview:true})).generated,1);
        assert.equal((await tools("get_project_overview")).revision,created.edit.committed_version.revision);
        assert.equal((await call("run_generator",program)).programRevision,1);
        assert.equal((await call("run_generator",{clip_id})).programRevision,2);
        const toolsChild = spawn(resolve(process.env.HUMHUM_SPIKE_BIN ?? "target/debug","humhum-mcp.exe"),
          ["--addr",addr,"--script-runtime",resolve("target/humhum-agent/agent-readers")], {windowsHide:true});
        try {
          const direct = jsonRpc(toolsChild);
          await direct("initialize",{protocolVersion:"2025-11-25"});
          const reply = await direct("tools/call",{name:"run_generator",arguments:{clip_id,preview:true}});
          assert.equal(reply.isError,false,reply.content[0].text);
          assert.equal(JSON.parse(reply.content[0].text).programRevision,3);
        } finally { toolsChild.kill(); }
        await call("save_project");
        await call("close_project");
        await call("open_project",{file_path:"procedural"});
        const saved = await tools("inspect_composition",{clip_id,source:true});
        assert.equal(saved.model,"procedural");
        assert.equal(saved.occurrences[0].program.source,program.code);
        assert.equal((await call("new_project",{name:"ordinary"})).model,null);
        assert.equal((await tools("inspect_composition")).model,null);
        await assert.rejects(call("run_generator",program),/procedural project/);
        await call("start_composition",{model:"score",intent:"off"});
        const score = await call("inspect_api",{query:"composition"});
        assert.equal(score.intent,"off");
        const schema = await call("inspect_api",{query:"studio.editComposition#Operation"});
        assert(JSON.stringify(schema).includes("transform"));
        assert(!JSON.stringify(schema).includes("record_layer"));
        await assert.rejects(script("await studio.addTrack({name:'Keys',kind:'instrument'}); throw Error('after write');"), /Already committed/);
        assert.equal((await tools("get_project_overview")).tracks.length,1);
        const op={code:"project.edit('add_track',{kind:'instrument',name:'Bass'});",operation_id:"add-bass"};
        await call("execute_script",op);
        assert.equal((await call("execute_script",op)).edit.replayed,true);
        assert.equal((await tools("get_project_overview")).tracks.length,2);
        await assert.rejects(call("execute_script",{...op,code:op.code.replace("Bass","Flute")}),/different edit content/);
      } finally {
        child.kill();
      }
    });
  } finally {
    await rm(dir,{recursive:true,force:true,maxRetries:5});
  }
});
