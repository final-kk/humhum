import { readHtml } from "./html.ts";
import midi from "@tonejs/midi";
import { unzipSync } from "fflate";
import { XMLParser } from "fast-xml-parser";
import { readerResources } from "./runtime.ts";
import { imageDimensions, imageTiles, loadCanvas } from "./images.ts";
import type { ModelMessage } from "ai";
import { publicUrl } from "./publicWeb.ts";
import type { Evidence, ReferenceNote, Source } from "./store.ts";
import { textWindow } from "../textWindow.ts";

const { Midi } = midi;
export const BaseViews = ["content", "text", "note_events", "notation"] as const;
export const ImageViews = ["image", "page_image"] as const;
export type View = typeof BaseViews[number] | typeof ImageViews[number];
export type Range = Record<string, number>;
type Recordable = Omit<Evidence, "evidence_id" | "source_id" | "url" | "source_title" | "view">;
type Media = Extract<ModelMessage, { role: "user" }>["content"];
type Page = { record: Recordable; media?: Media; links?: { url: string; title: string }[] };
type Reader = {
  inspect: (source: Source, bytes: Buffer, views: ReadonlySet<View>) => unknown | Promise<unknown>;
  read: (source: Source, bytes: Buffer, view: View, range: Range) => Page | Promise<Page>;
};

const pdfPackage = "pdfjs-dist/legacy/build/pdf.mjs";
const canvasPackage = "@napi-rs/canvas";
export function pdfAvailable() {
  return readerResources().some(require => {
    try { require.resolve(pdfPackage); require.resolve(canvasPackage); return true; }
    catch { return false; }
  });
}

async function withPdf<T>(bytes: Buffer, read: (pdf: import("pdfjs-dist").PDFDocumentProxy,
  canvasModule: typeof import("@napi-rs/canvas")) => Promise<T>): Promise<T> {
  for (const require of readerResources()) {
    let path: string;
    try { path = require.resolve(pdfPackage); require.resolve(canvasPackage); }
    catch { continue; }
    const canvasModule = require(canvasPackage) as typeof import("@napi-rs/canvas");
    const pdf = require(path) as typeof import("pdfjs-dist");
    const loading = pdf.getDocument({ data: new Uint8Array(bytes), useSystemFonts: true });
    try { return await read(await loading.promise, canvasModule); }
    finally { await loading.destroy(); }
  }
  throw new Error("本机未安装 PDF 阅读器。");
}

function integer(value: number | undefined, fallback: number, min: number, max: number, label: string) {
  const selected = value ?? fallback;
  if (!Number.isSafeInteger(selected) || selected < min || selected > max) throw new Error(`${label}范围无效。`);
  return selected;
}

function html(source: Source, bytes: Buffer) {
  const page = readHtml(bytes, source.original_content_type);
  const title = page.heading || page.title || source.candidate.title;
  const unique = new Map<string, { url: string; title: string }>();
  for (const link of page.links) {
    let url: URL;
    try {
      url = publicUrl(new URL(link.href, source.url).href);
    } catch { continue; }
    if (url.href === source.url) continue;
    const label = link.label || url.pathname.split("/").pop() || "";
    unique.set(url.href, { url: url.href, title: textWindow(label, 0, 160).text });
  }
  const links = [...unique.values()];
  const file = (item: { url: string }) => /\.(midi?|pdf|mxl|musicxml|xml|png|jpe?g|webp)(?:$|\?)/i.test(item.url);
  return { title: textWindow(title, 0, 200).text, text: page.text, links: [...links.filter(file), ...links.filter(item => !file(item))] };
}

function parseMidi(bytes: Buffer) {
  if (bytes.length < 14 || bytes.readUInt16BE(8) > 1 || bytes.readUInt16BE(12) & 0x8000) {
    throw new Error("此阅读器目前支持以拍为单位的 MIDI 格式 0 和 1。");
  }
  return new Midi(bytes);
}

function midiTimingInRange<T extends { ticks: number }>(points: T[], start: number, end: number) {
  const atStart = points.filter(point => point.ticks <= start).at(-1);
  return [...(atStart ? [atStart] : []), ...points.filter(point => point.ticks > start && point.ticks < end)];
}

type XmlNode = Record<string, unknown>;
const xml = new XMLParser({ preserveOrder: true, ignoreAttributes: false, processEntities: false, parseTagValue: false });
const containerXml = new XMLParser({ ignoreAttributes: false, processEntities: false });

