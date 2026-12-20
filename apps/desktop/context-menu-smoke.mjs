// Run in apps/desktop after building the portable Agent, daemon and custom-protocol desktop.
// All interaction targets the fixture's empty project. Read snapshots via the host only.
import assert from "node:assert/strict";
import { realpath, rm } from "node:fs/promises";
import { dirname, join } from "node:path";
import { desktopFixture } from "./desktop-smoke.mjs";

const { base, root, bin, started, start, poll, issues } = await desktopFixture();
try {
  const { page, call, context, close } = await start(bin, undefined, false, { loadWorkspace: false });
  page.setDefaultTimeout(8000);
  const button = name => page.getByRole("button", { name, exact: true });
  const menus = page.locator(".hh-context-menu");
  const action = text => menus.locator(".cmd-item").filter({ hasText: text }).first();
  const hint = id => menus.locator(`[data-command="${id}"] .hh-menu-shortcut`).textContent();
  const form = page.locator("#context-form");
  const apply = page.locator('[form="context-form"]');
  const headers = page.locator(".arr-track-head");
  const titles = headers.locator(".track-head-name");
  const dots = headers.locator("button.track-dot");
  const current = () => call("get_project_state");
  const tracks = async () => (await current()).state.tracks;
  const colors = async () => (await tracks()).map(t => t.color.toLowerCase());
  const visibleColors = async () => dots.evaluateAll(nodes =>
    nodes.map(el => el.style.getPropertyValue("--track-dot-color").trim().toLowerCase()));
  const right = async (target, position) => {
    await target.click({ button: "right", position });
    await menus.first().waitFor();
  };
  const dismiss = async () => {
    await page.keyboard.press("Escape");
    await menus.first().waitFor({ state: "hidden" });
  };
  const withinBounds = async () => {
    assert.ok(await menus.evaluateAll(nodes => nodes.length && nodes.every(menu => {
      const r = menu.getBoundingClientRect();
      return r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight;
    })));
  };
  const suppressed = locator => locator.evaluate(el => !el.dispatchEvent(new MouseEvent("contextmenu",
    { view: window, bubbles: true, cancelable: true, clientX: window.innerWidth - 1, clientY: innerHeight - 1 })));

  await button("简体中文").click();
  await button("新建编曲工程").hover();
  assert.match(await button("新建编曲工程").getAttribute("title"), /Ctrl\+N$/);
  await right(button("新建编曲工程"));
  assert.equal(await hint("file.new"), "Ctrl+N");
  assert.equal(await hint("file.open"), "Ctrl+O");
  await dismiss();
  await button("新建编曲工程").click();
  const projectName = page.locator(".lab-create [data-initial-focus]");
  // Keep the test independent of the user's clipboard and OS permissions.
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      value: { readText: async () => "menus" }, configurable: true,
    });
  });
  await projectName.fill("Context test");
  await projectName.evaluate(el => el.setSelectionRange(8, 12));
  assert.equal(await suppressed(projectName), true);
  await action("粘贴").waitFor();
  assert.equal(await action("粘贴").locator(".hh-menu-shortcut").textContent(), "Ctrl+V");
  await withinBounds();
  await action("粘贴").click();
  await poll(async () => await projectName.inputValue() === "Context menus");
  await page.evaluate(() => Reflect.deleteProperty(navigator, "clipboard"));
  assert.equal(await projectName.inputValue(), "Context menus");
  await button("新建空白工程").click();
  await page.locator(".brand-trigger").waitFor();
  assert.match(await page.locator(".tb-lcd").getAttribute("title"), /Ctrl\+P[\s\S]*Home/);
  assert.match(await page.locator(".tb-icon-btn.play").getAttribute("title"), /Space[\s\S]*Shift\+Space/);
  await right(page.locator(".tb-icon-btn.play"));
  assert.equal(await hint("transport.start"), "Home");
  await dismiss();
  await right(page.locator(".brand-trigger"));
  assert.equal(await hint("navigation.jump"), "Ctrl+P");
  await menus.locator('[data-command="navigation.jump"]').click();
  await page.locator(".shortcut-palette input").waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".shortcut-palette").waitFor({ state: "hidden" });
  assert.equal(await suppressed(page.locator("body")), true);
  assert.equal(await menus.count(), 0);

  for (const [i, preset] of ["drum_kit", "pluck_bass", "felt_piano"].entries()) {
    await page.locator(".arr-add-track").click();
    await page.locator(".add-track-search-input").fill(preset);
    await page.locator(".add-track-search-results .cmd-item").first().click();
    await titles.nth(i).waitFor();
  }
  const initial = await colors();
  assert.equal(new Set(initial).size, 3);
  assert.deepEqual(await visibleColors(), initial);
  assert.ok((await tracks()).every(t => t.color_mode === "instrument"));
  console.log("Tracks use distinct automatic colors.");

  await titles.first().click();
  await titles.nth(2).click({ modifiers: ["Control"] });
  await right(titles.first());
  const group = action("轨道颜色（已选 2 条）");
  await group.waitFor();
  await page.locator(".arr-scroll").evaluate(el => el.dispatchEvent(new Event("scroll")));
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert.ok(await group.isVisible(), "Selection scrolling must not close the track menu");
  assert.equal(await page.locator('.arr-track-head[data-multi="true"]').count(), 2);
  assert.ok(await menus.first().locator('[role="group"]').count() >= 3);
  assert.ok(await menus.first().locator(".cmd-item").evaluateAll(rows => rows.length && rows.every(row => {
    const slot = row.querySelector(".hh-menu-shortcut");
    return row.firstElementChild?.tagName.toLowerCase() === "svg" && slot && slot.offsetWidth > 0;
  })));
  assert.equal(await action("批量").locator(".hh-menu-shortcut").textContent(), "Shift+F2");
  assert.equal(await group.locator(".hh-menu-shortcut").textContent(), "");
  await group.hover();
  const palette = page.locator(".hh-color-grid");
  await palette.waitFor();
  await withinBounds();
  assert.equal(await palette.locator("button").count(), 16);
  await palette.locator('[aria-label="#ec4899"]').click();
  await poll(async () => (await visibleColors()).join() === ["#ec4899", initial[1], "#ec4899"].join());
  assert.deepEqual((await tracks()).map(t => t.color_mode), ["manual", "instrument", "manual"]);
  await page.locator(".tb-module button[aria-label='撤销']").first().click();
  await poll(async () => (await visibleColors()).join() === initial.join());
  assert.deepEqual(await colors(), initial);
  await titles.first().click();
  await titles.nth(2).click({ modifiers: ["Shift"] });
  await right(titles.nth(1));
  await action("轨道颜色（已选 3 条）").waitFor();
  await dismiss();
  await right(titles.nth(1));
  await page.mouse.move(1, 1);
  await page.mouse.wheel(0, 70);
  await menus.first().waitFor({ state: "hidden" });
  console.log("Multi-select, palette, shortcut hints and one-step undo passed.");

  await titles.first().click();
  await dots.first().click();
  await action("自定义颜色").click();
  const hex = form.locator('[name="color"]');
  await hex.fill("#7e29f2");
  assert.equal(await suppressed(hex), true);
  await action("全选").click();
  assert.equal(await hex.inputValue(), "#7e29f2");
  assert.ok(await hex.evaluate(el => el.selectionStart === 0 && el.selectionEnd === el.value.length));
  await apply.click();
  await poll(async () => (await visibleColors())[0] === "#7e29f2");
  await right(dots.nth(1));
  await action("整理全部轨道配色").click();
  await form.locator("select").selectOption("order");
  assert.ok(await form.locator('[name="preserve"]').isChecked());
  await apply.click();
  await poll(async () => (await tracks()).every((t, i) => t.color_mode === (i === 0 ? "manual" : "order")));
  assert.equal((await colors())[0], "#7e29f2");
  await poll(async () => (await colors()).join() === (await visibleColors()).join());

  const before = (await current()).project_version;
  await right(titles.first());
  await action("删除轨道").click();
  await page.locator('dialog[data-variant="danger"]').getByRole("button", { name: "取消" }).click();
  assert.deepEqual((await current()).project_version, before);
  console.log("Nested form menus, manual color protection and cancellation passed.");

  const tabs = page.locator(".chrome-tab-handle");
  await tabs.filter({ hasText: "混音台" }).first().click();
  const fader = page.locator('.channel-strip:not(.master) input[data-parameter-slider="vertical"]').first();
  const volume = async () => (await tracks())[0].mixer.volume_db;
  await right(fader);
  assert.deepEqual((await current()).project_version, before);
  await action("精确输入数值").click();
  await form.locator('input[name="value"]').fill("-6.3");
  await apply.click();
  await poll(async () => Math.abs(await volume() + 6.3) < 0.0001);
  await right(fader);
  await action("恢复默认值").click();
  await poll(async () => await volume() === 0);
  const afterReset = (await current()).project_version;
  console.log("Right-click did not move the fader. Exact values and reset passed.");

  const clip = page.locator("[data-clip-id]").first();
  await clip.hover();
  assert.match(await clip.getAttribute("title"), /Enter/);
  await right(clip, { x: 14, y: 10 });
  assert.equal(await action("在钢琴卷帘中打开").locator(".hh-menu-shortcut").textContent(), "Enter");
  assert.equal(await hint("navigation.fit"), "Z");
  assert.equal(await hint("transport.locators"), "P");
  assert.equal(await hint("agent.pin"), "Ctrl+Shift+K");
  assert.equal(await hint("editor.cut"), "Ctrl+X");
  assert.equal(await action("重命名").locator(".hh-menu-shortcut").textContent(), "");
  await action("在钢琴卷帘中打开").click();
  const grid = page.locator(".pr-canvas-wrap > svg");
  await grid.waitFor();
  await right(grid, { x: 90, y: 68 });
  assert.deepEqual((await current()).project_version, afterReset);
  await action("在此插入音符").click();
  const note = grid.locator('g rect[rx="4"]').first();
  await note.waitFor();
  const withNote = (await current()).project_version;
  await right(note);
  await action("试听音符").waitFor();
  assert.equal(await action("复制音符").locator(".hh-menu-shortcut").textContent(), "Ctrl+C");
  assert.equal(await hint("editor.duplicateSelection"), "Ctrl+D");
  assert.equal(await hint("piano.quantize"), "Q");
  assert.equal(await hint("piano.grid"), "Shift+Q");
  assert.equal(await hint("transport.locators"), "P");
  assert.equal(await hint("agent.pin"), "Ctrl+Shift+K");
  await action("移动、时值与力度").hover();
  assert.equal(await hint("piano.shorten"), "Shift+←");
  assert.equal(await hint("piano.velocityUp"), "Alt+↑");
  await withinBounds();
  await action("复制音符").click();
  assert.deepEqual((await current()).project_version, withNote);
  const notes = async () => (await tracks())[0].clips[0].content.notes;
  assert.equal((await notes()).length, 1);
  await right(grid, { x: 220, y: 68 });
  assert.equal(await hint("selection.all"), "Ctrl+A");
  assert.equal(await hint("editor.paste"), "Ctrl+V");
  await action("在此粘贴音符").click();
  await poll(async () => (await notes()).length === 2);
  const [first, second] = await notes();
  assert.notEqual(first.id, second.id);
  assert.equal(first.pitch, second.pitch);
  assert.ok(second.start_beat > first.start_beat);
  const active = page.locator(".chrome-tab.active");
  await right(tabs.nth(1));
  assert.equal(await active.locator(".chrome-tab-label").innerText(), "钢琴卷帘");
  await action("关闭右侧标签页").click();
  await poll(async () => (await tabs.count()) === 2);
  assert.equal(await active.locator(".chrome-tab-label").innerText(), "钢琴卷帘");
  console.log("Clip and note targeting and inactive Dock menus passed.");
  const field = page.locator(".composer-textarea");
  if (!await field.isVisible()) await button("协同").click();
  await right(field);
  await action("添加附件").waitFor();
  await action("引用工程实体").waitFor();
  await dismiss();
  await call("open_preferences_window", { tab: "appearance" });
  const pref = await poll(() => context.pages().find(p => p.url().includes("window=preferences")));
  pref.on("pageerror", e => issues.push(e.message));
  pref.setDefaultTimeout(10000);
  // Menus intentionally close if a different project finishes loading.
  await pref.locator(".detached-project-badge").filter({ hasText: "Context menus" }).waitFor();
  const tile = pref.locator(".theme-tile").nth(1);
  await tile.click({ button: "right" });
  const prefMenu = pref.locator(".hh-context-menu");
  await prefMenu.getByText("应用此主题", { exact: true }).waitFor();
  assert.ok(await prefMenu.locator(".hh-menu-shortcut").evaluateAll(nodes =>
    nodes.length === 3 && nodes.every(el => !el.textContent && el.offsetWidth > 0)));
  assert.equal(await tile.getAttribute("aria-pressed"), "false");
  await pref.keyboard.press("Escape");
  await prefMenu.waitFor({ state: "hidden" });
  assert.equal(await suppressed(pref.locator("body")), true);
  await page.bringToFront();
  console.log("Composer and detached preferences menus passed.");

  const persisted = await colors();
  await right(page.locator(".brand-trigger"));
  await action("保存当前工程").click();
  await poll(async () => (await call("get_workspace")).active?.dirty === false);
  const { active: project } = await call("get_workspace");
  await close();

  const restarted = await start(bin, project.root);
  await restarted.page.locator(".arr-track-head").nth(2).waitFor();
  const reopened = (await restarted.call("get_project_state")).state.tracks;
  assert.deepEqual(reopened.map(t => t.color.toLowerCase()), persisted);
  assert.deepEqual(reopened.map(t => t.color_mode), ["manual", "order", "order"]);
  await restarted.close();
  assert.deepEqual(issues, []);
  assert.equal(dirname(await realpath(root)), await realpath(base));
  assert.equal(await realpath(bin), join(await realpath(root), "portable"));
  await rm(bin, { recursive: true, maxRetries: 15, retryDelay: 100 });
  console.log("Context menu and color persistence smoke passed.");
} finally {
  for (const child of started) if (child.exitCode === null) child.kill();
}
