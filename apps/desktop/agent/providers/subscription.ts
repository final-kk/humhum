import { createHash, createPublicKey, randomBytes, randomUUID, verify } from "node:crypto";
import { createServer } from "node:http";
import { mkdir, open, readFile, rename, rm, link } from "node:fs/promises";
import { join } from "node:path";
import { spawn } from "node:child_process";
import { setTimeout as wait } from "node:timers/promises";
import { endpoints } from "../modelCatalog.ts";
import { registerSecret } from "../runtime/recovery/modelRequests.ts";

type SigningKey = JsonWebKey & { kid?: string };
const issuer = "https://auth.openai.com";
const direct = "chatgpt.tokens.use.direct";
const dynamic = "dynamic_agent_client";
const opaque = () => randomBytes(32).toString("base64url");
interface Discovery { issuer: string; authorization_endpoint: string; token_endpoint: string; jwks_uri: string; revocation_endpoint?: string }
interface Registration { host: string; client?: string; subject?: string }
interface Session { token: string; refresh: string; expires: number; scopes: string[]; subject: string; client: string }
interface Tokens { access_token: string; refresh_token?: string; expires_in: number; scope?: string; id_token?: string }
type Fetch = typeof fetch;

async function read<T>(file: string): Promise<T | undefined> {
  try { return JSON.parse(await readFile(file, "utf8")); }
  catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return;
    throw new Error("订阅授权文件无法读取。");
  }
}
async function write(file: string, value: unknown) {
  const tmp = file + "." + randomUUID();
  try {
    const handle = await open(tmp, "wx", 0o600);
    try { await handle.writeFile(JSON.stringify(value)); await handle.sync(); } finally { await handle.close(); }
    await rename(tmp, file);
  } finally { await rm(tmp, { force: true }); }
}

// Locks are shared by independent Agent processes. A live login must never lose its lock to a timeout.
export async function exclusive<T>(directory: string, task: () => Promise<T>): Promise<T> {
  await mkdir(directory, { recursive: true, mode: 0o700 });
  const lock = join(directory, "active.lock");
  const own = join(directory, randomUUID() + ".lock");
  await write(own, { pid: process.pid });
  try {
    const deadline = Date.now() + 310_000;
    for (;;) {
      try { await link(own, lock); break; }
      catch (e) {
        if ((e as NodeJS.ErrnoException).code !== "EEXIST" || Date.now() > deadline) throw new Error("订阅授权文件无法锁定。");
        const owner = await read<{ pid: number }>(lock);
        if (owner && Number.isInteger(owner.pid) && owner.pid > 0) {
          try { process.kill(owner.pid, 0); } catch (signalError) {
            if ((signalError as NodeJS.ErrnoException).code === "ESRCH" && (await read<{pid:number}>(lock))?.pid === owner.pid) await rm(lock, { force: true });
          }
        }
        await wait(75);
      }
    }
    try { return await task(); } finally { await rm(lock, { force: true }); }
  } finally { await rm(own, { force: true }); }
}

async function request<T>(fetch: Fetch, url: string, form?: Record<string, string>): Promise<T> {
  const endpoint = new URL(url);
  if (endpoint.origin !== issuer || endpoint.username || endpoint.password) throw new Error("身份服务地址校验失败。");
  const response = await fetch(url, { redirect: "error", signal: AbortSignal.timeout(25_000),
    ...(form && { method: "POST", body: new URLSearchParams(form) }) });
  if (!response.ok) throw Object.assign(new Error("订阅授权失败，请检查授权或重新登录。"), { statusCode: response.status });
  if (form?.token_type_hint) return undefined as T;
  try { return await response.json() as T; } catch { throw new Error("身份服务返回了无效数据。"); }
}
async function discover(fetch: Fetch) {
  const config = await request<Discovery>(fetch, issuer + "/.well-known/openid-configuration");
  if (config.issuer !== issuer || ![config.authorization_endpoint, config.token_endpoint, config.jwks_uri].every(value => {
    const url = new URL(value);
    return url.origin === issuer && !url.username && !url.password;
  })) throw new Error("OpenAI 身份服务元数据不匹配。");
  return config;
}