function scoreMarkup(source: Source, bytes: Buffer) {
  if (source.format !== "mxl") return bytes.toString();
  let total = 0;
  let entries = 0;
  const files = unzipSync(bytes, { filter: entry => {
    total += entry.originalSize;
    if (total > 20 * 1024 * 1024 || ++entries > 200) throw new Error("乐谱压缩包超过解压限制。");
    return true;
  } });
  const container = files["META-INF/container.xml"];
  if (!container) throw new Error("MXL 缺少容器目录。");
  const root = containerXml.parse(Buffer.from(container).toString()).container?.rootfiles?.rootfile;
  const path = (Array.isArray(root) ? root[0] : root)?.["@_full-path"];
  const score = typeof path === "string" ? files[path] : undefined;
  if (!(score instanceof Uint8Array)) throw new Error("MXL 缺少乐谱正文。");
  return Buffer.from(score).toString();
}

const children = (node: XmlNode, key: string) => (Array.isArray(node[key]) ? node[key] : []) as XmlNode[];
const attribute = (node: XmlNode, key: string) => (node[":@"] as Record<string, string> | undefined)?.["@_" + key];
function value(nodes: XmlNode[], key: string) {
  const target = nodes.find(node => Object.hasOwn(node, key));
  const result = target && children(target, key)[0]?.["#text"];
  return typeof result === "string" ? result : undefined;
}
const semitones: Record<string, number> = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };

function tabPosition(technical: XmlNode[], key: "string" | "fret") {
  const n = Number(value(technical, key));
  return Number.isInteger(n) && n >= (key === "string" ? 1 : 0) && n <= 255 ? n : undefined;
}

