// npm ci, then node candidate-card-smoke.mjs. No project files, devices or model needed.
import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { build } from "esbuild";
import { chromium } from "playwright-core";

function fixture() {
  const base = { session_id: "project", branch: "main", head_commit: "start", sequence: 1, revision: 29 };
  const selection = { track_id: "vocal", clip_id: "clip", note_ids: ["one", "two"],
    range: { start_beat: 96, end_beat: 128 } };
  return {
    base, selection, id: "test-group", created: Date.UTC(2026, 11, 20, 6, 42), adoptions: [], solo: false, shared_mix: true,
    entries: ["原版", "A · 保留第一句", "B · 旋律上扬", "C · 低起再绕回"].map((name, i) => ({
      name, audio_id: String(i), lufs: -18 + i, seconds: 20, patches: i ? [{ note_id: "one" }] : [],
    })),
  };
}

function wav() {
  const data = new Uint8Array(44 + 2 * 8000 * 20);
  const view = new DataView(data.buffer);
  const text = (pos, s) => data.set(new TextEncoder().encode(s), pos);
  text(0, "RIFF");
  text(8, "WAVEfmt ");
  text(36, "data");
  for (const [i, n] of [[4, data.length - 8], [16, 16], [24, 8000], [28, 16000], [40, data.length - 44]])
    view.setUint32(i, n, true);
  for (const [i, n] of [[20, 1], [22, 1], [32, 2], [34, 16]]) view.setUint16(i, n, true);
  return data.buffer;
}

const { outputFiles } = await build({
  stdin: { resolveDir: process.cwd(), loader: "tsx", contents: `
    import { createRoot } from "react-dom/client";
    import { mockIPC } from "@tauri-apps/api/mocks";
    import { CandidateCard } from "./src/components/Agent/CandidateCard";
    import { CandidateQuote } from "./src/components/Agent/CandidateQuote";
    import { ContextMenuHost } from "./src/components/Studio/ContextMenu";
    import { QuestionDock } from "./src/components/Agent/QuestionDock";
    import { useAgentStore } from "./src/components/Agent/agentStore";
    import { useProjectStore } from "./src/store/projectStore";
    import { applyLocale } from "./src/i18n/index.ts";
    const first = (${fixture})();
    const groups = [first];
    const next = {
      ...first, id: "second", parent: { candidate_id: first.id, index: 2 }, parent_name: first.entries[2].name,
      entries: [first.entries[2], { ...first.entries[1], name: "B1 · 保留上扬，句尾更舒展" },
        { ...first.entries[3], name: "B2 · 句尾留白" }],
    };
    const version = { ...first.base, head_commit: "new", sequence: 3, revision: 31 };
    const track = { id: "vocal", name: "女声 · 副歌", clips: [{ id: "clip" }] };
    useProjectStore.setState({ project: { id: "song", tracks: [track] }, projectVersion: version });
    const trace = [
      { name: "execute_script", result: { actions: [{ tool: "create_note_candidates", candidateId: first.id }] } },
      { name: "ask_user", input: { questions: [{ id: "q", question: "哪版更好？", candidate_id: first.id }] },
        result: { question_id: "batch" } },
    ];
    window.feedback = [];
    useAgentStore.setState({
      activeId: "chat", activeProjectId: "song", activeProjectSessionId: "project",
      sessions: [{ id: "chat", projectId: "song", turns: [{ id: "turn", trace }], history: { schema: 3, turns: [] } }],
      drafts: { chat: "已有草稿" }, attachmentDrafts: { chat: [{ name: "draft.wav" }] }, run: null,
    });
    window.agent = useAgentStore;
    window.freshTurn = (running = false) => useAgentStore.setState(s => ({
      activeId: "chat", run: running ? { sessionId: "chat", id: "turn", ready: true } : null,
      sessions: s.sessions.map(session => ({ ...session, turns: [{ id: "turn", trace }] })),
    }));
    window.answer = () => useAgentStore.setState(s => ({
      sessions: s.sessions.map(session => ({ ...session, turns: session.turns.map(turn => ({
        ...turn, trace: turn.trace.map(tool => tool.name === "ask_user"
          ? { ...tool, questionAnswer: { question_id: "batch", responses: [{ id: "q", answer: "B" }] } } : tool),
      })) })),
    }));
    window.project = useProjectStore;
    window.language = applyLocale;
    window.requests = [];
    mockIPC(async (cmd, args) => {
      window.requests.push({ cmd, args });
      if (cmd === "save_agent_session") return;
      if (cmd === "agent_start") {
        if (args.request.attachments.length) throw Error("Unexpected draft attachment");
        if (window.rejectStart) throw Error("mock host rejection");
        window.feedback.push({ text: args.request.prompt, ...args.request.candidateFeedback });
        return;
      }
      if (cmd === "agent_candidates") return structuredClone(args.ids.includes("second") ? [next] : groups);
      if (cmd === "agent_candidate_audio") {
        if (window.delay === args.id) await new Promise(resolve => { window.finish = resolve; });
        return (${wav})();
      }
      if (cmd === "agent_rebuild_candidates") {
        groups.unshift({ ...first, base: version, id: "new-group", rebuilt_from: first.id, created: first.created + 60000, adoptions: [],
          entries: first.entries.map(e => ({ ...e, audio_id: "updated-" + e.audio_id })) });
        return { candidate_id: "new-group" };
      }
      if (cmd === "agent_adopt_candidate") {
        if (window.conflict) throw Error("conflicting note edits");
        const applied = { ...version, head_commit: "applied", revision: 32, sequence: 4 };
        groups.find(group => group.id === args.id).adoptions.push({ version: applied, parts: args.parts });
        useProjectStore.setState({ projectVersion: applied });
        return { version: applied, warnings: [] };
      }
      throw Error(cmd);
    });
    const root = createRoot(document.getElementById("root"));
    root.render(<>
      <div className="chat-assistant-body"><CandidateCard candidateId={first.id} turnId="turn"/></div>
      <QuestionDock/><ContextMenuHost/>
    </>);
    window.showChild = () => root.render(<CandidateCard candidateId={next.id} turnId="turn"/>);
    window.showQuote = () => {
      const [message] = window.feedback;
      root.render(<div className="agent-user-bubble">
        <CandidateQuote text={message.text} feedback={message} version={version}/>
      </div>);
    };
    window.showManual = () => root.render(<CandidateCard candidateId={first.id}
      onDraft={() => { window.closedManual = true; }}/>);
  ` },
  jsx: "automatic", format: "esm", bundle: true, write: false,
  define: { "process.env.NODE_ENV": '"production"' },
  loader: { ".css": "empty", ".svg": "dataurl", ".png": "dataurl" },
});

