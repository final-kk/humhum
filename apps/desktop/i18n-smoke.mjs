// Optionally pass a clean release folder. Only the temporary copy will run.
import assert from "node:assert/strict";
import { mkdir, readFile, realpath, rm, rmdir, writeFile } from "node:fs/promises";
import { join, dirname } from "node:path";
import { desktopFixture } from "./desktop-smoke.mjs";

const portable = process.argv[2];
const { base, root, bin, start, started, poll, issues } = await desktopFixture(portable);
const uiFile = join(bin, "data", "ui.json");
const startup = project => start(bin, project, false, { loadWorkspace: false });
const lang = (p, locale) => poll(async () => await p.locator("html").getAttribute("lang") === locale);
const capture = (p, name) => p.screenshot({ path: join(root, name + ".png"), scale: "css", animations: "disabled" });
const get = (p, name) => p.getByRole("button", { name, exact: true });
const choice = p => p.locator(".language-stage[open]");
async function switchTo(pref, locale) {
  await get(pref, locale === "en" ? "界面语言" : "Display language").click();
  await pref.getByRole("option", { name: locale === "en" ? "English" : "简体中文", exact: true }).click();
  await lang(pref, locale);
}
async function detached(context, kind) {
  const p = await poll(() => context.pages().find(p => p.url().includes("window=" + kind)));
  p.setDefaultTimeout(10000);
  p.on("pageerror", e => issues.push(e.message));
  await p.locator(".studio-titlebar").waitFor();
  return p;
}

