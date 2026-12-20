import { existsSync } from "node:fs";
import { join } from "node:path";
import type { chromium as Chromium, Page } from "playwright-core";
import { fetchPublic, publicUrl, type PublicItem } from "./publicWeb.ts";
import { readerResources } from "./runtime.ts";

const MaxBytes = 20 * 1024 * 1024;
const downloadLabel = /download|midi|musicxml|score|pdf|谱|下载|ダウンロード/i;

function findBrowser() {
  const executablePath = [
    process.env.HUMHUM_AGENT_BROWSER,
    process.env.ProgramFiles && join(process.env.ProgramFiles, "Google", "Chrome", "Application", "chrome.exe"),
    process.env["ProgramFiles(x86)"] && join(process.env["ProgramFiles(x86)"], "Microsoft", "Edge", "Application", "msedge.exe"),
    "/usr/bin/chromium",
    "/usr/bin/google-chrome",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ].find((path): path is string => !!path && existsSync(path));
  if (!executablePath) return;
  for (const require of readerResources()) {
    try {
      return { executablePath, chromium: (require("playwright-core") as { chromium: typeof Chromium }).chromium };
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "MODULE_NOT_FOUND") throw error;
    }
  }
}

export function browserAvailable() { return !!findBrowser(); }

function downloadControl(page: Page, label: string) {
  return page.getByRole("link", { name: label, exact: true })
    .or(page.getByRole("button", { name: label, exact: true })).filter({ visible: true });
}

export async function browsePublic(url: string, label?: string, acquire = fetchPublic): Promise<PublicItem> {
  const runtime = findBrowser();
  if (!runtime) throw new Error("此页面需要已安装的 Chrome 或 Edge。");
  if (label && (!downloadLabel.test(label) || label.length > 120)) throw new Error("请选择网页返回的下载标签。");
  const initial = await acquire(url);
  if (!initial.contentType.includes("text/html")) return initial;
  const browser = await runtime.chromium.launch({
    executablePath: runtime.executablePath, headless: true, chromiumSandbox: true,
    args: ["--disable-background-networking", "--disable-quic"],
  });
  try {
    const context = await browser.newContext({ serviceWorkers: "block", acceptDownloads: true });
    await context.routeWebSocket("**/*", socket => socket.close());
    let requests = 0;
    await context.route("**/*", async route => {
      const request = route.request();
      if (++requests > 50 || request.method() !== "GET" || request.resourceType() === "media") {
        return route.abort();
      }
      try {
        const address = publicUrl(request.url()).href;
        const item = address === initial.url ? initial : await acquire(address, 4 * 1024 * 1024);
        await route.fulfill({ status: 200, body: item.bytes, contentType: item.contentType || "application/octet-stream" });
      } catch { await route.abort().catch(() => undefined); }
    });
    const page = await context.newPage();
    await page.goto(initial.url, { waitUntil: "domcontentloaded", timeout: 15_000 });
    await page.waitForLoadState("load", { timeout: 3000 }).catch(() => undefined);
    if (label) {
      const control = downloadControl(page, label);
      if (await control.count() !== 1 || !(await control.isEnabled())) throw new Error("没有唯一可用的下载按钮。");
      const [download] = await Promise.all([
        page.waitForEvent("download", { timeout: 12_000 }), control.click({ timeout: 6000 }),
      ]);
      const stream = await download.createReadStream();
      const chunks: Buffer[] = [];
      let size = 0;
      for await (const data of stream) {
        const chunk = Buffer.from(data);
        size += chunk.byteLength;
        if (size > MaxBytes) throw new Error("浏览器下载超过限制。");
        chunks.push(chunk);
      }
      return { url: initial.url, bytes: Buffer.concat(chunks), contentType: "", name: download.suggestedFilename() };
    }
    const labels = (await page.locator("a[download], button, input[type=submit], input[type=button]").filter({ visible: true })
      .evaluateAll(controls => controls.map(element => element.getAttribute("aria-label") ??
        ((element as HTMLInputElement).value || element.textContent || ""))))
      .map(text => text.trim()).filter(text => text.length <= 120 && downloadLabel.test(text));
    const available = await Promise.all([...new Set(labels)].slice(0, 12).map(async name => {
      const control = downloadControl(page, name);
      return await control.count() === 1 && await control.isEnabled() ? name : undefined;
    }));
    return { url: publicUrl(page.url()).href, bytes: Buffer.from(await page.content()), contentType: "text/html",
      browserActions: available.filter((name): name is string => !!name).slice(0, 8) };
  } finally {
    await browser.close();
  }
}
