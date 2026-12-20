import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const base = fileURLToPath(new URL(".", import.meta.url));

test("shared code and individual strategies have no sideways dependencies", () => {
  for (const name of readdirSync(base, { recursive: true, encoding: "utf8" })) {
    if (!/\.[jt]s$/.test(name) || name.endsWith(".test.ts")) continue;
    const file = join(base, name);
    const [area, strategy] = name.split(sep);
    const imports = ts.preProcessFile(readFileSync(file, "utf8"), true, true).importedFiles;
    for (const { fileName } of imports) {
      if (!fileName.startsWith(".")) continue;
      const target = relative(base, resolve(dirname(file), fileName)).split(sep);
      const [module, impl] = target;
      const reason = name + " -> " + target.join("/");
      if (module === "execution" && !(area === "runtime" && strategy === "loop") && area !== "manage.ts")
        assert.ok(area === "execution" && impl === strategy, reason);
      if (module === "composition" && impl !== "shared" && target.length > 2)
        assert.ok(area === "composition" && (impl === strategy || strategy === "registry.ts"), reason);
    }
  }
});
