import { createHash } from "node:crypto";
import type { ToolSpec } from "../../protocol.ts";
export function cacheKey(system: string, tools: ToolSpec[]) {
  const hash = createHash("sha256").update(system).update(JSON.stringify(tools)).digest("hex");
  return `humhum-${hash.slice(0, 32)}`;
}

export function estimateTokens(value: unknown) {
  const serialized =
    JSON.stringify(value, (_key, part) =>
      (part?.type === "image" && part.image instanceof Uint8Array) || (part?.type === "file" && part.data instanceof Uint8Array)
        ? { type: "image", estimated: " ".repeat(12_288) }
        : part,
    ) ?? "";
  const nonAscii = serialized.match(/[^\x00-\x7f]/g)?.length ?? 0;
  return Math.ceil((serialized.length - nonAscii) / 3 + nonAscii * 1.3);
}
