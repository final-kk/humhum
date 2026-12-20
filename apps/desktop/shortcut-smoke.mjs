// Run after npm run build. Exercise the actual editors and command host with
// deterministic keyboard events. This models macOS events, not a native Mac run.
import assert from "node:assert/strict";
import { readdir } from "node:fs/promises";
import { build } from "esbuild";
import { chromium, webkit } from "playwright-core";

const { outputFiles } = await build({
  stdin: {
    loader: "tsx",
    resolveDir: process.cwd(),
    contents: `
    import { createRoot } from "react-dom/client";
    import { useProjectStore as store } from "./src/store/projectStore";
    import { ArrangementView } from "./src/components/Timeline/ArrangementView";
    import { PianoRollEditor } from "./src/components/PianoRoll/PianoRollEditor";
    import { MixerConsole } from "./src/components/Mixer/MixerConsole";
    import { useAppearance } from "./src/components/Studio/Appearance";
    import { ContextMenuHost } from "./src/components/Studio/ContextMenu";
    import { DialogHost } from "./src/components/Studio/DialogSurface";
    import { bridge } from "./src/services/bridge";
    bridge.setLiveParam = async ()=>{};
    bridge.projectHistory = async ({type})=>{
      if (type !== "list") throw new Error("Unexpected history write");
      return {
        commits:[{summary:"Record bass",hash:"bass-edit"}],
        checkpoints:[{name:"Original",commit:"original-head",description:"Before bass"}],
      };
    };
    import { ShortcutHost } from "./src/shortcuts/ShortcutHost";
    import { useStudio, studio } from "./src/store/studioLink";
    import { applyLocale } from "./src/i18n/index.ts";
    const mac = navigator.platform === "MacIntel";
    applyLocale(mac ? "en" : "zh-CN");
    for(const [key, value] of Object.entries(useAppearance.getState().derived.cssVars))
      document.documentElement.style.setProperty(key, value);
    const notes = [60, 64].map((pitch, i) => ({ id:"n"+i, pitch, start_beat:0.326+i,
      duration_beats:0.5, velocity:0.7, articulation:"normal", humanize_offset_ms:0 }));
    const clip = {id:"c", start_beat:32, duration_beats:32, name:"Chorus", muted:false,
      content:{type:"symbolic", notes, expression_lanes:[]}};
    const track = {id:"t", name:"Bass", color:"#a855f7", kind:"instrument", clips:[clip],
      source:{type:"native_synth",preset:"pluck_bass"}, sends:[], dsp_chain:[], volume_db:0, pan:0, muted:false, solo:false};
    const global = { sample_rate:48000, tempo_map:[{beat:0,bpm:120}], time_signatures:[{beat:0,numerator:4,denominator:4}],
      chord_track:[], sections:[{id:"s",name:"Refrain",start_beat:32,duration_beats:32}],key_signature:{root:0,mode:"major"} };
    const prefs = { shortcut_preset:"humhum",shortcut_profiles:[], default_piano_roll_zoom:56,default_arrangement_zoom:12 };
    window.events=[];
    window.reactErrors=[];
    const log = (type, ...args) => window.events.push({type, args});
    const settings = preferences => ({ settingsSnapshot: { settings: {preferences} } });
    store.setState({
      project: { id:"p", name:"Demo", tracks:[track], global, master:{dsp_chain:[],volume_db:0}, constraints:[] },
      activeProject:{instance_id:"origin",settings:{view:{collapsed_tracks:[],scroll_y:0,scroll_beat:0}}},projectVersion:{session_id:"session",branch:"main",sequence:2,revision:2},
      trackIds:["t"],trackMetaById:{t:track},globalContext:global,clipsByTrackId:{t:["c"]},clipById:{c:clip},
      mixerByTrackId:{t:{mute:false,solo:false,volume_db:0,pan:0,output_target:{type:"master"}}},
      selectedTrackId:"t",selectedClipId:"c", ...settings(prefs), canUndo:true, canRedo:true,
      executeCommand: async (cmd,version)=>{log("edit",cmd,version);return true;},
      controlTransport: async (cmd,done)=>{log("transport",cmd);done?.();},
      controlRecording: async cmd=>log("record",cmd),
      updateTrackMixer: async (id,patch)=>log("mix",id,patch),
      undo:async ()=>log("undo"), redo:async ()=>log("redo"),
      quickSaveProject:async ()=>log("save"),
      updateProjectSettings:async ()=>{},
      updateSettings:async next=>{log("settings",next.preferences);store.setState(settings(next.preferences));return true;},
    });
    window.store=store;
    window.preset=(shortcut_preset,custom)=>store.setState(settings({...prefs,shortcut_preset,
      shortcut_profiles:custom?[{preset:shortcut_preset,platform:mac?"macos":"windows",macros:[],bindings:{},...custom}]:[]}));
    function Demo() {
      useStudio("draftFocus", args => log("pin",args));
      useStudio("locate", args => log("locate",args));
      useStudio("show", args => log("show",args));
      return <>
        <ShortcutHost preferences={()=>log("preferences")}/>
        <ContextMenuHost/><DialogHost/>
        <div style={{height:"290px",display:"flex"}}><ArrangementView/></div>
        <div style={{height:"320px",display:"flex"}}><PianoRollEditor/></div>
        <div style={{height:"300px",display:"flex"}}><MixerConsole/></div>
        <details className="agent-more"><summary>Menu</summary><div className="agent-more-menu"/></details>
        <audio controls id="player" tabIndex={0} />
        <textarea id="draft" defaultValue="keep"/><button id="native">Test</button>
      </>;
    }
    createRoot(document.getElementById("root"), {
      onUncaughtError: (error, info) => { window.reactErrors.push(error.message); console.error(error.message, error.stack, info.componentStack); },
    }).render(<Demo/>);
  `,
  },
  jsx: "automatic",
  format: "esm",
  write: false,
  bundle: true,
  define: { "process.env.NODE_ENV": '"production"' },
  loader: { ".svg": "dataurl", ".png": "dataurl", ".css": "empty" },
});
const useWebKit = process.argv.includes("--webkit");
const browser = useWebKit
  ? await webkit.launch({ headless: true })
  : await chromium.launch({ channel: "msedge", headless: true });