const browser = await chromium.launch({ channel: "msedge", headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 355, height: 750 }, deviceScaleFactor: 2 });
  const errors = [];
  page.setDefaultTimeout(6000);
  page.on("pageerror", e => { errors.push(String(e)); console.error(e); });
  await page.route("http://localhost/", route => route.fulfill({ contentType: "text/html", body:
    '<!DOCTYPE html><html data-theme="night" data-polarity="dark" data-density="standard" data-shape="balanced"><body><div id="root" style="padding:12px"></div></body></html>' }));
  await page.goto("http://localhost/");
  const base = await readFile("src/index.css", "utf8");
  for (const [, name] of base.matchAll(/@import "(\.\/styles\/.*?\.css)";/g)) await page.addStyleTag({ path: "src/" + name });
  await page.addStyleTag({ content: base.replace(/@import .*?;/g, "") });
  await page.addStyleTag({ path: "src/styles/candidate-card.css" });
  await page.addScriptTag({ type: "module", content: outputFiles[0].text });
  const card = page.locator(".candidate-card");
  const takes = card.locator(".candidate-versions button");
  const text = label => page.getByText(label, { exact: true });
  const progress = card.getByRole("slider");
  const fits = async () => assert.equal(await card.evaluate(c => c.scrollWidth <= c.clientWidth), true);
  await takes.nth(3).waitFor();
  assert.equal(await card.count(), 1);
  assert.match(await card.innerText(), /第 25–32 小节/);
  await takes.nth(0).click();
  await page.waitForFunction(() => Number(document.querySelector(".candidate-card input").value) > 0.2);
  await progress.focus();
  await page.keyboard.press("End");
  await page.keyboard.press("ArrowLeft");
  await progress.click({ position: { x: 40, y: 4 } });
  await takes.nth(2).click();
  await card.getByRole("button", { name: /暂停.*B/ }).waitFor();
  assert.ok(Number(await progress.inputValue()) > 1);
  await fits();
  await mkdir("../../target", { recursive: true });
  await card.screenshot({ path: "../../target/candidate-card.png" });
  const editor = card.getByRole("textbox");
  const feedback = text("提修改意见…");
  const send = text("发给助手");
  const mark = text("标记当前播放位置");
  const tags = card.locator(".opinion-mark");
  const readOnly = async () => {
    await editor.waitFor({ state: "detached" });
    assert.equal(await card.locator(".candidate-actions button").count(), 0);
    assert.doesNotMatch(await card.innerText(), /采用时会检查|重新试听后再采用/);
  };
  await feedback.click();
  assert.equal(await editor.evaluate(el => document.activeElement === el), true);
  assert.equal(await send.isDisabled(), true);
  assert.equal(await card.getByRole("button", { name: /暂停.*B/ }).count(), 0);
  await page.keyboard.insertText("保留上扬🎵，改一下句尾");
  await page.keyboard.press("Home");
  for (let i = 0; i < 5; i++) await page.keyboard.press("ArrowRight");
  await mark.click();
  assert.equal(await tags.count(), 1);
  const firstPosition = Number(await progress.inputValue());
  await takes.nth(1).click();
  await card.getByRole("button", { name: /暂停.*A/ }).waitFor();
  await progress.click({ position: { x: 90, y: 4 } });
  await text("基于 B · 旋律上扬").waitFor();
  await editor.focus();
  await page.keyboard.press("End");
  await mark.click();
  await mark.click();
  await tags.nth(2).getByRole("button", { name: /删除/ }).click();
  assert.equal(await tags.count(), 2);
  await tags.first().getByRole("button", { name: /播放B/ }).click();
  await card.getByRole("button", { name: /暂停.*B/ }).waitFor();
  assert.ok(Math.abs(Number(await progress.inputValue()) - firstPosition) < 1);
  await editor.focus();
  await page.keyboard.press("End");
  await page.keyboard.press("Shift+Enter");
  await page.keyboard.insertText("这里参考 A 的节奏。");
  await editor.dispatchEvent("keydown", { key: "Enter", isComposing: true });
  assert.equal(await page.evaluate(() => window.feedback.length), 0);
  await card.getByRole("button", { name: "收起并保留草稿" }).click();
  await takes.nth(1).click();
  await text("继续写意见…").click();
  await text("基于 B · 旋律上扬").waitFor();
  assert.equal(await tags.count(), 2);
  await fits();
  await card.screenshot({ path: "../../target/candidate-feedback.png" });
  await editor.press("Enter");
  await card.getByRole("alert").waitFor();
  assert.equal(await tags.count(), 2);
  await page.evaluate(() => window.agent.setState({
    settings: { settings: { bindings: { chat: "mock" }, behavior: {} } }
  }));
  await page.evaluate(() => { window.rejectStart = true; });
  await send.click();
  await card.getByText(/mock host rejection/).waitFor();
  assert.match(await editor.innerText(), /参考 A 的节奏/);
  assert.equal(await tags.count(), 2);
  assert.equal(await page.evaluate(() => window.agent.getState().sessions[0].turns.length), 1);
  assert.equal(await page.evaluate(() => window.agent.getState().run), null);
  await page.evaluate(() => { window.rejectStart = false; });
  await send.click();
  await editor.waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => window.agent.getState().sessions[0].turns.length), 2);
  const message = await page.evaluate(() => window.feedback[0]);
  assert.equal(message.candidate_id, "test-group");
  assert.equal(message.index, 2);
  assert.equal(message.text, "保留上扬🎵，改一下句尾\n这里参考 A 的节奏。");
  assert.deepEqual(message.marks.map(({ index, offset }) => [index, offset]),
    [[2, "保留上扬🎵".length], [1, "保留上扬🎵，改一下句尾".length]]);
  assert.equal(await page.evaluate(() => window.agent.getState().drafts.chat), "已有草稿");
  assert.equal(await page.evaluate(() => window.agent.getState().attachmentDrafts.chat[0].name), "draft.wav");
  await readOnly();
  await takes.nth(1).click();
  await card.getByRole("button", { name: /暂停.*A/ }).waitFor();
  await readOnly();
  await page.evaluate(() => window.freshTurn(true));
  await feedback.click();
  await page.keyboard.insertText("待发意见");
  await editor.press("Enter");
  await card.getByRole("status").waitFor();
  assert.match(await card.getByRole("status").innerText(), /待答问题/);
  await text("取消").click();
  assert.equal(await page.evaluate(() => window.feedback.length), 1);
  assert.equal(await page.locator(".question-dock input").inputValue(), "");
  await feedback.click();
  await page.keyboard.insertText("完成后发给助手");
  await editor.press("Enter");
  await card.getByRole("status").waitFor();
  await page.evaluate(() => window.answer());
  await page.locator(".question-dock").waitFor({ state: "detached" });
  assert.equal(await editor.getAttribute("aria-readonly"), "true");
  assert.equal(await text("取消").isEnabled(), true);
  await page.evaluate(() => window.agent.setState(s => ({
    run: null,
    sessions: s.sessions.map(session => ({ ...session,
      turns: session.turns.map(t => ({ ...t, lifecycle: "done" })) })),
  })));
  await editor.waitFor({ state: "detached" });
  assert.deepEqual(await page.evaluate(() => window.feedback.map(m => m.text)), [message.text, "完成后发给助手"]);
  await page.evaluate(() => window.agent.setState({ run: null }));
  await readOnly();
  await card.getByRole("button", { name: "更多试听选项" }).click();
  assert.equal(await text("用当前工程重新试听").count(), 0);
  await text("打乱顺序盲听").click();
  assert.doesNotMatch(await card.innerText(), /旋律上扬|保留第一句|原版/);
  assert.equal(await card.locator('[aria-pressed="true"]').count(), 0);
  await text("显示版本名").click();
  await takes.nth(2).click();
  await card.getByRole("button", { name: /暂停.*B/ }).waitFor();
  await readOnly();
  await page.evaluate(() => window.freshTurn());
  await page.evaluate(() => { window.delay = "3"; });
  await takes.nth(3).click();
  await page.waitForFunction(() => !!window.finish);
  assert.equal(await text("采用这版").isDisabled(), true);
  assert.equal(await feedback.isDisabled(), true);
  await takes.nth(1).click();
  await page.evaluate(() => window.finish());
  await card.getByRole("button", { name: /暂停.*A/ }).waitFor();
  await takes.nth(2).click();
  await page.evaluate(() => { window.conflict = true; });
  await text("采用这版").click();
  await card.getByRole("alert").waitFor();
  await text("用当前工程重新试听").click();
  await page.waitForFunction(() => document.querySelector(".candidate-card select")?.value === "new-group");
  await page.evaluate(() => { window.conflict = false; });
  await takes.nth(2).click();
  await page.setViewportSize({ width: 268, height: 750 });
  await page.evaluate(() => window.language("en"));
  await text("Original").waitFor();
  await fits();
  await text("Suggest changes…").click();
  await text("Mark this position").click();
  await page.keyboard.insertText("Keep that phrase.");
  await card.getByRole("combobox").selectOption("test-group");
  await text("Suggest changes…").waitFor();
  await card.getByRole("combobox").selectOption("new-group");
  await text("Resume feedback…").click();
  assert.equal(await tags.count(), 1);
  assert.match(await editor.innerText(), /Keep that phrase\./);
  await text("Cancel").click();
  await takes.nth(2).click();
  await text("Use this version").click();
  await text("Applied").waitFor();
  await readOnly();
  await fits();
  assert.deepEqual(await page.evaluate(() => window.requests.filter(r => r.cmd === "agent_adopt_candidate")
    .map(({ args }) => [args.id, args.parts, args.lock])),
    ["test-group", "new-group"].map(id => [id, [[2, ["one", "two"]]], false]));
  await page.setViewportSize({ width: 355, height: 750 });
  await page.evaluate(() => window.language("zh-CN"));
  await text("已采用").waitFor();
  await card.screenshot({ path: "../../target/candidate-applied-readonly.png" });
  await page.evaluate(() => window.language("en"));
  await card.getByRole("combobox").selectOption("test-group");
  await takes.nth(1).click();
  await card.getByRole("button", { name: /Pause.*A/ }).waitFor();
  await readOnly();
  await page.evaluate(() => window.agent.setState({ activeId: null }));
  await card.getByRole("button", { name: /Play.*A/ }).waitFor();
  await page.evaluate(() => window.freshTurn());
  await text("Applied").waitFor();
  await readOnly();
  await page.evaluate(() => {
    const { projectVersion } = window.project.getState();
    window.project.setState({ projectVersion: { ...projectVersion, session_id: "reopened" } });
    window.agent.setState({ activeProjectSessionId: "reopened" });
  });
  await readOnly();
  await page.evaluate(() => window.showChild());
  await text("Preview with current project").waitFor();
  assert.equal(await text("Suggest changes…").count(), 0);
  await page.evaluate(() => {
    const { projectVersion } = window.project.getState();
    window.project.setState({ projectVersion: { ...projectVersion, session_id: "project" } });
    window.agent.setState({ activeProjectSessionId: "project" });
  });
  await text("Previous version").waitFor();
  assert.match(await takes.first().innerText(), /B · 旋律上扬/);
  assert.equal(await text("Original").count(), 0);
  await text("Use this version").waitFor();
  await text("Suggest changes…").click();
  await text("Based on B · 旋律上扬").waitFor();
  await card.locator(".opinion-insert").evaluate(async button => {
    for (let i = 0; i < 65; i++) {
      button.click();
      await Promise.resolve();
    }
  });
  assert.equal(await tags.count(), 64);
  assert.equal(await card.locator(".opinion-insert").isDisabled(), true);
  assert.equal(await text("Send to assistant").isDisabled(), true);
  await fits();
  await text("Cancel").click();
  await page.setViewportSize({ width: 355, height: 750 });
  await page.evaluate(() => window.language("zh-CN"));
  await text("上一版").waitFor();
  await takes.nth(1).click();
  await card.getByRole("button", { name: /暂停.*B1/ }).waitFor();
  await card.screenshot({ path: "../../target/candidate-child.png" });
  await feedback.click();
  await page.keyboard.insertText("还没提交的草稿");
  await page.evaluate(() => window.agent.setState(s => ({
    sessions: s.sessions.map(session => ({ ...session, turns: session.turns.map(turn => ({
      ...turn, trace: [{ name: "ask_user", input: { questions: [{ id: "q", candidate_id: "second" }] },
        result: { question_id: "batch" } }],
    })) })),
  })));
  await page.evaluate(() => window.answer());
  await readOnly();
  await takes.first().click();
  await card.getByRole("button", { name: /暂停.*旋律上扬/ }).waitFor();
  await readOnly();
  await page.evaluate(() => window.showQuote());
  await page.locator(".candidate-quote-mark").first().waitFor();
  assert.equal(await page.locator(".candidate-quote-mark").count(), 2);
  assert.match(await page.locator(".candidate-quote").innerText(), /B · 旋律上扬/);
  await page.locator(".candidate-quote-mark").last().click();
  await page.waitForFunction(() => window.requests.at(-1).cmd === "agent_candidate_audio" &&
    window.requests.at(-1).args.id === "1");
  const pauseQuote = page.getByRole("button", { name: /暂停.*A/ });
  await pauseQuote.click();
  await pauseQuote.waitFor({ state: "detached" });
  await page.locator(".candidate-quote-mark").last().click();
  await pauseQuote.waitFor();
  await page.locator(".agent-user-bubble").screenshot({ path: "../../target/candidate-quote.png" });
  await pauseQuote.click();
  await page.evaluate(() => {
    window.agent.setState({ activeId: null, drafts: { __draft__: "manual draft" } });
    window.showManual();
  });
  await feedback.click();
  await page.keyboard.insertText("再试一版");
  await page.evaluate(() => { window.rejectStart = true; });
  await editor.press("Enter");
  await card.getByText(/mock host rejection/).waitFor();
  assert.match(await editor.innerText(), /再试一版/);
  assert.equal(await page.evaluate(() => window.closedManual), undefined);
  assert.equal(await page.evaluate(() => window.agent.getState().activeId), null);
  assert.equal(await page.evaluate(() => window.agent.getState().drafts.__draft__), "manual draft");
  await page.evaluate(() => { window.rejectStart = false; });
  await editor.press("Enter");
  await page.waitForFunction(() => window.closedManual);
  assert.equal(await page.evaluate(() => {
    const { drafts, activeId } = window.agent.getState();
    return drafts[activeId];
  }), "manual draft");
  assert.deepEqual(errors, []);
  console.log("Chat previews passed: playback, feedback, queue cancellation, acknowledged replies, read-only history, adoption, rebuilds and narrow bilingual layouts.");
} finally {
  await browser.close();
}
