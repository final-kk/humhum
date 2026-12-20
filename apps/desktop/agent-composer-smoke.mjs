// Run after npm run build. Only the Tauri boundary is simulated.
import assert from "node:assert/strict";
import { readdir } from "node:fs/promises";
import { build } from "esbuild";
import { chromium } from "playwright-core";

const { outputFiles } = await build({
  stdin: {
    loader: "tsx", resolveDir: process.cwd(),
    contents: `
      import { createRoot } from "react-dom/client";
      import { mockIPC } from "@tauri-apps/api/mocks";
      import { useProjectStore as project } from "./src/store/projectStore";
      import { useAgentStore as agent } from "./src/components/Agent/agentStore";
      import { AgentPanel } from "./src/components/Agent/AgentPanel";
      import { useAppearance } from "./src/components/Studio/Appearance";
      import { applyLocale } from "./src/i18n/index.ts";
      import { enableModel } from "./agent/modelCatalog.ts";

      applyLocale("zh-CN");
      for (const [key, value] of Object.entries(useAppearance.getState().derived.cssVars))
        document.documentElement.style.setProperty(key, value);
      const provider = {id:"test",source:"openai",name:"Demo"};
      const model = enableModel(provider, {slug:"gpt-6.3-astra", label:"Astra"}, []);
      const settings = {providers:[provider],models:[model],bindings:{chat:model.id},behavior:{autoAttachSelection:true}};
      window.requests = [];
      mockIPC((cmd, args) => {
        if (cmd === "agent_settings") return {settings, credentials:{test:"mock"}};
        if (cmd === "agent_start") window.requests.push(args.request.context.references.map(r => r.kind));
        if (cmd === "agent_pause") window.paused = args.runId;
        if (cmd === "agent_engage_questions") return args.questionIds;
      }, {shouldMockEvents:true});
      const sections = ["A","B"].map((id,i) => ({id,name:id,start_beat:i*8,duration_beats:8}));
      const clips = ["lead","bass"].map((id,i) => ({id,name:id,start_beat:i*8,duration_beats:8,content:{type:"audio"}}));
      const track = {id:"t",name:"Vocal",mixer:{volume_db:0,pan:0},clips};
      const global = {tempo_map:[{beat:0,bpm:120}],sections};
      project.setState({project:{id:"p",name:"Demo",tracks:[track],global},selectedTrackId:"t",selectedClipId:"lead",
        trackIds:["t"],trackMetaById:{t:track},globalContext:global});
      await agent.getState().initialize();
      window.focusSection = id => agent.getState().setFocus({kind:"section",id,label:id});
      window.selectClip = selectedClipId => project.setState({selectedClipId});
      window.selectTrack = selectedTrackId => project.setState({selectedTrackId, selectedClipId:null});
      window.finish = () => agent.setState({run:null});
      window.agent = agent;
      window.focusSection("A");
      createRoot(document.getElementById("root")).render(<AgentPanel/>);
    `,
  },
  jsx: "automatic", format: "esm", write: false, bundle: true,
  define: { "process.env.NODE_ENV": '"production"' },
  loader: { ".svg": "dataurl", ".png": "dataurl", ".css": "empty" },
});

