import { ShortIds } from "./runtime/receipts/shortIds.ts";
import { fromHost,toHost } from "./composition/shared/musicContract.ts";
import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer, type ServerResponse } from "node:http";
import { test, type TestContext } from "node:test";
import { mkdtemp, readFile, writeFile, rm } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { fixture } from "./fixtures.ts";
import { generateAudio } from "./media/audio.ts";
import { decide } from "./media/decision.ts";
import { run, withMediaTools } from "./runtime/loop/run.ts";
import { scriptSurface } from "./execution/script/surface.ts";
import { methods } from "./execution/script/types.ts";
import { argumentTypes } from "./runtime/scripting/schemaTypes.ts";
import type { StartRequest } from "./protocol.ts";
import { continuationIssue } from "../src/components/Studio/musicSource.ts";

type Row=Record<string,any>;
const settings={proxyMode:"direct" as const,proxyUrl:"",noProxy:""};
const spec=(name:string)=>({name,description:name,inputSchema:{type:"object",additionalProperties:true}});
const music=spec("generate_music_clip"),decision=spec("judge_audio");
const questions={keep_A_B:{type:"choice",criteria:{A_b:"One",B_C:"Two"},instructions:"Which?"}};
async function mock(t:TestContext,respond:(res:ServerResponse,body:Row,path?:string)=>void){
  const dir=await mkdtemp(join(tmpdir(),"humhum-media-"));
  const server=createServer(async(req,res)=>{
    const chunks=[];
    for await(const c of req)chunks.push(c);
    respond(res,JSON.parse(Buffer.concat(chunks).toString()),req.url);
  });
  server.listen(0,"127.0.0.1");
  await once(server,"listening");
  t.after(async()=>{server.closeAllConnections();server.close();await rm(dir,{recursive:true,force:true});});
  const addr=server.address();
  assert.ok(addr&&typeof addr==="object");
  return {dir,url:"http://127.0.0.1:"+addr.port+"/v1beta"};
}

test("choice labels, content order and answer distributions survive Decisions transport",async t=>{
  let sent:Row={};
  const answers={keep_A_B:{type:"choice",choice:"A_b",probabilities:{A_b:0.7,B_C:0.3}}};
  const {dir,url}=await mock(t,(res,body,path)=>{
    assert.equal(path,"/v1beta/decisions");sent=body;
    res.end(JSON.stringify({answers,usage:{total_input_tokens:15}}));
  });
  const path=join(dir,"sample.wav");
  await writeFile(path,"sample");
  const model=fixture("gemini-decision-2",url);
  const result=await decide({kind:"decision",settings,model,questions,input:[
    {type:"text",text:"A"},{type:"audio",asset:{path,mime_type:"audio/wav"}},{type:"text",text:"B"}
  ]});
  assert.deepEqual(sent.questions,questions);
  assert.deepEqual(sent.input,[{type:"text",text:"A"},{type:"audio",mime_type:"audio/wav",data:"c2FtcGxl"},{type:"text",text:"B"}]);
  assert.deepEqual(result.answers,answers);
  assert.equal(sent.model,"gemini-decision-2");
});

test("Lyria storage is opt in, reference and continuation are exclusive and errors never retry",async t=>{
  const calls:Row[]=[];
  const {dir,url}=await mock(t,(res,body,path)=>{
    assert.equal(path,"/v1beta/interactions");calls.push(body);
    if(body.previous_interaction_id==="expired"){res.writeHead(404);res.end();return;}
    res.end(JSON.stringify({steps:[{type:"model_output",content:[{type:"text",text:"plan"},{type:"audio",mime_type:"audio/wav",data:"UklGRg=="}]}],id:"v"+calls.length}));
  });
  const model=fixture("lyria-4",url);
  const request={kind:"audio" as const,operation:"music" as const,model,settings,text:"Song",output:join(dir,"song.wav")};
  const first=await generateAudio(request);
  assert.deepEqual(calls[0],{model:"lyria-4",input:"Song",store:false});
  assert.equal(first?.continuationId,undefined);
  const ref={store:true,wav:true,referencePath:request.output,sha256:createHash("sha256").update(await readFile(request.output)).digest("hex")};
  const second=await generateAudio({...request,music:ref,output:join(dir,"b")});
  assert.deepEqual(calls[1].response_format,{type:"audio",mime_type:"audio/wav"});
  assert.equal(calls[1].input[1].data,"UklGRg==");
  assert.equal(second?.plan,"plan");
  const third=await generateAudio({...request,music:{store:true,wav:false,previous:second?.continuationId},output:join(dir,"c")});
  assert.equal(third?.continuationId,"v3");
  assert.equal(calls[2].previous_interaction_id,"v2");
  await assert.rejects(generateAudio({...request,music:{...ref,previous:"v3"}}),/不兼容/);
  await assert.rejects(generateAudio({...request,model:fixture("lyria-3.5",url),music:ref}),/不兼容/);
  await assert.rejects(generateAudio({...request,music:{store:true,wav:false,previous:"expired"}}),/过期/);
  assert.equal(calls.length,4);
  const g={artifact_id:"id",source_sha256:"",continuation_id:"v2",model:model.id.slug,provider_id:model.providerId,protocol:"lyria",generated_at_unix:1};
  assert.equal(continuationIssue(model,g),undefined);
  assert.ok(continuationIssue(fixture("lyria-4",url),g));
});

