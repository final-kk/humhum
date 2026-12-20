// Run from apps/desktop after the custom-protocol desktop, daemon and Agent builds.
// Operate only on a synthetic portable instance. All project reads go through the host.
import assert from "node:assert/strict";
import { realpath, rm } from "node:fs/promises";
import { dirname, join } from "node:path";
import { desktopFixture } from "./desktop-smoke.mjs";

const { base, root, bin, started, start, poll, issues } = await desktopFixture();
const tick = (page) =>
  page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
const press = async (page, key) => {
  await page.keyboard.press(key);
  await tick(page);
};
async function command(page, id) {
  await press(page, "Control+k");
  const field = page.locator(".shortcut-palette input");
  await field.fill(id);
  await page.locator('.shortcut-results [aria-selected="true"][aria-disabled="false"]').waitFor();
  await press(page, "Enter");
  await field.waitFor({ state: "hidden" });
}
try {
  const { page, call, context, close } = await start(bin, undefined, false, { loadWorkspace: false });
  page.setDefaultTimeout(8000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  const read = () => call("get_project_state");
  const tracks = async () => (await read()).state.tracks;
  const actions = page.locator(".hh-context-menu .cmd-item");
  const notes = async () => (await tracks())[0].clips[0].content.notes;
  const current = async () => (await read()).project_version;
  const arrange = page.locator(".arr-root");
  const piano = page.locator(".piano-roll");
  const composer = page.locator(".composer-textarea");
  await button("简体中文").click();
  await button("新建编曲工程").click();
  await page.locator(".lab-create [data-initial-focus]").fill("Keyboard test");
  await button("新建空白工程").click();
  await arrange.waitFor();
  let bassHead;
  for (const [i, preset] of ["pluck_bass", "felt_piano"].entries()) {
    await page.locator(".arr-add-track").click();
    await page.locator(".add-track-search-input").fill(preset);
    await page.locator(".add-track-search-results .cmd-item").first().click();
    await page.locator(".arr-track-head").nth(i).waitFor();
    if (i === 0) bassHead = (await current()).head_commit;
  }

  await page.locator(".brand-trigger").click({ button: "right" });
  const menuCommand = (id) => page.locator(`.hh-context-menu [data-command="${id}"]`);
  await menuCommand("workspace.commands").click();
  await page.locator(".shortcut-palette input").waitFor();
  await press(page, "Escape");
  const names = async () => (await tracks()).map((t) => t.name);
  const initialNames = await names();
  await page.locator(".track-head-name").first().click();
  await press(page, "F2");
  const title = page.locator(".ux-title-edit");
  await title.fill("Temporary");
  await press(page, "Escape");
  assert.deepEqual(await names(), initialNames);
  assert.ok(await arrange.evaluate((el) => document.activeElement === el));
  await press(page, "F2");
  await title.fill("Chorus bass");
  await press(page, "Enter");
  await poll(async () => (await names())[0] === "Chorus bass");
  await press(page, "Control+z");
  await poll(async () => (await names())[0] === initialNames[0]);
  await press(page, "Shift+F2");
  const batch = page.locator(".ux-rename");
  await batch.locator("input.input-box").fill("Part {n}");
  const renameVersion = await current();
  await batch.locator(".cta").click();
  await poll(async () => (await names()).join() === "Part 01,Part 02");
  assert.equal((await current()).sequence, renameVersion.sequence + 1);
  await batch.waitFor({ state: "hidden" });
  await press(page, "Control+z");
  await poll(async () => (await names()).join() === initialNames.join());
  console.log("Inline rename, cancel, focus return and atomic batch rename passed.");

  const head = page.locator(".track-head-name");
  await head.first().click();
  await press(page, "Control+d");
  await poll(async () => (await tracks()).length === 3);
  const duplicated = await tracks();
  assert.equal(duplicated[1].name, initialNames[0] + " 副本");
  assert.notEqual(duplicated[0].clips[0].id, duplicated[1].clips[0].id);
  assert.deepEqual(duplicated[1].source, duplicated[0].source);
  await press(page, "Control+z");
  await poll(async () => (await tracks()).length === 2);
  await head.first().click();
  await head.nth(1).click({ modifiers: ["Control"] });
  const beforeDup = await current();
  await press(page, "Control+d");
  await poll(async () => (await tracks()).length === 4);
  assert.deepEqual(await names(), [...initialNames, ...initialNames.map(n => n + " 副本")]);
  assert.equal((await current()).sequence, beforeDup.sequence + 1);
  await poll(async () => (await page.locator('.arr-track-head[data-multi="true"] .track-head-name').allTextContents())
    .every(n => n.includes("副本")) && await page.locator('.arr-track-head[data-multi="true"]').count() === 2);
  await press(page, "Control+z");
  await poll(async () => (await tracks()).length === 2);
  await head.first().click({ button: "right" });
  await menuCommand("track.duplicateEmpty").click();
  await poll(async () => (await tracks()).length === 3);
  assert.equal((await tracks())[1].clips?.length ?? 0, 0);
  await arrange.focus();
  await press(page, "Control+z");
  await poll(async () => (await tracks()).length === 2);
  await head.first().click();
  await press(page, "Control+Shift+d");
  const options = page.locator(".dup-options");
  await options.locator('[name="preset"]').selectOption("custom");
  await options.locator('[name="effects"]').uncheck();
  assert.equal(await options.locator('[name="preset"]').inputValue(), "custom");
  await options.locator('[name="preset"]').selectOption("dupSettings");
  assert.ok(await options.locator('[name="effects"]').isChecked());
  await options.locator('[name="single"]').selectOption("end");
  await options.locator('[name="copies"]').fill("2");
  await options.locator('[name="remember"]').check();
  await page.locator('button[form="context-form"][type="submit"]').click();
  await poll(async () => (await tracks()).length === 4);
  assert.deepEqual((await tracks()).map(t => t.clips?.length ?? 0), [1,1,0,0]);
  await poll(async () => (await call("get_settings")).settings.preferences.track_duplication.single === "end");
  await arrange.focus();
  await press(page, "Control+z");
  await poll(async () => (await tracks()).length === 2);
  await head.first().click();
  await press(page, "Control+d");
  await poll(async () => (await tracks()).length === 3);
  assert.deepEqual((await tracks()).map(t => t.clips?.length ?? 0), [1,1,0]);
  await press(page, "Control+z");
  await poll(async () => (await tracks()).length === 2);
  console.log("Single and batch track duplication, new selection, empty tracks, defaults and undo passed.");

  await command(page, "workspace.mixer");
  const strip = page.locator(".channel-strip:not(.master)").first();
  await strip.focus();
  await press(page, "Control+d");
  await poll(async () => (await tracks()).length === 3);
  assert.equal((await tracks())[2].name, initialNames[0] + " 副本");
  await press(page, "Control+z");
  await poll(async () => (await tracks()).length === 2);
  await page.locator(".channel-strip.master").focus();
  await page.locator(".channel-strip.master.active").waitFor();
  await press(page, "Control+d");
  assert.equal((await tracks()).length, 2);
  await arrange.focus();
  console.log("Mixer duplication and master exclusion passed.");

  const clips = page.locator(".arr-clip");
  await clips.first().click();
  await clips.nth(1).click({ modifiers: ["Control"] });
  assert.equal(await page.locator(".arr-clip.selected").count(), 2);
  const version = await current();
  await press(page, "Control+d");
  await poll(async () => (await tracks()).every((track) => track.clips.length === 2));
  assert.equal((await current()).sequence, version.sequence + 1);
  await press(page, "Control+z");
  await poll(async () => (await tracks()).every((track) => track.clips.length === 1));
  console.log("Multi-track duplicate and one-step undo passed.");

  const beforeHistory = await current();
  await command(page, "history.checkpoint");
  const form = page.locator("form#context-form");
  await form.locator('input[name="name"]').fill("Original chorus");
  await page.locator('button[form="context-form"][type="submit"]').click();
  const selectedCommit = page.locator('.project-history-row[aria-pressed="true"]');
  await selectedCommit.filter({ hasText: "Original chorus" }).waitFor();
  const jumpTo = async (term) => {
    await arrange.focus();
    await press(page, "Control+p");
    await page.locator(".shortcut-palette input").fill(term);
    await page.locator('.shortcut-results [aria-selected="true"]').waitFor();
    await press(page, "Enter");
  };
  assert.notEqual(bassHead, beforeHistory.head_commit);
  await jumpTo("!" + bassHead);
  await selectedCommit
    .locator("code")
    .filter({ hasText: bassHead.slice(0, 10) })
    .waitFor();
  await jumpTo("~Original chorus");
  await selectedCommit.filter({ hasText: "Original chorus" }).waitFor();
  assert.deepEqual(await current(), beforeHistory);
  console.log("Recent changes and checkpoints select history entries without moving the project head.");

  if (!(await composer.isVisible())) await button("协同").click();
  await composer.fill("Keep this draft");
  const headers = page.locator(".track-head-name");
  await headers.first().click();
  await headers.nth(1).click({ modifiers: ["Control"] });
  await arrange.focus();
  await press(page, "Control+p");
  await page.locator(".shortcut-palette input").fill(":9-16");
  await press(page, "Enter");
  await press(page, "Control+Shift+k");
  await poll(() => composer.evaluate((el) => document.activeElement === el));
  assert.equal(await composer.inputValue(), "Keep this draft");
  const pins = page.locator(".ctx-chip.pinned");
  assert.ok((await pins.count()) >= 3, "Expected a beat range and both track references");
  await press(page, "Control+a");
  await press(page, "End");
  await press(page, "Space");
  assert.equal(await composer.inputValue(), "Keep this draft ");
  await arrange.focus();
  await press(page, "p");
  await poll(async () => (await read()).state.global.loop_region?.start_beat === 32);
  assert.equal((await read()).state.global.loop_region.end_beat, 64);
  await press(page, "Control+z");
  await poll(async () => !(await read()).state.global.loop_region);
  console.log("Bars 9–16, track references, loop bounds and unsent composer text passed.");

  await clips.first().click();
  await press(page, "Enter");
  const grid = page.locator(".pr-canvas-wrap > svg");
  await grid.waitFor();
  await poll(() => piano.evaluate((el) => document.activeElement === el));
  await grid.click({ button: "right", position: { x: 94, y: 73 } });
  await actions.filter({ hasText: "在此插入音符" }).click();
  await poll(async () => (await notes()).length === 1);
  const original = (await notes())[0];
  const first = await current();
  await piano.focus();
  await press(page, "Escape");
  await press(page, "Delete");
  assert.deepEqual(await current(), first);
  await press(page, "Control+a");
  await page.keyboard.down("ArrowUp");
  await page.keyboard.down("ArrowUp");
  await page.keyboard.down("ArrowUp");
  assert.deepEqual(await current(), first);
  await page.keyboard.up("ArrowUp");
  await poll(async () => (await notes())[0].pitch === original.pitch + 3);
  assert.equal((await current()).sequence, first.sequence + 1);
  await press(page, "Control+z");
  await poll(async () => (await notes())[0].pitch === original.pitch);
  assert.deepEqual((await notes())[0], original);
  console.log("Piano focus isolation, preview, single commit and exact undo passed.");

  await piano.focus();
  await command(page, "workspace.shortcuts");
  const manager = page.locator(".shortcut-manager");
  const preset = manager.locator(".shortcut-toolbar select").first();
  await preset.selectOption("fl_studio");
  const file = manager.locator("input[type=file]");
  const profile = {
    platform: "windows",
    preset: "fl_studio",
    bindings: {
      "macro.chorus": ["F6"], "piano.quantize": [], "arrangement.toggleMute": ["F4"],
      "piano.grid": ["F10"], "track.rename": ["F12"], "history.branches": ["F11"],
    },
    macros: [{ id: "macro.chorus", name: "Chorus correction", commands: ["piano.up", "piano.lengthen"] }],
  };
  const importJson = (value) =>
    file.setInputFiles({
      name: "keys.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(value)),
    });
  await importJson({ ...profile, bindings: { "unknown.command": ["F6"] } });
  await manager.locator('[role="status"]').filter({ hasText: "unknown.command" }).waitFor();
  assert.notEqual((await call("get_settings")).settings.preferences.shortcut_preset, "fl_studio");
  await importJson({ ...profile, platform: "macos" });
  await manager.locator('[role="status"]').filter({ hasText: "另一平台" }).waitFor();
  await importJson(profile);
  await page.locator("dialog[open]").getByRole("button", { name: "导入" }).click();
  await manager.locator("footer .cta").click();
  await poll(async () => (await call("get_settings")).settings.preferences.shortcut_preset === "fl_studio");
  await press(page, "Escape");
  const tabs = page.locator(".chrome-tab-handle");
  const mixerTab = tabs.filter({ hasText: "混音台" }).first();
  await mixerTab.hover();
  assert.match(await mixerTab.getAttribute("title"), /F9$/);
  assert.match(await tabs.filter({ hasText: "钢琴卷帘" }).first().getAttribute("title"), /F7$/);
  assert.match(await page.locator(".mode-btn").filter({ hasText: "编曲" }).first().getAttribute("title"), /F5$/);
  await page.locator(".mode-switcher").click({ button: "right" });
  assert.equal(await menuCommand("workspace.arrangement").locator(".hh-menu-shortcut").textContent(), "F5");
  await press(page, "Escape");
  assert.match(await headers.first().getAttribute("title"), /F12$/);
  const branch = page.locator(".center-pill-btn").first();
  assert.match(await branch.getAttribute("title"), /F11$/);
  await branch.click({ button: "right" });
  assert.equal(await menuCommand("history.branches").locator(".hh-menu-shortcut").textContent(), "F11");
  await press(page, "Escape");
  await mixerTab.click({ button: "right" });
  assert.equal(await menuCommand("workspace.mixer").locator(".hh-menu-shortcut").textContent(), "F9");
  await press(page, "Escape");
  await clips.first().click({ button: "right" });
  assert.equal(
    await menuCommand("editor.duplicateSelection").locator(".hh-menu-shortcut").textContent(),
    "Ctrl+B"
  );
  assert.equal(await menuCommand("arrangement.toggleMute").locator(".hh-menu-shortcut").textContent(), "F4");
  await press(page, "Escape");
  const note = grid.locator('g rect[rx="4"]').first();
  await note.click({ button: "right" });
  assert.equal(await menuCommand("piano.quantize").locator(".hh-menu-shortcut").textContent(), "");
  assert.equal(await menuCommand("piano.grid").locator(".hh-menu-shortcut").textContent(), "F10");
  assert.equal(await menuCommand("editor.duplicateSelection").locator(".hh-menu-shortcut").textContent(), "Ctrl+B");
  await press(page, "Escape");
  const quantize = (editor) => editor.getByRole("button", { name: "量化", exact: true });
  const tooltip = await quantize(piano).getAttribute("title");
  assert.match(tooltip, /F10/);
  assert.doesNotMatch(tooltip, /Ctrl\+Q/);
  await piano.focus();
  await press(page, "Control+a");
  await press(page, "Control+d");
  await press(page, "Delete");
  assert.deepEqual(await notes(), [original]);
  await press(page, "Control+a");
  await press(page, "Control+b");
  await poll(async () => (await notes()).length === 2);
  await press(page, "Control+z");
  await poll(async () => (await notes()).length === 1);
  await piano.focus();
  await press(page, "Control+a");
  const beforeMacro = await current();
  await press(page, "F6");
  await poll(async () => (await notes())[0].pitch === original.pitch + 1);
  assert.ok((await notes())[0].duration_beats > original.duration_beats);
  assert.equal((await current()).sequence, beforeMacro.sequence + 1);
  await press(page, "Control+z");
  await poll(async () => (await notes())[0].pitch === original.pitch);
  assert.deepEqual((await notes())[0], original);
  console.log("Invalid import blocked, valid note macro applied atomically and undone.");
  await press(page, "Control+s");
  await poll(async () => (await call("get_workspace")).active?.dirty === false);
  console.log("FL Studio remap, deselect, duplicate and save passed.");

  await call("open_dock_window", { tab: "piano-roll" });
  const dock = await poll(() => context.pages().find((p) => p.url().includes("window=dock")));
  dock.on("pageerror", (error) => issues.push(error.message));
  dock.setDefaultTimeout(8000);
  const detached = dock.locator(".piano-roll");
  await detached.waitFor();
  // A detached editor portals its toolbar into the window chrome.
  assert.equal(await quantize(dock).getAttribute("title"), tooltip);
  await detached.focus();
  await press(dock, "Control+a");
  await command(dock, "piano.up");
  await poll(async () => (await notes())[0].pitch === original.pitch + 1);
  await press(dock, "Control+z");
  await poll(async () => (await notes())[0].pitch === original.pitch);
  await detached.focus();
  await press(dock, "Control+a");
  await press(dock, "Control+Shift+k");
  await poll(async () => (await pins.count()) >= 4);
  assert.equal(await composer.inputValue(), "Keep this draft ");
  const pinnedNote = pins.filter({ has: page.locator(".ctx-chip-kind", { hasText: "音符" }) });
  await pinnedNote.locator("button[aria-pressed=true]").click();
  await pinnedNote.waitFor({ state: "hidden" });
  await dock.bringToFront();
  await detached.locator('.pr-canvas-wrap > svg g rect[rx="4"]').first().click({ button: "right" });
  const pinItem = dock.locator('.hh-context-menu [data-command="agent.pin"]');
  assert.equal(await pinItem.locator(".hh-menu-shortcut").textContent(), "Ctrl+Shift+K");
  await pinItem.click();
  await pinnedNote.waitFor();
  await poll(() => composer.evaluate((el) => document.activeElement === el));
  assert.equal(await composer.inputValue(), "Keep this draft ");
  console.log("Detached palette, undo and keyboard/menu pinning to the same unsent draft passed.");
  await call("close_dock_window", { tab: "piano-roll" });
  await poll(() => dock.isClosed());
  await page.bringToFront();
  await arrange.focus();
  await press(page, "Control+s");
  await poll(async () => (await call("get_workspace")).active?.dirty === false);
  const project = (await call("get_workspace")).active;
  await close();
  const restart = await start(bin, project.root);
  await restart.page.locator(".arr-root").waitFor();
  assert.equal((await restart.call("get_settings")).settings.preferences.shortcut_preset, "fl_studio");
  assert.deepEqual((await restart.call("get_settings")).settings.preferences.shortcut_profiles, [profile]);
  const defaults = (await restart.call("get_settings")).settings.preferences.track_duplication;
  assert.equal(defaults.single, "end");
  assert.equal(defaults.multiple, "group");
  assert.equal(defaults.contents.clips, false);
  assert.deepEqual((await restart.call("get_project_state")).state.tracks[0].clips[0].content.notes, [original]);
  await restart.close();
  assert.deepEqual(issues, []);
  assert.equal(dirname(await realpath(root)), await realpath(base));
  assert.equal(await realpath(bin), join(await realpath(root), "portable"));
  await rm(bin, { recursive: true, maxRetries: 15, retryDelay: 100 });
  console.log("Shortcut settings and project remained independent across restart.");
} finally {
  for (const child of started) if (child.exitCode === null) child.kill();
}
