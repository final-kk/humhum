import type { ModelMessage } from "ai";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { lstat, readFile } from "node:fs/promises";
import { join } from "node:path";
import type { SourceAttachment, SourcePin, StartRequest } from "../protocol.ts";
import { type ReferenceStore, digest } from "./store.ts";
import { type View } from "./readers.ts";
import { frameAt, measureWindow, splitWindow } from "./signal.ts";

type Args = Record<string, unknown>;
type Content = Extract<ModelMessage, { role: "user" }>["content"];
type Attach = (media: Content, reference: { evidence_id: string; source_id: string; page?: number }) => void;
type Read = (name: string, args: Args, attach: Attach) => Promise<{ result: Args }>;
const attachmentId = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;

export function mediaRange(file: SourceAttachment, view: string, input: unknown) {
  const r = (input ?? {}) as Record<string, number>;
  const keys =
    view === "audio"
      ? ["start_seconds", "end_seconds"]
      : view === "frame"
        ? ["seconds"]
        : view === "page_image"
          ? ["page"]
          : ["tile"];
  if (
    typeof r !== "object" ||
    Array.isArray(r) ||
    Object.entries(r).some(([k, v]) => !keys.includes(k) || !Number.isFinite(v) || v < 0)
  )
    throw Error("范围应为非负数，允许字段 " + keys.join(", "));
  const duration = file.durationSeconds ?? 0;
  if (view === "audio") {
    const start = r.start_seconds ?? 0,
      end = r.end_seconds ?? Math.min(start + 15, duration);
    if (!file.hasAudio || !(start < end && end <= duration)) throw Error("请选择音轨内的有效秒数范围。");
    return { start_seconds: start, end_seconds: end } as Record<string, number>;
  }
  if (view === "frame") {
    const seconds = r.seconds ?? 0;
    if (seconds >= duration) throw Error("画面时间超出视频长度。");
    return { seconds } as Record<string, number>;
  }
  const key = keys[0],
    value = r[key] ?? 1;
  if (!Number.isInteger(value) || value < 1) throw Error("页码、分区从 1 开始。");
  return { [key]: value };
}

export class SessionSources {
  private files = new Map<string, SourceAttachment>();
  private pins = new Map<string, SourcePin>();
  private current = new Set<string>();
  private sent = new Set<string>();
  private verified = new Map<string, string>();
  private candidates = new Map<string, string>();
  private cache = new Map<string, { content: Content; result: Args }>();
  private directory?: string;
  private views: ReadonlySet<View>;
  private store: ReferenceStore;

  constructor(
    start: Pick<StartRequest, "library" | "attachments" | "attachmentDirectory" | "history">,
    store: ReferenceStore,
    views: ReadonlySet<View>,
  ) {
    this.directory = start.attachmentDirectory;
    this.store = store;
    this.views = views;
    for (const file of [...(start.library ?? []), ...(start.attachments ?? [])]) this.files.set(file.id, file);
    for (const file of start.attachments ?? []) {
      this.current.add(file.id);
      if (file.mediaType.startsWith("image/") && views.has("image") && !this.pins.has(file.id))
        this.pins.set(file.id, { source_id: file.id, view: "image", range: {}, scope: "turn" });
    }
    for (const pin of start.history.sourcePins ?? []) {
      if (pin.scope === "session" && this.files.has(pin.source_id)) this.pins.set(pin.source_id, pin);
    }
  }

  get persistent() {
    return [...this.pins.values()].filter((p) => p.scope === "session");
  }
  get audio() {
    return [...this.files.values()]
      .reverse()
      .filter((f) => f.hasAudio)
      .slice(0, 12)
      .map(({ id, name }) => ({ id, name }));
  }

  private available(file: SourceAttachment) {
    const type = file.mediaType;
    if (file.durationSeconds !== undefined)
      return [
        ...(type.startsWith("video/") && this.views.has("image") ? ["frame"] : []),
        ...(file.hasAudio ? ["audio", "stems"] : []),
      ];
    if (type.startsWith("image/")) return this.views.has("image") ? ["image"] : [];
    if (type === "application/pdf") return this.views.has("page_image") ? ["page_image", "text"] : ["text"];
    return [type === "audio/midi" ? "note_events" : "notation"];
  }

