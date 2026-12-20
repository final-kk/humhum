import { readHtml } from "./html.ts";
import { createHash, randomUUID } from "node:crypto";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fetchPublic, publicUrl, type PublicItem } from "./publicWeb.ts";

export const digest = (value: string | Buffer) => createHash("sha256").update(value).digest("hex");
function referenceId(prefix: string, value: string) { return prefix + "_" + digest(value).slice(0, 24); }
export type Format = "html" | "text" | "pdf" | "image" | "midi" | "musicxml" | "mxl";

export interface Candidate {
  candidate_id: string;
  url?: string;
  attachment?: string;
  title: string;
  found_by: string;
  parent_source_id?: string;
  snippet?:string;
  retrieved_at?:string;
  query?:string;
}

export interface Source {
  source_id: string;
  candidate: Candidate;
  url?: string;
  format: Format;
  media_type: string;
  original_content_type?: string;
  sha256: string;
  bytes: number;
  browser_actions?: string[];
  reading_method?: PublicItem["readingMethod"];
  provider?:string;
  retrieved_at?:string;
}

export interface ReferenceNote {
  pitch: number;
  start_beat: number;
  duration_beats: number;
  velocity: number;
  reference_id?: number;
  articulation?: "legato" | "hammer_on" | "pull_off" | "slide";
  performance?: { string?: number; fret?: number; transition_from?: number };
}
export interface Evidence {
  evidence_id: string;
  source_id: string;
  url?: string;
  source_title: string;
  view: string;
  range: Record<string, number>;
  notes?: ReferenceNote[];
  duration_beats?: number;
  next_range?: Record<string, number>;
  payload?: Record<string, unknown>;
}

function recognized(item: PublicItem) {
  const { bytes, contentType } = item;
  const header = bytes.subarray(0, 16).toString("latin1");
  const prefix = bytes.subarray(0, 4096).toString();
  if (item.readingMethod) return { format:"text", media_type:"text/plain" } as const;
  if (header.startsWith("MThd")) return { format: "midi", media_type: "audio/midi" } as const;
  if (header.startsWith("%PDF-")) return { format: "pdf", media_type: "application/pdf" } as const;
  if (header.startsWith("\x89PNG\r\n\x1a\n")) return { format: "image", media_type: "image/png" } as const;
  if (header.startsWith("\xff\xd8\xff")) return { format: "image", media_type: "image/jpeg" } as const;
  if (header.startsWith("RIFF") && header.slice(8, 12) === "WEBP") return { format: "image", media_type: "image/webp" } as const;
  if (/<score-(partwise|timewise)\b/.test(prefix)) return { format: "musicxml", media_type: "application/vnd.recordare.musicxml+xml" } as const;
  if (header.startsWith("PK\x03\x04") && (/\.mxl$/i.test(item.name ?? new URL(item.url).pathname) || contentType.includes("recordare.musicxml"))) {
    return { format: "mxl", media_type: "application/vnd.recordare.musicxml" } as const;
  }
  if (/<(?:!doctype html|html|head|body)\b/i.test(prefix) || contentType.startsWith("text/html") && !prefix.includes("\u0000")) {
    return { format: "html", media_type: "text/html" } as const;
  }
  if (contentType.startsWith("text/plain") && !prefix.includes("\u0000")) return { format: "text", media_type: "text/plain" } as const;
  throw new Error("该原件格式暂未支持。");
}

function pathFor(directory: string, id: string, namespace: string) {
  const format = namespace === "blobs" ? /^[a-f0-9]{64}$/ : namespace === "sources" ? /^s_[a-f0-9]{24}$/
    : namespace === "evidence" ? /^e_[a-f0-9]{24}$/ : /^c_[a-f0-9]{24}$/;
  if (!format.test(id)) throw new Error("资料 ID 无效，请复制工具回执里的 ID。");
  return join(directory, namespace, id);
}

async function write(path: string, data: string | Buffer) {
  const temporary = path + "." + randomUUID() + ".tmp";
  try {
    await writeFile(temporary, data, { flag: "wx" });
    await rename(temporary, path);
  } finally {
    await rm(temporary, { force: true });
  }
}

