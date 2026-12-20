// Run after npm run build. Drive the real store through the Tauri event interface.
import assert from "node:assert/strict";
import { mkdir, readdir } from "node:fs/promises";
import { build } from "esbuild";
import { chromium } from "playwright-core";

function wav(frequency) {
  const data = new Uint8Array(44 + 2 * 8000);
  const view = new DataView(data.buffer);
  const text = (pos, s) => data.set(new TextEncoder().encode(s), pos);
  text(0, "RIFF");
  text(8, "WAVEfmt ");
  text(36, "data");
  for (const [i, n] of [[4, data.length - 8], [16, 16], [24, 8000], [28, 16000], [40, data.length - 44]])
    view.setUint32(i, n, true);
  for (const [i, n] of [[20, 1], [22, 1], [32, 2], [34, 16]]) view.setUint16(i, n, true);
  for (let i = 0; i < 8000; i++) {
    const sample = Math.sin(Math.PI * 2 * frequency * i / 8000) * Math.sin(Math.PI * i / 8000);
    view.setInt16(44 + i * 2, sample * 8000, true);
  }
  return data.buffer;
}

function version(revision) {
  return { session_id: "song", branch: "main", sequence: revision - 80, revision, head_commit: "rev" + revision };
}

const { outputFiles } = await build({
  stdin: { loader: "tsx", resolveDir: process.cwd(), contents: `
    import { createRoot } from "react-dom/client";
    import { emit } from "@tauri-apps/api/event";
    import { mockIPC } from "@tauri-apps/api/mocks";
    import { enableModel } from "./agent/modelCatalog";
    import { AgentPanel } from "./src/components/Agent/AgentPanel";
    import { useAgentStore as agent } from "./src/components/Agent/agentStore";
    import { useAppearance } from "./src/components/Studio/Appearance";
    import { applyLocale } from "./src/i18n/index.ts";
    import { useProjectStore as project } from "./src/store/projectStore";

    applyLocale("zh-CN");
    window.switchLocale = applyLocale;
    for (const [key, value] of Object.entries(useAppearance.getState().derived.cssVars))
      document.documentElement.style.setProperty(key, value);
    const provider = { id: "test", source: "openai", name: "Demo" };
    const model = enableModel(provider, { slug: "gpt-6.3-astra", label: "Astra" }, []);
    const settings = { providers: [provider], models: [model], bindings: { chat: model.id }, behavior: {} };
    ${wav.toString()}
    ${version.toString()}
    const track = { id: "track", name: "女声 · 副歌", mixer: { volume_db: 0, pan: 0 }, clips: [] };
    const global = { tempo_map: [{ beat: 0, bpm: 120 }], sections: [] };
    project.setState({
      project: { id: "project", name: "Demo", tracks: [track], global },
      trackIds: [track.id], trackMetaById: { track }, globalContext: global,
      activeBranch: "main", revision: 81, projectVersion: version(81),
    });
    let sequence = 0;
    window.decisions = [];
    window.previews = [];
    mockIPC((cmd, args) => {
      if (cmd === "agent_settings") return { settings, credentials: { test: "mock" } };
      if (cmd === "agent_start") { window.runId = args.request.runId; return; }
      if (cmd === "read_agent_sessions") return [];
      if (cmd === "agent_decide") window.decisions.push(args);
      if (cmd === "agent_preview_proposal") window.previews.push(args);
      if (cmd === "read_agent_proposal_audio") return wav(args.id === "original" ? 440 : 494);
    }, { shouldMockEvents: true });
    await agent.getState().initialize();
    window.events = async events => {
      for (const event of events) {
        const committed = event.result?.committed_version;
        if (committed) project.setState({ revision: committed.revision, projectVersion: committed });
        await emit("humhum://agent", { runId: window.runId, sequence: ++sequence, event });
      }
    };
    createRoot(document.getElementById("root")).render(<AgentPanel/>);
  ` },
  bundle: true, write: false, jsx: "automatic", format: "esm",
  define: { "process.env.NODE_ENV": '"production"' },
  loader: { ".svg": "dataurl", ".png": "dataurl", ".css": "empty" },
});

