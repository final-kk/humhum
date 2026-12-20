import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";

test("WebUI business state must go through the host", () => {
  const root = fileURLToPath(new URL("../",import.meta.url));
  for (const file of readdirSync(root, { recursive:true, encoding:"utf8" })) {
    if (!/\.[jt]sx?$/.test(file) || file.endsWith(".test.ts")) continue;
    const text = readFileSync(join(root,file),"utf8");
    assert.doesNotMatch(text, /\b(?:localStorage|sessionStorage|indexedDB|cookieStore|openDatabase)\b|\bdocument\s*\.\s*cookie\b|\bnavigator\s*\.\s*storage\b/,file);
  }
});
