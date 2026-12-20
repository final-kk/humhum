// Run after npm run build. Uses the production arrangement view in an isolated Edge page.
import assert from "node:assert/strict";
import { readdir } from "node:fs/promises";
import { createCanvas, loadImage } from "@napi-rs/canvas";
import { build } from "esbuild";
import { chromium } from "playwright-core";

const dense = process.argv.includes("--dense");
const tracks = dense ? 16 : 8;
const notes = dense ? 16384 : 4096;

function fixture(trackCount, noteCount) {
  let seed = 43;
  const random = () => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296;
  const global = {
    sample_rate: 48000, tempo_map: [{ beat: 0, bpm: 112 }],
    time_signatures: [{ beat: 0, numerator: 4, denominator: 4 }],
    sections: [], chord_track: [], loop_region: null, key_signature: { root: 0, mode: "major" },
  };
  const trackIds = [], clipById = {}, trackMetaById = {}, clipsByTrackId = {};
  for (let k = 0; k < trackCount; k++) {
    const id = "t" + k, cid = "c" + k;
    const notes = Array.from({ length: noteCount }, (_, i) => ({
      id: cid + "_" + i, pitch: 40 + Math.floor(random() * 36), start_beat: (i + 0.3 * random()) * 448 / noteCount,
      duration_beats: 0.08 + random() * 0.7, velocity: random(), articulation: "normal", humanize_offset_ms: 0,
    }));
    const clip = { id: cid, name: cid, start_beat: 0, duration_beats: 448, muted: false,
      content: { type: "symbolic", notes, expression_lanes: [] } };
    trackIds.push(id);
    clipsByTrackId[id] = [cid];
    clipById[cid] = clip;
    trackMetaById[id] = { id, name: id, kind: "instrument", color: "#a855f7",
      source: { type: "native_synth", preset: "acoustic_piano" }, sends: [], dsp_chain: [],
      volume_db: 0, pan: 0, muted: false, solo: false, clips: [clip] };
  }
  return { project: { id: "test", name: "Preview", global, tracks: Object.values(trackMetaById),
    master: { dsp_chain: [] }, constraints: [] }, globalContext: global, trackIds, clipsByTrackId, clipById, trackMetaById };
}

const { outputFiles } = await build({
  stdin: { loader: "tsx", resolveDir: process.cwd(), contents: `
    import {createRoot} from "react-dom/client";
    import {ArrangementView} from "./src/components/Timeline/ArrangementView";
    import {PianoRollEditor} from "./src/components/PianoRoll/PianoRollEditor";
    import {useProjectStore} from "./src/store/projectStore";
    import {applyLocale} from "./src/i18n/index.ts";
    applyLocale("zh-CN");
    const state = (${fixture})(${tracks}, ${notes});
    useProjectStore.setState(state);
    window.moveNotes = () => {
      const {c0} = state.clipById;
      const notes = c0.content.notes.map(n => ({...n, start_beat:0}));
      useProjectStore.setState({clipById: {...state.clipById, c0: {...c0, content:{...c0.content,notes}}}});
    };
    const root = createRoot(document.getElementById("root"));
    window.showCapsules = () => {
      const {c0} = state.clipById;
      const note = {...c0.content.notes[0], pitch:60, start_beat:128.317, duration_beats:1, velocity:1};
      const notes = [
        {...note, id:"low", pitch:36, start_beat:0}, note,
        {...note, id:"repeat", start_beat:129.317}, {...note, id:"high", pitch:84, start_beat:256},
      ];
      useProjectStore.setState({clipById: {...state.clipById, c0: {...c0, content:{...c0.content,notes}}}});
    };
    window.showPiano = () => {
      const {c0} = state.clipById;
      const notes = [0.2, 0.55, 0.9].map((velocity,i) => ({...c0.content.notes[i], pitch:60,
        start_beat:i+0.25, duration_beats:1, velocity}));
      useProjectStore.setState({selectedClipId:"c0", selectedTrackId:"t0",
        clipById: {...state.clipById, c0: {...c0, content:{...c0.content,notes}}}});
      root.render(<PianoRollEditor/>);
    };
    root.render(<ArrangementView/>);
  ` },
  jsx: "automatic", format: "esm", write: false, bundle: true, define: { "process.env.NODE_ENV": '"production"' },
  loader: { ".svg": "dataurl", ".png": "dataurl", ".css": "empty" },
});

