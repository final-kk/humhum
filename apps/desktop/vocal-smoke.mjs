import { build } from "esbuild";
import { chromium } from "playwright-core";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL(".", import.meta.url));
const { outputFiles } = await build({
  absWorkingDir: root,
  bundle: true,
  write: false,
  jsx: "automatic",
  define: { "process.env.NODE_ENV": '"production"' },
  stdin: {
    resolveDir: root,
    loader: "tsx",
    contents: `
 import {createRoot} from "react-dom/client";
 import {VocalLane} from "./src/components/PianoRoll/VocalLane";
 const root=createRoot(document.getElementById("lane"));
 const notes=[{id:"a",pitch:60,start_beat:0,duration_beats:2}];
 const tempo=[{beat:0,bpm:120}];
 const phrases=[{phrase_id:"p",start_beat:0,end_beat:2,status:"ready",measurements:{pronunciations:[{first_note_id:"a",phonemes:[{symbol:"l",start_ms:0},{symbol:"a",start_ms:60}]}]}}];
 window.commands=[];
 window.renderBank=(rich)=>root.render(<VocalLane key={String(rich)} trackId="t" clipId="c" overlay={document.getElementById("overlay")}
 notes={notes} selected={notes} phrases={phrases} tempo={tempo} width={700} height={220} bounds={4} left={0} start={0} zoom={140} top={68} row={15} ruler={24}
 keyWidth={88} score={{tuning:{setup:{},breaths:{},takes:{},regions:window.commands.map(c=>c.edits[0].region)},syllables:[{note_ids:["a"],text:"la"}]}} info={{
 parameters:rich?["pitch_cents","gain_db","tension_db","pitch_expression","speaker_mix"]:["pitch_cents","gain_db"],
 capabilities:{pitch:rich,pitch_retake:rich,variance_retake:false,predicted:[],steps:rich,seeded:rich,speakers:rich?["Soft","Strong"]:[],vocoders:[],breath:rich}
 }}/>);
 window.renderBank(false);
 `,
  },
  plugins: [
    {
      name: "fixture",
      setup(b) {
        b.onResolve({ filter: /\/(projectStore|bridge|menuActions|Select|Switch|useMessage|i18n\/index)(\.ts)?$/ }, (a) => ({
          path: a.path,
          namespace: "fixture",
        }));
        b.onLoad({ filter: /.*/, namespace: "fixture" }, () => ({
          contents: `
 export const tr=(key)=>key;
 export const currentLocale=()=>"en";
 export const bridge={vocalOperation:async()=>({traces:{seconds:[0,.25,.5,.75],target:{pitch_cents:[6000,6004,6010,6000]},predicted:{}}})};
 export const useProjectStore=Object.assign(fn=>fn({projectVersion:1}),{getState:()=>({executeCommand:cmd=>window.commands.push(cmd)})});
 export const item=null,openMenu=null,submenu=null,copyText=null,Select=null,Switch=null,useMessage=null;
 `,
        }));
      },
    },
  ],
});
const browser = await chromium.launch({ channel: process.platform === "win32" ? "msedge" : "chrome", headless: true });
try {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(5000);
  await page.setContent('<svg width="700" height="220"><g id="overlay"></g></svg><div id="lane"></div>');
  await page.addScriptTag({ content: outputFiles[0].text });
  await page.locator("#overlay path").waitFor({ state: "attached" });
  const channels = () =>
    page
      .locator(".hh-tools select")
      .first()
      .locator("option")
      .evaluateAll((opts) => opts.map((o) => o.value));
  assert.deepEqual(await channels(), ["velocity", "pitch_cents", "gain_db"]);
  await page.getByText("vocal.settings").click();
  assert.equal(await page.getByText("vocal.speaker", { exact: true }).count(), 0);
  assert.equal(await page.locator(".hh-options select").count(), 0);
  for (const field of [
    "vocal.ap",
    "vocal.steps",
    "vocal.prediction_steps",
    "vocal.score_pitch",
    "vocal.retake",
    "vocal.intensity_percent",
  ]) {
    assert.equal(await page.locator(".hh-options label").filter({ hasText: field }).count(), 0);
  }
  await page.evaluate(() => window.renderBank(true));
  await page.locator("option[value=speaker_mix]").waitFor({ state: "attached" });
  assert.ok((await channels()).includes("tension_db"));
  assert.ok(!(await channels()).includes("energy_db"));
  await page.getByText("vocal.drawPitch").click();
  const box = await page.locator("#overlay rect").last().boundingBox();
  await page.mouse.move(box.x + 20, box.y + 40);
  await page.mouse.down();
  await page.mouse.move(box.x + 126, box.y + 58, { steps: 10 });
  await page.mouse.up();
  const edits = await page.evaluate(() => window.commands);
  assert.equal(edits.length, 1);
  assert.equal(edits[0].edits[0].region.mode, "absolute");
  assert.ok(edits[0].edits[0].region.points.length > 5);
  await page.getByText("vocal.settings").click();
  assert.equal(await page.locator(".hh-options select").count(), 3);
  await page.evaluate(() => window.renderBank(true));
  await page.locator('select[aria-label="vocal.tool"]').selectOption("nodes");
  const handle = await page.locator("#overlay circle").nth(2).boundingBox();
  await page.mouse.move(handle.x + 4, handle.y + 4);
  await page.mouse.down();
  await page.mouse.move(handle.x + 4, handle.y + 19, { steps: 4 });
  await page.mouse.up();
  const changed = await page.evaluate(() => window.commands);
  assert.equal(changed.length, 2);
  assert.equal(Math.round(changed[1].edits[0].region.points[2].value - edits[0].edits[0].region.points[2].value), -100);
  assert.equal(await page.locator(".hh-options label").filter({ hasText: "vocal.prediction_steps" }).count(), 0);
  assert.deepEqual(await page.locator(".hh-options select").last().locator("option").allTextContents(), [
    "vocal.scopepitch",
  ]);
  const phone = await page.locator('.hh-vocal svg[height="22"] g rect').nth(1).boundingBox();
  await page.mouse.move(phone.x + 1, phone.y + 5);
  await page.mouse.down();
  await page.mouse.move(phone.x + 29, phone.y + 5, { steps: 4 });
  await page.mouse.up();
  const afterDrag = await page.evaluate(() => window.commands);
  assert.equal(afterDrag.length, 3);
  const phones = afterDrag[2].edits[0].syllable.phonemes;
  assert.equal(phones[0].start_ms, null);
  assert.ok(Math.abs(phones[1].start_ms - 160) < 6);
  await page.getByText("vocal.chooseTake").click();
  const take = await page.evaluate(() => window.commands.at(-1).edits[0].take);
  assert.deepEqual(take, { scope: "pitch", seed: 1, end_note_id: "a" });
  assert.deepEqual(errors, []);
  console.log(
    "Vocal roll capability filtering, pitch overlay, single-commit drawing, phoneme movement and retake scope passed",
  );
} finally {
  await browser.close();
}