  private summary(file: SourceAttachment) {
    return {
      source_id: file.id,
      current: this.current.has(file.id),
      name: file.name,
      media_type: file.mediaType,
      duration_seconds: file.durationSeconds,
      views: this.available(file),
      pin: this.pins.get(file.id),
    };
  }

  list(offset = 0, limit = 12) {
    if (!Number.isSafeInteger(offset) || offset < 0) throw Error("offset 应为非负整数。");
    const files = [...this.files.values()].reverse();
    return {
      total: files.length,
      sources: files.slice(offset, offset + limit).map((f) => this.summary(f)),
      ...(files.length > offset + limit && { next_offset: offset + limit }),
    };
  }

  private async path(file: SourceAttachment) {
    if (!this.directory || !attachmentId.test(file.id)) throw Error("附件 ID 无效。");
    const path = join(this.directory, file.id);
    const info = await lstat(path).catch(() => {
      throw Error("附件已丢失，请重新添加。");
    });
    if (!info.isFile() || info.size !== file.bytes) throw Error("附件已变化，请重新添加。");
    const stamp = [info.size, info.mtimeMs, info.ctimeMs].join("/");
    if (this.verified.get(file.id) !== stamp) {
      const hash = createHash("sha256");
      for await (const bytes of createReadStream(path)) hash.update(bytes);
      if (hash.digest("hex") !== file.sha256) throw Error("附件内容已变化，请重新添加。");
      this.verified.set(file.id, stamp);
    }
    return path;
  }

  async call(name: string, args: Args, attach: Attach, read: Read): Promise<{ result: Args } | undefined> {
    if (name === "list_sources") return { result: this.list(args.offset as number | undefined) };
    const file = this.files.get(String(args.source_id));
    if (!file) {
      if (["pin_source", "unpin_source", "analyze_source", "transcribe_source"].includes(name))
        throw Error("请使用 list_sources 返回的会话附件 ID。");
      return;
    }
    if (args.url || args.candidate_id) throw Error("请只提供一种资料标识。");
    if (name === "unpin_source") return { result: { removed: this.pins.delete(file.id) } };
    const views = this.available(file);
    const view = String(args.view ?? views[0]);
    if (name === "pin_source") {
      if (
        !["once", "turn", "session"].includes(String(args.scope)) ||
        !["image", "page_image", "frame", "audio"].includes(view) ||
        !views.includes(view)
      )
        throw Error("请指定可用的图片、页图、视频帧或音轨以及有效固定范围。");
      const pin: SourcePin = {
        source_id: file.id,
        scope: args.scope as SourcePin["scope"],
        view: view as SourcePin["view"],
        range: view === "image" && !args.range ? {} : mediaRange(file, view, args.range),
      };
      if (pin.scope === "session" && this.pins.get(file.id)?.scope !== "session" && this.persistent.length >= 8)
        throw Error("请先解除部分固定资料。");
      await this.render(pin, read);
      this.pins.set(file.id, pin);
      return { result: { pin } };
    }
    const path = await this.path(file);
    if (name === "inspect_source" && file.durationSeconds !== undefined)
      return {
        result: { ...this.summary(file), sha256: file.sha256, bytes: file.bytes, has_audio: file.hasAudio },
      };
    if (file.durationSeconds === undefined) {
      if (name !== "read_source" && name !== "inspect_source") throw Error("此资料没有音轨。");
      if (file.bytes > 20 * 1024 * 1024) throw Error("附件超过阅读上限。");
      let candidate_id = this.candidates.get(file.id);
      if (!candidate_id) {
        const candidate = await this.store.candidate(
          { attachment: file.id, title: file.name, found_by: "attachment" },
          await readFile(path),
        );
        candidate_id = candidate.candidate_id;
        this.candidates.set(file.id, candidate_id);
      }
      const { source_id, ...rest } = args;
      const reply = await read(name, { ...rest, candidate_id, provider: "http" }, (media, reference) =>
        attach(media, { ...reference, source_id: file.id }),
      );
      const result = { ...reply.result, version_id: reply.result.source_id, source_id };
      for (const key of ["suggested_read", "next_read"] as const) {
        const next = reply.result[key];
        if (next && typeof next === "object") Object.assign(result, { [key]: { ...next, source_id } });
      }
      return { result };
    }
    const analysis = name === "analyze_source" || name === "transcribe_source";
    const selected = analysis ? "audio" : view;
    if (!views.includes(selected)) throw Error("此媒体不支持指定视图。");
    const range = mediaRange(file, selected === "stems" ? "audio" : selected, args.range);
    const payload = analysis
      ? await measureWindow(path, range, name === "transcribe_source")
      : view === "stems"
        ? await this.stems(path, range)
        : view === "frame"
          ? { image_attached: true }
          : { sample: { id: file.id, ...range } };
    const image = selected === "frame" ? await frameAt(path, range.seconds) : undefined;
    const evidence = await this.store.saveEvidence(
      { source_id: file.id, candidate: { candidate_id: file.id, title: file.name, found_by: "attachment" } },
      { range, view: analysis ? name : view, payload: { ...payload, sha256: file.sha256 } },
    );
    const { evidence_id, source_id } = evidence;
    if (image) attach([{ type: "file", data: image, mediaType: "image/jpeg" }], { evidence_id, source_id });
    return { result: { source_id, evidence_id, range, ...payload } };
  }

