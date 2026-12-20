import { createHash } from "node:crypto";
import { generateSpeech } from "ai";
import { createOpenAI } from "@ai-sdk/openai";
import { createGoogleGenerativeAI } from "@ai-sdk/google";
import { readFile, writeFile } from "node:fs/promises";
import { requireModel } from "../modelCatalog.ts";
import { makeTransport } from "../providers/transport.ts";
import type { Network } from "../protocol.ts";

export interface AudioRequest {
  kind: "audio";
  operation: "speech" | "music";
  settings: Network;
  model: import("../modelCatalog.ts").ModelEntry;
  text: string;
  instructions?: string | null;
  output: string;
  music?: {referencePath?:string; sha256?:string; previous?:string; store:boolean; wav:boolean} | null;
}

const maxAudio = 64 * 1024 * 1024;

async function lyricAudio(reply: Response) {
  if (!reply.ok) {
    const detail=reply.status===400?"请检查提示、参考音频和内容限制。":reply.status===404||reply.status===410?"模型或接续版本不可用，可能已过期。":"";
    throw new Error("Lyria 生成失败 HTTP "+reply.status+"。"+detail);
  }
  if (!reply.body) throw new Error("Lyria 未返回音频响应。");
  const input = reply.body.getReader();
  const blocks: Uint8Array[] = [];
  let length = 0;
  try {
    while (true) {
      const { done, value } = await input.read();
      if (done) break;
      length += value.length;
      if (length > Math.ceil(maxAudio * 4 / 3) + 128_000) {
        await input.cancel();
        throw new Error("Lyria 响应超过音频大小上限。");
      }
      blocks.push(value);
    }
  } finally { input.releaseLock(); }
  type Audio = { text?:string; type?: string; mime_type?: string; data?: string };
  const response = JSON.parse(Buffer.concat(blocks).toString("utf8")) as {
    steps?: { type?: string; content?: Audio[] }[];
    outputs?: Audio[];
    output_audio?: Audio;
    status?: string; id?:string; usage?:unknown;
  };
  const candidates = response.steps?.filter((step) => step.type === "model_output").flatMap((step) => step.content ?? [])
    ?? response.outputs ?? (response.output_audio ? [response.output_audio] : []);
  const output = [...candidates].reverse().find((item) => (item.type === "audio" || item.mime_type?.startsWith("audio/")) && item.data);
  if (!output?.data) throw new Error("Lyria 未返回可播放音频。");
  if(response.status && response.status!=="completed") throw Error("生成尚未完成，远端状态待核对。");
  return {audio:Buffer.from(output.data, "base64"),id:response.id,usage:response.usage,
    plan:candidates.filter(c=>c.type==="text"&&typeof c.text==="string").map(c=>c.text).join("\n"),mime:output.mime_type};
}

export async function generateAudio(request: AudioRequest) {
  const entry = requireModel(request.model, request.operation);
  const transport = makeTransport(request.settings, entry);
  const timeout = AbortSignal.timeout(request.operation === "music" ? 420_000 : 90_000);
  let audio: Uint8Array;
  let receipt;
  if (request.operation === "music") {
    const {referencePath,previous,store=false,wav=false}=request.music??{};
    const spec=entry.spec.music;
    if ((store&&!spec?.continuation)||(previous&&(!store||referencePath))||(wav&&!spec?.wavOutput)||(referencePath&&!spec?.referenceAudio))
      throw Error("所选模型与参考、接续或输出设置不兼容。");
    const bytes=referencePath?await readFile(referencePath):undefined;
    if(bytes && (bytes.length>maxAudio || createHash("sha256").update(bytes).digest("hex")!==request.music?.sha256))
      throw Error("参考资产内容发生变化。");
    const input=bytes?[{type:"text",text:request.text},
      {type:"audio",mime_type:"audio/wav",data:bytes.toString("base64")}]:request.text;
    const reply = await transport.fetch(`${transport.baseUrl}/interactions`, {
      method: "POST", signal: timeout, redirect:"error",
      headers: { "x-goog-api-key": transport.apiKey, "api-revision": "2026-05-20", "content-type": "application/json" },
      body: JSON.stringify({model:entry.id.slug,input,store,previous_interaction_id:previous,
        response_format:wav?{type:"audio",mime_type:"audio/wav"}:undefined}),
    });
    const result=await lyricAudio(reply);
    audio=result.audio;
    receipt={continuationId:store?result.id:undefined,plan:result.plan,usage:result.usage,mime:result.mime};
  } else {
    const instructions = request.instructions?.trim() || undefined;
    if (instructions && !entry.spec.directions) throw new Error("所选语音模型不支持语气指导。请切换模型或移除指导。");
    const options = { baseURL: transport.baseUrl, apiKey: transport.apiKey || "unauthenticated", fetch: transport.fetch };
    const model = entry.provider === "google" ? createGoogleGenerativeAI(options).speech(entry.id.slug) : createOpenAI(options).speech(entry.id.slug);
    const response = await generateSpeech({
      model, text: request.text, voice: entry.spec.voice, instructions,
      outputFormat: "wav", maxRetries: 0, abortSignal: timeout,
    });
    audio = response.audio.uint8Array;
  }
  if (audio.byteLength === 0 || audio.byteLength > maxAudio) throw new Error("生成的音频为空或超过大小上限。");
  await writeFile(request.output, audio, { flag: "wx" });
  return receipt;
}
