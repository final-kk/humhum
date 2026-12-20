import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { jsonRpc, withProject } from "./project.mjs";

const banks = process.env.HUMHUM_VOCAL_ACCEPTANCE_VOICEBANKS;
test(
  "MCP Script tunes a real DiffSinger phrase and reads the resulting frame values",
  {
    skip: banks ? false : "requires a local lang voicebank and its vocoder",
  },
  async () => {
    const dir = await mkdtemp(join(tmpdir(), "humhum-script-vocal-"));
    try {
      const config = join(dir, "daemon-config");
      await mkdir(config);
      await writeFile(
        join(config, "paths.json"),
        JSON.stringify({
          project_directory: dir,
          import_directory: dir,
          adapter_search_paths: [],
          vst3_preset_search_paths: [],
          vst3_search_paths: [],
          include_default_vst3_paths: false,
          include_default_diffsinger_paths: false,
          diffsinger_search_paths: [resolve(banks, "lang")],
        }),
        { flag: "wx" },
      );
      await withProject(dir, async (tools, addr) => {
        const bank = (await tools("find_vocal_voices", { scope: "installed" })).voices[0];
        assert.equal(bank.voice.voice_id, "lang");
        const bin = resolve(process.env.HUMHUM_SPIKE_BIN ?? "target/debug", "humhum-mcp.exe");
        const child = spawn(
          bin,
          ["--addr", addr, "--mode", "script", "--script-runtime", resolve("target/humhum-agent/agent-readers")],
          { windowsHide: true },
        );
        try {
          const rpc = jsonRpc(child);
          await rpc("initialize", { protocolVersion: "2025-11-25" });
          async function run(code) {
            const r = await rpc("tools/call", { name: "execute_script", arguments: { code, mode: "run" } }, 100000);
            if (r.isError) throw Error(r.content[0].text);
            return JSON.parse(r.content[0].text).printed.flat();
          }
          const [speakers, parameters] = await run(`
          const c = await vocal.capabilities("lang");
          print(c.speakers,c.parameters);
        `);
          assert.deepEqual(speakers, bank.capabilities.speakers);
          assert.deepEqual(parameters, bank.parameters);
          await run(`
          const line = vocal.line({at:0,lyrics:"你好",pitches:[60,62],steps:[1.2],hold:1});
          line.notes[0].duration = .8;
          vocal.submit(vocal.score({type:"new_track",trackName:"Singer",clipName:"Test",
            voice:{id:"lang",backend:"diffsinger",language:"zh"},start:0,duration:4},[line]));
        `);
          await run(`
          const t=project.tracks[0], c=t.clips[0], first=c.notes[0].id!, last=c.notes[1].id!;
          vocal.setup(t.id!,c.id!,{speakerWeights:{soft:1,power:2},steps:5,predictionSteps:4});
          vocal.paint(t.id!,c.id!,{start:0,end:.8,parameter:"pitch_cents",
            mode:"absolute",points:[{beat:0,value:6400}]});
          vocal.breath(t.id!,c.id!,first,110);
          vocal.vibrato(t.id!,c.id!,last,{rateHz:5,depthCents:30,delayMs:100,attackMs:60});
          vocal.retake(t.id!,c.id!,last,{scope:"both",seed:2,endNoteId:last});
        `);
          const result = await run(`
          const t=project.tracks[0], c=t.clips[0];
          await project.vocals.waitUntilReady({waitSeconds:45});
          const r=await studio.getVocalClip({trackId:t.id!,clipId:c.id!});
          const trace=await vocal.traces(t.id!,c.id!,r.phrases[0].phraseId,
            {maxPoints:32,parameter:"pitch_cents"});
          print(trace.target.pitchCents[0],trace.predicted.pitchCents.length,r.clip.tuning?.setup.speakerWeights);
        `);
          assert.deepEqual(result, [6400, 32, { power: 2, soft: 1 }]);
        } finally {
          child.kill();
        }
      });
    } finally {
      await rm(dir, { recursive: true, force: true, maxRetries: 5 });
    }
  },
);
