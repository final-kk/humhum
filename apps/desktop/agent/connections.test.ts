import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { generateKeyPairSync, sign } from "node:crypto";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { candidates, enableModel, endpoints, modelKey, supportedLevels, type AgentConfig, type ProviderConnection } from "./modelCatalog.ts";
import { fixture } from "./fixtures.ts";
import { listenTransport } from "./media/listen.ts";
import { discoverModels, testWav } from "./manage.ts";
import { accessToken, logout, sessionFrom, verifyIdentity } from "./providers/subscription.ts";
import { makeTransport } from "./providers/transport.ts";
import { loadCapabilities, verifyCapabilities } from "./providers/modelCapabilities.ts";
import { describeError } from "./runtime/recovery/modelRequests.ts";
import type { StartRequest } from "./protocol.ts";

const direct={proxyMode:"direct" as const,proxyUrl:"",noProxy:""};
const issuer="https://auth.openai.com";
const authorization={issuer,token_endpoint:issuer+"/token",authorization_endpoint:issuer+"/auth",jwks_uri:issuer+"/keys",revocation_endpoint:issuer+"/revoke"};

test("provider identity, independent capabilities, and no default assignment",()=>{
  const providers:ProviderConnection[]=[{id:"one",source:"openai",name:"API"},{id:"two",source:"chatgpt",name:"订阅"}];
  const models=providers.map(p=>enableModel(p,{slug:"gpt-6.3-astra",label:"Astra",efforts:["low","high"]},[]));
  const config:AgentConfig={revision:0,behavior:{preferNativeAudio:true,autoAttachSelection:true,scriptEnabled:false,promptScript:""},providers,models,facts:[],bindings:{chat:null,listen:null,speech:null,music:null,decision:null}};
  assert.deepEqual(candidates(config,"chat").map(m=>modelKey(m.id)),["one/gpt-6.3-astra","two/gpt-6.3-astra"]);
  models[1].spec.audioInput=true;
  assert.deepEqual(candidates(config,"listen"),[models[0]]);
  assert.equal(candidates(config,"speech").length,0);
  assert.deepEqual(supportedLevels(models[0].spec),["default","low","medium","high","xhigh","max"]);
  assert.deepEqual(supportedLevels(models[1].spec),["default","low","high"]);
  assert(Object.values(config.bindings).every(v=>v===null));
  const user=enableModel(providers[0],{slug:"future",label:"New"},[],models[0].spec);
  user.spec.tools=false;
  assert(models[0].spec.tools);
  assert(!enableModel(providers[0],{slug:"unclassified",label:"New"},[]).spec.tools);
});
test("Google directory pagination, no unauthenticated SDK header, and destination isolation",async t=>{
  const server=createServer((req,res)=>{
    assert.equal(req.headers.authorization,undefined);
    assert.equal(req.headers["x-goog-api-key"],undefined);
    const second=req.url?.includes("pageToken=next");
    res.setHeader("content-type","application/json");
    res.end(JSON.stringify({models:[{name:second?"models/b":"models/a",inputTokenLimit:7000,outputTokenLimit:500}],nextPageToken:second?undefined:"next"}));
  });
  server.listen(0,"127.0.0.1");await once(server,"listening");t.after(()=>{server.close();server.closeAllConnections();});
  const address=server.address();assert(address&&typeof address==="object");
  const entry=fixture("gemini-4-neon","http://127.0.0.1:"+address.port+"/v1beta");
  entry.apiKey=null;
  const data=await discoverModels(direct,entry);
  assert.deepEqual(data.map(m=>m.slug),["a","b"]);
  assert.equal(data[0].maxInput,7000);
  await assert.rejects(makeTransport(direct,entry).fetch("https://example.org/v1beta/models"));
  await assert.rejects(makeTransport(direct,entry).fetch("http://127.0.0.1:"+address.port+"/other/models"));
  entry.apiKey="dummy-secret";
  makeTransport(direct,entry);
  assert(!describeError(new Error("bad dummy-secret")).includes("dummy-secret"));
});
test("Responses audio keeps numbered WAV data inline and omits default effort",async t=>{
  const bodies:Record<string,unknown>[]=[];
  const server=createServer(async(req,res)=>{
    const chunks=[];
    for await(const chunk of req) chunks.push(chunk);
    assert.equal(req.url,"/v1/responses");
    assert.equal(req.headers.authorization,"Bearer mock");
    bodies.push(JSON.parse(Buffer.concat(chunks).toString()));
    res.setHeader("content-type","application/json");
    res.end(JSON.stringify({output:[{type:"message",content:[{type:"output_text",text:"测试音"}]}]}));
  });
  server.listen(0,"127.0.0.1");await once(server,"listening");t.after(()=>{server.close();server.closeAllConnections();});
  const addr=server.address();assert(addr&&typeof addr==="object");
  const model=fixture("gpt-6.3-astra","http://127.0.0.1:"+addr.port+"/v1");
  const input={query:"比较",samples:[{index:2,wav:testWav()},{index:1,wav:testWav()}]};
  const run=()=>listenTransport({...direct,promptScript:"",listen:model,chat:null},input,()=>{});
  assert.equal(await run(),"测试音");
  assert(!("reasoning" in bodies[0]));
  assert.equal(bodies[0].store,false);
  assert.deepEqual(bodies[0].input,[{role:"user",content:[{type:"input_text",text:"比较"},...input.samples.flatMap(s=>[
    {type:"input_text",text:"片段 "+s.index},{type:"input_audio",audio_url:"data:audio/wav;base64,"+s.wav}])]}]);
  model.spec.reasoning="max";
  await run();
  assert.deepEqual(bodies[1].reasoning,{effort:"max"});
  model.source="chatgpt";
  await assert.rejects(run());
  assert.equal(bodies.length,2);
});
test("OIDC verifies identity, nonce, signature, scope and expiry",()=>{
  const {privateKey,publicKey}=generateKeyPairSync("rsa",{modulusLength:2048});
  const keys=[{...publicKey.export({format:"jwk"}),kid:"1"}];
  function token(exp:number){
    const encoded=[{alg:"RS256",kid:"1"},{iss:issuer,sub:"account",aud:"client",nonce:"nonce",exp,iat:Date.now()/1000}].map(part=>Buffer.from(JSON.stringify(part)).toString("base64url")).join(".");
    return encoded+"."+sign("sha256",Buffer.from(encoded),privateKey).toString("base64url");
  }
  const jwt=token(Date.now()/1000+100);
  assert.equal(verifyIdentity(jwt,keys,"client","nonce"),"account");
  assert.throws(()=>verifyIdentity(jwt,keys,"client","bad"));
  assert.throws(()=>verifyIdentity(jwt,keys,"another","nonce"));
  assert.throws(()=>verifyIdentity(jwt+"AAA",keys,"client","nonce"));
  assert.throws(()=>verifyIdentity(token(1),keys,"client","nonce"));
  assert.throws(()=>sessionFrom({access_token:"x",expires_in:3600,scope:"openid"},"client","account"));
});
test("an untested subscription sends the user turn directly and surfaces the provider rejection",async t=>{
  const root=await mkdtemp(join(tmpdir(),"hh-sub-turn-"));
  t.after(()=>rm(root,{force:true,recursive:true}));
  const identity={client:"fixture",subject:"test"};
  await writeFile(join(root,"registration.json"),JSON.stringify(identity));
  await writeFile(join(root,"session.json"),JSON.stringify({...identity,scopes:["chatgpt.tokens.use.direct"],token:"test-token",expires:Date.now()+3600000}));
  const chat={...fixture("gpt-6.3-astra"),source:"chatgpt" as const,apiKey:null,oauthDirectory:root};
  chat.spec={...chat.spec,audioInput:false,nativeSearch:false};
  const start:StartRequest={
    kind:"run",turnId:"subscription",prompt:"untested user turn",context:{},tools:[],
    history:{schema:3,turns:[]},resultDirectory:root,capabilityDirectory:join(root,"empty-cache"),
    settings:{...direct,chat,listen:null,promptScript:""},
  };
  // Replace the HTTP boundary in the child before the Agent imports its SDK transport.
  const child=spawn(process.execPath,["-e",`
    const assert=require("node:assert/strict");
    let requests=0;
    require("undici").fetch=async (url,init)=>{
      assert.equal(++requests,1);
      assert.equal(String(url),"https://api.openai.com/v1/responses");
      assert.match(init.body,/untested user turn/);
      return Response.json({error:{message:"subscription rejected this model",code:"model_not_available"}},{status:403});
    };
    import("./agent/main.ts");
  `],{timeout:15000});
  const exited=once(child,"close");
  const send=(value:unknown)=>child.stdin.write(JSON.stringify(value)+"\n");
  let failure="";
  send(start);
  for await(const line of createInterface({input:child.stdout})){
    const message=JSON.parse(line);
    if(message.method==="snapshot")send({kind:"response",id:message.id,result:{
      version:{session_id:"test",revision:1,sequence:1,branch:"main"},listenAssets:[],references:[],
    }});
    if(message.event?.kind==="failed")failure=message.event.message;
    if(["done","failed"].includes(message.event?.kind))child.stdin.end();
  }
  assert.deepEqual(await exited,[0,null]);
  assert.match(failure,/HTTP 403.*model_not_available.*subscription rejected this model/);
});
test("concurrent refresh rotates once, subscription replays namespaced tool result, logout revokes",async t=>{
  const root=await mkdtemp(join(tmpdir(),"hh-siwc-"));t.after(()=>rm(root,{force:true,recursive:true}));
  const file=join(root,"session.json");
  await writeFile(join(root,"registration.json"),JSON.stringify({client:"c",subject:"s",host:"urn:uuid:"+crypto.randomUUID()}));
  await writeFile(file,JSON.stringify({scopes:["chatgpt.tokens.use.direct"],client:"c",subject:"s",refresh:"abc",token:"old",expires:1}));
  let rotations=0,calls=0,revoked=false;
  const mock:typeof fetch=async(input,init)=>{
    const url=String(input);
    if(url===issuer+"/.well-known/openid-configuration")return Response.json(authorization);
    if(url===issuer+"/token"){
      rotations++;assert.equal((init?.body as URLSearchParams).get("refresh_token"),"abc");
      return Response.json({access_token:"new",refresh_token:"def",expires_in:3600});
    }
    if(url===issuer+"/revoke"){
      assert.equal((init?.body as URLSearchParams).get("token"),"def");revoked=true;return new Response(null,{status:204});
    }
    assert.equal(url,endpoints.openai+"/responses");
    assert.equal(new Headers(init?.headers).get("authorization"),"Bearer new");
    const body=JSON.parse(String(init?.body));
    assert(body.stream&&body.store===false&&!body.max_output_tokens&&!body.previous_response_id);
    const output=[];
    if(++calls===1){
      assert.equal(body.tools[0].type,"namespace");assert.equal(body.tools[0].tools[0].name,"probe");
      output.push({type:"function_call",id:"fc_1",name:"probe",call_id:"call_1",namespace:"humhum",arguments:'{"ok":true}',status:"completed"});
    }else if(calls===3){
      assert.equal(body.tools[0].type,"web_search");
      output.push({type:"web_search_call",id:"ws_1",status:"completed",action:{type:"search",query:"IANA"}});
      output.push({type:"message",role:"assistant",id:"msg_web",status:"completed",content:[{type:"output_text",text:"IANA",
        annotations:[{type:"url_citation",url:"https://www.iana.org/",title:"IANA",start_index:0,end_index:4}]}]});
    }else{
      const result=body.input.find((item:{type:string})=>item.type==="function_call_output");
      assert.equal(result.call_id,"call_1");
      const proof=JSON.stringify(result.output).match(/[\da-f]{8}-[\da-f-]{27}/)?.[0];
      assert(proof);
      output.push({type:"message",role:"assistant",id:"msg",status:"completed",content:[{type:"output_text",text:proof,annotations:[]}]});
    }
    const response={id:"resp_1",created_at:Math.floor(Date.now()/1000),model:body.model,status:"completed",object:"response",output,usage:{input_tokens:1,output_tokens:1,total_tokens:2}};
    return new Response("event: response.completed\ndata: "+JSON.stringify({type:"response.completed",response})+"\n\n",{headers:{"content-type":"text/event-stream"}});
  };
  assert.deepEqual(await Promise.all([accessToken(root,mock),accessToken(root,mock)]),["new","new"]);
  assert.equal(rotations,1);
  const entry={...fixture("gpt-6.3-astra"),source:"chatgpt" as const,apiKey:null,oauthDirectory:root};
  entry.spec={...entry.spec,images:false,audioInput:false,nativeSearch:false};
  const transport=makeTransport(direct,entry,mock);
  const settings={...direct,chat:entry,listen:null,promptScript:""};
  assert.equal((await loadCapabilities(root,entry,settings,transport)).connectionVerified,false);
  assert.equal(calls,0);
  const verified=await verifyCapabilities(root,entry,settings,transport,true);
  assert.equal(verified.nativeSearch,"openai");
  entry.spec.reasoning="low";
  assert.equal((await loadCapabilities(root,entry,settings,transport)).connectionVerified,true);
  assert.equal(calls,3);
  await logout(root,mock);assert(revoked);
  await assert.rejects(readFile(file));
});