try {
  for (const mac of useWebKit ? [true] : [false, true]) {
    const page = await browser.newPage({
      viewport: { width: 1330, height: 960 },
      deviceScaleFactor: process.argv.includes("--shots") ? 2 : 1,
    });
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") console.error(msg.text().slice(0, 1600));
    });
    page.on("pageerror", (e) => {
      console.error(e);
      errors.push(e.message);
    });
    await page.route(/^https?:/, (route) => route.abort());
    await page.setContent('<!DOCTYPE html><div id="root"></div>');
    await page.evaluate(
      (mac) => Object.defineProperty(navigator, "platform", { value: mac ? "MacIntel" : "Win32" }),
      mac
    );
    for (const file of await readdir("dist/assets")) {
      if (file.endsWith(".css")) await page.addStyleTag({ path: "dist/assets/" + file });
    }
    await page.addScriptTag({ type: "module", content: outputFiles[0].text });
    await page.waitForSelector(".piano-roll");
    await page.waitForFunction(() => document.querySelector(".arr-clip canvas")?.height > 0);
    const focus = async (selector) => page.locator(selector).first().focus();
    const tick = () =>
      page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    const key = async (key, extra = {}, type = "press") => {
      const consumed = await page.evaluate(
        ({ key, extra, type }) => {
          const code =
            key.length === 1 && /[a-z]/i.test(key) ? "Key" + key.toUpperCase() : key === " " ? "Space" : key;
          const fire = (t) =>
            !document.activeElement.dispatchEvent(
              new KeyboardEvent(t, {
                bubbles: true,
                cancelable: true,
                key,
                code,
                ...extra,
              })
            );
          const result = fire(type === "up" ? "keyup" : "keydown");
          if (type === "press") fire("keyup");
          return result;
        },
        { key, extra, type }
      );
      await tick();
      return consumed;
    };
    const mod = mac ? { metaKey: true } : { ctrlKey: true };
    const events = () => page.evaluate(() => window.events.splice(0));
    const preset = async (name, custom) => {
      await page.evaluate(([name, custom]) => window.preset(name, custom), [name, custom]);
      await tick();
    };
    const find = page.locator(".shortcut-palette input");
    const edit = page.locator(".shortcut-manager");
    const palette = async (query) => {
      await key("k", mod);
      await find.fill(query);
      await page.keyboard.press("Enter");
      await tick();
    };
    await focus("#draft");
    for (const [k, m] of [
      [" ", {}],
      ["z", mod],
      ["x", mod],
      ["k", mod],
      ["Backspace", {}],
      ["Delete", {}],
    ]) {
      assert.equal(await key(k, m), false);
    }
    assert.equal(await page.locator("#draft").inputValue(), "keep");
    await focus(".arr-root");
    await page.evaluate(() => {
      document.querySelector(".agent-more").open = true;
    });
    assert.equal(await key("d", mod), false);
    assert.equal(await key("k", mod), false);
    await page.evaluate(() => {
      document.querySelector(".agent-more").open = false;
    });
    await focus("#player");
    for (const k of [" ", "ArrowLeft", "ArrowRight", "r"]) assert.equal(await key(k), false);
    await focus("#native");
    assert.equal(await key(" "), false);
    await focus(".piano-roll");
    assert.equal(await key(" ", { isComposing: true }), false);
    assert.equal(await key("Delete"), true);
    assert.deepEqual(await events(), []);
    assert.equal(await key("a", mod), true);
    await key("ArrowUp", {}, "down");
    await key("ArrowUp", { repeat: true }, "down");
    await key("ArrowUp", { repeat: true }, "down");
    assert.deepEqual(await events(), []);
    await key("ArrowUp", {}, "up");
    const single = await events();
    assert.equal(single.length, 1);
    assert.equal(single[0].args[0].type, "patch_notes");
    assert.deepEqual(
      single[0].args[0].patches.map((p) => p.pitch),
      [63, 67]
    );
    assert.equal(single[0].args[1].sequence, 2);
    await key("ArrowDown", {}, "down");
    await focus("#draft");
    await key("ArrowDown", {}, "up");
    assert.deepEqual(await events(), []);
    await focus(".piano-roll");
    await key("k", { ...mod, shiftKey: true });
    assert.equal((await events())[0].args[0].references[0].clip_id, "c");
    await key("z", mod);
    await key("z", { ...mod, shiftKey: true });
    assert.deepEqual(
      (await events()).map((e) => e.type),
      ["undo", "redo"]
    );
    await key("k", mod);
    await find.fill("piano.up");
    if (process.argv.includes("--shots"))
      await page.screenshot({ path: "../../target/shortcut-tests/palette-" + mac + ".png" });
    await page.keyboard.press("Enter");
    await tick();
    assert.deepEqual(
      (await events())[0].args[0].patches.map((p) => p.pitch),
      [61, 65]
    );
    assert.equal(await page.evaluate(() => document.activeElement.classList.contains("piano-roll")), true);
    await key("k", mod);
    await find.fill("piano.delete");
    await page.evaluate(() =>
      window.store.setState((s) => ({ projectVersion: { ...s.projectVersion, sequence: 3 } }))
    );
    await page.locator(".shortcut-issue").waitFor();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Escape");
    assert.deepEqual(await events(), []);
    await focus(".arr-root");
    for (const [query, target] of [
      ["@Bass", { track: "t", focusArrangement: true }],
      ["#Refrain", { start: 32, end: 64, focusArrangement: true }],
      ["Chorus", { track: "t", clip: "c", start: 32, focusArrangement: true }],
      ["~Original", { commit: "original-head", tab: "history" }],
      ["!Record bass", { commit: "bass-edit", tab: "history" }],
    ]) {
      await key("p", mod);
      await find.fill(query);
      await page.locator('.shortcut-results [role="option"]').first().waitFor();
      await page.keyboard.press("Enter");
      await tick();
      assert.deepEqual(await events(), [{ type: "locate", args: [target] }], query);
    }
    // A clip implicitly opened in the piano roll is not a selection to delete.
    await key(mac ? "Backspace" : "Delete");
    assert.deepEqual(await events(), []);
    await key("a", mod);
    await key("e", mod);
    assert.deepEqual(await events(), []);
    await page.evaluate(() => window.store.getState().focusTimelineBeat(36, "arrangement"));
    await tick();
    await key("e", mod);
    const split = (await events())[0].args[0];
    assert.deepEqual([split.type, split.split_beat, split.clip_id], ["split_clip", 36, "c"]);
    await key(" ", { shiftKey: true });
    assert.deepEqual(
      (await events()).map((e) => e.args[0]),
      [{ type: "seek", beat: 28 }, { type: "play" }]
    );
    await key("p", mod);
    await find.fill(":9-16");
    await page.keyboard.press("Enter");
    assert.deepEqual((await events())[0].args[0], { start: 32, end: 64, focusArrangement: true });
    await focus(".arr-root");
    await key("d", mod);
    const duplicated = (await events())[0].args[0];
    assert.equal(duplicated.type, "add_clip");
    assert.equal(duplicated.clip.start_beat, 64);
    await key("a", mod);
    await key(mac ? "Backspace" : "Delete");
    assert.equal((await events())[0].args[0].type, "delete_clip");
    await key("r");
    assert.deepEqual(await events(), []);
    await page.evaluate(() =>
      window.store.setState((s) => ({ recording: { ...s.recording, armed_track_ids: ["t"] } }))
    );
    await key("r");
    await key("r", { repeat: true });
    await tick();
    assert.equal((await events()).filter((e) => e.type === "record").length, 1);
    const recording = async (value) => {
      await page.evaluate(
        (recording) => window.store.setState((s) => ({ recording: { ...s.recording, recording } })),
        value
      );
      await tick();
    };
    await recording(true);
    await key("a", mod);
    await key("d", mod);
    await key("Delete");
    assert.deepEqual(await events(), []);
    await recording(false);
    console.log(
      mac ? "macOS events" : "Windows events",
      "focus, transport, repeat, palette, stale selection and undo passed."
    );

    await focus(".piano-roll");
    for (const name of ["humhum", "cubase", "logic_pro", "fl_studio", "ableton_live"]) {
      await preset(name);
      await key("a", mod);
      if (name === "fl_studio") await key("q", mac ? { ...mod, altKey: true } : mod);
      else if (name === "ableton_live") await key("u", mod);
      else await key("q");
      const quantized = await events();
      assert.equal(quantized.length, 1, name);
      assert.equal(quantized[0].args[0].type, "patch_notes", name);
      assert.ok(
        quantized[0].args[0].patches.every((p) => Object.hasOwn(p, "start_beat")),
        name
      );
      await key("Escape");
    }
    await preset("logic_pro");
    await key("t");
    assert.equal(await page.locator("[data-shortcut-chord] button").count(), 5);
    await key("Escape");
    assert.equal(await page.locator("[data-shortcut-chord]").count(), 0);
    await key("t");
    await page.locator("[data-shortcut-chord] button").first().click();
    assert.equal(await page.locator("[data-shortcut-chord]").count(), 0);
    await key("t");
    await key("p");
    await page.locator('.piano-tools button[title*="T → P"][aria-pressed=true]').waitFor();
    await key("t");
    await focus("#draft");
    assert.equal(await page.locator("[data-shortcut-chord]").count(), 0);
    await focus(".piano-roll");
    assert.equal(await key("d", mod), false);
    await key("a", mod);
    await key("r", mod);
    assert.equal((await events())[0].args[0].type, "upsert_notes");
    await preset("fl_studio");
    await key("a", mod);
    await key("d", mod);
    await key("Delete");
    assert.deepEqual(await events(), []);
    await key("a", mod);
    await key("b", mod);
    assert.equal((await events())[0].args[0].type, "upsert_notes");
    await key("F9");
    assert.equal((await events())[0].args[0].tab, "mixer");
    assert.equal(await page.evaluate(() => document.activeElement.classList.contains("channel-strip")), true);
    await key("F7");
    assert.equal((await events())[0].args[0].tab, "piano-roll");
    assert.equal(await page.evaluate(() => document.activeElement.classList.contains("piano-roll")), true);
    await preset("ableton_live");
    await key("F9");
    assert.equal((await events())[0].type, "record");
    await preset("cubase");
    await key("r", { altKey: true });
    assert.equal((await events())[0].type, "record");
    await preset("humhum", {
      bindings: { "macro.chorus": ["F6"], "editor.duplicateSelection": [] },
      macros: [{ id: "macro.chorus", name: "Chorus fix", commands: ["piano.up", "piano.lengthen"] }],
    });
    await focus(".piano-roll");
    await key("a", mod);
    assert.equal(await key("d", mod), false);
    await key("F6");
    const macro = await events();
    assert.equal(macro.length, 1);
    assert.deepEqual(
      macro[0].args[0].patches.map((p) => p.pitch),
      [61, 65]
    );
    assert.ok(macro[0].args[0].patches.every((p) => p.duration_beats > 0.5));
    await focus(".channel-strip");
    await key("ArrowDown", {}, "down");
    await key("ArrowDown", { repeat: true }, "down");
    await key("ArrowDown", {}, "up");
    assert.deepEqual(await events(), [{ type: "mix", args: ["t", { volume_db: -0.2 }] }]);
    await key("m");
    assert.deepEqual(await events(), [{ type: "mix", args: ["t", { mute: true }] }]);
    await preset("humhum");
    await focus(".arr-root");
    await palette("workspace.shortcuts");
    await edit.waitFor();
    const managerSearch = edit.locator(".shortcut-search input");
    const about = edit.locator("fieldset > small");
    assert.ok((await about.textContent()).includes(mac ? "⌘P" : "Ctrl+P"));
    const row = (id) => edit.locator('[data-command="' + id + '"]');
    const duplicateRow = row("editor.duplicateSelection");
    const save = edit.locator("footer .cta");
    await managerSearch.fill("editor.duplicateSelection");
    await duplicateRow.locator("kbd").click();
    await key("k", mod);
    assert.equal(await save.isDisabled(), true);
    assert.ok((await duplicateRow.locator(".shortcut-issue").count()) >= 1);
    await duplicateRow.locator(".shortcut-row-tools button").last().click();
    await duplicateRow.locator("kbd").click();
    await edit.locator(".shortcut-recorder input[type=checkbox]").check();
    await key("F6");
    await key("d");
    assert.equal(await duplicateRow.locator("kbd").textContent(), "F6 → D");
    await edit.locator(".shortcut-toolbar").last().locator("button.pill-btn").click();
    await key("F6");
    assert.equal(await edit.locator(".shortcut-row").count(), 1);
    await edit.locator(".shortcut-search .icon-btn").click();
    if (process.argv.includes("--shots"))
      await page.screenshot({ path: "../../target/shortcut-tests/manager-" + mac + ".png" });
    await page.setViewportSize({ width: 610, height: 580 });
    await tick();
    assert.equal(await edit.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), true);
    await page.setViewportSize({ width: 1330, height: 960 });
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      edit.locator(".shortcut-toolbar").first().locator("button").nth(1).click(),
    ]);
    const chunks = [];
    for await (const block of await download.createReadStream()) chunks.push(block);
    assert.deepEqual(JSON.parse(Buffer.concat(chunks).toString("utf8")), {
      preset: "humhum",
      platform: mac ? "macos" : "windows",
      bindings: { "editor.duplicateSelection": ["F6,D"] },
      macros: [],
    });
    await download.delete();
    await save.click();
    await tick();
    assert.deepEqual((await events())[0].args[0].shortcut_profiles[0].bindings["editor.duplicateSelection"], [
      "F6,D",
    ]);
    await page.keyboard.press("Escape");
    await focus(".arr-root");
    await key("a", mod);
    assert.equal(await key("d", mod), false);
    await key("F6");
    await key("d");
    assert.equal((await events())[0].args[0].type, "add_clip");
    console.log(
      mac ? "macOS events" : "Windows events",
      "presets, chords, macros, mixer, recorder and overrides passed."
    );
    await checkShortcutHints(page, mac, preset);
    assert.deepEqual(await page.evaluate(() => window.reactErrors), []);
    assert.deepEqual(errors, []);
    await page.close();
  }
} finally {
  await browser.close();
}