const browser = await chromium.launch({ channel: "msedge", headless: true });
try {
  const errors = [];
  for (const dpr of [2, 1.25]) {
    const page = await browser.newPage({ deviceScaleFactor: dpr, viewport: { width: 1360, height: dense ? 1580 : 820 } });
    page.on("pageerror", e => errors.push(e.message));
    await page.setContent('<!DOCTYPE html><div id="root" style="display:flex;flex-direction:column"></div>');
    for (const file of await readdir("dist/assets")) {
      if (file.endsWith(".css")) await page.addStyleTag({ path: "dist/assets/" + file });
    }
    await page.addScriptTag({ type: "module", content: outputFiles[0].text });
    await page.waitForSelector(".arr-clip canvas");
    assert.equal(await page.locator(".arr-clip canvas").count(), tracks);
    const stats = await page.evaluate(async () => {
      const host = document.querySelector(".arr-scroll"), slider = document.querySelector(".arr-zoom-slider");
      const clip = document.querySelector(".arr-clip"), canvas = clip.querySelector("canvas");
      const tick = () => new Promise(resolve => requestAnimationFrame(resolve));
      window.zoom = value => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(slider, value);
        slider.dispatchEvent(new Event("input", { bubbles: true }));
      };
      const results = {};
      host.scrollLeft = 4200;
      await tick();
      await tick();
      for (const mode of ["zoom", "pan", "fastPan", "overview", "fullRange"]) {
        if (mode === "pan" || mode === "fastPan") {
          window.zoom(850);
          await tick();
          await tick();
        }
        const frames = [], widths = new Set(), positions = new Set();
        let prev = await tick();
        for (let i = 0; i < 132; i++) {
          if (mode === "zoom") window.zoom(Math.round(800 + 200 * Math.sin(i * 0.105)));
          if (mode === "fullRange") window.zoom(Math.round(500 - 500 * Math.cos(i * Math.PI / 65)));
          if (mode === "overview") window.zoom(Math.round(90 + 90 * Math.sin(i * 0.105)));
          if (mode === "pan" || mode === "fastPan") host.scrollLeft = 2010 + i * (mode === "pan" ? 42 : 148);
          const t = await tick();
          if (i >= 12) frames.push(t - prev);
          prev = t;
          const c = canvas.getBoundingClientRect(), r = clip.getBoundingClientRect();
          widths.add(r.width);
          positions.add(host.scrollLeft);
          const header = document.querySelector(".arr-corner").getBoundingClientRect().right;
          if (c.left > Math.max(header, r.left) + 2 || c.right < Math.min(host.clientWidth, r.right) - 2)
            throw Error(mode + " left a gap on frame " + i);
          if (c.width * devicePixelRatio > canvas.width + 1) throw Error(mode + " stretched the note raster");
        }
        const changes = mode === "pan" || mode === "fastPan" ? positions : widths;
        if (changes.size < (mode === "fullRange" ? 60 : 80)) throw Error(mode + " did not exercise enough positions");
        frames.sort((a, b) => a - b);
        results[mode] = { median: +frames[59].toFixed(1), p95: +frames[113].toFixed(1), max: +frames[119].toFixed(1), over17: frames.filter(t => t > 17).length };
      }
      window.zoom(840);
      await tick();
      window.moveNotes();
      await tick();
      window.zoom(0);
      await tick();
      await tick();
      const pixels = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data;
      let found = false;
      for (let i = 3; i < pixels.length; i += 4) {
        if (!pixels[i]) continue;
        if ((i >>> 2) % canvas.width > canvas.width / 100) throw Error("stale notes in overview after edit");
        found = true;
      }
      if (!found) throw Error("missing edited notes");
      window.showCapsules();
      return results;
    });
    console.log({ tracks, notes, dpr, frameMs: stats });
    for (const value of [778, 1000]) {
      const clip = await page.evaluate(async value => {
        const tick = () => new Promise(resolve => requestAnimationFrame(resolve));
        window.zoom(value);
        await tick();
        await tick();
        const el = document.querySelector(".arr-clip");
        const zoom = el.getBoundingClientRect().width / 448;
        document.querySelector(".arr-scroll").scrollLeft = 128 * zoom - 170;
        await tick();
        await tick();
        const canvas = el.querySelector("canvas");
        const bounds = canvas.getBoundingClientRect();
        // Measure the opaque body and the top of both caps independently of grid lines.
        const { width, height } = canvas;
        const first = Math.round((128.317 * zoom - parseFloat(canvas.style.left)) * width / bounds.width);
        const join = Math.round((129.317 * zoom - parseFloat(canvas.style.left)) * width / bounds.width);
        const alpha = canvas.getContext("2d").getImageData(first, 0, join - first + 2, height);
        const at = (x, y) => alpha.data[(y * alpha.width + x) * 4 + 3];
        const mid = Math.floor(alpha.width / 2);
        const body = Array.from({length:height}, (_, y) => y).filter(y => at(mid, y) > 128);
        if (Math.abs(body.length - height * 3.75 / 38) > 1) throw Error("wrong capsule thickness " + body.length);
        if (at(0, body[0]) > 120 || at(join - first, body[0]) > 120)
          throw Error("missing round cap at note start or reattack");
        return { x: Math.floor(el.getBoundingClientRect().left + 128.317 * zoom) - 8,
          y: Math.floor(bounds.top + bounds.height / 2) - 1, width: 16, height: 3 };
      }, value);
      const image = await loadImage(await page.screenshot({ clip }));
      const ctx = createCanvas(image.width, image.height).getContext("2d");
      ctx.drawImage(image, 0, 0);
      const row = ctx.getImageData(0, Math.floor(image.height / 2), image.width, 1).data;
      const blue = Array.from(row).filter((_, i) => i % 4 === 2);
      const lo = blue[0], hi = blue.at(-1);
      assert.ok(hi - lo > 90, "expected a visible note edge");
      const transition = blue.filter(v => v > lo + 6 && v < hi - 6).length;
      assert.ok(transition <= 2, "blurred edge spanning " + transition + " physical pixels");
      console.log({ value, transition });
    }
    await page.evaluate(() => window.showPiano());
    await page.waitForSelector(".piano-note-label");
    const piano = await page.locator(".piano-note-label").evaluateAll(labels => labels.map(label => {
      const rect = label.parentElement.querySelector("rect");
      return [label.textContent, ...["height", "rx", "stroke-width", "fill-opacity"].map(attr => rect.getAttribute(attr))];
    }));
    assert.deepEqual(piano, ["0.62", "0.78", "0.95"].map(opacity => ["C4", "13", "4", "0.9", opacity]));
    await page.close();
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