function parseScore(source: Source, bytes: Buffer) {
  const parsed = xml.parse(scoreMarkup(source, bytes)) as XmlNode[];
  const partwise = parsed.find(node => node["score-partwise"]);
  const timewise = parsed.find(node => node["score-timewise"]);
  if (!partwise && !timewise) throw new Error("文件没有 MusicXML 谱面。");
  const root = partwise ? children(partwise, "score-partwise") : children(timewise!, "score-timewise");
  const partList = root.find(node => node["part-list"]);
  const definitions = partList ? children(partList, "part-list").filter(node => node["score-part"]) : [];
  const partNames = new Map(definitions.map(node => [attribute(node, "id"), value(children(node, "score-part"), "part-name")]));
  const measuresByPart = new Map<string, XmlNode[]>();
  if (partwise) {
    for (const part of root.filter(node => node.part)) {
      measuresByPart.set(attribute(part, "id") ?? String(measuresByPart.size + 1), children(part, "part").filter(node => node.measure));
    }
  } else {
    for (const measure of root.filter(node => node.measure)) {
      for (const part of children(measure, "measure").filter(node => node.part)) {
        const id = attribute(part, "id") ?? "1";
        const group = measuresByPart.get(id) ?? [];
        group.push({ measure: children(part, "part"), ":@": measure[":@"] });
        measuresByPart.set(id, group);
      }
    }
  }
  return [...measuresByPart].map(([id, rawMeasures]) => {
    let divisions = 1;
    let measureBeats = 4;
    let partBeat = 0;
    const notes: ReferenceNote[] = [];
    const held = new Map<string, ReferenceNote>();
    const techniques = new Map<string, ReferenceNote>();
    const slurs = new Map<string, Map<string, ReferenceNote>>();
    const measures = rawMeasures.map((measure, index) => {
      let time = 0;
      let extended = 0;
      let previous = 0;
      const notation: Array<{ pitch: number; beat: number; length: number; voice: string; staff: string; ties: string[] }> = [];
      const elements = children(measure, "measure");
      for (const element of elements) {
        const name = Object.keys(element).find(key => key !== ":@")!;
        const item = children(element, name);
        const duration = Number(value(item, "duration") ?? "0") / divisions;
        if (name === "attributes") {
          const nextDivisions = Number(value(item, "divisions"));
          if (nextDivisions > 0) divisions = nextDivisions;
          for (const entry of item.filter(node => node.time)) {
            const meter = children(entry, "time");
            const beats = (value(meter, "beats") ?? "").split("+").reduce((sum, number) => sum + Number(number), 0);
            const type = Number(value(meter, "beat-type"));
            if (beats > 0 && type > 0) measureBeats = beats * 4 / type;
          }
        } else if (name === "backup") time -= duration;
        else if (name === "forward") time += duration;
        else if (name === "note") {
          const isChord = item.some(node => Object.hasOwn(node, "chord"));
          const onset = isChord ? previous : time;
          const p = item.find(node => node.pitch);
          if (p && duration > 0) {
            const pitchData = children(p, "pitch");
            const pitch = (Number(value(pitchData, "octave")) + 1) * 12
              + (semitones[value(pitchData, "step") ?? ""] ?? NaN) + Number(value(pitchData, "alter") ?? "0");
            if (Number.isInteger(pitch) && pitch >= 0 && pitch <= 127) {
              const voice = value(item, "voice") ?? "1";
              const staff = value(item, "staff") ?? "1";
              const ties = item.filter(node => node.tie).map(tie => attribute(tie, "type") ?? "");
              notation.push({ pitch, beat: onset, length: duration, voice, staff, ties });
              const key = [pitch, voice, staff].join("/");
              const start = partBeat + onset;
              const prior = ties.includes("stop") ? held.get(key) : undefined;
              const note: ReferenceNote = prior ?? { pitch, start_beat: start, duration_beats: duration, velocity: 0.75, reference_id: notes.length };
              if (prior) prior.duration_beats = start + duration - prior.start_beat;
              else notes.push(note);
              const notations = item.flatMap(node => children(node, "notations"));
              const technical = notations.flatMap(node => children(node, "technical"));
              const string = tabPosition(technical, "string");
              const fret = tabPosition(technical, "fret");
              const lane = [voice, staff].join("/");
              const active = slurs.get(lane) ?? new Map<string, ReferenceNote>();
              if (!slurs.has(lane)) slurs.set(lane, active);
              const preceding = [...active.values()].filter(n => n !== note && n.start_beat < start)
                .sort((a, b) => b.start_beat - a.start_beat)[0];
              let articulation: ReferenceNote["articulation"] = preceding ? "legato" : undefined;
              let from = preceding;
              for (const [tag, kind, marks] of [
                ["hammer-on", "hammer_on", technical], ["pull-off", "pull_off", technical], ["slide", "slide", notations],
              ] as const) {
                for (const mark of marks.filter(node => Object.hasOwn(node, tag))) {
                  const span = [lane, tag, attribute(mark, "number") ?? "1"].join("/");
                  if (attribute(mark, "type") === "stop") {
                    const source = techniques.get(span);
                    if (source && source !== note && source.start_beat < start) {
                      articulation = kind;
                      from = source;
                    }
                    techniques.delete(span);
                  } else if (attribute(mark, "type") === "start") {
                    techniques.set(span, note);
                  }
                }
              }
              for (const [number, source] of active) {
                if (source.start_beat < start) active.set(number, note);
              }
              for (const mark of notations.filter(node => Object.hasOwn(node, "slur"))) {
                const number = attribute(mark, "number") ?? "1";
                if (attribute(mark, "type") === "stop") active.delete(number);
                if (attribute(mark, "type") === "start") active.set(number, note);
              }
              if (!prior && articulation) note.articulation = articulation;
              if (!prior && (string !== undefined || fret !== undefined || from)) {
                note.performance = { string, fret, transition_from: from?.reference_id };
              }
              if (ties.includes("start")) held.set(key, note);
              else held.delete(key);
            }
          }
          if (!isChord) { previous = time; time += duration; }
        }
        extended = Math.max(extended, time);
      }
      const repeats = elements.filter(node => node.barline).flatMap(node => children(node, "barline")
        .filter(item => item.repeat).map(item => attribute(item, "direction") ?? ""));
      const result = { measure: index + 1, label: attribute(measure, "number"), start_beat: partBeat, notation, repeats };
      partBeat += (index === 0 || attribute(measure, "implicit") === "yes") && extended > 0
        ? extended : Math.max(extended, measureBeats);
      return result;
    });
    return { id, name: partNames.get(id) || id, measures, notes, beats: partBeat };
  });
}

function selectNotes(notes: ReferenceNote[], start: number, end: number) {
  const selection = notes.filter(note => note.start_beat >= start && note.start_beat < end);
  const ids = new Set(selection.map(note => note.reference_id));
  const linked = new Set(selection.map(note => note.performance?.transition_from).filter(id => id !== undefined && ids.has(id)));
  return selection.map(note => {
    const from = note.performance?.transition_from;
    const performance = note.performance && { ...note.performance, transition_from: linked.has(from ?? -1) ? from : undefined };
    return { ...note, start_beat: note.start_beat - start,
      reference_id: linked.has(note.reference_id ?? -1) ? note.reference_id : undefined,
      articulation: performance?.transition_from !== undefined ? note.articulation : undefined,
      performance: performance && Object.values(performance).some(value => value !== undefined) ? performance : undefined };
  })
    .sort((a, b) => a.start_beat - b.start_beat || a.pitch - b.pitch);
}

