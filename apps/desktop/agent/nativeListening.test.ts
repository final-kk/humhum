import { strict as assert } from "node:assert";
import test from "node:test";
import { fixture } from "./fixtures.ts";
import { MAX_REQUEST_BYTES } from "./media/listen.ts";
import { NativeListening, nativeAudioFetch } from "./media/nativeListening.ts";
import { registerHearing, type Verification } from "./media/verification.ts";
import { PersistentTurn } from "./providers/persistent.ts";
import type { Snapshot } from "./protocol.ts";
import type { Row } from "./runtime/receipts/data.ts";

const snapshot = { project_id: "p", version: { branch: "main", session_id: "i", revision: 1, sequence: 1 } } as Snapshot;
const clip = { id: "a", index: 1, start: 0, end: 1, wav: "UklGRg==" };
const input = { query: "Attack?", samples: [clip] };
const model = fixture("gpt-6.3-astra");

test("native audio cannot target an upload endpoint or spill a comparison over the step budget", async () => {
  const audio = new NativeListening();
  const entry = audio.queue("call", input, snapshot);
  const verification: Verification = { measurements: [], vocal: {} };
  registerHearing(verification, entry.windows, "receipt", snapshot);
  assert.equal(verification.excerpts, undefined);
  assert.throws(() => audio.queue("other", {
    ...input, comparison: true, samples: [clip, { ...clip, index: 2, wav: "a".repeat(MAX_REQUEST_BYTES) }],
  }, snapshot), /缩短窗口/);
  assert.equal(audio.entries.length, 1);
  for (const protocol of ["gemini", "responses"]) {
    const send = nativeAudioFetch(async () => assert.fail("unexpected network call"), protocol, () => [audio]);
    await assert.rejects(send("https://example.test/v1/files", {method:"POST"}), /推理接口/);
    await assert.rejects(send("https://example.test/upload/v1beta/files"), /推理接口/);
  }
});

test("persistent tool output retains inline audio through HTTP retries without changing portable receipts", async () => {
  const audio = new NativeListening();
  const first = audio.queue("call", input, snapshot);
  first.receipt = "first";
  first.ordinal = 2;
  audio.queue("call", { query:"Earlier", samples:[{ ...clip,index:2 }] }, snapshot).ordinal = 1;
  audio.order(["call"]);
  const turn = new PersistentTurn(model);
  const deadline = {type:"reasoning_deadline",deadline:new Date(Date.now()+3600000).toISOString()};
  const call = {type:"function_call",call_id:"call",name:"execute_script",arguments:"{}"};
  turn.observe({type:"response.completed",response:{output:[deadline,call]}});
  const replay = turn.frame(new Map([["call",{status:"queued"}]]));
  const requests: Row[] = [];
  const send = turn.wrap(nativeAudioFetch(async (_, init) => {
    requests.push(JSON.parse(String(init?.body)));
    return new Response(null, {status: requests.length === 1 ? 503 : 200});
  }, "responses", () => [audio], async () => assert.fail("audio went to preflight")));
  turn.beginStep();
  const marker = (text: string) => ({role:"user",content:[{type:"input_text",text}]});
  const request = {model:model.id.slug, store:false, stream:true,
    input:[marker(String(turn.messages({replay,replies:[]})[0].content)), marker(audio.marker)]};
  for (let i=0;i<3;i++) {
    if (i===2) request.input.push(marker("next"));
    await send("https://example.test/v1/responses", {method:"POST",body:JSON.stringify(request)});
  }
  assert.deepEqual(requests[0], requests[1]);
  assert.deepEqual(requests[2].input.slice(0,-1), requests[0].input);
  const output = requests[0].input[2].output;
  assert.match(output[1].text,/Earlier/);
  assert.match(output[4].text,/Attack/);
  assert.equal(output[6].audio_url,"data:audio/wav;base64," + clip.wav);
  assert.ok(!JSON.stringify(replay).includes(clip.wav));
  assert.ok(!JSON.stringify(requests).includes(audio.marker));
});