test("scripts replace discoverable schemas and methods together, retaining unrelated tools",()=>{
  const start={settings:{listen:null}} as StartRequest;
  let tools=[spec("get_track")];
  for(const enabled of [[music],[decision,music],[decision],[]]){
    tools=withMediaTools(tools,enabled);
    const {api,system}=scriptSurface(start,tools);
    for(const [name,tool] of [["judgeAudio",decision],["generateMusicClip",music]] as const){
      assert.equal(!!methods(api)[name],enabled.includes(tool));
      assert.equal(system.includes("studio."+name),enabled.includes(tool));
      assert.equal(JSON.stringify(argumentTypes(api)).includes(name),enabled.includes(tool));
    }
    assert.ok(methods(api).getTrack);
  }
});

test("one live turn adds and removes tools at primary request boundaries in both modes",async t=>{
  const bodies:Row[]=[];
  const dispatched:Row[]=[];
  const original=process.argv[1];
  t.after(()=>{process.argv[1]=original;});
  process.argv[1]=fileURLToPath(new URL("../../../target/humhum-agent/main.cjs",import.meta.url));
  const {dir,url}=await mock(t,(res,body)=>{
    bodies.push(body);
    const call=[{name:"list_agent_tools",args:{}},{name:"execute_script",args:{
      summary:"Check judge",code:'const out=await studio.judgeAudio({input:"test",questions:'+JSON.stringify(questions)+'});print(out.answers.keep_A_B.probabilities.A_b);'
    }},
      {name:"inspect_api",args:{query:"studio"}},{name:"list_agent_tools",args:{}}][bodies.length-1];
    res.writeHead(200,{"Content-Type":"text/event-stream"});
    res.end("data: "+JSON.stringify({candidates:[{content:{parts:call?[{functionCall:call}]:[{text:"ok"}],role:"model"},finishReason:"STOP"}],
      usageMetadata:{promptTokenCount:3000,candidatesTokenCount:20,totalTokenCount:3020}})+"\n\n");
  });
  const start:StartRequest={kind:"run",mode:"tools",liveMedia:true,turnId:"test",history:{schema:3,turns:[]},
    settings:{...settings,chat:fixture("gemini-4-hydrogen",url),listen:null,promptScript:""},
    tools:[music,spec("list_agent_tools")],resultDirectory:dir,prompt:"test",context:{}};
  let updates=0;
  await run(start,{event:()=>{},request:async <T>(method:string,data?:Row):Promise<T>=>{
    if(method==="reads")return data!.calls.map(()=>({project_id:"p",project_name:"song",active_branch:"main",
      revision:0,tracks:[],global:{tempo_map:[{beat:0,bpm:120}],time_signatures:[{beat:0,numerator:4,denominator:4}]},
      master:{volume_db:0},constraints:[]})) as T;
    if(method==="tool"&&data?.name==="judge_audio"){
      dispatched.push(data.input);
      return {answers:{keep_A_B:{probabilities:{A_b:0.71923}}}} as T;
    }
    if(method==="media_tools")return [[],[music,decision],[],[decision],[]][updates++] as T;
    if(method==="snapshot")return {requestedMode:[1,2].includes(bodies.length)?"script":"tools",
      project_id:"p",project_name:"song",references:[],listenAssets:[],transport:{generation:0},
      version:{session_id:"instance",branch:"main",sequence:0,revision:0}} as T;
    throw Error(method);
  }});
  assert.deepEqual(dispatched,[{input:"test",questions}]);
  assert.match(JSON.stringify(bodies[2].contents),/0.71923/);
  assert.equal(updates,5);
  assert.equal(bodies.length,5);
  const names=bodies.map(b=>JSON.stringify(b.tools));
  assert.ok(!names[0].includes("generate_music_clip"));
  assert.match(JSON.stringify(bodies[1].systemInstruction),/studio.judgeAudio/);
  assert.match(JSON.stringify(bodies[1].systemInstruction),/studio.generateMusicClip/);
  assert.doesNotMatch(JSON.stringify(bodies[2].systemInstruction),/studio.judgeAudio|studio.generateMusicClip/);
  assert.match(names[3],/judge_audio/);
  assert.doesNotMatch(names[3],/generate_music_clip/);
  assert.doesNotMatch(names[4],/judge_audio|generate_music_clip/);
});

