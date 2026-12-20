// Run after building the desktop as described in desktop-smoke.mjs.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { readFile, realpath, rm } from "node:fs/promises";
import { dirname, join } from "node:path";
import { desktopFixture } from "./desktop-smoke.mjs";

const { base, root, bin, started, start, poll, issues } = await desktopFixture();
try {
  const { page, call, close } = await start(bin, undefined, false, { loadWorkspace: false });
  page.setDefaultTimeout(10000);
  const button = name => page.getByRole("button", { name, exact: true });
  const tabs = page.locator(".chrome-tab-handle");
  const dock = page.locator(".chrome-dock-wrap");
  const active = dock.locator(".chrome-tab.active");
  const card = dock.locator(".chrome-dock-card");
  await button("简体中文").click();
  await button("新建编曲工程").click();
  await page.locator(".lab-create [data-initial-focus]").fill("Workbench");
  await button("新建空白工程").click();
  await page.locator(".brand-trigger").waitFor();
  if (!await page.locator(".composer-textarea").isVisible()) await button("协同").click();
  await page.locator(".chat-empty-state").waitFor();
  const suggestions = page.locator(".chat-starter");
  assert.equal(await suggestions.count(), 0);

  // Give the isolated instance a local model binding. Filling a starter must never submit it.
  const { settings } = await call("agent_settings");
  const { facts } = JSON.parse(await readFile("agent/models.json", "utf8"));
  const provider = { id: randomUUID(), name: "Test", source: "custom",
    custom: { baseUrl: "http://127.0.0.1:1/v1", apiStyle: "openai-compatible", requiresKey: false } };
  const { spec } = facts.find(f => f.spec.protocol === "responses" && f.spec.tools && f.spec.streaming);
  const localSpec = { ...spec, protocol: "chat", nativeSearch: false, audioInput: false, reasoning: "default", reasoningMap: {} };
  const id = { providerId: provider.id, slug: "local-test" };
  await call("agent_update_settings", {
    settings: { ...settings, providers: [provider], models: [{ id, label: "Test", spec: localSpec }],
      bindings: { ...settings.bindings, chat: id } },
    keys: {},
  });
  await suggestions.nth(3).waitFor();
  assert.equal(await suggestions.count(), 4);
  const field = page.locator(".composer-textarea");
  await field.fill("Intro");
  const prompt = await suggestions.first().getAttribute("title");
  await suggestions.first().click();
  await page.locator(".composer-textarea:focus").waitFor();
  assert.equal(await field.inputValue(), "Intro\n" + prompt);
  assert.equal(await suggestions.count(), 4);

  const toolbar = page.locator(".arr-header");
  const metrics = await toolbar.evaluate(el => [el.clientWidth, el.scrollWidth, el.clientHeight]);
  assert.ok(metrics[0] >= metrics[1] && metrics[2] <= 44, JSON.stringify(metrics));
  await tabs.first().click();
  const first = await active.boundingBox();
  const closeTab = active.locator(".chrome-tab-close");
  const checkClose = (button, visible) => poll(() => button.evaluate((el, shown) => {
    const style = getComputedStyle(el);
    return (Number(style.opacity) > 0) === shown && style.pointerEvents === (shown ? "auto" : "none");
  }, visible), 2000);
  if (await page.evaluate(() => matchMedia("(hover: hover)").matches)) {
    await checkClose(closeTab, true);
    await toolbar.hover();
    await checkClose(closeTab, false);
    await tabs.nth(1).hover();
    await checkClose(dock.locator(".chrome-tab-close").nth(1), true);
    await checkClose(closeTab, false);
    await tabs.first().press("Tab");
    await checkClose(closeTab, true);
    assert.equal(await closeTab.evaluate(el => el.matches(":focus-visible")), true);
    assert.equal((await active.boundingBox()).width, first.width);
  }
  const panel = await card.boundingBox();
  assert.equal(first.x, panel.x);
  assert.ok(Math.abs(first.y - panel.y - panel.height) <= 1.1);
  assert.equal(await card.evaluate(el => getComputedStyle(el).borderBottomLeftRadius), "0px");
  await tabs.nth(3).click();
  await button("开始分析").waitFor();
  assert.notEqual(await card.evaluate(el => getComputedStyle(el).borderBottomLeftRadius), "0px");
  for (const side of ["::before", "::after"]) {
    assert.notEqual(await active.evaluate((el, side) => getComputedStyle(el, side).content, side), "none");
  }
  await tabs.nth(3).press("Alt+ArrowLeft");
  assert.equal(await tabs.nth(2).innerText(), "听觉分析实验室");
  const source = await tabs.nth(2).boundingBox();
  await page.mouse.move(source.x + 8, source.y + source.height / 2);
  await page.mouse.down();
  await page.mouse.move(first.x + 5, first.y + first.height / 2, { steps: 8 });
  await page.mouse.up();
  await dock.locator(".chrome-tab:first-child.active").waitFor();
  assert.equal(await tabs.first().innerText(), "听觉分析实验室");
  assert.equal((await active.boundingBox()).x, panel.x);
  await button("收起底部标签工作区").click();
  await card.waitFor({ state: "hidden" });
  await button("导出").click();
  assert.equal(await active.locator(".chrome-tab-label").innerText(), "母带与导出");
  assert.equal(await card.locator(".dock-result-card").count(), 0);
  await button("开始离线渲染导出").click();
  await card.getByText("离线混音导出完成").waitFor();
  assert.match(await card.locator(".dock-result-card").innerText(), /Workbench\.wav/);
  await active.locator(".chrome-tab-handle").hover();
  await closeTab.click();
  await dock.locator(".chrome-tab-add").click();
  await page.locator(".add-tab-portal .cmd-item").filter({ hasText: "母带与导出" }).click();
  await button("开始离线渲染导出").waitFor();
  assert.equal(await active.count(), 1);
  await close();
  assert.deepEqual(issues, []);
  assert.equal(dirname(await realpath(root)), await realpath(base));
  assert.equal(await realpath(bin), join(await realpath(root), "portable"));
  await rm(bin, { recursive: true, maxRetries: 25, retryDelay: 100 });
  console.log("Starter draft, arrangement toolbar, dock geometry, tab actions and WAV export passed.");
} finally {
  for (const child of started) if (child.exitCode === null) child.kill();
}
