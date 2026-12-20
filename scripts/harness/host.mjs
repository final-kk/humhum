import { seedPaths } from "./paths.mjs";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { createServer } from "node:net";
import { once } from "node:events";
import { mkdir, mkdtemp } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
export const root = fileURLToPath(new URL("../../", import.meta.url));
export const lab = join(root, "target", "lab");
const bin = (name) =>
  join(
    process.env.HUMHUM_TEST_BIN || join(root, "target", "debug"),
    name + (process.platform === "win32" ? ".exe" : ""),
  );
export async function host({scanFixture, collection = lab, plugins}={}) {
  await mkdir(lab, { recursive: true });
  if (scanFixture && !/^daemon-[a-z0-9]+$/i.test(scanFixture)) throw Error("Invalid scan fixture");
  const config = scanFixture ? join(lab, scanFixture) : await mkdtemp(join(lab, "daemon-"));
  if (!scanFixture) await seedPaths(config, collection, plugins);
  const srv = createServer();
  srv.listen(0, "127.0.0.1");
  await once(srv, "listening");
  const addr = "127.0.0.1:" + srv.address().port;
  await new Promise((resolve) => srv.close(resolve));
  const daemon = spawn(
    bin("humhum-daemon"),
    [
      "--addr",
      addr,
      "--http-addr",
      "none",
      "--headless",
      "--config-dir",
      config,
      "--app-root",
      root,
      "--no-discovery",
      "--profiles-dir",
      join(root, "resources", "profiles"),
      "--parent-stdin",
    ],
    { windowsHide: true, stdio: ["pipe", "ignore", "pipe"] },
  );
  daemon.stdin.write("\x01");
  let err = "";
  daemon.stderr.on("data", (x) => {
    err = (err + x.toString()).slice(-1000);
  });
  await new Promise((resolve, reject) => {
    daemon.once("error", reject);
    daemon.once("exit", () => reject(Error(err)));
    daemon.stderr.on("data", () => {
      if (err.includes("humhum-startup-ready")) resolve();
    });
  });
  const mcp = spawn(bin("humhum-mcp"), ["--addr", addr, "--config-dir", config, "--allow-project-audio"], {
    windowsHide: true,
    stdio: ["pipe", "pipe", "inherit"],
  });
  const queue = new Map();
  const lines = createInterface({ input: mcp.stdout });
  lines.on("line", (line) => {
    const { id, result, error } = JSON.parse(line);
    const req = queue.get(id);
    if (req) error ? req.reject(Error(error.message)) : req.resolve(result);
    queue.delete(id);
  });
  mcp.on("exit", () => {
    for (const req of queue.values()) req.reject(Error("MCP stopped"));
  });
  let serial = 0;
  const rpc = (method, params = {}) =>
    new Promise((resolve, reject) => {
      const id = ++serial;
      queue.set(id, { resolve, reject });
      mcp.stdin.write(JSON.stringify({ jsonrpc: "2.0", method, params, id }) + "\n");
    });
  await rpc("initialize", { protocolVersion: "2025-11-25" });
  const specs = (await rpc("tools/list")).tools;
  const call = async (name, args = {}) => {
    const x = await rpc("tools/call", { name, arguments: args });
    const text = x.content?.[0]?.text;
    if (x.structuredContent) return x.structuredContent;
    try {
      return JSON.parse(text);
    } catch {
      return { error: text ?? "invalid MCP response" };
    }
  };
  const stop = async () => {
    mcp.stdin.end();
    if (mcp.exitCode === null) await once(mcp, "exit");
    daemon.stdin.end();
    if (daemon.exitCode === null) await once(daemon, "exit");
  };
  return { specs, call, stop, config };
}