test("audition feedback stays bound to the take and marked text across Tools and Script", async t => {
  const bodies: Row[] = [];
  const { dir, url } = await mock(t, (res, body) => {
    bodies.push(body);
    const parts = bodies.length === 1
      ? [{ functionCall: { name: "list_agent_tools", args: {} } }]
      : [{ text: "ok" }];
    res.writeHead(200, { "Content-Type": "text/event-stream" });
    res.end("data: " + JSON.stringify({
      candidates: [{ content: { parts, role: "model" }, finishReason: "STOP" }],
      usageMetadata: { promptTokenCount: 3000, candidatesTokenCount: 20, totalTokenCount: 3020 },
    }) + "\n\n");
  });
  const start: StartRequest = {
    kind: "run", mode: "tools", turnId: "refine", history: { schema: 3, turns: [] },
    settings: { ...settings, chat: fixture("gemini-4-hydrogen", url), listen: null, promptScript: "" },
    tools: [spec("list_agent_tools"), spec("create_note_candidates")],
    resultDirectory: dir, prompt: "保留🎵，参考这两处", context: {},
    audition: {
      candidate_id: "group", target: { index: 2, name: "B-up", audio_id: "selected-wave" },
      marks: [
        { offset_utf16: 4, index: 2, seconds: 3, project_beat: 96.5 },
        { offset_utf16: 10, index: 1, seconds: 8, project_beat: 106.5 },
        { offset_utf16: 10, index: 0, seconds: 9, project_beat: 108.5 },
      ],
    },
  };
  const history: Row[] = [];
  await run(start, {
    event: (kind, data) => { if (kind === "done") history.push(data!.history as Row); },
    request: async <T>(method: string): Promise<T> => {
      if (method === "snapshot") return {
        requestedMode: bodies.length ? "script" : "tools", project_id: "p", project_name: "song",
        references: [], listenAssets: [], transport: { generation: 0 },
        version: { session_id: "instance", branch: "main", sequence: 0, revision: 0 },
      } as T;
      throw Error(method);
    },
  });
  const prompt = "保留🎵[mark 1]，参考这两处[mark 2][mark 3]";
  assert.equal(bodies.length, 2);
  for (const body of bodies) {
    assert.match(JSON.stringify(body.systemInstruction), /preview-only.*fixed target/);
    const messages = JSON.stringify(body.contents);
    assert.ok(messages.includes(prompt));
    assert.match(messages, /selected-wave/);
    assert.match(messages, /project_beat.*106\.5/);
  }
  assert.equal(history[0].turns[0].request, prompt);
});

test("opaque decision keys do not collide with project fields and continuation IDs expand",()=>{
  const input={questions:{velocity:{type:"choice",instructions:"Compare",criteria:{start:"start",end:"end"}}}};
  assert.deepEqual(toHost("judge_audio",input),input);
  assert.deepEqual(toHost("judgeAudio",input),input);
  const raw={answers:{velocity:{probabilities:{start:0.25,end:0.75}}}};
  assert.deepEqual(fromHost("judge_audio",raw),raw);
  const ids=new ShortIds();
  const id=crypto.randomUUID();
  const code=ids.convert(id,false,"","audio_id");
  assert.notEqual(code,id);
  assert.deepEqual(ids.convert({music:{continue_from:code}},true),{music:{continue_from:id}});
});