const notation: Reader = {
  inspect(source, bytes) {
    const parts = parseScore(source, bytes);
    if (!parts.length) throw new Error("谱面没有可读声部。");
    return { parts: parts.map((part, index) => ({ part: index, name: part.name, measures: part.measures.length })),
      suggested_read: { view: "notation", range: { part: 0, start_measure: 1, count: Math.min(8, parts[0]!.measures.length) } } };
  },
  read(source, bytes, view, range) {
    if (view !== "notation") throw new Error("请按声部和小节读取乐谱。");
    const parts = parseScore(source, bytes);
    const partIndex = integer(range.part, 0, 0, parts.length - 1, "声部");
    const part = parts[partIndex]!;
    const first = integer(range.start_measure, 1, 1, part.measures.length, "小节");
    const count = integer(range.count, 8, 1, 32, "小节数量");
    const measures = part.measures.slice(first - 1, first - 1 + count);
    const next = first + measures.length;
    const start = measures[0]!.start_beat;
    const end = part.measures[next - 1]?.start_beat ?? part.beats;
    return { record: { range: { part: partIndex, start_measure: first, count: measures.length },
      ...(next <= part.measures.length && { next_range: { part: partIndex, start_measure: next, count } }),
      notes: selectNotes(part.notes, start, end), duration_beats: end - start,
      payload: { part: part.name, measures: measures.map(measure => ({ ...measure, notation: measure.notation.slice(0, 16) })),
        performance: "记谱顺序，反复标记保留，未展开。", velocity: "默认值" } } };
  },
};

