import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const app = fileURLToPath(new URL("../../apps/desktop/", import.meta.url));
const { packages } = JSON.parse(readFileSync(join(app, "package-lock.json"), "utf8"));
const notices = ["Desktop npm packages and Node.js " + process.version];
const runtime = join(dirname(process.execPath), "LICENSE");
if (existsSync(runtime)) notices.push(readFileSync(runtime, "utf8"));
else notices.push("Node.js license https://github.com/nodejs/node/blob/" + process.version + "/LICENSE");

for (const [key, pkg] of Object.entries(packages)) {
  if (!key || (pkg.dev && key !== "node_modules/typescript")) continue;
  const dir = resolve(app, key);
  if (!dir.startsWith(join(app, "node_modules") + sep)) throw new Error("Unexpected package directory " + key);
  if (!existsSync(dir)) continue;
  notices.push("=".repeat(72), key.split("node_modules/").pop() + "@" + pkg.version, pkg.license ?? "See upstream notice");
  for (const file of readdirSync(dir, { withFileTypes: true })) {
    if (file.isFile() && /^(licen[cs]e|notice|thirdpartynotices)([.-].*)?$/i.test(file.name)) {
      notices.push(readFileSync(join(dir, file.name), "utf8"));
    }
  }
}
writeFileSync(process.argv[2], notices.join("\n") + "\n");
