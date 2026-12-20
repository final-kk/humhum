// Check the Git index, so ignored local copies can never satisfy a documentation link.
import { execFileSync } from "node:child_process";
import { posix as path } from "node:path";
import { fileURLToPath } from "node:url";

const cwd = fileURLToPath(new URL("../../", import.meta.url));
function git(args, input) {
  return execFileSync("git", args, { cwd, input, maxBuffer: 128 * 1024 * 1024 });
}

const entries = git(["ls-files", "--stage", "-z"]).toString().split("\0").filter(Boolean).map(line => {
  const [meta, ...name] = line.split("\t");
  const [mode, id, stage] = meta.split(" ");
  if (stage !== "0" || !/^100(644|755)$/.test(mode)) throw Error("Unresolved or linked entry " + name);
  return { id, name: name.join("\t") };
});
if (!entries.length) throw Error("Stage the public files before checking them.");
const paths = new Set(entries.map(item => item.name));
for (const file of entries) {
  for (let dir = path.dirname(file.name); dir !== "."; dir = path.dirname(dir)) paths.add(dir);
}
const errors = [];
const forbidden = /(^|\/)(\.temp|\.local|\.design|\.improve|\.ruff_cache|\.vst3-test-vault|node_modules|target|local-release|\.idea|\.vscode)(\/|$)|^workers\/[^/]+\/build\/|^apps\/desktop\/(dist|src-tauri\/gen)\/|^(projects|data|experiments)\/|(^|\/)(\.env(\..*)?|\.npmrc|portable\.flag)$|\.(exe|dll|pdb|vst3|log|humhum|humlab|key|pem|pfx|p12|wav|zip|msi)$/i;
const rules = [
  ["local user directory", /(?:\b[a-z]:[\\/]+(?:users|documents and settings)[\\/]+|\/(?:Users|home)\/)[\w.-]+[\\/]/i],
  ["credential in a URL", /https?:\/\/[^\s/:@]+:[^/\s@]+@/i],
  ["possible private key", /-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----/],
  ["possible access token", /\b(?:gh[pors]_|github_pat_|sk-(?:proj-)?)[A-Za-z0-9_-]{25,}/],
];
const bytes = git(["cat-file", "--batch"], entries.map(e => e.id + "\n").join(""));
let offset = 0;
for (const { name, id } of entries) {
  const end = bytes.indexOf(10, offset);
  const [found, type, length] = bytes.toString("ascii", offset, end).split(" ");
  if (found !== id || type !== "blob") throw Error("Cannot read " + name);
  const data = bytes.subarray(end + 1, end + 1 + Number(length));
  offset = end + 2 + data.length;
  if (forbidden.test(name) && path.basename(name) !== ".env.example") errors.push(name + " (local artifact)");
  if (data.includes(0)) continue;
  const source = data.toString("utf8");
  // These literal dummy credentials exercise URL rejection in the proxy and reference tests.
  const checked = source.replace(/https?:\/\/user:(?:password@example\.com\/|pass@host")/g, "");
  for (const [what, re] of rules) if (re.test(checked)) errors.push(name + " (" + what + ")");
  if (!/\.md(\.in)?$/i.test(name)) continue;
  for (const [, href] of source.matchAll(/\]\(([^)\s]+)\)/g)) {
    if (/^(?:https?:|mailto:|#)/i.test(href)) continue;
    const relative = decodeURIComponent(href.split("#")[0]);
    const target = path.normalize(path.join(path.dirname(name), relative)).replace(/\/$/, "");
    if (!paths.has(target)) errors.push(name + " (missing link " + target + ")");
  }
}
if (errors.length) {
  console.error(errors.join("\n"));
  process.exitCode = 1;
} else console.log("Public tree checks passed for " + entries.length + " staged files.");