export function verifyIdentity(token: string, keys: SigningKey[], client: string, nonce?: string): string {
  try {
    const [header, body, signature, extra] = token.split(".");
    const decode = (value: string) => JSON.parse(Buffer.from(value, "base64url").toString("utf8"));
    const h = decode(header);
    const jwk = keys.find(k => k.kty === "RSA" && k.kid === h.kid && (!k.use || k.use === "sig") && (!k.alg || k.alg === "RS256"));
    if (extra !== undefined || !jwk || !h.kid || h.alg !== "RS256" || !verify("RSA-SHA256", Buffer.from(header + "." + body),
      createPublicKey({ key: jwk, format: "jwk" }), Buffer.from(signature, "base64url"))) throw new Error();
    const identity = decode(body);
    const aud = Array.isArray(identity.aud) ? identity.aud : [identity.aud];
    const now = Date.now() / 1000;
    if (identity.iss !== issuer || !aud.includes(client) || client === dynamic || !client ||
      ((aud.length > 1 || identity.azp) && identity.azp !== client) ||
      !Number.isFinite(identity.exp) || identity.exp <= now - 5 || !Number.isFinite(identity.iat) || identity.iat > now + 5 ||
      (identity.nbf != null && identity.nbf > now + 5) || (nonce && identity.nonce !== nonce) ||
      typeof identity.sub !== "string" || !identity.sub) throw new Error();
    return identity.sub;
  } catch { throw new Error("OpenAI 身份签名、时效或授权对象校验失败。"); }
}

export function sessionFrom(tokens: Tokens, client: string, subject: string, previous?: Session, callbackScopes?: string): Session {
  const scopes = (tokens.scope ?? callbackScopes)?.split(/\s+/) ?? previous?.scopes ?? [];
  if (!scopes.includes(direct)) throw new Error("未授予 ChatGPT 订阅直接调用权限。");
  const refresh = tokens.refresh_token ?? previous?.refresh;
  if (!refresh || !tokens.access_token || !Number.isFinite(tokens.expires_in) || tokens.expires_in <= 0) throw new Error("订阅授权结果不完整。");
  return { token: tokens.access_token, refresh, expires: Date.now() + tokens.expires_in * 1000, scopes, client, subject };
}

function openBrowser(url: URL) {
  const win = process.platform === "win32";
  const program = win ? join(process.env.SystemRoot!, "System32", "rundll32.exe") : process.platform === "darwin" ? "open" : "xdg-open";
  const child = spawn(program, win ? ["url.dll,FileProtocolHandler", url.href] : [url.href], { stdio: "ignore", windowsHide: true });
  return new Promise<void>((resolve, reject) => {
    child.on("error", () => reject(new Error("无法打开系统浏览器。")));
    child.once("spawn", () => { child.unref(); resolve(); });
  });
}
export const manageUsage = () => openBrowser(new URL("https://chatgpt.com/settings/usage"));