const summary = "保留你选的第 71–72 小节女声，前接原调 D5 双呼唤，后接第 77 小节升调回应，配齐 C2 和声与钢琴";
function changes(vocals) {
  const counts = (pitch, added, removed) => ({ total: pitch + added + removed, pitch, added, removed,
    velocity: 0, timing: 0, expression: 0 });
  const tracks = ["钢琴", "贝斯", "电吉他", "木吉他", "弦乐", "铜管", "电钢", "风琴", "铃鼓", "鼓组", "主唱", "和声一", "和声二"]
    .slice(0, vocals ? 13 : 10).map((name, i) => {
      const vocal = i >= 10;
      const lost = vocal ? (i === 10 ? 32 : 31) : 0;
      const notes = vocal ? counts(0, 0, lost) : i ? counts(1, 0, 0) : counts(62, 115, 11);
      const edits = Array.from({ length: notes.total }, (_, n) => {
        const note = { beat: 280 + n / 8, duration: 0.125, pitch: 60 + n % 12, velocity: 100, channel: 0 };
        return { before: n < notes.pitch + notes.removed ? note : null,
          after: n < notes.pitch ? { ...note, pitch: note.pitch - 1 } : n < notes.pitch + notes.removed ? null : note,
          expression: false };
      });
      const clip = { name: "C2 · 十年越しの返事", change: "updated", structure: false, start_beat: 280, notes, edits, vocal,
        lost_bindings: lost, controllers: false };
      return { name, change: "updated", structure: false, notes, clips: [clip], mixer: false, source: false, effects: false, routing: false };
    });
  const review = {
    track_count: tracks.length, tracks, notes: counts(71, 115, vocals ? 105 : 11),
    removed_tracks: 0, added_tracks: 0, clip_count: tracks.length, removed_clips: 0, added_clips: 0,
    lyric_clips: vocals ? 3 : 0, lost_bindings: vocals ? 94 : 0, controllers: 0, sources: 0, mixers: 0,
    effects: 0, structure: false, routing: false, automation: false, master: false, shared: vocals, shared_buses: [],
    removed_expression: 0, removed_automation: 0, chord_count: 2,
    chords: [{ before: "G", after: "Gmaj9", beat: 280 }, { before: "Bm", after: "Bm9", beat: 284 }],
    played: { added: 115, removed: vocals ? 105 : 11, pitches: 71, onsets: 0, durations: 0, velocities: 0, expression: 0 },
    meter: [{ beat: 0, numerator: 4, denominator: 4 }], global: [], truncated: false,
  };
  const diffs = tracks.flatMap(track => track.clips[0].edits).map(({ before, after }, i) => {
    const change = !before ? "Added" : !after ? "Deleted" : `pitch: ${before.pitch} → ${after.pitch}`;
    return { summary: `Note d95913d1-8042-4a0e-a44d-${String(i).padStart(12, "0")}: ${change}` };
  });
  return { review, diffs };
}

