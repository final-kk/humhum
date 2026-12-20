import { strict as assert } from "node:assert";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import test from "node:test";
import { fixture } from "./fixtures.ts";
import type { StartRequest } from "./protocol.ts";
import type { Row } from "./runtime/receipts/data.ts";
import { Workspace } from "./runtime/memory/workspace.ts";
import { historyMessages, memoryFacts } from "./runtime/context/conversation.ts";

test("single live turn switches from scripts to tools and back with the same committed identity", { timeout: 25000 }, async t => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-switch-"));
  t.after(() => rm(dir, { force: true, recursive: true }));
  const initial=await Workspace.open(dir);
  initial.book.scripts.groove="const beats=4;";
  initial.book.forms={groove:{meter:"previous"}};
  await initial.flush();
  const bodies: Row[] = [];
  const track = "12345678-0000-4000-8000-123456789012";
  const code = "await studio.updateMixer({target:project.tracks[0].id,volumeDb:-6}); print(project.tracks[0].id)";
  const script = { name: "execute_script", args: { operationId: "gain-1", include:["groove"], acceptFormChange:true,code, summary: "set gain" } };
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = JSON.parse(Buffer.concat(chunks).toString());
    bodies.push(body);
    const id = JSON.stringify(body.contents).match(/@t[0-9]+/)?.[0];
    const issue=events.find(e=>e.name==="memory" && e.kind==="tool_result")?.result.failures[0].id;
    const calls = [
      [script],
      [{name:"get_track",args:{track_id:id}}, {name:"working_memory",args:{goal:"keep the waltz"}}],
      [script],
      [{name:"memory",args:{}}],
      [{name:"memory",args:{issue,status:"resolved",value:"Read the track again"}}],
    ][bodies.length-1];
    const parts = calls ? calls.map(functionCall => ({ functionCall })) : [{text:"Finished."}];
    const response = {candidates:[{content:{parts,role:"model"},finishReason:"STOP"}],
      usageMetadata:{promptTokenCount:3000,candidatesTokenCount:20,totalTokenCount:3020}};
    res.writeHead(200, {"Content-Type":"text/event-stream"});
    res.end("data: " + JSON.stringify(response) + "\n\n");
  });
  t.after(() => { server.closeAllConnections(); server.close(); });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const start: StartRequest = {
    kind: "run", turnId: "same", prompt: "Set the gain once", context: {},
    settings: { chat: fixture("gemini-4-hydrogen", "http://127.0.0.1:" + address.port + "/v1beta"),
      listen: null, promptScript: "", proxyMode:"direct",proxyUrl:"",noProxy:"" },
    tools: ["update_mixer","get_track","working_memory"].map(name => ({
      name,description:name,inputSchema:{type:"object",additionalProperties:true},
    })),
    history:{schema:3,memoryScope:'["p","main","context","0/0"]',
      memory:{summary:"obsolete-swing",facts:[],coveredTurns:100},turns:[]},resultDirectory:dir,
  };
  const child = spawn(process.execPath, [resolve("../../target/humhum-agent/main.cjs")], {timeout:20000});
  t.after(() => { child.kill(); });
  const send = (m: unknown) => child.stdin.write(JSON.stringify(m)+"\n");
  const events: Row[] = [];
  const targets: string[] = [];
  let revision = 1;
  let stderr = "";
  child.stderr.on("data",chunk => { stderr += chunk; });
  send(start);
  for await (const line of createInterface({input:child.stdout})) {
    const m = JSON.parse(line);
    if (m.kind === "event") {
      events.push(m.event);
      if (["done","failed"].includes(m.event.kind)) child.stdin.end();
      continue;
    }
    let result;
    const version = { session_id:"instance", branch:"main", sequence:revision, revision };
    if (m.method === "snapshot") {
      result = {requestedMode:bodies.length === 0 ? undefined : bodies.length === 1 ? "tools" : "script", version, project_id:"p",project_name:"song",
        creativeMemory:{revision:"0/3",generation:"0/1",entries:[
          {note:{key:"groove",scope:"project",value:"current-straight"},source:"user"},
          {note:{key:"elsewhere",scope:"section",target:"other",value:"hidden-section"},source:"user"}]},
        references:[],listenAssets:[],transport:{generation:0}};
    } else if (m.method === "reads") {
      result = m.calls.map((c:Row) => c.name === "get_project_overview" ? {
        project_id:"p",project_name:"song",active_branch:"main",revision,tracks:[{id:track}],
        global:{tempo_map:[{beat:0,bpm:120}],time_signatures:[{beat:0,numerator:4,denominator:4}]}, master:{volume_db:0}, constraints:[],
      } : {id:track,name:"piano",kind:"instrument",mixer:{volume_db:0,pan:0},clips:[]});
    } else if (m.name === "update_mixer") {
      targets.push(m.input.target);
      revision++;
      result = {committed_version:{...version,revision,sequence:revision}};
    } else {
      assert.equal(m.name,"get_track");
      assert.equal(m.input.track_id,track);
      result = {error:"track inspection failed"};
    }
    send({kind:"response",id:m.id,result});
  }
  const final = events.at(-1);
  assert.equal(final?.kind,"done",stderr + JSON.stringify(final));
  assert.deepEqual(targets,[track],JSON.stringify(events.filter(e=>e.kind==="tool_result")));
  assert.deepEqual(events.filter(e=>e.kind==="state_sync").map(e=>e.harnessMode),["script","tools","script","script","script","script"]);
  assert.doesNotMatch(JSON.stringify(bodies),/obsolete-swing|hidden-section/);
  assert.match(JSON.stringify(bodies[0]),/current-straight/);
  assert.equal(final.history.turns.length,1);
  assert.equal(final.history.turns[0].id,"same");
  assert.equal(final.history.work.goal, "keep the waltz");
  const facts = memoryFacts(final.history.turns[0]);
  assert.ok(facts.some(f => f.error === "track inspection failed"));
  assert.ok(facts.some(f => Array.isArray(f.committed) && f.committed[0] === 2));
  assert.match(JSON.stringify(bodies[3].contents), /replayed/);
  assert.equal(events.find(e => e.kind === "tool_result" && e.name === "memory")?.result.task_notes.goal, "keep the waltz");
  assert.match(JSON.stringify(bodies[2].contents), /track inspection failed/);
  assert.doesNotMatch(JSON.stringify(bodies[1].tools), /execute_script/);
  assert.match(JSON.stringify(bodies[2].tools), /execute_script/);
  const reopened = await Workspace.open(dir);
  assert.equal(reopened.recall().recent[0].revision,2);
  assert.notEqual(reopened.book.forms?.groove.meter,"previous");
  assert.equal(events.filter(e=>e.kind==="tool_result" && e.result.acknowledged?.includes("groove")).length,1);
  const resolved = reopened.recall();
  assert.equal(reopened.book.failures.length,1);
  assert.equal(events.filter(e=>e.kind==="tool_result" && e.name==="memory").at(-1)?.result.ok,true);
  assert.equal(resolved.failures.length,0);
  assert.equal(resolved.resolved[0].note,"Read the track again");
  const portable = historyMessages(final.history,final.history.turns[0].model,"tools");
  assert.ok(!portable.some(m=>m.role==="tool"));
  assert.match(JSON.stringify(portable),/replayed/);
});