try {
  const first = await startup();
  await choice(first.page).waitFor();
  await first.page.addInitScript(() => {
    window.earlyWorkbench = false;
    new MutationObserver(() => {
      if (document.querySelector(".welcome-stage,.brand-trigger")) window.earlyWorkbench = true;
    }).observe(document, { subtree: true, childList: true });
  });
  await first.page.reload();
  await choice(first.page).waitFor();
  assert.equal(await first.page.evaluate(() => window.earlyWorkbench), false);
  assert.equal(await first.page.locator(".welcome-stage,.brand-trigger").count(), 0);
  assert.equal((await first.call("get_ui_settings")).locale, undefined);
  await capture(first.page, "first-launch");
  await first.close();

  const { page, call, context, close } = await startup();
  page.setDefaultTimeout(10000);
  await choice(page).waitFor();
  await page.keyboard.press("Escape");
  assert.ok(await choice(page).isVisible());
  // Block the atomic rename at its destination, then remove only this empty test directory.
  await mkdir(uiFile);
  await get(page, "English").press("Enter");
  await choice(page).getByRole("alert").waitFor();
  assert.match(await choice(page).innerText(), /save your language/);
  assert.equal((await call("get_ui_settings")).locale, undefined);
  assert.equal(await page.locator(".welcome-stage").count(), 0);
  await rmdir(uiFile);
  await get(page, "English").press("Enter");
  await get(page, "New music project").waitFor();
  await lang(page, "en");
  assert.equal(JSON.parse(await readFile(uiFile, "utf8")).locale, "en");
  await capture(page, "welcome-en");
  console.log("Startup, exit without a selection, keyboard, write failure and retry passed.");

  const read = () => call("get_ui_settings");
  const update = (revision, changes) => call("update_ui_settings", { revision, changes });
  const set = async change => {
    const [ok, next] = await update((await read()).revision, [change]);
    assert.ok(ok);
    return next;
  };
  const initial = await read();
  await assert.rejects(update(initial.revision, [{ field: "locale", value: "de" }]));
  assert.deepEqual(await read(), initial);
  await set({ field: "chatWidth", value: 468 });
  const [ok, current] = await update(initial.revision, [{ field: "locale", value: "zh-CN" }]);
  assert.equal(ok, false);
  assert.equal(current.chatWidth, 468);
  assert.equal(current.locale, "en");
  const path = join(root, "settings.json");
  const saved = await call("application_file", { path, export: true });
  assert.equal(saved.ui.locale, "en");
  const reset = await set({ field: "resetLayout" });
  assert.equal(reset.locale, "en");
  assert.equal(reset.chatWidth, undefined);
  await set({ field: "locale", value: "zh-CN" });
  await get(page, "新建编曲工程").waitFor();
  const imported = await call("application_file", { path, export: false });
  await set({ field: "replace", value: imported.ui });
  await get(page, "New music project").waitFor();
  assert.equal((await read()).chatWidth, 468);
  const empty = await call("application_file", { path: null, export: false });
  await set({ field: "replace", value: empty.ui });
  await choice(page).waitFor();
  await get(page, "简体中文").press("Enter");
  await get(page, "新建编曲工程").waitFor();
  assert.equal((await read()).locale, "zh-CN");
  if (portable) {
    await poll(() => call("get_workspace"));
    const adapters = JSON.parse(await readFile(join(bin, "data", "cache", "adapters.json"), "utf8"));
    const kontakt = adapters.find(([, manifest]) => manifest.id === "native-instruments.kontakt");
    assert.ok(kontakt, "Packaged Kontakt adapter must be discovered by the daemon");
    assert.equal(await realpath(kontakt[0]), await realpath(join(bin, "adapter", "kontakt-vst3")));
    console.log("Packaged Kontakt adapter was discovered in the isolated release copy.");
  }
  console.log("Invalid change rejection, revision conflict, settings export/import, layout and full reset passed.");

  await call("open_preferences_window", { tab: "appearance" });
  const pref = await detached(context, "preferences");
  await get(pref, "界面语言").waitFor();
  await get(page, "新建编曲工程").click();
  const name = "编曲 α & Beta";
  const input = page.locator(".lab-create [data-initial-focus]");
  await input.fill(name);
  await input.evaluate(e => e.setSelectionRange(1, 4));
  await get(pref, "界面密度").click();
  await pref.getByRole("option", { name: /^紧凑/ }).click();
  await switchTo(pref, "en");
  await lang(page, "en");
  await poll(async () => (await read()).appearance?.density === "compact");
  assert.equal((await read()).locale, "en");
  assert.equal(await page.locator("html").getAttribute("data-density"), "compact");
  await get(page, "New blank project").waitFor();
  assert.equal(await input.inputValue(), name);
  assert.deepEqual(await input.evaluate(e => [e.selectionStart, e.selectionEnd]), [1, 4]);
  await capture(page, "draft-en");
  await get(page, "New blank project").click();
  await page.locator(".brand-trigger").waitFor();
  await poll(async () => (await call("get_workspace")).active?.name === name);
  const project = (await call("get_workspace")).active;
  const version = (await call("get_project_state")).project_version;
  assert.ok(version?.head_commit);
  await call("open_dock_window", { tab: "mixer" });
  const dock = await detached(context, "dock");
  await lang(dock, "en");
  const windows = [page, pref, dock];
  const startTimes = await Promise.all(windows.map(p => p.evaluate(() => performance.timeOrigin)));
  const play = page.locator(".tb-icon-btn.play");
  await play.click();
  await page.locator(".tb-icon-btn.play.playing").waitFor();
  for (const locale of ["zh-CN", "en", "zh-CN"]) {
    await switchTo(pref, locale);
    await Promise.all(windows.map(p => lang(p, locale)));
    await poll(async () => (await dock.title()).includes(locale === "en" ? "Mixer" : "混音台"));
    assert.match(await pref.title(), locale === "en" ? /Preferences/ : /偏好设置/);
    assert.match(await page.title(), locale === "en" ? /Music Workstation/ : /音乐工作站/);
    assert.equal(await play.getAttribute("aria-label"), locale === "en" ? "Pause" : "暂停");
    assert.deepEqual(await Promise.all(windows.map(p => p.evaluate(() => performance.timeOrigin))), startTimes);
    assert.deepEqual((await call("get_project_state")).project_version, version);
    assert.equal((await call("get_workspace")).active.instance_id, project.instance_id);
  }
  await play.click();
  await capture(dock, "dock-zh");
  await capture(pref, "appearance-zh");
  await close();
  console.log("Draft, selection, project identity, playback, main/preferences/dock live updates passed.");

  const restart = await startup();
  await get(restart.page, "新建编曲工程").waitFor();
  const workspace = await poll(() => restart.call("get_workspace"));
  assert.ok(!workspace.startup_error, workspace.startup_error);
  assert.equal((await restart.call("get_ui_settings")).locale, "zh-CN");
  assert.equal(workspace.active, null);
  assert.equal(await restart.page.locator(".language-stage").count(), 0);
  await lang(restart.page, "zh-CN");
  await restart.close();
  const invalid = JSON.stringify({ revision: 0, locale: "invalid" });
  await writeFile(uiFile, invalid);
  const pending = await startup(join(project.root, "project.humhum"));
  await pending.page.locator(".startup-error [role=alert]").waitFor();
  assert.equal(await readFile(uiFile, "utf8"), invalid);
  await assert.rejects(pending.call("update_ui_settings", { revision: 0, changes: [{ field: "locale", value: "en" }] }));
  assert.equal(await readFile(uiFile, "utf8"), invalid);
  await writeFile(uiFile, JSON.stringify({ revision: 0 }));
  await pending.page.locator(".startup-error .language-choice").click();
  await choice(pending.page).waitFor();
  assert.equal(await pending.page.locator(".brand-trigger").count(), 0);
  await get(pending.page, "English").click();
  await pending.page.locator(".brand-trigger").waitFor();
  await lang(pending.page, "en");
  assert.equal((await poll(() => pending.call("get_workspace"))).active.name, name);
  await pending.close();
  await writeFile(uiFile, JSON.stringify({ revision: 0 }));
  const missing = join(dirname(project.root), "missing-project");
  await mkdir(missing);
  const warning = await startup(join(missing, "project.humhum"));
  await choice(warning.page).waitFor();
  await get(warning.page, "English").click();
  const alert = warning.page.locator(".project-notice[role=alert]");
  await alert.waitFor({ timeout: 12000 });
  assert.match(await alert.innerText(), /open the project/);
  await alert.locator("summary").click();
  const detail = (await poll(() => warning.call("get_workspace"))).startup_error;
  assert.ok(detail);
  assert.equal(await alert.locator("pre").textContent(), detail);
  await capture(warning.page, "startup-warning");
  await warning.close();
  assert.deepEqual(issues, []);
  assert.equal(dirname(await realpath(root)), await realpath(base));
  assert.equal(await realpath(bin), join(await realpath(root), "portable"));
  await rm(bin, { recursive: true, maxRetries: 25, retryDelay: 100 });
  console.log("Restart, invalid file protection, repair/retry, startup project and warning passed.");
} finally {
  for (const child of started) if (child.exitCode === null) child.kill();
}
