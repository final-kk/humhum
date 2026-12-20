import {executionFailure} from "../recovery/outcome.ts";
import { fromHost } from "../../composition/shared/musicContract.ts";
import { storeFile } from "./data.ts";
import { resultView } from "./resultView.ts";
import type { ShortIds } from "./shortIds.ts";
import { randomBytes } from "node:crypto";
import { mkdir, readFile, readdir } from "node:fs/promises";
import { join } from "node:path";
import { estimateTokens } from "../context/tokens.ts";
import { textWindow } from "../../textWindow.ts";

const receiptName = /^(\d{13})-([a-z0-9_]{1,100})-(r_[a-f0-9]{12})(?:-(failed|denied|deferred))?\.json$/;
const receiptIdPattern = /^r_[a-f0-9]{12}$/;
const pageBudget = 1000;
type Fields = Record<string, unknown>;

function fields(value: unknown): Fields {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Fields : {};
}

function failures(value: Fields): Fields[] {
  if (Array.isArray(value.failures)) return value.failures;
  if(executionFailure(value))return [value];
  if (Array.isArray(value.scan_failures)) return value.scan_failures;
  const rows = Array.isArray(value.phrases) ? value.phrases : value.units ?? value.steps;
  if (!Array.isArray(rows)) return [];
  return rows.flatMap((row, index) => {
    const { error } = fields(row);
    return typeof error === "string" ? [{ ...fields(row), index }] : [];
  });
}

export async function archiveReceipt(directory: string, tool: string, value: unknown) {
  const receiptId = "r_" + randomBytes(6).toString("hex");
  value = fromHost(tool,value);
  const result = fields(value);
  const reportedFailures = failures(result);
  const status = result.denied ? "denied" : result.deferred ? "deferred" : executionFailure(result) ? "failed" : "complete";
  const filename = [Date.now(), tool, receiptId, ...(status === "complete" ? [] : [status])].join("-") + ".json";
  if (!receiptName.test(filename)) throw new Error("无法以该工具名保存回执。");
  await mkdir(directory, { recursive: true });
  await storeFile(join(directory,filename), {result:value, failures:reportedFailures});

  return { receiptId, result, reportedFailures };
}

export async function modelToolResult(directory: string, tool: string, value: unknown, budget: number, ids?: ShortIds, input?: unknown) {
  const small = estimateTokens(value) <= budget;
  const { receiptId, result, reportedFailures } = await archiveReceipt(directory, tool, value);

  if (typeof value === "string") {
    const length = Math.max(50, Math.floor((budget - 50) / 1.4));
    return { receipt_id: receiptId, text: small ? value : textWindow(value, 0, length).text,
      ...(!small && { summarized: true, available_paths: ["/result"],total_bytes:Buffer.byteLength(value),next_cursor:textWindow(value,0,length).text.length }) };
  }
  if(tool==="listen"&&typeof result.text==="string"&&!small){
    const part=textWindow(result.text,0,Math.max(50,Math.floor((budget-100)/1.4)));
    return {receipt_id:receiptId,text:part.text,total_bytes:Buffer.byteLength(result.text),
      next_cursor:part.text.length<result.text.length?part.text.length:undefined,
      summarized:true,available_paths:["/result/text","/result/windows"],window_count:Array.isArray(result.windows)?result.windows.length:0};
  }
  if (!small && (tool==="find_sources" || tool==="native_search")) {
    const search=fields(result.result);
    const candidates=[];
    for (const candidate of Array.isArray(search.candidates)?search.candidates:[]) {
      const {candidate_id,title,domain,file,source_id,view,content_error,snippet}=fields(candidate);
      const hit={candidate_id,title,domain,file,source_id,view,content_error,snippet:typeof snippet==="string"?textWindow(snippet,0,140).text:undefined};
      if(candidates.length && estimateTokens([...candidates,hit])>budget-160) break;
      candidates.push(hit);
    }
    return {summarized:true,receipt_id:receiptId,available_paths:["/result/result/candidates"],
      provider:result.provider,backend:result.backend,error:result.error,cached:result.cached,count:search.count,candidates};
  }
  const data = !value || typeof value !== "object" || Array.isArray(value) ? { value } : result;
  const view = ids ? fields(ids.convert(data, false, tool.replace(/^get_/, ""))) : data;
  const requested = fields(input).fields;
  return resultView(tool, view, receiptId, budget, reportedFailures, !small, Array.isArray(requested) ? requested : undefined);
}

