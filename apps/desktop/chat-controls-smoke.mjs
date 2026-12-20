// Run with "node chat-controls-smoke.mjs" after the builds described in desktop-smoke.mjs.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { readFile, realpath, rm } from "node:fs/promises";
import { dirname, join } from "node:path";
import { createCanvas, loadImage } from "@napi-rs/canvas";
import { desktopFixture } from "./desktop-smoke.mjs";

const { base, root, bin, started, start, poll, issues } = await desktopFixture();
const launch = () => start(bin, undefined, false, { loadWorkspace: false });
const button = (p, name) => p.getByRole("button", { name, exact: true });
try {
  const { page, context, call, close } = await launch();
  page.setDefaultTimeout(10000);
  await button(page, "简体中文").click();
  await button(page, "新建编曲工程").waitFor();
  const { settings } = await call("agent_settings");
  assert.equal(settings.behavior.scriptMode, true);
  const { facts } = JSON.parse(await readFile("agent/models.json", "utf8"));
  const providers = ["chatgpt", "openai", "anthropic", "deepseek", "custom", "google"].map(source => ({
    id: randomUUID(), name: source === "google" ? "Studio" : source, source,
    ...(source === "custom" && { custom: { baseUrl: "http://127.0.0.1:1/v1", apiStyle: "openai-compatible", requiresKey: false } }),
  }));
  const { spec, slug: known } = facts.find(f => f.spec.protocol === "responses" && f.spec.tools && f.spec.streaming);
  const models = [
    ["chatgpt", "responses"], ["openai", "responses"], ["anthropic", "anthropic"], ["deepseek", "deepseek"],
    ["custom", "chat"], ["custom", "chat", "anthropic/test"], ["custom", "chat", known], ["google", "gemini"],
  ].map(([source, protocol, slug], i) => ({
    id: { providerId: providers.find(p => p.source === source).id, slug: i < 2 ? "gpt-6.3-astra" : slug ?? "test-" + i },
    label: "Model " + i,
    spec: { ...spec, protocol, nativeSearch: false, audioInput: false, reasoning: "default",
      reasoningMap: i === 0 ? { low: "low", high: "high", max: "max" } : i === 1 ? { low: "low", high: "high" } : i === 3 ? { max: "max" } : {} },
  }));
  for (const slug of ["gemini-4-neon", "gemini-4-argon"]) {
    const { label, spec } = facts.find(f => f.slug === slug);
    models.push({ id: { providerId: providers.find(p => p.source === "google").id, slug }, label,
      spec: { ...spec, reasoning: "medium" } });
  }
  await call("agent_update_settings", {
    settings: { ...settings, providers, models, bindings: { ...settings.bindings, chat: models[0].id } },
    keys: {},
  });
  await button(page, "新建编曲工程").click();
  await page.locator(".lab-create [data-initial-focus]").fill("Chat controls");
  await button(page, "新建空白工程").click();
  await page.locator(".brand-trigger").waitFor();
  const field = page.locator(".composer-textarea");
  if (!await field.isVisible()) await button(page, "协同").click();
  await field.focus();
  assert.deepEqual(await field.evaluate(e => {
    const s = getComputedStyle(e);
    return [s.outlineStyle, s.borderTopWidth, s.boxShadow];
  }), ["none", "0px", "none"]);
  const mode = button(page, "执行模式");
  assert.equal(await mode.innerText(), "脚本模式");
  await call("open_preferences_window", { tab: "appearance" });
  const pref = await poll(() => context.pages().find(p => p.url().includes("window=preferences")));
  pref.on("pageerror", e => issues.push(e.message));
  pref.setDefaultTimeout(10000);
  const themes = pref.locator(".theme-tile strong");
  await themes.nth(7).waitFor();
  assert.deepEqual(await themes.allTextContents(), [
    "极夜玻璃", "东京夜曲", "AT力场-01", "双马尾歌姬", "晴昼玻璃", "羊皮纸", "AT力场-02", "精灵魔法使",
  ]);
  await themes.nth(1).click();
  await page.locator('html[data-theme="tokyo"]').waitFor({ state: "attached" });
  await page.bringToFront();
  await button(page, "模型与推理强度").click();
  const panel = page.locator(".chat-model-picker");
  const logos = page.locator(".composer-model-select .provider-logo, .chat-effort-heading .provider-logo");
  const brands = locator => locator.evaluateAll(nodes => nodes.map(node => node.dataset.brand));
  assert.deepEqual(await brands(logos), ["openai", "openai"]);
  const slider = panel.getByRole("slider", { name: "推理强度" });
  const effort = () => slider.getAttribute("aria-valuetext");
  const persistent = button(panel, "持续模式");
  const reset = button(panel, "恢复模型默认推理强度");
  const checkDefault = async (label = "默认", auto = "自动") => {
    assert.equal(await button(panel, auto).count(), 0);
    assert.equal(await button(panel, label).count(), 0);
    assert.equal(await panel.locator(".chat-effort-heading strong").innerText(), label);
    assert.equal(await page.locator(".composer-model-select .chat-model-effort").innerText(), label);
    assert.equal(await panel.locator(".chat-effort-fill").count(), 0);
  };
  assert.equal(await persistent.count(), 0);
  assert.equal(await panel.locator("[data-model]").count(), 0);
  await checkDefault();
  assert.equal(await effort(), "默认");
  assert.equal(await slider.getAttribute("max"), "2");
  const box = await slider.boundingBox();
  const y = box.y + box.height / 2;
  await page.mouse.click(box.x + box.height / 2, y);
  assert.equal(await effort(), "低");
  await page.mouse.down();
  await page.mouse.move(box.x + box.width - box.height / 2, y, { steps: 12 });
  await page.mouse.up();
  assert.equal(await effort(), "最高");
  await slider.press("ArrowLeft");
  assert.equal(await effort(), "高");
  // WebView2 does not expose the native range thumb via getComputedStyle.
  const image = await loadImage(await slider.screenshot());
  const pixel = createCanvas(1, 1).getContext("2d");
  pixel.drawImage(image, -Math.floor(image.width / 2), -Math.floor(image.height / 2));
  const color = Buffer.from(pixel.getImageData(0, 0, 1, 1).data).toString("hex").slice(0, 6);
  assert.equal("#" + color, await slider.evaluate(el => getComputedStyle(el).getPropertyValue("--slider-thumb-bg").trim()));
  await slider.press("ArrowLeft");
  assert.equal(await effort(), "低");
  await reset.click();
  await checkDefault();
  assert.equal(await effort(), "默认");
  await button(panel, "对话模型").click();
  assert.deepEqual(await brands(panel.locator("[data-model] .provider-logo")),
    ["openai", "openai", "anthropic", "deepseek", "custom", "anthropic", "openai", "google", "google", "google"]);
  await panel.locator("[data-model]").nth(1).click();
  assert.equal(await slider.getAttribute("max"), "1");
  await slider.press("End");
  await persistent.click();
  assert.equal(await persistent.getAttribute("aria-pressed"), "true");
  assert.equal(await slider.isDisabled(), true);
  assert.equal(await button(panel, "自动").count(), 0);
  assert.match(await panel.innerText(), /24 小时/);
  await persistent.click();
  assert.equal(await effort(), "高");
  await persistent.click();
  await reset.click();
  assert.equal(await persistent.getAttribute("aria-pressed"), "false");
  assert.equal(await slider.isEnabled(), true);
  await checkDefault();
  assert.equal(await effort(), "默认");
  await persistent.click();
  await button(panel, "对话模型").click();
  await panel.locator("[data-model]").nth(3).click();
  assert.equal(await persistent.count(), 0);
  assert.equal(await slider.count(), 0);
  await button(panel, "最高").click();
  assert.equal(await button(panel, "最高").getAttribute("aria-pressed"), "true");
  await reset.click();
  await checkDefault();
  assert.equal(await button(panel, "最高").getAttribute("aria-pressed"), "false");
  assert.equal(await slider.count(), 0);
  await button(panel, "对话模型").click();
  const search = panel.getByRole("textbox");
  const top = (await search.boundingBox()).y;
  await search.fill("test-7");
  assert.equal(await panel.locator("[data-model]").count(), 1);
  assert.equal((await search.boundingBox()).y, top);
  await search.press("Enter");
  await panel.getByText("此模型不支持调整推理强度").waitFor();
  assert.match(await panel.innerText(), /Studio · Model 7/);
  assert.deepEqual(await brands(logos), ["google", "google"]);
  assert.equal(await slider.count(), 0);
  for (const [name, labels] of [["Gemini 4 Neon", ["低", "中", "高", "极高"]], ["Gemini 4 Argon", ["低", "中", "高"]]]) {
    await button(panel, "对话模型").click();
    await panel.locator("[data-model]").filter({ hasText: name }).click();
    assert.equal(await slider.getAttribute("max"), String(labels.length - 1));
    assert.deepEqual(await panel.locator(".chat-effort-labels button").allTextContents(), labels);
    assert.equal(await effort(), "中");
    assert.equal(await panel.locator(".chat-effort-heading strong").innerText(), "中");
    await reset.click();
    await checkDefault();
    assert.equal(await effort(), "默认");
    assert.equal(await panel.locator(".chat-effort-ticks i").count(), labels.length);
    assert.equal(await slider.getAttribute("max"), String(labels.length - 1));
    await slider.press("ArrowRight");
    assert.equal(await effort(), "低");
    await button(panel, labels.at(-1)).click();
    assert.equal(await effort(), labels.at(-1));
    await reset.click();
    await checkDefault();
    assert.equal(await effort(), "默认");
  }
  await page.keyboard.press("Escape");
  await panel.waitFor({ state: "hidden" });

  await pref.bringToFront();
  await button(pref, "Agent 设置与模型配置").click();
  await button(pref, "Agent 设置").click();
  const defaults = button(pref, "默认执行模式");
  assert.equal(await defaults.innerText(), "脚本模式");
  await defaults.click();
  await pref.getByRole("option", { name: "工具模式" }).click();
  await button(pref, "保存设置").click();
  await poll(async () => await mode.innerText() === "工具模式");
  await mode.click();
  await page.getByRole("option", { name: "脚本模式" }).click();
  const { revision } = await call("get_ui_settings");
  const [ok] = await call("update_ui_settings", { revision, changes: [{ field: "locale", value: "en" }] });
  assert.ok(ok);
  assert.equal(await button(pref, "Default execution mode").innerText(), "Tools mode");
  assert.equal(await button(page, "Execution mode").innerText(), "Script mode");

  const { active } = await call("get_workspace");
  const request = { persistent: true, prompt: "test", runId: randomUUID(), instanceId: active.instance_id,
    sessionId: randomUUID(), history: { schema: 3, turns: [] }, model: models[0].id,
    context: { references: [] }, approval: "proposal" };
  await assert.rejects(call("agent_start", { request }), /不支持持续模式/);
  await assert.rejects(call("agent_start", { request: { ...request, model: models[1].id, reasoning: "max" } }), /不能同时指定/);

  // The isolated API connection has no key. Exercise submission without sending a paid request.
  await page.locator(".composer-model-select").click();
  await panel.locator(".chat-model-name").click();
  await panel.locator("[data-model]").nth(1).click();
  await checkDefault("Default", "Auto");
  assert.equal(await panel.getByRole("slider").getAttribute("aria-valuetext"), "Default");
  await panel.getByRole("slider").press("End");
  await button(panel, "Persistent mode").click();
  await page.keyboard.press("Escape");
  const history = async () => (await call("read_agent_sessions", { instanceId: active.instance_id }))[0];
  for (const [i, label] of ["Persistent offline test", "Standard offline test"].entries()) {
    await field.fill(label);
    await page.locator(".send-circle-btn").click();
    await poll(async () => (await history())?.turns?.[i]?.lifecycle === "failed", 6000);
    const session = await history();
    assert.equal(session.mode, "script");
    assert.equal(session.reasoning, "high");
    assert.equal(session.turns[i].effort, i === 0 ? "persistent" : undefined);
    assert.match(session.turns[i].error, /API Key/);
  }
  await close();
  const restart = await launch();
  await button(restart.page, "New music project").waitFor();
  assert.equal((await restart.call("agent_settings")).settings.behavior.scriptMode, false);
  await restart.close();
  assert.deepEqual(issues, []);
  console.log("Theme names, slider color, model levels, focus, execution defaults, language switch and restart passed.");
  assert.equal(dirname(await realpath(root)), await realpath(base));
  assert.equal(await realpath(bin), join(await realpath(root), "portable"));
  await rm(bin, { recursive: true, maxRetries: 25, retryDelay: 100 });
} finally {
  for (const child of started) if (child.exitCode === null) child.kill();
}
