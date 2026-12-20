import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import test from "node:test";
import { generateText, streamText } from "ai";
import { fixture } from "./fixtures.ts";
import { discoverModels } from "./manage.ts";
import { enableModel, endpoints, requireModel, supportedLevels, type ModelEntry, type Provider } from "./modelCatalog.ts";
import { aiModel, aiOptions, makeTransport, probeModel } from "./providers/transport.ts";

const network = {proxyMode:"direct" as const,proxyUrl:"",noProxy:""};
function model(provider: Extract<Provider,"deepseek"|"openai-compatible"|"anthropic">): ModelEntry {
  const base = fixture("deepseek-flash");
  if (provider === "deepseek") return base;
  const custom = provider === "openai-compatible";
  return {...base,provider,source:custom ? "custom" : "anthropic",baseUrl:custom ? "https://example.test/v1" : endpoints.anthropic,
    id:{...base.id,slug:custom ? "local" : "claude-test"},spec:{...base.spec,protocol:custom ? "chat" : "anthropic"}};
}
for (const sdk of ["deepseek","anthropic","openai-compatible"] as const) {
  test(sdk + " uses its SDK, authorization and tool format",async () => {
    const entry = model(sdk);
    entry.spec.reasoning = "high";
    const claude = sdk === "anthropic";
    let calls = 0;
    const transport = makeTransport(network,entry,async (input,init) => {
      calls++;
      assert.equal(String(input),entry.baseUrl + (claude ? "/messages" : "/chat/completions"));
      const headers = new Headers(init?.headers);
      assert.equal(headers.get("authorization"),claude ? null : "Bearer mock");
      assert.equal(headers.get("x-api-key"),claude ? "mock" : null);
      const data = JSON.parse(String(init?.body));
      assert.equal(data.model,entry.id.slug);
      if (claude) {
        assert(headers.has("anthropic-version"));
        assert.equal(data.output_config.effort,"high");
        assert.equal(data.tools[0].name,"probe");
        return Response.json({id:"msg_test",type:"message",role:"assistant",model:data.model,stop_reason:"tool_use",
          content:[{type:"tool_use",name:"probe",id:"tool_test",input:{ok:true}}],usage:{input_tokens:1,output_tokens:2}});
      }
      assert.equal(data.tools[0].function.name,"probe");
      assert.equal(data.reasoning_effort,"high");
      return Response.json({id:"test",object:"chat.completion",created:1,model:data.model,choices:[{index:0,finish_reason:"tool_calls",
        message:{role:"assistant",content:null,tool_calls:[{id:"tool_call",type:"function",function:{name:"probe",arguments:'{"ok":true}'}}]}}],
        usage:{prompt_tokens:1,completion_tokens:2,total_tokens:3}});
    });
    await probeModel(aiModel(transport,entry),entry);
    assert.equal(calls,1);
    assert.throws(() => requireModel(entry,"listen"));
    assert.throws(() => requireModel({...entry,provider:"openai"},"chat"));
  });
}

test("DeepSeek streaming keeps reasoning for the next request and omits the default effort",async () => {
  const entry = model("deepseek");
  const transport = makeTransport(network,entry,async (_input,init) => {
    const body = JSON.parse(String(init?.body));
    assert(!("reasoning_effort" in body));
    if (body.stream) {
      const chunks = [{role:"assistant",reasoning_content:"first"},{content:"answer"},{}].map((delta,i) =>
        "data: " + JSON.stringify({id:"test",created:1,model:body.model,object:"chat.completion.chunk",
          choices:[{index:0,delta,finish_reason:i===2?"stop":null}]}) + "\n\n");
      return new Response(chunks.join("")+"data: [DONE]\n\n",{headers:{"content-type":"text/event-stream"}});
    }
    assert.equal(body.messages.find((m:{role:string})=>m.role==="assistant").reasoning_content,"first");
    return Response.json({id:"test",created:1,model:body.model,choices:[{index:0,finish_reason:"stop",message:{role:"assistant",content:"done"}}]});
  });
  const options = {model:aiModel(transport,entry),providerOptions:aiOptions(entry),maxRetries:0};
  const response = streamText({...options,prompt:"start"});
  assert.equal(await response.text,"answer");
  const follow = await generateText({...options,messages:[{role:"user",content:"start"},...(await response.response).messages,{role:"user",content:"next"}]});
  assert.equal(follow.text,"done");
});

test("catalogs read context, supported effort levels and Anthropic pagination",async t => {
  const server = createServer((req,res) => {
    res.setHeader("Content-Type","application/json");
    if (req.headers["x-api-key"]) {
      assert.equal(req.headers["x-api-key"],"mock");
      assert(req.headers["anthropic-version"]);
      assert(!req.headers.authorization);
      if (req.url === "/models?after_id=claude-1") return res.end(JSON.stringify({data:[{id:"claude-2"}]}));
      assert.equal(req.url,"/models");
      return res.end(JSON.stringify({has_more:true,last_id:"claude-1",data:[{id:"claude-1",display_name:"Claude",
        max_input_tokens:200000,max_tokens:64000,capabilities:{effort:{supported:true,low:{supported:true},max:{supported:false}}}}]}));
    }
    assert.equal(req.headers.authorization,"Bearer mock");
    res.end(JSON.stringify({data:[{id:"deepseek-test",name:"Future",context_window:1048576,max_output_tokens:393216,
      input_modalities:["text","image"],effort:{supported_levels:["high","max"]}}]}));
  }).listen(0,"127.0.0.1");
  t.after(()=>{server.close();server.closeAllConnections();});
  await once(server,"listening");
  const address = server.address();
  assert(address && typeof address !== "string");
  const baseUrl = "http://127.0.0.1:" + address.port;
  for (const sdk of ["anthropic","deepseek"] as const) {
    const items = await discoverModels(network,{...model(sdk),baseUrl,source:"custom"});
    const spec = enableModel({id:"fixture",name:"test",source:sdk},items[0],[]).spec;
    assert.equal(spec.protocol,sdk);
    assert(spec.tools && spec.streaming);
    assert.equal(spec.context?.contextWindow,sdk==="anthropic"?200000:1048576);
    assert.deepEqual(supportedLevels(spec),sdk==="anthropic"?["default","low"]:["default","high","max"]);
    if (sdk==="anthropic") assert.equal(items[1].slug,"claude-2");
    else assert(spec.images);
  }
});
