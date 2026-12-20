import { join } from "node:path";
import type { ModelMessage } from "ai";
import { directory, load, storeFile } from "./data.ts";

const token = /\b(?:[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}|[\da-f]{64}|[cse]_[\da-f]{24}|r_[\da-f]{12})\b/gi;
const literal = new Set(["name","title","lyrics","lyric","text","description","query","summary","code","label","plugin_path","path","url","prompt","wait","humhum_approval","inputSchema","schema"]);
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const identifier = /(?:^|_)ids?$|^(hash|head_commit|commit_hash|retry_batch|target|source_track|destination_track|target_bus|transition_from|continue_from)$/;
const prefixes: Record<string, string> = {
  track: "t", clip: "c", note: "n", phrase: "p", audio: "a", stem: "a", section: "s", instrument: "i",
};

// Only the model projection uses short IDs. Persist the dictionary before returning
// a step to the model, so a restarted sidecar can resolve the same chat history.
export class ShortIds {
  private byId = new Map<string, string>();
  private byCode = new Map<string, string>();
  private directory = "";
  private saved = 0;
  static async open(directory: string) {
    const ids = new ShortIds();
    ids.directory = directory;
    const rows = await load<string[]>(join(directory, "tool-ids.json"), []);
    if (!Array.isArray(rows)) throw new Error("会话短引用表无效");
    for (const row of rows) {
      const id = row.slice(1);
      if (!/^[tcnpasiu]$/.test(row[0]) || id.match(token)?.[0] !== id || ids.byId.has(id)) throw new Error("会话短引用无效");
      ids.register(id, row[0]);
    }
    ids.saved = rows.length;
    return ids;
  }
  private register(id: string, prefix: string) {
    let code = this.byId.get(id);
    if (!code) {
      code = "@" + prefix + (this.byId.size + 1);
      this.byId.set(id, code);
      this.byCode.set(code, id);
    }
    return code;
  }
  async save() {
    if (this.saved === this.byId.size) return;
    const rows = Array.from(this.byId, ([id, code]) => code[1] + id);
    await directory(this.directory);
    await storeFile(join(this.directory,"tool-ids.json"),rows);
    this.saved = rows.length;
  }
  encode = (s: string) => s.replace(token, id => this.register(id, "u"));
  decode = (s: string) => s.replace(/@[tcnpasiu]\d+\b/g, key => this.byCode.get(key) ?? key);
  private map(value: any, expand: boolean, field = ""): any {
    if (ArrayBuffer.isView(value)) return value;
    if (Array.isArray(value)) return value.map(v => this.map(v, expand, field));
    const fn = expand ? this.decode : this.encode;
    if (value && typeof value === "object")
      return Object.fromEntries(Object.entries(value).map(([k,v]) => [fn(k), this.map(v, expand, k)]));
    if (typeof value !== "string" || literal.has(field)) return value;
    return expand ? this.byCode.get(value) ?? value : value.match(token)?.[0] === value ? this.encode(value) : value;
  }
  short = (v: any) => this.map(this.convert(v, false), false);
  full = (v: any) => this.map(v, true);
  // Provider call IDs and signatures must round-trip unchanged.
  messages = (messages: ModelMessage[]): ModelMessage[] =>
    messages.map((m) => {
      if (m.role === "user" && typeof m.content === "string" && m.content.startsWith('{"humhum_host":'))
        return { ...m, content: this.encode(m.content) };
      if (m.role === "tool")
        return {
          ...m,
          content: m.content.map((p) =>
            p.type === "tool-result" ? { ...p, output: this.short(p.output) } : p,
          ),
        };
      return m;
    });
  page(value: unknown) {
    const page = this.convert(value, false) as Record<string, unknown>;
    if (Array.isArray(page.columns) && Array.isArray(page.rows)) {
      const columns = page.columns;
      page.rows = page.rows.map(cells => Array.isArray(cells)
        ? cells.map((cell, i) => this.convert(cell, false, "", columns[i])) : cells);
    }
    for (const entries of [page.items, page.values]) {
      if (Array.isArray(entries)) for (const item of entries) {
        if (typeof item.path !== "string" || !("value" in item) || item.path.includes("/wait/")) continue;
        item.value = this.convert(item.value, false, "", item.path.split("/").at(-1));
      }
    }
    if (Array.isArray(page.items) && (page.kind === "object" || page.kind === "array")) {
      // JSON pointer paths remain available for large child objects. Inline
      // scalars share the parent's path and need no repeated pointer prefix.
      const { items, ...rest } = page;
      const expandable = items.filter(item => item.expandable).map(item => item.path);
      const data = Object.fromEntries(items.filter(item => "value" in item).map(item => [item.key, item.value]));
      const compact = { ...rest, data, ...(expandable.length > 0 && { expandable }) };
      if (JSON.stringify(compact).length < JSON.stringify(page).length) return compact;
    }
    return page;
  }

  convert(value: unknown, expand: boolean, parent = "", key = ""): unknown {
    if (["wait","humhum_approval","inputSchema","schema"].includes(key)) return value;
    if (typeof value === "string" && (identifier.test(key) || (key==="tracks" && expand && /^@t\d+$/.test(value)))) {
      if (expand) return this.byCode.get(value) ?? value;
      if (uuid.test(value) || ["hash","head_commit","commit_hash","phrase_id"].includes(key) && /^[a-f0-9]{64}$/.test(value)) {
        const kind = key === "id" ? (parent === "audio_render" ? "audio" : parent) : key.split("_").at(-2);
        return this.register(value, prefixes[(kind ?? "").replace(/s$/, "")] ?? "u");
      }
    }
    if (Array.isArray(value)) return value.map(item => this.convert(item, expand, parent, key));
    if (!value || typeof value !== "object") return value;
    return Object.fromEntries(Object.entries(value).map(([field, item]) =>
      [field, this.convert(item, expand, key || parent, key.endsWith("_ids") && typeof item === "string" ? key : field)]));
  }
}
