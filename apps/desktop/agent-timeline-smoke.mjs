// Run after npm run build. Drive the real store through the Tauri event interface.
import assert from "node:assert/strict";
import { mkdir, readdir } from "node:fs/promises";
import { build } from "esbuild";
import { chromium } from "playwright-core";

const { outputFiles } = await build({
  stdin: { loader: "tsx", resolveDir: process.cwd(), contents: `
    import { createRoot } from "react-dom/client";
    import { emit } from "@tauri-apps/api/event";
    import { mockIPC } from "@tauri-apps/api/mocks";
    import { enableModel } from "./agent/modelCatalog";
    import { AgentPanel } from "./src/components/Agent/AgentPanel";
    import { useAgentStore as agent } from "./src/components/Agent/agentStore";
    import { makeNodeMarker } from "./src/components/Agent/turnDocument";
    import { useAppearance } from "./src/components/Studio/Appearance";
    import { applyLocale } from "./src/i18n/index.ts";
    import { useProjectStore as project } from "./src/store/projectStore";

    applyLocale("zh-CN");
    for (const [key, value] of Object.entries(useAppearance.getState().derived.cssVars))
      document.documentElement.style.setProperty(key, value);
    const provider = { id: "test", source: "openai", name: "Demo" };
    const model = enableModel(provider, { slug: "gpt-6.3-astra", label: "Astra" }, []);
    const settings = { providers: [provider], models: [model], bindings: { chat: model.id }, behavior: {} };
    const version = revision => ({ session_id: "song", branch: "main", sequence: revision - 37,
      revision, head_commit: "rev" + revision });
    const track = { id: "track", name: "女声 · 副歌", mixer: { volume_db: 0, pan: 0 },
      clips: [{ id: "clip", name: "副歌", start_beat: 96, duration_beats: 32, content: { type: "audio" } }] };
    const global = { tempo_map: [{ beat: 0, bpm: 120 }], sections: [] };
    project.setState({
      project: { id: "project", name: "Demo", tracks: [track], global },
      trackIds: [track.id], trackMetaById: { track }, globalContext: global,
      activeBranch: "main", revision: 38, projectVersion: version(38),
    });
    const groups = ["first", "second"].map((id, i) => ({
      id, base: version(i ? 40 : 38), created: i, adoptions: [], solo: false, shared_mix: true,
      selection: { track_id: track.id, clip_id: "clip", note_ids: ["n1"], range: { start_beat: 96, end_beat: 128 } },
      entries: ["原版", i ? "A · 收短句尾" : "A · 保留首句", i ? "B · 尾音留白" : "B · 旋律上扬"]
        .map((name, j) => ({ name, audio_id: id + j, seconds: 20, lufs: -18, patches: j ? [{ note_id: "n1" }] : [] })),
    }));
    let sequence = 0;
    window.starts = [];
    window.answers = [];
    mockIPC((cmd, args) => {
      if (cmd === "agent_settings") return { settings, credentials: { test: "mock" } };
      if (cmd === "agent_start") { window.starts.push(args.request.runId); return; }
      if (cmd === "read_agent_sessions") return window.saved ? [structuredClone(window.saved)] : [];
      if (cmd === "save_agent_session") { window.saved = structuredClone(args.session); return; }
      if (cmd === "agent_candidates") return groups.filter(g => args.ids.includes(g.id));
      if (cmd === "agent_engage_questions") return args.questionIds;
      if (cmd === "agent_answer_questions") {
        if (window.rejectAnswer) throw new Error("mock answer rejection");
        window.answers.push(args);
      }
    }, { shouldMockEvents: true });
    await agent.getState().initialize();
    window.events = async events => {
      for (const event of events) {
        if (event.kind === "tool_result" && event.name === "apply_project_edits") {
          const revision = event.result.revision;
          project.setState({ revision, projectVersion: version(revision) });
        }
        await emit("humhum://agent", { runId: window.starts[0], sequence: ++sequence, event });
      }
    };
    window.reopen = async legacy => {
      if (legacy) {
        // Older sessions only kept the tools as step nodes, with answers on their traces.
        const turn = window.saved.turns[0];
        for (const [id, node] of Object.entries(turn.nodes)) {
          if (node.kind === "step") continue;
          delete turn.nodes[id];
          turn.markdown = turn.markdown.replace(makeNodeMarker(id), "");
        }
      }
      agent.getState().activateProject(null);
      await new Promise(requestAnimationFrame);
      agent.getState().activateProject("project", "song");
    };
    createRoot(document.getElementById("root")).render(<AgentPanel/>);
  ` },
  bundle: true, write: false, jsx: "automatic", format: "esm",
  define: { "process.env.NODE_ENV": '"production"' },
  loader: { ".svg": "dataurl", ".png": "dataurl", ".css": "empty" },
});