const browser = await chromium.launch({ channel: "msedge", headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 520, height: 820 } });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route(/^https?:/, route => route.request().isNavigationRequest()
    ? route.fulfill({contentType:"text/html", body:'<!DOCTYPE html><div id="root"></div>'})
    : route.abort());
  await page.goto("http://localhost/");
  for (const file of await readdir("dist/assets"))
    if (file.endsWith(".css")) await page.addStyleTag({ path: "dist/assets/" + file });
  await page.addStyleTag({content:".card-agent { height:100vh; width:100vw; transition:none }"});
  await page.addScriptTag({ type:"module", content:outputFiles[0].text });
  const chips = page.locator(".ctx-tray .ctx-chip");
  const editor = page.locator(".composer-shell textarea");
  const send = async text => {
    await editor.fill(text);
    await editor.press("Enter");
    await page.waitForSelector(".send-circle-btn.danger");
  };
  await chips.nth(2).waitFor();
  await chips.nth(1).locator("[aria-pressed]").click();
  for (let i = 0; i < 3; i++) await chips.first().locator("button:last-child").click();
  await send("First");
  assert.equal(await chips.count(), 0);
  await page.evaluate(() => window.finish());
  await send("Second");
  assert.deepEqual(await page.evaluate(() => window.requests), [["branch"], ["branch"]]);
  assert.deepEqual(await page.evaluate(() => window.agent.getState().sessions[0].pins), []);
  await page.evaluate(() => window.focusSection("A"));
  assert.equal(await chips.count(), 0);
  await page.evaluate(() => window.selectClip("bass"));
  await chips.filter({hasText:"bass"}).waitFor();
  assert.equal(await chips.count(), 1);
  await page.evaluate(() => { window.selectClip("lead"); window.focusSection("B"); window.focusSection("A"); });
  await chips.filter({hasText:"lead"}).waitFor();
  assert.equal(await chips.count(), 2);
  await page.evaluate(() => window.finish());
  await editor.fill("@Vocal");
  await page.locator(".composer-mention-menu").waitFor();
  await editor.press("Enter");
  const vocal = chips.filter({hasText:"Vocal"});
  await vocal.locator('[aria-pressed="true"]').waitFor();
  await vocal.locator("button:last-child").click();
  await send("Third");
  assert.deepEqual(await page.evaluate(() => window.requests.at(-1)), ["branch", "clip", "section"]);
  assert.deepEqual(await page.evaluate(() => window.agent.getState().sessions[0].pins), []);
  await page.evaluate(() => {
    const session = window.agent.getState().sessions[0];
    const turn = session.turns.at(-1);
    const progress = {steps:5,calls:5,ms:117000,warning:"Review",recovery:{pending:[],recent:[],failed:[{tool:"edit"}]}};
    const trace = [{callId:"q",name:"ask_user",state:"complete",input:{questions:[{id:"a",question:"A?"}]},
      result:{question_id:"q",deadline_ms:Date.now()+60000}}];
    const waiting = {...turn, progress, trace, status:{phase:"questions"}};
    window.agent.setState({sessions:[{...session,turns:[...session.turns.slice(0,-1),waiting]}]});
  });
  await page.locator(".turn-progress summary").waitFor();
  assert.equal(await page.locator(".turn-progress [role=status]").innerText(), "Review");
  assert.doesNotMatch(await page.locator(".turn-progress").innerText(), /次调用/);
  await page.locator(".question-clock").waitFor();
  await page.locator(".agent-status-open").click();
  assert.deepEqual(await page.evaluate(() => window.agent.getState().questionDrafts), {});
  await page.locator(".agent-status-pause").click();
  assert.equal(await page.evaluate(() => window.paused === window.agent.getState().run.id), true);
  for (const width of [520, 280]) {
    await page.mouse.move(0, 0);
    await page.setViewportSize({ width, height:820 });
    const strip = page.locator(".agent-status-strip");
    await page.waitForFunction(() => document.querySelector(".card-agent").getBoundingClientRect().width === innerWidth);
    assert.ok(await strip.evaluate(el => {
      const rect = el.getBoundingClientRect();
      return rect.top >= document.querySelector(".ctx-tray").getBoundingClientRect().bottom &&
        rect.bottom <= document.querySelector(".composer-shell").getBoundingClientRect().top &&
        rect.right <= innerWidth && el.scrollWidth <= el.clientWidth;
    }));
    await page.locator(".agent-status-open").hover();
    const tip = page.locator("#agent-status-info");
    await tip.waitFor();
    assert.ok(await tip.evaluate(el => {
      const {x,y} = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(x + 12,y + 12));
    }));
  }
  await page.evaluate(() => {
    window.finish();
    window.agent.getState().createSession();
    window.selectTrack(null);
    window.selectTrack("t");
    window.selectClip("lead");
    window.agent.getState().selectSession(window.agent.getState().sessions[0].id);
  });
  await send("Fourth");
  assert.deepEqual(await page.evaluate(() => window.requests.at(-1)), ["branch", "clip", "section"]);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
