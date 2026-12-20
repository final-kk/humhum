// Run after building the desktop, daemon and Agent as described in desktop-smoke.mjs.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { cp, readFile, realpath, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { setTimeout as wait } from "node:timers/promises";
import { desktopFixture } from "./desktop-smoke.mjs";

const { base, root, bin, started, start, poll, issues } = await desktopFixture();
await cp("../../target/humhum-agent/agent-readers", join(bin, "agent-readers"), { recursive: true });
const requests = [];
const ask = questions => ({ name: "ask_user", args: { questions } });
function reply(step, messages) {
  if (step === 1 || step === 6) return {
    name: "execute_script",
    args: { summary: "Render previews", code:
      `for (const end of ${step === 1 ? "[6,5]" : "[4,3,2]"}) { const r=await studio.renderAndAnalyze({start:0,end,captureAudio:true}); print("clip",r.audioRender?.id); }` },
  };
  if (step === 2 || step === 7) {
    const result = messages.filter(m => m.role === "tool").at(-1)?.content;
    const ids = JSON.stringify(result)?.match(/@u\d+/g);
    const printed = JSON.parse(result)?.printed?.flat().filter(s => String(s).startsWith("@"));
    const clips = printed ?? ids;
    if (step === 2) {
      assert.equal(clips?.length, 2, result);
      return ask(clips.map((audio_id, i) => ({
        id: "part" + i, question: ["副歌衔接如何？", "桥段衔接如何？"][i], audio_id,
      })));
    }
    assert.equal(clips?.length, 3, result);
    return ask(clips.map((id, i) => ({
      id: "q" + i, question: "试听 " + "ABC"[i], options: ["喜欢", "再试试", "没有这种感觉", "无法播放"],
      [i === 1 ? "candidate_id" : "audio_id"]: id,
    })));
  }
  if (step === 4) return ask([{ id: "ending", question: "保留尾奏吗？", options: ["保留"] }]);
  if (step === 9) return ask([{ id: "next", question: "继续试听？", options: ["好的"] }]);
  if (step === 11) return ask([{ id: "free", question: "想改哪里？" }]);
  return { content: "第 " + step + " 步。" };
}
const server = createServer(async (req, res) => {
  try {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const { messages } = JSON.parse(Buffer.concat(chunks));
    requests.push(messages);
    const { name, args, content } = reply(requests.length, messages);
    const delta = name ? { tool_calls: [{ index: 0, id: "call_" + requests.length, type: "function",
      function: { name, arguments: JSON.stringify(args) } }] } : { content };
    const chunk = (delta, finish_reason = null) => "data: " + JSON.stringify({
      id: "completion-" + requests.length, model: "test", object: "chat.completion.chunk", created: 1,
      choices: [{ index: 0, delta, finish_reason }],
    }) + "\n\n";
    res.writeHead(200, { "Content-Type": "text/event-stream" });
    res.end(chunk({ role: "assistant", ...delta }) + chunk({}, name ? "tool_calls" : "stop") + "data: [DONE]\n\n");
  } catch (e) {
    issues.push(String(e));
    res.writeHead(400);
    res.end("Invalid test request");
  }
}).listen(0, "127.0.0.1");
await once(server, "listening");
let page;
try {
  const desktop = await start(bin, undefined, false, { loadWorkspace: false });
  page = desktop.page;
  page.setDefaultTimeout(15_000);
  const { call, close } = desktop;
  const button = name => page.getByRole("button", { name, exact: true });
  await button("简体中文").click();
  await button("新建编曲工程").click();
  await page.locator(".lab-create [data-initial-focus]").fill("Questions");
  await button("新建空白工程").click();
  await page.locator(".brand-trigger").waitFor();
  const field = page.locator(".composer-textarea");
  if (!await field.isVisible()) await button("协同").click();
  const { settings } = await call("agent_settings");
  const { facts } = JSON.parse(await readFile("agent/models.json", "utf8"));
  const provider = { id: randomUUID(), name: "Test", source: "custom",
    custom: { baseUrl: "http://127.0.0.1:" + server.address().port + "/v1", apiStyle: "openai-compatible", requiresKey: false } };
  const { spec } = facts.find(f => f.spec.protocol === "responses" && f.spec.tools && f.spec.streaming);
  const localSpec = { ...spec, protocol: "chat", nativeSearch: false, audioInput: false, reasoning: "default", reasoningMap: {} };
  const id = { providerId: provider.id, slug: "local-test" };
  await call("agent_update_settings", {
    settings: { ...settings, providers: [provider], models: [{ id, label: "Test", spec: localSpec }],
      bindings: { ...settings.bindings, chat: id } }, keys: {},
  });
  await page.locator(".chat-starter").first().waitFor();
  async function submit(text, timed = true) {
    await field.fill(text);
    await field.press("Enter");
    await dock.waitFor();
    if (timed) await dock.locator(".question-clock").waitFor();
    else assert.equal(await dock.locator(".question-clock").count(), 0);
  }
  const dock = page.locator(".question-dock");
  const proposalTurn = () => page.locator(".chat-turn").filter({ hasText: "副歌衔接如何？" });
  const fullTurn = () => page.locator(".chat-turn").filter({ hasText: "试听三版" });
  async function replay(turn, index, count) {
    await turn.locator(".question-prompt").waitFor();
    for (const toggle of await turn.locator('.agent-render-card > button[aria-expanded="false"]').all()) {
      await toggle.click();
    }
    const previews = turn.locator(".agent-render-card, .question-prompt");
    const buttons = previews.locator(".agent-render-play");
    assert.equal(await buttons.count(), count);
    await buttons.nth(index).click();
    await poll(() => previews.locator("audio").evaluate(a => a.currentTime > 0));
  }
  const end = () => page.locator(".send-circle-btn.danger").waitFor({ state: "detached" });
  await submit("分段试听", false);
  assert.equal(requests.length, 2);
  assert.equal(await dock.locator(".agent-render-play").count(), 2);
  await dock.locator(".agent-render-play").first().click();
  await poll(() => dock.locator("audio").evaluate(a => a.currentTime > 0.2));
  const inputs = dock.locator(".question-input input");
  assert.equal(await inputs.count(), 2);
  await inputs.first().fill("副歌的节奏很好");
  await dock.locator(".agent-render-play").last().click();
  await poll(() => dock.locator(".question-row").last().locator("audio").evaluate(a => a.currentTime > 0.2));
  assert.equal(await inputs.first().inputValue(), "副歌的节奏很好");
  assert.ok(await button("提交回答").isDisabled());
  await inputs.last().fill("桥段留一拍");
  assert.ok(await button("提交回答").isEnabled());
  assert.equal(requests.length, 2, "the model must not resume during playback or typing");
  assert.equal(await proposalTurn().locator(".question-outcome").count(), 0);
  await button("提交回答").click();
  await dock.waitFor({ state: "detached" });
  await end();
  assert.equal(requests.length, 3);
  const delivered = requests[2].filter(m => m.role === "user" && /user_answers.*副歌的节奏很好/.test(JSON.stringify(m.content)));
  assert.equal(delivered.length, 1);
  assert.match(JSON.stringify(delivered), /副歌的节奏很好.*桥段留一拍/);
  assert.equal(await proposalTurn().locator(".question-reply .agent-user-bubble").count(), 1);
  assert.doesNotMatch(await proposalTurn().innerText(), /本轮未回答|已超时/);
  await replay(proposalTurn(), 0, 2);
  await submit("再问一次", false);
  assert.equal(requests.length, 4);
  assert.ok(await button("提交回答").isDisabled());
  await dock.getByRole("button", { name: "跳过", exact: true }).click();
  await end();
  assert.equal(requests.length, 5);
  assert.match(JSON.stringify(requests[4]), /user_answers.*保留尾奏吗？.*skipped.{1,3}true/);
  await page.locator(".chat-turn").last().locator(".question-outcome").filter({ hasText: "已跳过" }).waitFor();
  console.log("Proposal questions held through playback and typing, resumed once on submit or skip.");
  await button("Agent 权限").click();
  await page.getByRole("option", { name: "完全授权" }).click();
  await button("开启").click();
  await submit("试听三版");
  assert.equal(requests.length, 7);
  assert.equal(await dock.locator(".agent-render-play").count(), 3);
  assert.ok(Number(await dock.getByRole("timer").innerText()) > 0);
  await page.locator(".card-agent").screenshot({ path: join(root, "timer.png") });
  assert.equal(await dock.locator(".question-input").count(), 0);
  const list = dock.locator(".question-options").first();
  assert.deepEqual(await list.locator(".question-letter").allTextContents(), ["A", "B", "C", "D"]);
  const rows = await list.locator("button").evaluateAll(items => items.map(item => {
    const { left, top, bottom, width } = item.getBoundingClientRect();
    return { left, top, bottom, width, textLeft: item.children[1].getBoundingClientRect().left };
  }));
  const listWidth = (await list.boundingBox()).width;
  assert.equal(rows.length, 4);
  for (const [i, row] of rows.entries()) {
    assert.ok(Math.abs(row.width - listWidth) < 1);
    assert.equal(row.left, rows[0].left);
    assert.equal(row.textLeft, rows[0].textLeft);
    if (i) assert.ok(row.top > rows[i - 1].bottom);
  }
  const liked = dock.getByRole("button", { name: "喜欢", exact: true }).nth(1);
  const footer = dock.locator(".question-actions");
  const footerVisible = () => footer.evaluate(actions => {
    const dock = actions.closest(".question-dock").getBoundingClientRect();
    const rect = actions.getBoundingClientRect();
    return rect.top >= dock.top && rect.bottom <= dock.bottom;
  });
  assert.ok(await footerVisible());
  await liked.click();
  await dock.getByText(/已停止倒计时/).waitFor();
  assert.equal(await liked.getAttribute("aria-pressed"), "true");
  assert.match(await footer.innerText(), /已填 1 \/ 3/);
  assert.ok(await footerVisible());
  await dock.locator(".agent-render-play").nth(1).click();
  await poll(() => dock.locator("audio").evaluate(a => a.currentTime > 0));
  await page.locator(".card-agent").screenshot({ path: join(root, "listening.png") });
  const write = dock.locator(".question-custom").first();
  await write.click();
  const customInput = dock.locator(".question-input input");
  await customInput.fill("保留弱起");
  await customInput.hover();
  const clearance = await dock.locator(".question-list").evaluate(scroller => {
    const left = scroller.getBoundingClientRect().left + scroller.clientLeft;
    const right = left + scroller.clientWidth;
    const controls = [...scroller.querySelectorAll(".question-options button, .question-input input")];
    return {
      scrolls: scroller.scrollHeight > scroller.clientHeight,
      focused: scroller.querySelector(".question-input input") === document.activeElement,
      gaps: controls.map(control => {
        const rect = control.getBoundingClientRect();
        return [rect.left - left, right - rect.right];
      }),
    };
  });
  assert.ok(clearance.scrolls && clearance.focused);
  assert.ok(clearance.gaps.every(([left, right]) => left >= 7.5 && right >= 7.5), JSON.stringify(clearance));
  await dock.screenshot({ path: join(root, "focused.png") });
  await write.click();
  await write.click();
  assert.equal(await customInput.inputValue(), "保留弱起");
  assert.match(await footer.innerText(), /已填 2 \/ 3/);
  assert.ok(await button("提交回答").isDisabled());
  await wait(61_000);
  assert.equal(requests.length, 7);
  assert.equal(await liked.getAttribute("aria-pressed"), "true");
  await dock.locator(".question-row").last().getByRole("button", { name: "跳过", exact: true }).click();
  assert.match(await footer.innerText(), /已填 3 \/ 3/);
  assert.ok(await button("提交回答").isEnabled());
  await button("提交回答").click();
  await dock.waitFor({ state: "detached" });
  const first = fullTurn();
  const bubble = first.locator(".question-reply .agent-user-bubble");
  await bubble.waitFor();
  await end();
  assert.equal(requests.length, 8);
  assert.match(JSON.stringify(requests[7]), /喜欢/);
  assert.match(JSON.stringify(requests[7]), /保留弱起/);
  assert.equal(await first.locator(".question-prompt").count(), 1);
  assert.equal(await bubble.count(), 1);
  assert.match(await bubble.innerText(), /1\. 保留弱起\s+2\. 喜欢/);
  assert.match(await first.locator(".question-outcome").innerText(), /已跳过第 3 项/);
  assert.match(await first.innerText(), /试听 A.*保留弱起.*第 8 步。/s);
  assert.equal(await first.locator(".question-batch, .question-history").count(), 0);
  await page.locator(".card-agent").screenshot({ path: join(root, "replay.png") });
  await replay(first, 0, 3);
  console.log("Rendered and replayed three linked previews, including a corrected candidate ID.");
  const startTime = Date.now();
  await submit("等待一分钟");
  assert.equal(requests.length, 9);
  await poll(() => requests.length === 10, 75_000);
  await end();
  assert.ok(Date.now() - startTime >= 59_900);
  assert.match(JSON.stringify(requests[9]), /完全授权.*用户未响应/);
  const timeout = page.locator(".chat-turn").last();
  await timeout.locator(".question-outcome").filter({ hasText: /已超时/ }).waitFor();
  assert.equal(await timeout.locator(".question-reply .agent-user-bubble").count(), 0);
  assert.equal(await timeout.getByText("补充回答").count(), 0);
  assert.match(await timeout.innerText(), /继续试听？.*已超时.*第 10 步。/s);
  await submit("等待后停止");
  assert.equal(requests.length, 11);
  const text = dock.locator(".question-input input");
  await text.focus();
  await page.keyboard.insertText("保留第一拍");
  await dock.getByText(/已停止倒计时/).waitFor();
  assert.equal(await text.inputValue(), "保留第一拍");
  await page.locator(".send-circle-btn.danger").click();
  await end();
  assert.equal(requests.length, 11);
  assert.equal(await dock.count(), 0);
  assert.match(await page.locator(".chat-turn").last().innerText(), /想改哪里？.*本轮未回答/s);
  const project = (await call("get_workspace")).active.root;
  await close();
  const reopened = await start(bin, join(project, "project.humhum"));
  page = reopened.page;
  await page.locator(".brand-trigger").waitFor();
  if (!await page.locator(".composer-textarea").isVisible()) await button("协同").click();
  await replay(proposalTurn(), 1, 2);
  assert.equal(await proposalTurn().locator(".question-reply .agent-user-bubble").count(), 1);
  const restored = fullTurn();
  await replay(restored, 2, 3);
  assert.equal(await restored.locator(".question-reply .agent-user-bubble").count(), 1);
  assert.match(await restored.innerText(), /试听 A.*保留弱起.*第 8 步。/s);
  await reopened.close();
  assert.deepEqual(issues, []);
  assert.equal(dirname(await realpath(root)), await realpath(base));
  assert.equal(await realpath(bin), join(await realpath(root), "portable"));
  await rm(bin, { recursive: true, maxRetries: 25, retryDelay: 100 });
  console.log("Full-access wait, timeline order, timeout, cancellation and playback after reopening passed.");
} catch (error) {
  console.error("Calls", requests.length, issues, await page?.locator(".card-agent").innerText({ timeout: 1000 }).catch(() => ""));
  throw error;
} finally {
  server.closeAllConnections();
  server.close();
  for (const child of started) if (child.exitCode === null) child.kill();
}
