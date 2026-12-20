import { lookup } from "node:dns";
import { isIP } from "node:net";
import { Agent, ProxyAgent, fetch } from "undici";
import { lookup as resolve } from "node:dns/promises";
import type { Network } from "../protocol.ts";
import { matchesHost } from "../providers/transport.ts";

const MaxBytes = 20 * 1024 * 1024;

export function isPublicAddress(address: string) {
  const version = isIP(address);
  if (version === 6) return /^[23]/i.test(address) && !/^2001:(?:0|db8):/i.test(address);
  if (version !== 4) return false;
  const [a, b, c] = address.split(".").map(Number);
  return (
    a !== undefined &&
    b !== undefined &&
    c !== undefined &&
    a > 0 &&
    a < 224 &&
    a !== 10 &&
    a !== 127 &&
    !(a === 100 && b >= 64 && b < 128) &&
    !(a === 169 && b === 254) &&
    !(a === 172 && b >= 16 && b < 32) &&
    !(a === 192 && (b === 168 || b === 0 || (b === 88 && c === 99))) &&
    !(a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100))) &&
    !(a === 203 && b === 0 && c === 113)
  );
}

export function publicUrl(input: string) {
  const url = new URL(input);
  const host = url.hostname.replace(/^\[|\]$/g, "").replace(/\.$/, "");
  if (
    !["https:", "http:"].includes(url.protocol) ||
    url.username ||
    url.password ||
    url.port ||
    (!host.includes(".") && isIP(host) !== 6) ||
    host.endsWith(".local") ||
    host.endsWith(".localhost") ||
    (isIP(host) !== 0 && !isPublicAddress(host))
  ) {
    throw new Error("仅支持公网资料链接。");
  }
  url.hash = "";
  return url;
}

const dispatcher = new Agent({
  connect: {
    lookup(hostname, options, callback) {
      lookup(hostname, { ...options, all: true }, (error, addresses) => {
        if (error || !addresses.length || addresses.some(({ address }) => !isPublicAddress(address))) {
          callback(error ?? Object.assign(new Error("资料地址未解析到公网。"), { code: "ENOTFOUND" }), "", 0);
        } else if (options.all) {
          callback(null, addresses);
        } else {
          const first = addresses[0]!;
          callback(null, first.address, first.family);
        }
      });
    },
  },
});

export interface PublicItem {
  url: string;
  bytes: Buffer;
  contentType: string;
  name?: string;
  browserActions?: string[];
  provider?: string;
  readingMethod?: "url_context" | "fetch" | "search";
}

export function publicProxy(url: URL, network?: Network) {
  if (!network || network.proxyMode === "direct") return;
  const system = network.proxyMode === "system";
  const bypass = network.noProxy + " " + (system ? (process.env.no_proxy ?? process.env.NO_PROXY ?? "") : "");
  if (
    bypass
      .split(/[\s,;]+/)
      .filter(Boolean)
      .some((entry) => matchesHost(url.hostname, entry))
  )
    return;
  if (!system) return network.proxyUrl;
  const http = process.env.http_proxy ?? process.env.HTTP_PROXY;
  return url.protocol === "https:" ? (process.env.https_proxy ?? process.env.HTTPS_PROXY ?? http) : http;
}

export async function fetchPublic(input: string, limit = MaxBytes, network?: Network): Promise<PublicItem> {
  let url = publicUrl(input);
  const signal = AbortSignal.timeout(25_000);
  for (let hop = 0; hop <= 5; hop++) {
    const proxy = publicProxy(url, network);
    let tunnel: ProxyAgent | undefined;
    const target = new URL(url);
    if (proxy) {
      // Pin the CONNECT destination, preserving the original Host and certificate identity.
      const hostname = url.hostname.replace(/^\[|\]$/g, "");
      const addresses = await resolve(hostname, { all: true });
      if (!addresses.length || addresses.some(({ address }) => !isPublicAddress(address)))
        throw new Error("资料地址未解析到公网。");
      const ip = addresses.find((a) => a.family === 4) ?? addresses[0];
      target.hostname = ip.family === 6 ? "[" + ip.address + "]" : ip.address;
      tunnel = new ProxyAgent({ uri: proxy, proxyTunnel: true, requestTls: { servername: hostname } });
    }
    try {
      const pinned = tunnel?.compose((next) => (opts, handler) => {
        const headers = Array.isArray(opts.headers)
          ? [...opts.headers, "host", url.host]
          : { ...opts.headers, host: url.host };
        return next({ ...opts, origin: target.origin, headers }, handler);
      });
      const response = await fetch(url, { dispatcher: pinned ?? dispatcher, redirect: "manual", signal });
      const location = response.headers.get("location");
      if (response.status >= 300 && response.status < 400 && location) {
        await response.body?.cancel();
        url = publicUrl(new URL(location, url).href);
        continue;
      }
      if (!response.ok || !response.body || Number(response.headers.get("content-length")) > limit) {
        await response.body?.cancel();
        throw new Error(!response.ok ? `资料网页返回 HTTP ${response.status}。` : "资料超过下载限制或没有内容。");
      }
      const chunks: Uint8Array[] = [];
      let total = 0;
      for await (const chunk of response.body) {
        total += chunk.byteLength;
        if (total > limit) throw new Error("资料超过下载限制。");
        chunks.push(chunk);
      }
      const name = response.headers.get("content-disposition")?.match(/(?:^|;\s*)filename=(?:"([^"]+)"|([^;]+))/i);
      return {
        url: url.href,
        bytes: Buffer.concat(chunks),
        contentType: response.headers.get("content-type") ?? "",
        ...(name && { name: (name[1] ?? name[2])?.trim().slice(0, 200) }),
      };
    } finally {
      if (tunnel) await tunnel.destroy();
    }
  }
  throw new Error("资料链接重定向过多。");
}