async function receipts(directory: string, toolName?: string) {
  let names: string[];
  try { names = await readdir(directory); }
  catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error; else names = []; }
  return names.sort().reverse().flatMap((filename) => {
    const match = receiptName.exec(filename);
    return match && (!toolName || match[2] === toolName)
      ? [{ filename, receipt_id: match[3]!, tool_name: match[2]!, status: match[4] ?? "complete" }]
      : [];
  });
}

function childPath(path: string, key: string) {
  return `${path}/${key.replaceAll("~", "~0").replaceAll("/", "~1")}`;
}

function pageAt(value: unknown, path: string, cursor: number) {
  if (typeof value === "string" && estimateTokens(value) > pageBudget) {
    if (cursor > value.length) return { error_code: "bad_receipt_cursor", error: "请使用回执返回的 next_cursor。" };
    const { text, end } = textWindow(value, cursor, 1200);
    return { text, next_cursor: end < value.length ? end : undefined };
  }
  if (value && typeof value === "object") {
    const entries = Object.entries(value);
    if (cursor > entries.length) return { error_code: "bad_receipt_cursor", error: "请使用回执返回的 next_cursor。" };
    const items: { key: string; path: string; value?: unknown; expandable?: boolean }[] = [];
    let size = 0;
    for (const [key, entry] of entries.slice(cursor, cursor + 20)) {
      const nextPath = childPath(path, key);
      const item = estimateTokens(entry) > pageBudget / 2
        ? { key, path: nextPath, expandable: true }
        : { key, path: nextPath, value: entry };
      const cost = estimateTokens(item);
      if (items.length && size + cost > pageBudget) break;
      items.push(item);
      size += cost;
    }
    const end = cursor + items.length;
    return { items, kind: Array.isArray(value) ? "array" : "object", total: entries.length,
      next_cursor: end < entries.length ? end : undefined };
  }
  return cursor === 0 ? { value } : { error_code: "bad_receipt_cursor", error: "请从该字段的第一页开始。" };
}

// Script-local lookups return data into the isolated VM. Only explicit prints
// are token-budgeted. Use the same session index and ID checks as paged reads.
export async function scriptResult(directory:string,receiptId:string,tool?:string,outcome=false) {
  if(typeof receiptId!=="string" || !receiptIdPattern.test(receiptId)) throw Error("Invalid receipt ID");
  const entry=(await receipts(directory)).find(x=>x.receipt_id===receiptId);
  if(!entry) throw Error("Receipt not found in this session");
  if(tool && (entry.tool_name!==tool || (!outcome && entry.status!=="complete")))throw Error("Expected successful "+tool+" receipt, got "+entry.tool_name+" ("+entry.status+")");
  const {result,failures}=JSON.parse(await readFile(join(directory,entry.filename),"utf8"));
  if (outcome) return {status:entry.status,tool:entry.tool_name,receipt_id:receiptId,result,failures};
  return typeof result==="string"?{text:result,receipt_id:receiptId}:{...result,receipt_id:receiptId};
}