export class InvalidPage extends Error {
  readonly code: string;
  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

function checkReadable(source: Source, bytes: Buffer) {
  if (source.candidate.attachment || !["html", "text"].includes(source.format)) return;
  const plain = source.format === "text" ? bytes.toString("utf8") : "";
  const page = source.format === "html" || /<(?:html|body|title)\b/i.test(plain.slice(0, 1024))
    ? readHtml(bytes, source.original_content_type) : undefined;
  const text = page?.text ?? plain.replace(/\s+/g, " ").trim();
  const lead = ((page?.title ?? "") + " " + text).trim().slice(0, 420);
  if (
    text.length < 3000 &&
    /^(?:#*\s*)?(?:client challenge\b|just a moment(?:\.{3}|…)|access denied\b|verify (?:that )?you are human|安全验证|人机验证)|a required part of this site couldn.t load|enable javascript and cookies to continue|checking (?:your browser|if the site connection is secure)/i.test(
      lead,
    )
  )
    throw new InvalidPage("source_challenge", "页面返回了访问验证，未取得正文。请改用其他来源或抓取服务。");
  if (
    text.length < 1600 &&
    (page?.password ||
      /^(?:sign in|log in|login|登录|请先登录)(?:\s|$|[|·-])/i.test(lead) ||
      /(?:sign|log) in to (?:continue|read)|登录后(?:阅读|查看)/i.test(lead))
  )
    throw new InvalidPage("source_login", "页面要求登录，未取得可核验正文。");
  if (!page?.links.length && !/[\p{L}\p{N}]/u.test(text))
    throw new InvalidPage("source_empty", "页面没有可读取的正文或资料链接。");
}
export class ReferenceStore {
  private directory: string;
  private pending = new Map<string,Promise<void>>();

  constructor(directory: string) {
    this.directory = directory;
  }

  private async persist(namespace: string, id: string, bytes: Buffer | string) {
    const path=pathFor(this.directory,id,namespace);
    // Concurrent readers can produce the same immutable blob or evidence range.
    const existing=this.pending.get(path);
    if(existing) return existing;
    const job=mkdir(join(this.directory,namespace),{recursive:true}).then(()=>write(path,bytes));
    this.pending.set(path,job);
    try {await job;} finally {this.pending.delete(path);}
  }

  private async json<T>(namespace: string, id: string): Promise<T> {
    try {
      return JSON.parse(await readFile(pathFor(this.directory, id, namespace), "utf8")) as T;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") throw new Error("当前会话没有这份资料。");
      throw error;
    }
  }

  async candidate(input: Omit<Candidate, "candidate_id">, data?: Buffer): Promise<Candidate> {
    const url = input.url ? publicUrl(input.url).href : undefined;
    const id = referenceId("c", JSON.stringify([url, input.attachment, input.parent_source_id, input.found_by, input.query]));
    const candidate = { ...input, url, candidate_id: id };
    if (data) await this.persist("attachments", id, data);
    await this.persist("candidates", id, JSON.stringify(candidate));
    return candidate;
  }

  async acquire(candidateId: string, fetcher: (url: string) => Promise<PublicItem> = fetchPublic) {
    const candidate = await this.json<Candidate>("candidates", candidateId);
    const attached = candidate.attachment
      ? await readFile(pathFor(this.directory, candidateId, "attachments")).catch(() => {
        throw new Error("请重新添加附件。");
      }) : undefined;
    if (!attached && !candidate.url) throw new Error("资料候选没有地址。");
    const item: PublicItem = attached ? {
      url: "https://attachment.invalid/", bytes: Buffer.from(attached), contentType: "", name: candidate.title,
    } : await fetcher(candidate.url!);
    const kind = recognized(item);
    const sha256 = digest(item.bytes);
    const id = referenceId("s", JSON.stringify([candidateId, item.url, sha256, item.readingMethod,item.provider]));
    const source: Source = {
      ...kind, candidate, retrieved_at:new Date().toISOString(), provider:item.provider, source_id: id, sha256, url: attached ? undefined : item.url, bytes: item.bytes.length,
      ...(item.contentType && { original_content_type: item.contentType }),
      ...(item.browserActions?.length && { browser_actions: item.browserActions }),
      ...(item.readingMethod && { reading_method: item.readingMethod }),
    };
    checkReadable(source,item.bytes);
    await this.persist("blobs", sha256, item.bytes);
    await this.persist("sources", id, JSON.stringify(source));
    return { source, bytes: item.bytes };
  }

  async open(id: string) {
    const source = await this.json<Source>("sources", id);
    const bytes=await readFile(pathFor(this.directory, source.sha256, "blobs"));
    checkReadable(source,bytes);
    return {source,bytes};
  }

  async readEvidence(id:string){
    const evidence=await this.json<Evidence>("evidence",id);
    if (evidence.source_id.startsWith("s_")) await this.open(evidence.source_id);
    return evidence;
  }

  async saveStem(wav:Buffer) {
    const hash = digest(wav);
    const id = [hash.slice(0,8),hash.slice(8,12),hash.slice(12,16),hash.slice(16,20),hash.slice(20,32)].join("-");
    const directory = join(this.directory,"stems");
    await mkdir(directory,{recursive:true});
    await write(join(directory,id+".wav"),wav);
    return {id};
  }

  async saveEvidence(source: Pick<Source, "source_id" | "candidate" | "url">, value: Omit<Evidence, "evidence_id" | "source_id" | "url" | "source_title">) {
    const evidence: Evidence = {
      ...value, evidence_id: referenceId("e", JSON.stringify([1, source.source_id, value.view, value.range])),
      source_id: source.source_id, url: source.url, source_title: source.candidate.title,
    };
    await this.persist("evidence", evidence.evidence_id, JSON.stringify(evidence));
    return evidence;
  }
}
