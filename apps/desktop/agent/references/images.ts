import { readerResources } from "./runtime.ts";

export function loadCanvas() {
  for (const require of readerResources()) {
    try {
      return require("@napi-rs/canvas") as typeof import("@napi-rs/canvas");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "MODULE_NOT_FOUND") throw error;
    }
  }
  throw new Error("本机未安装图像渲染组件。");
}

function jpegSize(bytes: Buffer) {
  for (let at = 2; at + 8 <= bytes.length && bytes[at] === 0xff;) {
    while (bytes[at] === 0xff) at++;
    const marker = bytes[at++]!;
    if (marker === 0xd9 || marker === 0xda || at + 7 > bytes.length) break;
    if (marker === 0x01 || marker >= 0xd0 && marker <= 0xd7) continue;
    const size = bytes.readUInt16BE(at);
    if (size < 2 || at + size > bytes.length) break;
    if ([0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7, 0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf].includes(marker) && size >= 7) {
      return { width: bytes.readUInt16BE(at + 5), height: bytes.readUInt16BE(at + 3) };
    }
    at += size;
  }
}

export function imageDimensions(bytes: Buffer, mime: string) {
  let size: { width: number; height: number } | undefined;
  if (mime === "image/png" && bytes.length >= 24) {
    size = { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
  } else if (mime === "image/jpeg") {
    size = jpegSize(bytes);
  } else if (mime === "image/webp" && bytes.length >= 30) {
    const chunk = bytes.toString("ascii", 12, 16);
    if (chunk === "VP8X") size = { width: 1 + bytes.readUIntLE(24, 3), height: 1 + bytes.readUIntLE(27, 3) };
    if (chunk === "VP8L" && bytes[20] === 0x2f) {
      const bits = bytes.readUInt32LE(21);
      size = { width: (bits & 0x3fff) + 1, height: (bits >>> 14 & 0x3fff) + 1 };
    }
    if (chunk === "VP8" || chunk === "VP8 ") {
      size = { width: bytes.readUInt16LE(26) & 0x3fff, height: bytes.readUInt16LE(28) & 0x3fff };
    }
  }
  if (!size?.width || !size.height || size.width * size.height > 60_000_000) throw new Error("无法识别图片尺寸或图片像素超出限制。");
  return size;
}

export function imageTiles({ width, height }: { width: number; height: number }) {
  const vertical = height >= width;
  const longest = vertical ? height : width;
  const shortest = vertical ? width : height;
  const size = Math.min(longest, Math.max(1, Math.floor(shortest * 1.85)));
  const overlap = longest > size ? Math.max(1, Math.floor(shortest * 0.07)) : 0;
  const steps = Math.max(1, size - overlap);
  const count = Math.ceil(Math.max(0, longest - size) / steps) + 1;
  if (count > 256) throw new Error("图片纵横比超出分页限制。");
  return Array.from({ length: count }, (_, i) => {
    const from = Math.min(i * steps, longest - size);
    return vertical ? { x: 0, y: from, width, height: size } : { x: from, y: 0, width: size, height };
  });
}
