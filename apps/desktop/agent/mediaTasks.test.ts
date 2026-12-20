import { strict as assert } from "node:assert";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, readdir, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import test from "node:test";
import { fixture } from "./fixtures.ts";
import { listenFixture } from "./listenFixture.ts";
import { testWav } from "./manage.ts";
import type { StartRequest } from "./protocol.ts";
import type { Row } from "./runtime/receipts/data.ts";
import { Workspace } from "./runtime/memory/workspace.ts";

function responsesStream(calls: {name:string; args:unknown}[]) {
  const events: Row[] = [];
  for (const [output_index, call] of calls.entries()) {
    const item = { type:"function_call", id:"fc_"+call.name+output_index, name:call.name,
      call_id:"call_"+call.name+output_index, arguments:JSON.stringify(call.args), status:"completed" };
    events.push({type:"response.output_item.added",output_index,item:{...item,arguments:""}},
      {type:"response.output_item.done",output_index,item});
  }
  if (!calls.length) {
    const item = {type:"message", id:"msg_1", role:"assistant", status:"completed",content:[]};
    events.push({type:"response.output_item.added",output_index:0,item},
      {type:"response.output_text.delta",item_id:item.id,output_index:0,content_index:0,delta:"ok"},
      {type:"response.output_item.done",output_index:0,item});
  }
  events.push({type:"response.completed",response:{id:"resp",status:"completed",
    usage:{input_tokens:100,output_tokens:5,total_tokens:105}}});
  return events.map(e=>"data: "+JSON.stringify(e)+"\n\n").join("");
}