async function authorize(config: Discovery, registration: Registration) {
  const state = opaque(), nonce = opaque(), verifier = opaque();
  const server = createServer();
  try {
    await new Promise<void>((resolve, reject) => {
      server.on("error", reject);
      server.listen(0, "127.0.0.1", resolve);
    });
    const address = server.address();
    if (typeof address !== "object" || !address) throw new Error("无法启动本机授权回调。");
    const redirect = "http://127.0.0.1:" + address.port + "/auth/callback";
    const url = new URL(config.authorization_endpoint);
    url.search = new URLSearchParams({ client_id: registration.client ?? dynamic, response_type: "code",
      redirect_uri: redirect, scope: "openid profile email offline_access resource.invoke " + direct, resource: endpoints.chatgpt,
      state, nonce, code_challenge: createHash("sha256").update(verifier).digest("base64url"), code_challenge_method: "S256",
      ext_agent_host_id: registration.host, ...(!registration.client && { agent_name_hint: "HumHum" }) }).toString();
    const result = await new Promise<{code:string; client:string; scopes?:string}>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("订阅授权超时。")), 275_000);
      server.on("close", () => clearTimeout(timer));
      server.on("request", (req, res) => {
        const callback = new URL(req.url ?? "/", redirect);
        const q = callback.searchParams;
        if (req.method !== "GET" || req.headers.host !== new URL(redirect).host || callback.origin + callback.pathname !== redirect || q.get("state") !== state) {
          res.writeHead(400).end(); return;
        }
        const code = q.get("code"), client = q.get("client_id") ?? registration.client;
        res.setHeader("Cache-Control", "no-store");
        res.setHeader("Content-Type", "text/plain; charset=utf-8");
        if (!code || !client || client === dynamic || (registration.client && registration.client !== client) || q.has("error")) {
          res.writeHead(400).end("授权未完成。请返回 HumHum。"); reject(new Error("用户取消授权或客户端不匹配。")); return;
        }
        res.end("已收到授权结果，请返回 HumHum 查看验证状态。");
        resolve({ code, client, scopes: q.get("scope") ?? undefined });
      });
      void openBrowser(url).catch(reject);
    });
    return { ...result, nonce, verifier, redirect };
  } finally { server.close(); server.closeAllConnections(); }
}

export async function login(directory: string, fetch: Fetch) {
  return exclusive(directory, async () => {
    const file = join(directory, "registration.json");
    const registration = await read<Registration>(file) ?? { host: "urn:uuid:" + randomUUID() };
    await write(file, registration);
    const config = await discover(fetch);
    const auth = await authorize(config, registration);
    const tokens = await request<Tokens>(fetch, config.token_endpoint, {
      grant_type: "authorization_code", client_id: auth.client, code: auth.code, code_verifier: auth.verifier,
      redirect_uri: auth.redirect, resource: endpoints.chatgpt });
    const keys = await request<{keys:SigningKey[]}>(fetch, config.jwks_uri);
    const subject = verifyIdentity(tokens.id_token ?? "", keys.keys, auth.client, auth.nonce);
    if (registration.subject && subject !== registration.subject) throw new Error("重新授权的账号不匹配，请为其他账号新建接入。");
    const session = sessionFrom(tokens, auth.client, subject, undefined, auth.scopes);
    await write(file, { host: registration.host, client: auth.client, subject });
    await write(join(directory, "session.json"), session);
  });
}

export async function accessToken(directory: string, fetch: Fetch, rejected?: string) {
  return exclusive(directory, async () => {
    const file = join(directory, "session.json");
    const session = await read<Session>(file);
    const registration = await read<Registration>(join(directory, "registration.json"));
    if (!session || session.subject !== registration?.subject || registration.client !== session.client ||
        !session.scopes.includes(direct)) throw new Error("请先授权此 ChatGPT 订阅。");
    if (session.expires > Date.now() + 60_000 && session.token !== rejected) return registerSecret(session.token);
    const config = await discover(fetch);
    const tokens = await request<Tokens>(fetch, config.token_endpoint, { grant_type: "refresh_token", client_id: session.client,
      refresh_token: session.refresh, resource: endpoints.chatgpt });
    if (tokens.id_token) {
      const keys = await request<{keys:SigningKey[]}>(fetch, config.jwks_uri);
      if (verifyIdentity(tokens.id_token, keys.keys, session.client) !== session.subject) throw new Error("订阅账号发生变更。");
    }
    const next = sessionFrom(tokens, session.client, session.subject, session);
    await write(file, next);
    return registerSecret(next.token);
  });
}
export async function logout(directory: string, fetch: Fetch) {
  return exclusive<"no_session" | "signed_out" | "local_only">(directory, async () => {
    const file = join(directory, "session.json");
    const session = await read<Session>(file);
    if (!session) return "no_session";
    try {
      const config = await discover(fetch);
      if (!config.revocation_endpoint) throw new Error();
      await request(fetch, config.revocation_endpoint, { token: session.refresh, token_type_hint: "refresh_token", client_id: session.client });
      return "signed_out";
    } catch {
      return "local_only";
    } finally { await rm(file, { force: true }); }
  });
}
