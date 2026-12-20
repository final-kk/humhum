import { createHash, randomUUID } from "node:crypto";
import { readFile, writeFile, rename, mkdir, appendFile, lstat, unlink } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";
import { join } from "node:path";
import type { ProjectVersion } from "../../protocol.ts";
export type Row = Record<string, any>;
export type Invoke = (name: string, args: Row) => Promise<any>;
export type Emit = (kind: string, detail?: Row) => void;
export const digest = (s: string | Uint8Array) => createHash("sha256").update(s).digest("hex");
export const bytes = (v: unknown) => Buffer.byteLength(JSON.stringify(v) ?? "null");
export const camel = (s: string) => s.replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());
export const snake = (s: string) => s.replace(/[A-Z]/g, (c) => "_" + c.toLowerCase());
export function transform(x: any, key: (s: string) => string, leaf: (s: string) => string = (s) => s): any {
  if (ArrayBuffer.isView(x)) return x;
  if (Array.isArray(x)) return x.map((v) => transform(v, key, leaf));
  if (x && typeof x === "object")
    return Object.fromEntries(Object.entries(x).map(([k, v]) => [
      key(k), k === "speaker_weights" || k === "speakerWeights" ? v : transform(v, key, leaf)
    ]));
  return typeof x === "string" ? leaf(x) : x;
}

export async function load<T>(path: string, missing: T): Promise<T> {
  try {
    return JSON.parse(await readFile(path, "utf8"));
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return missing;
    throw e;
  }
}
export async function storeFile(path: string, data: unknown, replace = rename) {
  const tmp = path + "." + randomUUID() + ".tmp";
  await writeFile(tmp, JSON.stringify(data), { flag: "wx" });
  // Windows readers can briefly hold the destination without delete sharing.
  // Keep the last successful snapshot intact throughout the retry.
  for (let attempt = 0; ; attempt++) {
    try {
      await replace(tmp, path);
      return;
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (attempt === 6 || !["EPERM", "EBUSY", "EACCES"].includes(code ?? "")) {
        await unlink(tmp).catch(() => {});
        throw error;
      }
      await sleep(15 * 2 ** attempt);
    }
  }
}
export async function directory(path: string) {
  await mkdir(path, { recursive: true });
  if ((await lstat(path)).isSymbolicLink()) throw Error("会话目录不能为链接");
  return path;
}
export const stamp = (v: ProjectVersion) =>
  [v.session_id, v.branch, v.sequence, v.head_commit ?? v.revision].join("/");
export function journal(dir: string) {
  const path = join(dir, "events.jsonl");
  let chain = Promise.resolve();
  return (event: Row) => {
    const line = JSON.stringify({ at: Date.now(), ...event });
    chain = chain.then(() => appendFile(path, line + "\n"));
    return chain;
  };
}
const f = (n: number) => Number(n.toFixed(5));
export function compact(value: any): any {
  if (typeof value === "number") return f(value);
  if (!value || typeof value !== "object") return value;
  if (Array.isArray(value)) {
    if (
      value.length &&
      value.every(
        (n) => n && typeof n.pitch === "number" && "start" in n,
      )
    ) {
      const rows = value.map((n) => {
        const {
          id,
          note_id,
          noteId,
          pitch,
          start,
          duration,
          velocity,
          ...rest
        } = n;
        const row = [
          id ?? note_id ?? noteId ?? null,
          pitch,
          start,
          duration,
          velocity,
        ].map((v) => (typeof v === "number" ? f(v) : v));
        if (Object.keys(rest).length) row.push(compact(rest));
        return row;
      });
      return { columns: "id pitch start duration velocity [extra]", rows };
    }
    return value.map(compact);
  }
  return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, compact(v)]));
}
export function summarize(v: unknown, chars = 3600): any {
  const data = compact(v) ?? null;
  if (JSON.stringify(data).length <= chars) return data;
  if (Array.isArray(data) || data?.rows instanceof Array) {
    const a = Array.isArray(data) ? data : data.rows;
    const rows = [];
    if (a.length === 1 && chars > 600) return [summarize(a[0], chars - 50)];
    for (const x of a) {
      if (JSON.stringify([...rows, x]).length > chars - 180) {
        const left = chars - JSON.stringify(rows).length - 200;
        if (left > 380) rows.push(summarize(x, left));
        break;
      }
      rows.push(x);
    }
    return {
      columns: data.columns,
      count: a.length,
      rows,
      truncated: true,
      hint: "Project only fields you need with map/filter/slice.",
    };
  }
  if (data && typeof data === "object") {
    const fields: Row = {};
    for (const [k, x] of Object.entries(data)) {
      if (JSON.stringify(fields).length > chars - 500) break;
      fields[k] =
        (JSON.stringify(x)?.length ?? 0) > 500
          ? Array.isArray(x)
            ? { count: x.length }
            : typeof x === "object"
              ? { keys: Object.keys(x as object).slice(0, 24) }
              : String(x).slice(0, 320)
          : x;
    }
    return { truncated: true, fields, hint: "Use a narrower projection." };
  }
  return { truncated: true, text: String(data).slice(0, chars - 100) };
}