for (const mode of ["tools", "script"] as const)
 for (const route of ["dedicated", "gemini", "responses", "switch", "rejected"] as const)
  test(
    route === "rejected"
      ? mode + " never marks rejected audio as heard or resends it to a dedicated listener"
      : route === "switch"
        ? mode + " preserves queued audio in order when switching mode before delivery"
        : mode + " " + route + " keeps approved audio in tool order and isolated from checkpoints",
    { timeout: 25000 },
    async (t) => {
      const dir = await mkdtemp(join(tmpdir(), "hh-media-"));
      const wav = testWav();
      const native = route !== "dedicated";
      const switching = route === "switch";
      const responses = route === "responses" || switching;
      const requests: Row[] = [];
      const endpoints: string[] = [];
      t.after(() => rm(dir, { recursive: true, force: true }));
      const version = { session_id: "inst", revision: 40, sequence: 40, branch: "main", head_commit: "h" };
      const id = "12345678-0123-4567-8901-123456789012";
      const book = await Workspace.open(dir);
      book.verification.measurements.push({
        project: "p",
        version,
        asset: id,
        receipt: "r",
        sampleRate: 48000,
        seconds: 60,
        heard: [],
        failed: [],
        exact: true,
        skipped: 0,
      });
      await book.flush();
      let chats = 0,
        listened = 0,
        exported = false;
      let release!: () => void;
      const exportStarted = new Promise<void>((resolve) => (release = resolve));
      const approvals: string[] = [];
      const listen = (n: number) => ({ query: "window " + n, samples: [{ id }] });
      const tasks =
        mode === "tools"
          ? [
              { name: "export_audio", args: { path: "mix.wav" } },
              ...[1, 2].map((n) => ({ name: "listen", args: listen(n) })),
            ]
          : [
              {
                name: "execute_script",
                args: { task: "export", code: "print((await studio.exportAudio({path:'mix.wav'})).path)" },
              },
              ...[1, 2].map((n) => ({
                name: "execute_script",
                args: {
                  task: "listen",
                  code: "print((await studio.listen(" + JSON.stringify(listen(n)) + "))." + (native?"status":"text") + ")",
                },
              })),
            ];
      const server = createServer(async (req, res) => {
        const chunks = [];
        for await (const c of req) chunks.push(c);
        const body = Buffer.concat(chunks).toString();
        endpoints.push(req.url!);
        const isListener = req.url?.endsWith(":generateContent");
        if (isListener) {
          listened++;
          await exportStarted;
        } else {
          chats++;
          requests.push(JSON.parse(body));
          if (!native || chats === 1) assert.ok(!body.includes(wav));
          if (route === "rejected" && chats === 2) {
            res.writeHead(400, { "Content-Type": "application/json" });
            res.end(JSON.stringify({error:{code:400,status:"INVALID_ARGUMENT",message:"Audio input refused"}}));
            return;
          }
        }
        const calls = chats === 1 ? tasks : native && chats === 2 ? [{name:"memory",args:{}}] : [];
        if (responses) {
          res.writeHead(200, {"Content-Type":"text/event-stream"});
          res.end(responsesStream(calls));
          return;
        }
        const parts = isListener
          ? [{ text: "heard" }]
          : calls.length
            ? calls.map((functionCall) => ({ functionCall }))
            : [{ text: "ok" }];
        const response = { candidates: [{ content: { parts, role: "model" }, finishReason: "STOP" }] };
        res.writeHead(200, { "Content-Type": isListener ? "application/json" : "text/event-stream" });
        res.end(isListener ? JSON.stringify(response) : "data: " + JSON.stringify(response) + "\n\n");
      });
      t.after(() => {
        release();
        server.closeAllConnections();
        server.close();
      });
      server.listen(0, "127.0.0.1");
      await once(server, "listening");
      const addr = server.address();
      assert.ok(addr && typeof addr === "object");
      const url = "http://127.0.0.1:" + addr.port + "/v1beta";
      const start: StartRequest = {
        kind: "run",
        mode,
        turnId: "t",
        prompt: "review and export",
        context: {},
        resultDirectory: dir,
        history: { schema: 3, turns: [] },
        settings: {
          chat: fixture(responses ? "gpt-6.3-astra" : "gemini-4-hydrogen", url),
          nativeListen: native,
          listen: native ? null : fixture("gemini-4-neon", url),
          promptScript: "",
          proxyMode: "direct",
          proxyUrl: "",
          noProxy: "",
        },
        tools: ["listen", "export_audio"].map((name) => ({
          name,
          description: name,
          inputSchema: { type: "object", additionalProperties: true },
        })),
      };
      const child = spawn(process.execPath, [resolve("../../target/humhum-agent/main.cjs")], {
        timeout: 18000,
      });
      t.after(() => {
        child.kill();
      });
      const send = (data: unknown) => child.stdin.write(JSON.stringify(data) + "\n");
      const events: Row[] = [];
      let stderr = "";
      child.stderr.on("data", (s) => {
        stderr += s;
      });
      send(start);
      for await (const line of createInterface({ input: child.stdout })) {
        const m = JSON.parse(line);
        if (m.kind === "event") {
          events.push(m.event);
          if (["done", "failed"].includes(m.event.kind)) child.stdin.end();
          continue;
        }
        let result;
        if (m.method === "snapshot")
          result = {
            requestedMode: switching && chats > 0 ? (mode === "tools" ? "script" : "tools") : mode,
            version,
            project_id: "p",
            project_name: "song",
            references: [],
            listenAssets: [],
            transport: { generation: 0 },
          };
        else if (m.method === "reads")
          result = m.calls.map(() => ({
            project_id: "p",
            project_name: "song",
            active_branch: "main",
            revision: 40,
            tracks: [],
            global: {
              tempo_map: [{ beat: 0, bpm: 120 }],
              time_signatures: [{ beat: 0, numerator: 4, denominator: 4 }],
            },
            master: { volume_db: 0 },
            constraints: [],
          }));
        else if (m.name === "listen") {
          approvals.push(m.input.query);
          result = {
            privateListenInput: await listenFixture(dir, {
              query: m.input.query,
              samples: [{ id, index: 1, wav, start: 0, end: 60 }],
            }),
          };
        } else {
          assert.equal(m.name, "export_audio");
          assert.equal(approvals.length, 2);
          exported = true;
          release();
          result = { version, path: "mix.wav", telemetry: { duration_sec: 60, sample_rate: 48000 } };
        }
        send({ kind: "response", id: m.id, result });
      }
      const rejected = route === "rejected";
      assert.equal(events.at(-1)?.kind, rejected ? "failed" : "done", stderr + JSON.stringify(events.slice(-2)).slice(0, 600));
      assert.equal(listened, native ? 0 : 2, JSON.stringify(events.filter((x) => x.kind === "tool_result")).slice(0, 600));
      if (native) {
        assert.equal(endpoints.length,rejected ? 2 : 3);
        assert.ok(endpoints.every(path=>responses ? path.endsWith("/responses") : path.includes(":streamGenerateContent")));
        assert.equal(events.filter(e=>e.kind==="listening_delivered").length,rejected ? 0 : 2);
        assert.ok(events.every(e=>e.service?.role!=="listen"));
        assert.deepEqual(events.filter(e=>e.kind==="usage").slice(1).map(e=>e.wireReason),
          rejected ? [] : [switching ? "settings" : "append", "append"]);
        const wire = requests.map(b=>b.input??b.contents);
        for (let i=1;i<wire.length;i++) {
          if (!switching || i > 1) assert.deepEqual(wire[i].slice(0,wire[i-1].length),wire[i-1]);
          assert.equal(JSON.stringify(wire[i]).split(wav).length-1,2);
          assert.doesNotMatch(JSON.stringify(wire[i]), /privateListenInput|transferId|file_id|fileData/);
        }
        if (switching) {
          const packets = wire[1].filter((m: Row) =>
            m.role === "user" && Array.isArray(m.content) && m.content.some((part: Row) => part.type === "input_audio"));
          assert.equal(packets.length, 1);
          assert.deepEqual(packets[0].content.filter((part: Row) => part.type === "input_audio"),
            [1, 2].map(() => ({ type:"input_audio", audio_url:"data:audio/wav;base64,"+wav })));
          const labels = packets[0].content.filter((part: Row) => part.type === "input_text" && part.text.includes("window"));
          assert.deepEqual(labels.map((part: Row) => JSON.parse(part.text).query), ["window 1", "window 2"]);
        } else if (responses) {
          assert.ok(requests.every(r=>r.store===false && r.stream===true && !r.previous_response_id));
          const outputs=wire[1].filter((m:Row)=>m.type==="function_call_output"&&Array.isArray(m.output));
          assert.equal(outputs.length,2);
          for(const [i,output] of outputs.entries()){
            assert.ok(output.output[1].text.includes("window "+(i+1)));
            assert.deepEqual(output.output.at(-1),{type:"input_audio",audio_url:"data:audio/wav;base64,"+wav});
          }
        } else {
          const parts=wire[1].flatMap((m:Row)=>m.parts??[]);
          const clips=parts.filter((part:Row)=>part.inlineData);
          assert.ok(clips.every((part:Row)=>part.inlineData.mimeType==="audio/wav"));
          assert.equal(clips.length,2);
        }
        assert.ok(!JSON.stringify(events).includes(wav));
        for(const file of await readdir(dir,{recursive:true})) {
          assert.ok(!file.endsWith(".wav"), file);
          if (!/\.jsonl?$/.test(file)) continue;
          assert.ok(!(await readFile(join(dir,file),"utf8")).includes(wav),file);
        }
      }
      assert.equal(exported, true);
      const reopened = await Workspace.open(dir);
      if (rejected) {
        assert.deepEqual(reopened.verification.measurements[0].heard, []);
        assert.equal(reopened.verification.measurements[0].observations?.length ?? 0, 0);
        assert.equal(reopened.book.jobs?.filter(j => j.status === "interrupted").length, 2);
        return;
      }
      assert.equal(reopened.book.jobs?.filter((j) => j.status === "complete").length, 3);
      assert.equal(reopened.verification.measurements[0].observations?.length, 2);
      assert.equal(reopened.verification.delivery?.whole, true);
    },
  );