const browser = await chromium.launch({ channel: "msedge", headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 460, height: 960 }, deviceScaleFactor: 2 });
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
  const doc = page.locator(".chat-doc");
  const steps = doc.locator(".chat-step");
  const card = doc.locator(".chat-approval-card");
  const action = name => card.getByRole("button", { name, exact: true });
  const details = card.locator(".review-scroll");
  const category = card.locator('.review-category[data-kind="notes"]');
  const shot = (name, target = card) => target.screenshot({ path: "../../target/approval-" + name + ".png", animations: "disabled" });
  const safe = async node => assert.doesNotMatch(await node.innerText(), /[a-f0-9]{8}-[a-f0-9]{4}-|create_checkpoint|apply_project_edits|Note .*pitch:/i);
  async function fit(width) {
    await page.setViewportSize({ width, height: 960 });
    await card.scrollIntoViewIfNeeded();
    const overflow = await card.evaluate(node => {
      const rect = node.getBoundingClientRect();
      return Math.max(-rect.left, rect.right - innerWidth, node.scrollWidth - node.clientWidth);
    });
    assert.ok(overflow <= 1, `approval overflows by ${overflow}px at ${width}px`);
  }
  async function ask(step, name, input, extra = {}) {
    const call = { step, name, input, callId: "call-" + step };
    await emit({ kind: "state_sync", step }, { kind: "tool_queued", ...call },
      { kind: "approval", ...call, approvalId: step, summary: input.summary ?? name, version: version(81), ...extra });
    await card.waitFor();
    assert.equal(await steps.nth(step - 1).locator(".chat-step-head").count(), 0);
    return call;
  }
  async function decide(call, button, allowed, result, selection = null) {
    await action(button).click();
    await page.waitForFunction(count => window.decisions.length === count, call.step);
    const { runId, decisions } = await page.evaluate(() => ({ runId: window.runId, decisions: window.decisions }));
    assert.deepEqual(decisions.at(-1), { runId, approvalId: call.step, allowed, selection });
    await emit({ kind: "tool_result", ...call, result });
    await card.waitFor({ state: "hidden" });
    const step = steps.nth(call.step - 1);
    const head = step.locator(".chat-step-head");
    assert.equal(await head.getAttribute("aria-expanded"), "false");
    await safe(step);
    assert.ok((await step.boundingBox()).height <= (await head.boundingBox()).height + 1);
    await head.click();
    await card.waitFor();
    assert.equal(await card.locator(".chat-approval-actions").count(), 0);
    assert.equal(await action("采纳所选").count(), 0);
    await safe(step);
    if (call.step === 2) {
      await category.click();
      await details.waitFor();
      await shot("history");
    }
    if (selection) {
      assert.match(await category.innerText(), /移除 11\b/);
      assert.doesNotMatch(await card.innerText(), /94 处歌词|配齐 C2/);
    }
    await head.click();
    await card.waitFor({ state: "hidden" });
  }

  await mkdir("../../target", { recursive: true });
  const editor = page.locator(".composer-shell textarea");
  await editor.fill("先建检查点，再调整副歌旋律与和声。");
  await editor.press("Enter");
  await page.waitForFunction(() => window.runId);
  const checkpoint = await ask(1, "create_checkpoint", { name: "调整副歌和声前", persist: true });
  await safe(card);
  assert.match(await card.locator(".chat-approval-head").innerText(), /检查点/);
  assert.match(await card.innerText(), /调整副歌和声前.*r81/);
  assert.match(await card.innerText(), /磁盘/);
  await fit(320);
  await shot("checkpoint");
  await page.evaluate(() => window.switchLocale("en"));
  await action("Approve and run").waitFor();
  assert.match(await card.locator(".chat-approval-head").innerText(), /checkpoint/i);
  assert.match(await card.innerText(), /disk/);
  await safe(card);
  await decide(checkpoint, "Approve and run", true, { persisted: true });
  await page.evaluate(() => window.switchLocale("zh-CN"));

  const all = changes(true);
  const edit = await ask(2, "apply_project_edits", { summary }, all);
  await safe(card);
  assert.match(await card.locator(".chat-approval-head").innerText(), /音符.*人声.*和弦/);
  assert.match(await card.locator(".review-risks").innerText(), /94/);
  assert.match(await category.innerText(), /71.*115.*105/);
  assert.match(await card.locator('[data-kind="voice"]').innerText(), /3/);
  assert.match(await card.locator('[data-kind="chords"]').innerText(), /2/);
  assert.equal(await details.count(), 0);
  await fit(320);
  await shot("narrow");
  await page.evaluate(() => window.switchLocale("en"));
  await action("Approve and run").waitFor();
  assert.match(await category.innerText(), /Pitch 71/);
  await fit(320);
  await shot("english");
  await page.evaluate(() => window.switchLocale("zh-CN"));
  await action("批准并执行").waitFor();
  await fit(460);
  await shot("summary");
  const collapsedHeight = (await card.boundingBox()).height;
  await category.click();
  await details.waitFor();
  assert.equal(await details.count(), 1);
  assert.match(await details.innerText(), /第 71 小节/);
  assert.match(await details.innerText(), /C4 → B3/);
  const buttons = card.locator(".chat-approval-actions");
  assert.equal(await details.locator(".chat-approval-actions").count(), 0);
  const height = (await details.boundingBox()).height;
  assert.ok(height > 0 && height <= 360);
  const track = details.locator(".review-track").first();
  if (await track.getAttribute("aria-expanded") === "false") await track.click();
  await fit(320);
  await safe(card);
  await page.setViewportSize({ width: 320, height: 540 });
  assert.ok((await details.boundingBox()).height < height);
  assert.ok(await details.evaluate(node => node.scrollHeight > node.clientHeight));
  await fit(460);
  await shot("details");
  const top = (await buttons.boundingBox()).y;
  const scroll = await details.evaluate(node => {
    node.scrollTop = node.scrollHeight;
    return { y: node.scrollTop, overflow: getComputedStyle(node).overflowY, width: node.scrollWidth - node.clientWidth };
  });
  assert.match(scroll.overflow, /auto|scroll/);
  assert.ok(scroll.y > 0 && scroll.width <= 1);
  assert.equal((await details.boundingBox()).height, height);
  assert.equal((await buttons.boundingBox()).y, top);
  await shot("scrolled");
  await card.locator('[data-kind="chords"]').click();
  assert.equal(await details.count(), 1);
  assert.equal((await details.boundingBox()).height, height);
  assert.match(await details.innerText(), /Gmaj9/);
  assert.equal(await category.getAttribute("aria-expanded"), "false");
  await card.locator(".review-technical").click();
  assert.equal(await details.count(), 1);
  assert.equal((await details.boundingBox()).height, height);
  assert.match(await details.innerText(), /d95913d1-8042-4a0e/);
  assert.equal(await details.locator("ol li").count(), all.diffs.length);
  await fit(320);
  await fit(460);
  await card.locator(".review-technical").click();
  assert.equal(await details.count(), 0);
  assert.equal((await card.boundingBox()).height, collapsedHeight);
  await safe(card);
  await decide(edit, "拒绝", false, { denied: true });

  const proposal = { groups: ["伴奏与和弦", "女声旋律"], range: { start_beat: 280, end_beat: 304 } };
  const grouped = await ask(3, "apply_project_edits", { summary }, { ...all, proposal });
  const preview = selection => emit({ kind: "proposal_preview", callId: grouped.callId, selection,
    comparison: { a: { id: "original", lufs: -18, seconds: 1 }, b: { id: "preview" + selection.length, lufs: -18, seconds: 1 } } });
  await emit({ kind: "proposal_preview", callId: grouped.callId, selection: [0, 1], loading: true });
  await preview([0, 1]);
  await fit(320);
  await safe(card);
  await fit(460);
  for (const side of ["B 候选", "A 原版"]) {
    await action(side).click();
    assert.equal(await action(side).getAttribute("aria-pressed"), "true");
  }
  await shot("groups");
  await category.click();
  assert.equal(await details.locator(".agent-proposal-actions").count(), 0);
  assert.equal((await details.boundingBox()).height, height);
  await card.locator('.proposal-groups label:has([aria-label="女声旋律"])').click();
  await page.waitForFunction(() => window.previews.length === 1);
  assert.deepEqual(await page.evaluate(() => window.previews[0].selection), [0]);
  assert.ok(await action("采纳所选").isDisabled());
  assert.equal(await details.count(), 0);
  assert.equal(await category.count(), 0);
  // The server refreshes the selection's review before the new audio is available.
  await emit({ kind: "proposal_preview", callId: grouped.callId, selection: [0], loading: true, ...changes(false) });
  assert.ok(await action("采纳所选").isDisabled());
  await preview([0]);
  await card.locator(".review-risks").filter({ hasText: "94" }).waitFor({ state: "hidden" });
  assert.match(await category.innerText(), /移除 11\b/);
  assert.equal(await card.locator('[data-kind="voice"]').count(), 0);
  assert.doesNotMatch(await card.innerText(), /94 处歌词|配齐 C2|人声/);
  await decide(grouped, "采纳所选", true, { revision: 82, committed_version: version(82) }, [0]);
  assert.equal(await steps.count(), 3);
  await shot("timeline", doc);
  assert.deepEqual(errors, []);
  console.log("Approval summary, scroll, decisions, history and preview selection passed.");
} finally {
  await browser.close();
}
