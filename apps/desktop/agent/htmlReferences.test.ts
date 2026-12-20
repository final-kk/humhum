import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { readers } from "./references/readers.ts";
import { InvalidPage, ReferenceStore, type Source } from "./references/store.ts";
import { ReferenceTools } from "./references/tools.ts";

const source: Source = {
  url: "https://example.org/articles/intro", source_id: "s_page", sha256: "", bytes: 0,
  format: "html", media_type: "text/html",
  candidate: { candidate_id: "c_page", title: "Fallback", found_by: "direct" },
};

function read(html: string | Buffer, contentType = "text/html") {
  return readers.html.read({ ...source, original_content_type: contentType }, Buffer.from(html), "content", {});
}

test("HTML uses the first article/main in document order, keeping the page heading separate", async () => {
  const page = await read(`<title>Sheet</title><h1>吉他 &amp; <i>Keys</i></h1><nav>Skip</nav>
    <article> A <b>short</b>  乐句<!-- hidden --><script>bad()</script><style>body{}</style>
      <noscript>bad</noscript><template><h1>bad</h1></template><svg><text>bad</text></svg> 🎵</article>
    <main>Second</main>`);
  assert.equal(page.record.payload?.title, "吉他 & Keys");
  assert.equal(page.record.payload?.text, "A short 乐句 🎵");
  const malformed = await read("<title>Title</title><body>Intro <b>unfinished");
  assert.equal(malformed.record.payload?.title, "Title");
  assert.equal(malformed.record.payload?.text, "Intro unfinished");
  assert.equal((await read("<p>Only text")).record.payload?.title, "Fallback");
});

test("HTML decodes UTF-8, GBK declarations, HTTP charset precedence and BOM", async () => {
  const gbk = Buffer.from([0xd6, 0xd0, 0xce, 0xc4]);
  for (const [meta, type] of [
    ["gbk", "text/html"],
    ["UTF-8", 'text/html; charset="GBK"'],
  ]) {
    const bytes = Buffer.concat([Buffer.from(`<meta charset="${meta}"><main>`), gbk, Buffer.from("</main>")]);
    assert.equal((await read(bytes, type)).record.payload?.text, "中文");
  }
  assert.equal((await read("\uFEFF<main>节奏 🎵</main>", "text/html; charset=gbk")).record.payload?.text, "节奏 🎵");
});

test("HTML keeps file order, last duplicate labels and public links outside the main content", async () => {
  const page = await read(`<a href="/info">First</a><main>Piano</main>
    <a href="song.mid"><b>练习</b> 1</a><img src="/cover.png" alt="封面">
    <a href="/info#more">Updated</a><a href="sheet.pdf"></a><a href="#self">same</a>
    <a href="http://127.0.0.1/">local</a><img src="data:,test">
    <template><a href="/hidden">bad</a></template><svg><a href="/bad">bad</a></svg>`);
  assert.deepEqual(page.links, [
    { url: "https://example.org/articles/song.mid", title: "练习 1" },
    { url: "https://example.org/cover.png", title: "封面" },
    { url: "https://example.org/articles/sheet.pdf", title: "sheet.pdf" },
    { url: "https://example.org/info", title: "Updated" },
  ]);
});

test("source validation excludes hidden forms, rejects login and challenge pages and accepts image-only pages", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-html-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = new ReferenceStore(dir);
  const url = source.url!;
  const item = await store.candidate({ url, title: "Example", found_by: "direct" });
  const acquire = (html: string) => store.acquire(item.candidate_id, async () =>
    ({ url, contentType: "text/html", bytes: Buffer.from(html) }));
  for (const [input, code] of [
    ["<main>Members only</main><input type=PASSWORD>", "source_login"],
    ["<title>Just a moment...</title><h1>Score</h1>", "source_challenge"],
    ["<template><img src='/hidden'></template><script>test</script>", "source_empty"],
  ]) {
    await assert.rejects(acquire(input), e => e instanceof InvalidPage && e.code === code);
  }
  await acquire("<template><input type=password></template><main>曲谱</main>");
  await acquire("<img src='/sheet.png'>");
  await assert.rejects(store.acquire(item.candidate_id, async () => ({
    url, contentType: "text/plain", bytes: Buffer.from("<title>登录</title> <input type=password>"),
  })), e => e instanceof InvalidPage && e.code === "source_login");
  const plain = await store.acquire(item.candidate_id, async () => ({
    url, contentType: "text/plain", bytes: Buffer.from("A minor / 节奏"),
  }));
  assert.equal(plain.source.format, "text");
});

test("read_source resumes a cached page with stable link order and evidence across sessions", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "humhum-html-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = new ReferenceStore(dir);
  const url = source.url!;
  const item = await store.candidate({ url, title: "Index", found_by: "direct" });
  const links = Array.from({ length: 12 }, (_, i) => `<a href="/piece/${i}">曲目 ${i}</a>`).join("");
  const bytes = Buffer.from(`<main>正文</main>${links}<a href="music.pdf">谱例</a>`);
  const { source: cached } = await store.acquire(item.candidate_id, async () =>
    ({ url, contentType: "text/html", bytes }));
  const readPage = async (input: unknown) => {
    const tools = new ReferenceTools(dir, { views: new Set(["content"]), searchBackends: [] });
    return (await tools.call("read_source", input, () => {})).result;
  };
  const first = await readPage({ source_id: cached.source_id, view: "content" });
  assert.equal(first.text, "正文");
  assert.ok(Array.isArray(first.candidates));
  assert.equal(first.candidates.length, 12);
  assert.equal(first.candidates[0].title, "谱例");
  assert.equal(first.candidates[0].url, "https://example.org/articles/music.pdf");
  assert.equal(first.candidates[0].parent_source_id, cached.source_id);
  assert.ok(first.next_read);
  const last = await readPage(first.next_read);
  assert.ok(Array.isArray(last.candidates));
  assert.equal(last.candidates.length, 1);
  assert.equal(last.candidates[0].title, "曲目 11");
  assert.equal(last.next_read, undefined);
});

test("deep HTML keeps the reader usable and preserves nested link labels", async () => {
  const nested = "<div>".repeat(12000) + "歌声" + "</div>".repeat(12000);
  const page = await read(`<main><a href="/song">${nested}</a></main>`);
  assert.equal(page.record.payload?.text, "歌声");
  assert.equal(page.links?.[0].title, "歌声");
  assert.equal((await read("<main>Next</main>")).record.payload?.text, "Next");
});