export const readers: Record<Source["format"], Reader> = {
  html: {
    inspect(source, bytes) {
      const page = html(source, bytes);
      return { title: page.title, link_count: page.links.length, suggested_read: { view: "content" } };
    },
    read(source, bytes, view, range) {
      if (view !== "content") throw new Error("网页可以读取正文和链接。");
      const page = html(source, bytes);
      const offset = integer(range.offset, 0, 0, page.text.length, "正文位置");
      const linkOffset = integer(range.link_offset, 0, 0, page.links.length, "链接位置");
      const window = textWindow(page.text, offset, 1800);
      return { record: { range: { offset: window.start, link_offset: linkOffset }, payload: { title: page.title, text: window.text },
        ...((window.end < page.text.length || linkOffset + 12 < page.links.length) && {
          next_range: { offset: window.end, link_offset: Math.min(linkOffset + 12, page.links.length) },
        }) }, links: page.links.slice(linkOffset, linkOffset + 12) };
    },
  },
  text: {
    inspect() { return { suggested_read: { view: "text" } }; },
    read(source, bytes, view, range) {
      if (view !== "text") throw new Error("请选择文本读法。");
      const text = bytes.toString();
      const offset = integer(range.offset, 0, 0, text.length, "文本位置");
      const window = textWindow(text, offset, 2200);
      return { record: { range: { offset: window.start }, payload: { text: window.text,
        ...(source.reading_method && { reading_method: source.reading_method, ...(source.reading_method==="url_context" && {summary_only:true}) }) },
        ...(window.end < text.length && { next_range: { offset: window.end } }) } };
    },
  },
  pdf: {
    inspect(_source, bytes, views) { return withPdf(bytes, async pdf =>
      ({ pages: pdf.numPages, suggested_read: { view: views.has("page_image") ? "page_image" : "text", range: { page: 1 } } })); },
    read(_source, bytes, view, range) {
      if (view !== "page_image" && view !== "text") throw new Error("PDF 支持页图和页文本。");
      return withPdf(bytes, async (pdf, canvasModule) => {
        const pageNumber = integer(range.page, 1, 1, pdf.numPages, "页码");
        const page = await pdf.getPage(pageNumber);
        const record: Recordable = { range: { page: pageNumber }, payload: { pages: pdf.numPages },
          ...(pageNumber < pdf.numPages && { next_range: { page: pageNumber + 1 } }) };
        if (view === "text") {
          const text = await page.getTextContent();
          record.payload!.text = textWindow(text.items.flatMap(item => "str" in item ? [item.str] : []).join(" "), 0, 2400).text;
          return { record };
        }
        const unit = page.getViewport({ scale: 1 });
        const viewport = page.getViewport({ scale: Math.min(2, 1920 / Math.max(unit.width, unit.height)) });
        const canvas = canvasModule.createCanvas(Math.ceil(viewport.width), Math.ceil(viewport.height));
        await page.render({ canvas: canvas as unknown as HTMLCanvasElement, viewport }).promise;
        return { record, media: [{ type: "file", data: canvas.toBuffer("image/png"), mediaType: "image/png" }] };
      });
    },
  },
  image: {
    inspect(source, bytes, views) {
      const dimensions = imageDimensions(bytes, source.media_type);
      const tiles = imageTiles(dimensions).length;
      return { ...dimensions, tiles, ...(views.has("image") && { suggested_read: { view: "image", range: { tile: 1 } } }) };
    },
    async read(source, bytes, view, range) {
      if (view !== "image") throw new Error("请选择图片视图。");
      const dimensions = imageDimensions(bytes, source.media_type);
      const tiles = imageTiles(dimensions);
      const tile = integer(range.tile, 1, 1, tiles.length, "图片分区");
      const region = tiles[tile - 1]!;
      const record = { range: { tile }, payload: { tiles: tiles.length, region },
        ...(tile < tiles.length && { next_range: { tile: tile + 1 } }) };
      if (source.media_type === "image/jpeg" && tiles.length === 1 && bytes.length <= 5 * 1024 * 1024
        && Math.max(dimensions.width, dimensions.height) <= 2304) {
        return { record, media: [{ type: "file", data: bytes, mediaType: source.media_type }] };
      }
      const canvas = loadCanvas();
      const image = await canvas.loadImage(bytes);
      const scale = Math.min(1, 2304 / Math.max(region.width, region.height));
      const cropped = canvas.createCanvas(Math.max(1, Math.ceil(region.width * scale)), Math.max(1, Math.ceil(region.height * scale)));
      const context = cropped.getContext("2d");
      // Transparent score images can contain black markings over an empty background.
      context.fillStyle = "white";
      context.fillRect(0, 0, cropped.width, cropped.height);
      context.drawImage(image, region.x, region.y, region.width, region.height, 0, 0, cropped.width, cropped.height);
      return { record, media: [{ type: "file", data: cropped.toBuffer("image/jpeg", 92), mediaType: "image/jpeg" }] };
    },
  },
  midi: {
    inspect(_source, bytes) {
      const midi = parseMidi(bytes);
      const duration = midi.durationTicks / midi.header.ppq;
      const tracks = midi.tracks.map((track, index) => ({ track: index, name: track.name, instrument: track.instrument.name,
        channel: track.channel, notes: track.notes.length, first_note_beat: track.notes[0] && track.notes[0].ticks / midi.header.ppq }));
      const firstAudible = tracks.find(track => track.first_note_beat !== undefined);
      const start = Math.floor((firstAudible?.first_note_beat ?? 0) / 32) * 32;
      return { tracks, duration_beats: duration, ...(firstAudible && duration > start && {
        suggested_read: { view: "note_events", range: { track: firstAudible.track, start_beat: start, end_beat: Math.min(duration, start + 32) } },
      }) };
    },
    read(_source, bytes, view, range) {
      if (view !== "note_events") throw new Error("请选择 MIDI 音符事件视图。");
      const midi = parseMidi(bytes);
      const total = midi.durationTicks / midi.header.ppq;
      const track = integer(range.track, 0, 0, midi.tracks.length - 1, "轨道");
      const start = range.start_beat ?? 0;
      const end = range.end_beat ?? Math.min(start + 32, total);
      if (!(start >= 0 && end > start && end - start <= 128 && end <= Math.ceil(total))) throw new Error("请读取有效的拍区间，每次最多 128 拍。");
      const ppq = midi.header.ppq;
      const tempo = midiTimingInRange(midi.header.tempos, start * ppq, end * ppq);
      const meter = midiTimingInRange(midi.header.timeSignatures, start * ppq, end * ppq);
      const events = midi.tracks[track]!.notes.map(note => ({
        pitch: note.midi, start_beat: note.ticks / ppq, duration_beats: note.durationTicks / ppq, velocity: note.velocity,
      })).filter(note => note.duration_beats > 0);
      return { record: { range: { track, start_beat: start, end_beat: end }, duration_beats: end - start,
        notes: selectNotes(events, start, end),
        ...(end < total && { next_range: { track, start_beat: end, end_beat: Math.min(end + end - start, total) } }),
        payload: { tempo: tempo.slice(0, 16).map(point => ({ beat: point.ticks / ppq, bpm: point.bpm, micros_per_quarter: Math.round(60_000_000 / point.bpm) })),
          meter: meter.slice(0, 16).map(point => ({ beat: point.ticks / ppq, signature: point.timeSignature })),
          ...(tempo.length > 16 || meter.length > 16 ? { timing_truncated: true } : {}) } } };
    },
  },
  musicxml: notation,
  mxl: notation,
};