async function checkShortcutHints(page, mac, preset) {
  const clip = page.locator(".arr-clip").first();
  const menu = page.locator(".hh-context-menu");
  const command = (id) => menu.locator(`[data-command="${id}"]`);
  const keys = (id) => command(id).locator(".hh-menu-shortcut").textContent();
  const rightClick = async (target) => {
    await target.click({ button: "right" });
    await menu.first().waitFor();
  };
  const dismiss = async () => {
    await page.keyboard.press("Escape");
    await menu.first().waitFor({ state: "hidden" });
  };
  const hover = async (locator) => {
    await locator.hover();
    return locator.getAttribute("title");
  };
  const aligned = async () => {
    await menu.evaluateAll((panels) => Promise.all(panels.flatMap((panel) =>
      panel.getAnimations().map((animation) => animation.finished))));
    const issues = await menu.locator(".cmd-item").evaluateAll((rows) => rows.flatMap((row) => {
      const end = row.querySelector(".hh-menu-shortcut");
      if (!end) return [row.innerText];
      const rect = row.getBoundingClientRect();
      const css = getComputedStyle(row);
      const edge = rect.right - parseFloat(css.paddingRight) - parseFloat(css.borderRightWidth);
      const trailing = end.lastElementChild ?? end;
      const distance = Math.abs(edge - trailing.getBoundingClientRect().right);
      const gap = end.getBoundingClientRect().left - row.children[1].getBoundingClientRect().right;
      return distance > 1 || gap < 0 || row.scrollWidth > row.clientWidth + 1
        ? [{ label: row.innerText, distance, gap }] : [];
    }));
    assert.deepEqual(issues, [], "Shortcut or indicator must occupy the right edge of every menu row");
  };

  await preset("humhum");
  const open = mac ? "Return" : "Enter";
  const ctrl = mac ? "⌘" : "Ctrl+";
  const pin = mac ? "⇧⌘K" : "Ctrl+Shift+K";
  assert.ok((await hover(clip)).includes(open));
  assert.ok((await hover(page.locator(".track-head-name").first())).includes("F2"));
  assert.match(await hover(page.locator(".pr-zoom-slider")), /H[\s\S]*G/);
  assert.match(await hover(page.locator('.channel-strip:not(.master) [data-parameter-slider="vertical"]').first()), /↑[\s\S]*↓/);
  assert.match(await hover(page.locator(".mixer-pan-slider").first()), /←[\s\S]*→/);
  await rightClick(clip);
  for (const [id, expected] of Object.entries({
    "arrangement.open": open, "editor.copy": ctrl + "C", "editor.cut": ctrl + "X",
    "editor.duplicateSelection": ctrl + "D", "arrangement.splitAtCursor": ctrl + "E",
    "arrangement.toggleMute": "0", "transport.locators": "P", "navigation.fit": "Z", "agent.pin": pin,
    "arrangement.delete": mac ? "⌫ / ⌦" : "Delete", "selection.clip": "",
  })) assert.equal(await keys(id), expected, id);
  assert.equal(await command("track.rename").count(), 0, "F2 renames a track, not a clip");
  await aligned();
  if (process.argv.includes("--shots"))
    await menu.first().screenshot({ path: "../../target/shortcut-tests/clip-menu-" + (mac ? "macos" : "windows") + ".png" });

  // The open menu and the underlying controls must both react to the same preference update.
  await preset("humhum", { bindings: {
    "arrangement.open": ["F6,D"], "agent.pin": [], "selection.clip": ["F4"],
    "navigation.zoomIn": ["F11"], "navigation.zoomOut": [],
    "editor.duplicateSelection": ["Ctrl+Alt+Shift+BracketRight,Ctrl+Shift+NumEnter", "F12"],
  } });
  assert.equal(await keys("agent.pin"), "");
  assert.equal(await keys("arrangement.open"), "F6 → D");
  assert.equal(await keys("selection.clip"), "F4");
  await aligned();
  await dismiss();
  const remapped = await hover(clip);
  assert.ok(remapped.includes("F6 → D") && !remapped.includes(open));
  const zoom = await hover(page.locator(".pr-zoom-slider"));
  assert.ok(zoom.includes("F11") && !zoom.includes("  ·  G"));

  const snap = page.locator(".piano-roll .snap-main-btn");
  const quantize = page.locator(".piano-roll").getByRole("button", { name: mac ? "Quantize" : "量化", exact: true });
  await preset("fl_studio");
  assert.ok((await hover(quantize)).includes(mac ? "⌥⌘Q" : "Ctrl+Q"));
  await rightClick(snap);
  assert.equal(await keys("tool.snap"), mac ? "" : "Backspace");
  await dismiss();
  await preset("logic_pro");
  assert.ok((await hover(snap)).includes(ctrl + "G"));
  await rightClick(clip);
  assert.equal(await keys("arrangement.splitAtCursor"), "");
  assert.equal(await keys("arrangement.splitAtPlayhead"), ctrl + "T");
  await dismiss();
  await rightClick(page.locator(".arr-header"));
  await menu.getByText(mac ? "Editing tools" : "编辑工具", { exact: true }).click();
  assert.equal(await keys("tool.draw"), "T → P");
  const checked = menu.locator('[data-command^="tool."][aria-checked=true] .hh-menu-shortcut');
  assert.equal(await checked.locator("svg").count(), 1);
  assert.match(await checked.textContent(), /T → /);
  await aligned();
  if (process.argv.includes("--shots"))
    await menu.last().screenshot({ path: "../../target/shortcut-tests/tools-menu-" + (mac ? "macos" : "windows") + ".png" });
  await preset("cubase");
  assert.equal(await keys("tool.previous"), "F9");
  assert.equal(await keys("tool.next"), "F10");
  await aligned();
  await preset("ableton_live");
  assert.equal(await command("tool.draw").count(), 0);
  assert.equal(await keys("tool.toggleDraw"), "B");
  await preset("ableton_live", { bindings: { "tool.toggleDraw": [] } });
  assert.equal(await keys("tool.draw"), "");
  await aligned();
  await dismiss();
  await preset("humhum", { bindings: {
    "tool.snap": [], "piano.quantize": [], "piano.grid": [], "editor.copy": ["F11"], "editor.undo": [],
  } });
  assert.equal(await hover(quantize), mac ? "Quantize" : "量化");
  await rightClick(snap);
  assert.equal(await keys("tool.snap"), "");
  await dismiss();
  await rightClick(clip);
  assert.equal(await keys("editor.copy"), "F11");
  await dismiss();
  await rightClick(page.locator("#draft"));
  assert.deepEqual(await menu.locator(".hh-menu-shortcut").allTextContents(), [
    ctrl + "Z", mac ? "⇧⌘Z" : "Ctrl+Y", ctrl + "X", ctrl + "C", ctrl + "V", ctrl + "A",
  ]);
  await dismiss();
  console.log(mac ? "macOS" : "Windows", "menu alignment, check marks, hover titles, presets, custom bindings and unbinding passed.");
}