export async function readToolResult(directory: string, input: unknown) {
  const { receipt_id, view, paths, fields: keys, status, tool_name, cursor: position } = fields(input);
  let {path}=fields(input);
  const cursor = position ?? 0;
  if (typeof cursor !== "number" || !Number.isSafeInteger(cursor) || cursor < 0)
    return { error_code: "bad_receipt_cursor", error: "请使用回执返回的 next_cursor。" };

  if (receipt_id == null) {
    if (path != null || paths != null || keys != null || (tool_name != null && (typeof tool_name !== "string" || !/^[a-z0-9_]{1,100}$/.test(tool_name))))
      return { error_code: "bad_receipt_query", error: "列出回执只接受工具名和分页游标。" };
    const entries = (await receipts(directory, typeof tool_name === "string" ? tool_name : undefined)).filter(r => !status || r.status === status);
    const end = cursor + 10;
    return { receipts: entries.slice(cursor, end).map(({ receipt_id, tool_name, status }) => ({ receipt_id, tool_name, status })),
      next_cursor: end < entries.length ? end : undefined };
  }

  if (typeof receipt_id !== "string" || !receiptIdPattern.test(receipt_id) || tool_name != null)
    return { error_code: "bad_receipt_id", error: "请使用当前会话中返回的 receipt_id，或按工具名列出可用回执。" };
  if (path != null && (typeof path !== "string" || path.length > 512 || !path.startsWith("/")))
    return { error_code: "bad_receipt_path", error: "请使用回执中返回的字段路径，或省略 path 查看根目录。" };
  const entry = (await receipts(directory)).find((entry) => entry.receipt_id === receipt_id);
  if (!entry)
    return { error_code: "receipt_not_found", error: "当前会话没有这条回执。省略 receipt_id，并按 tool_name 查找。" };
  let value: unknown;
  try { value = JSON.parse(await readFile(join(directory, entry.filename), "utf8")); }
  catch { return { error_code: "receipt_unavailable", error: "已归档回执无法读取。请重新执行对应的只读查询或查看工具详情。" }; }
  if(view!=null){
    if(path!=null||paths!=null||typeof view!=="string"||!["issues","failures","windows","printed","text"].includes(view))
      return {error_code:"bad_receipt_view",error:"Use one view: issues, failures, windows, printed or text, without a path."};
    const options:Record<string,string[]>={
      failures:["/failures"],issues:["/result/issues","/result/analysis/issues","/result/openListening","/result/failures","/failures"],
      windows:["/result/windows","/result/analysis/windows","/result/verification/recentExcerpts"],
      printed:["/result/printed"],text:["/result/text","/result"]
    };
    path=options[view].find(p=>{
      const match=lookup(value,p);return match.found&&(view!=="text"||typeof match.value==="string");
    });
    if(!path)return {receipt_id,view,items:[],total:0,available:Object.keys(fields(fields(value).result)).slice(0,20)};
  }
  if (paths != null) {
    if (path != null || keys != null || !Array.isArray(paths) || !paths.length ||
        paths.some(p => typeof p !== "string" || p.length > 512 || !p.startsWith("/")))
      return { error_code: "bad_receipt_path", error: "Use paths with JSON pointers, without path or fields." };
    const values = [];
    let size = 0;
    for (const pointer of paths.slice(cursor)) {
      const resolved = lookup(value, pointer);
      const item = !resolved.found ? { path: pointer, missing: true, available: Object.keys(fields(resolved.value)).slice(0, 16) }
        : estimateTokens(resolved.value) > pageBudget / 2 ? { path: pointer, expandable: true } : { path: pointer, value: resolved.value };
      const cost = estimateTokens(item);
      if (values.length && size + cost > pageBudget) break;
      values.push(item);
      size += cost;
    }
    const end = cursor + values.length;
    return { receipt_id, values, next_cursor: end < paths.length ? end : undefined };
  }
  let selected = "";
  if (typeof path === "string") {
    const resolved = lookup(value, path);
    selected = resolved.selected;
    value = resolved.value;
    if (!resolved.found) return { receipt_id, path: selected || undefined, error_code: "receipt_field_not_found",
        error: "回执中没有这个字段。以下是最近的可读字段。",
        hint: path.endsWith("/source") ? "Use get_track with the track id for source details." : undefined,
        items: Object.keys(fields(value)).slice(0, 16).map(key => ({ key, path: childPath(selected,key) })) };
  }
  if (keys != null) {
    if (!Array.isArray(keys) || !keys.length || keys.some(k => typeof k !== "string"))
      return { error_code: "bad_receipt_fields", error: "fields must contain object keys" };
    const select = (item: unknown) => Object.fromEntries(keys.filter(k => Object.hasOwn(fields(item), k)).map(k => [k, fields(item)[k]]));
    const objects = Array.isArray(value) ? value : [value];
    const missing = keys.filter(key => !objects.some(item => Object.hasOwn(fields(item), key)));
    if (missing.length && objects.length) return { receipt_id, error_code: "receipt_field_not_found",
      error: "Unknown fields", missing, available: Object.keys(fields(objects[0])).slice(0, 24) };
    if (Array.isArray(value)) {
      const rows = [];
      let size = estimateTokens(keys);
      for (const item of value.slice(cursor)) {
        const data = select(item);
        const cells = keys.map(k => Object.hasOwn(data, k) ? data[k] : null);
        const cost = estimateTokens(cells);
        if (size + cost > pageBudget) break;
        rows.push(cells);
        size += cost;
      }
      const end = cursor + rows.length;
      if (!rows.length && end < value.length) return { receipt_id, error_code: "projection_too_large", error: "Use fewer fields or select a deeper path." };
      return { receipt_id, columns: keys, rows, total: value.length, next_cursor: end < value.length ? end : undefined };
    }
    value = select(value);
  }
  return { receipt_id, path: selected || undefined, ...pageAt(value, selected, cursor) };
}

function lookup(value: unknown, path: string) {
  let selected = "";
  for (const part of path.slice(1).split("/")) {
    const key = part.replaceAll("~1", "/").replaceAll("~0", "~");
    if (!value || typeof value !== "object" || !Object.hasOwn(value, key))
      return { found: false, selected, value };
    value = (value as Fields)[key];
    selected = childPath(selected, key);
  }
  return { found: true, selected, value };
}
