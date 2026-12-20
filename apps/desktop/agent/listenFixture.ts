import { createHash, randomUUID } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import type { ListenInput } from "./media/listen.ts";

export async function listenFixture(resultDirectory: string, input: ListenInput) {
  const transferId = randomUUID();
  const folder = join(resultDirectory, "listen-renders", "listen-" + transferId);
  await mkdir(folder, { recursive: true });
  const samples = [];
  for (const [n, { wav, ...window }] of input.samples.entries()) {
    const bytes = Buffer.from(wav, "base64");
    await writeFile(join(folder, n + ".wav"), bytes, { flag: "wx" });
    samples.push({ ...window, sha256: createHash("sha256").update(bytes).digest("hex") });
  }
  return { ...input, transferId, samples };
}
