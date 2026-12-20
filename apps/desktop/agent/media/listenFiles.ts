import { lstat, open, rmdir, unlink } from "node:fs/promises";
import { isAbsolute, join } from "node:path";
import { digest } from "../runtime/receipts/data.ts";
import type { ListenInput, ListeningWindow } from "./listen.ts";

const transferIdPattern = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
const maxWindow = 13_500_000;
const maxTransfer = 96 * 1024 * 1024;

type Transfer = Omit<ListenInput, "samples"> & {
  transferId: string;
  samples: (ListeningWindow & { sha256: string })[];
};

async function checkedDirectory(resultDirectory: string, id: string) {
  const renders = join(resultDirectory, "listen-renders");
  const folder = join(renders, "listen-" + id);
  for (const path of [resultDirectory, renders, folder]) {
    const info = await lstat(path);
    if (!info.isDirectory() || info.isSymbolicLink()) throw Error("听辨目录不能为链接。");
  }
  return folder;
}

async function readWindow(path: string, remaining: number, sha256: string) {
  const info = await lstat(path);
  if (!info.isFile() || info.isSymbolicLink() || info.nlink !== 1 ||
      info.size <= 44 || info.size > Math.min(remaining, maxWindow)) {
    throw Error("听辨文件无效或超出传输预算。");
  }
  const file = await open(path, "r");
  try {
    const actual = await file.stat();
    if (actual.dev !== info.dev || actual.ino !== info.ino || actual.size !== info.size)
      throw Error("听辨文件已变更。");
    const wav = await file.readFile();
    if (wav.length !== info.size || wav.toString("ascii", 0, 4) !== "RIFF" ||
        wav.toString("ascii", 8, 12) !== "WAVE" || digest(wav) !== sha256) {
      throw Error("听辨音频校验失败。");
    }
    return wav;
  } finally {
    await file.close();
  }
}

export async function readListenInput(resultDirectory: string, raw: unknown): Promise<ListenInput> {
  const input = raw as Transfer;
  if (!isAbsolute(resultDirectory) || typeof input?.transferId !== "string" ||
      !transferIdPattern.test(input.transferId) || !Array.isArray(input.samples) || !input.samples.length ||
      typeof input.query !== "string") {
    throw Error("缺少有效的听辨文件引用。");
  }
  const { transferId, ...request } = input;
  try {
    const folder = await checkedDirectory(resultDirectory, transferId);
    // Only the host can choose a transfer ID. Filenames follow array order,
    // since a single user-supplied sample index can span several windows.
    const files = request.samples.map((_, n) => join(folder, n + ".wav"));
    try {
      let remaining = maxTransfer;
      const samples: ListenInput["samples"] = [];
      for (const [n, sample] of request.samples.entries()) {
        if (!sample || !Number.isSafeInteger(sample.index) || "wav" in sample ||
            typeof sample.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(sample.sha256)) {
          throw Error("听辨片段引用无效。");
        }
        const { sha256, ...window } = sample;
        const bytes = await readWindow(files[n], remaining, sha256);
        remaining -= bytes.length;
        samples.push({ ...window, wav: bytes.toString("base64") });
      }
      return { ...request, samples };
    } finally {
      await checkedDirectory(resultDirectory, transferId);
      for (const path of files) {
        await unlink(path).catch((error: NodeJS.ErrnoException) => {
          if (error.code !== "ENOENT") throw error;
        });
      }
      await rmdir(folder);
    }
  } catch (error) {
    const code = (error as NodeJS.ErrnoException)?.code;
    if (code) throw Error("无法读取或清理听辨文件（" + code + "）。");
    throw error;
  }
}