  private async stems(path: string, range: Record<string, number>) {
    const { harmonic, percussive } = await splitWindow(path, range);
    return {
      method: "Harmonic/percussive separation, 16 kHz mono. Relative time starts at zero. Leakage possible.",
      harmonic: await this.store.saveStem(harmonic),
      percussive: await this.store.saveStem(percussive),
    };
  }

  private async render(pin: SourcePin, read: Read) {
    const key = JSON.stringify([pin.source_id, pin.view, pin.range]);
    const cached = this.cache.get(key);
    if (cached) return cached;
    const file = this.files.get(pin.source_id);
    if (!file || !this.available(file).includes(pin.view)) throw Error("当前模型或阅读器不支持此视图。");
    let content: Content = [];
    let result: Args;
    if (pin.view === "image" && !pin.range.tile) {
      if (file.bytes > 5 * 1024 * 1024) throw Error("图片过大。");
      const image = await readFile(await this.path(file));
      content = [{ type: "file", data: image, mediaType: file.mediaType }];
      result = { sha256: file.sha256 };
    } else {
      const reply = await this.call(
        "read_source",
        { ...pin },
        (media) => {
          content = media;
        },
        read,
      );
      if (!reply) throw Error("附件不可用。");
      result = reply.result;
    }
    if (this.cache.size >= 8) this.cache.delete(this.cache.keys().next().value!);
    this.cache.set(key, { content, result });
    return { content, result };
  }

  async project(read: Read, encode: (value: string) => string, maxImages: number, pending: ModelMessage[]) {
    this.sent.clear();
    const delivered = new Set<string>();
    const messages: ModelMessage[] = [];
    const status: Args[] = [];
    const add = (message: ModelMessage) => {
      const keys = Array.isArray(message.content)
        ? message.content.flatMap((part) => {
            const bytes = part.type === "image" ? part.image : part.type === "file" ? part.data : null;
            return bytes instanceof Uint8Array ? [digest(Buffer.from(bytes))] : [];
          })
        : [];
      if (keys.length && keys.every((k) => delivered.has(k))) return "duplicate";
      if (messages.length >= maxImages) return "budget";
      keys.forEach((k) => delivered.add(k));
      messages.push(message);
      return "delivered";
    };
    for (const msg of pending)
      if (add(msg) === "budget") status.push({ error: "读取的图片超过上下文预算，请减少固定视图或分步读取。" });
    const priority = { once: 0, turn: 1, session: 2 };
    for (const pin of [...this.pins.values()].sort((a, b) => priority[a.scope] - priority[b.scope])) {
      try {
        const { content, result } = await this.render(pin, read);
        const state =
          pin.view === "audio"
            ? "selector"
            : add({
                role: "user",
                content: [
                  {
                    type: "text",
                    text: encode(
                      JSON.stringify({ humhum_host: "source_image", ...pin, evidence_id: result.evidence_id }),
                    ),
                  },
                  ...(Array.isArray(content) ? content : []),
                ],
              });
        if (state !== "budget") this.sent.add(pin.source_id);
        status.push({ ...pin, state, sample: result.sample });
      } catch (error) {
        status.push({ ...pin, state: "unavailable", error: String(error) });
      }
    }
    if (status.length)
      messages.unshift({
        role: "user",
        content: encode(JSON.stringify({ humhum_host: "source_delivery", status })),
      });
    return messages;
  }

  consumed() {
    for (const [id, pin] of this.pins) if (pin.scope === "once" && this.sent.has(id)) this.pins.delete(id);
  }
}