const browser = await chromium.launch({ channel: "msedge", headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 510, height: 1240 }, deviceScaleFactor: 1.5 });
  page.setDefaultTimeout(6500);
  const errors = [];
  page.on("pageerror", e => { errors.push(e.message); console.error(e); });
  await page.route(/^https?:/, route => route.request().isNavigationRequest()
    ? route.fulfill({ contentType: "text/html", body: '<!DOCTYPE html><div id="root"></div>' })
    : route.abort());
  await page.goto("http://localhost/");
  for (const file of await readdir("dist/assets"))
    if (file.endsWith(".css")) await page.addStyleTag({ path: "dist/assets/" + file });
  await page.addStyleTag({ content: ".card-agent { height:100vh; width:100vw; transition:none }" });
  await page.addScriptTag({ type: "module", content: outputFiles[0].text });
  const emit = (...events) => page.evaluate(events => window.events(events), events);
  const step = (step, name, result, input = {}) => {
    const call = { step, callId: "call-" + step, name, input };
    return [{ kind: "state_sync", step }, { kind: "tool_queued", ...call },
      { kind: "tool_result", ...call, summary: input.summary, result }];
  };
  const prose = text => ({ kind: "text", text });
  const doc = page.locator(".chat-doc");
  const editor = page.locator(".composer-shell textarea");
  const draft = "这条草稿留到下一轮。";
  const question = "哪一版副歌听起来更自然？";
  const answer = "先按段落合并人声，再复制一轨钢琴，我想先调一下音符。";
  const dock = page.locator(".question-dock");
  const state = page.locator(".agent-state-name");
  const bubble = doc.locator(".question-reply .agent-user-bubble");
  const prompt = doc.locator(".question-prompt");
  const intro = "这里有两个副歌旋律可供试听。";
  const follow = "好，我先整理人声，再准备钢琴轨。";
  const outro = "钢琴轨已经就绪，下面是两种句尾处理。";
  await editor.fill("请给副歌做两版旋律，保留伴奏。");
  await editor.press("Enter");
  await page.waitForFunction(() => window.starts.length === 1);
  await editor.fill(draft);
  await emit(
    prose(intro),
    ...step(1, "create_note_candidates", { candidate_id: "first" }),
    ...step(2, "render_and_analyze", { audio_render: { id: "mix", name: "副歌混音" } }),
    ...step(3, "ask_user", { question_id: "batch", status: "pending" },
      { questions: [{ id: "chorus", question, candidate_id: "first" }] }),
    ...step(4, "list_project_history", { revision: 38 }),
    { kind: "question_waiting" },
  );
  const input = dock.getByRole("textbox", { name: question });
  const submit = dock.getByRole("button", { name: "提交回答" });
  await doc.getByText("A · 保留首句", { exact: true }).waitFor();
  assert.equal(await state.innerText(), "等待你回答或跳过");
  const firstCard = await doc.locator(".candidate-card").elementHandle();
  await input.fill(answer);
  await page.evaluate(() => { window.rejectAnswer = true; });
  await submit.click();
  await dock.getByRole("alert").waitFor();
  assert.equal(await input.inputValue(), answer);
  assert.equal(await bubble.count(), 0);
  await page.evaluate(() => { window.rejectAnswer = false; });
  await submit.click();
  await dock.waitFor({ state: "detached" });
  await bubble.waitFor();
  assert.notEqual(await state.innerText(), "等待你回答或跳过");
  assert.equal(await bubble.innerText(), answer);
  assert.equal(await editor.inputValue(), draft);
  assert.deepEqual(await page.evaluate(() => window.answers), [
    { runId: await page.evaluate(() => window.starts[0]), questionId: "batch", answers: { chorus: answer } },
  ]);
  // Work may arrive while the host is still forwarding the user's reply to the agent.
  await emit(
    prose(follow),
    ...step(5, "apply_project_edits", { revision: 39 }, { summary: "合并人声片段" }),
    { kind: "question_answered", callId: "call-3", result: {
      question_id: "batch", responses: [{ id: "chorus", question, answer, skipped: false }],
    } },
    ...step(6, "apply_project_edits", { revision: 40 }, { summary: "新建钢琴轨道" }),
    prose(outro),
    ...step(7, "execute_script", { actions: [{ tool: "create_note_candidates", candidateId: "second" }] }),
  );
  const checkOrder = async (legacy = false) => {
    await doc.getByText("B · 尾音留白", { exact: true }).waitFor();
    await doc.getByText("A · 保留首句", { exact: true }).waitFor();
    assert.equal(await doc.locator(".candidate-card").count(), 2);
    assert.equal(await doc.locator(".agent-render-card").count(), 1);
    assert.equal(await prompt.count(), 1);
    assert.equal(await bubble.count(), 1);
    assert.equal(await bubble.innerText(), answer);
    assert.equal(await page.locator(".question-history,.question-dock").count(), 0);
    assert.equal(await page.locator(".chat-turn").count(), 1);
    const transcript = await doc.innerText();
    let index = -1;
    const order = [intro, "B · 旋律上扬", "副歌混音", question,
      ...(legacy ? [answer, "r38"] : ["r38", answer]), follow, "r39", "r40", outro, "B · 尾音留白"];
    for (const text of order) {
      const next = transcript.indexOf(text);
      assert.ok(next > index, "Expected " + text + " in chronological order in " + transcript);
      index = next;
    }
    assert.ok(await bubble.evaluate(el => {
      const rect = el.getBoundingClientRect();
      return Math.abs(rect.right - el.closest(".chat-doc").getBoundingClientRect().right) < 4;
    }));
  };
  await checkOrder();
  assert.ok(await firstCard.evaluate(el => el.isConnected), "Appending a reply must not remount a playing card");
  assert.equal(await editor.inputValue(), draft);
  assert.equal(await page.evaluate(() => window.starts.length), 1);
  assert.ok(await page.locator(".agent-status-strip").evaluate(el =>
    el.getBoundingClientRect().bottom <= document.querySelector(".composer-shell").getBoundingClientRect().top));
  await mkdir("../../target", { recursive: true });
  const extra = await page.locator(".agent-scroll").evaluate(el => el.scrollHeight - el.clientHeight);
  if (extra > 0) await page.setViewportSize({ width: 510, height: 1240 + extra });
  await page.screenshot({ path: "../../target/agent-timeline.png" });
  await emit({ kind: "done" });
  await page.waitForFunction(() => window.saved?.turns[0]?.lifecycle === "done");
  for (const legacy of [false, true]) {
    await page.evaluate(old => window.reopen(old), legacy);
    await checkOrder(legacy);
  }
  assert.deepEqual(errors, []);
  console.log("Chat timeline passed for live replies, delayed acknowledgements, retry and reopened sessions.");
} finally {
  await browser.close();
}
