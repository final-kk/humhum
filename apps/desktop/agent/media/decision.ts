import { createHash } from "node:crypto";
import { readFile, stat } from "node:fs/promises";
import { requireModel, type ModelEntry } from "../modelCatalog.ts";
import { makeTransport } from "../providers/transport.ts";
import type { Network } from "../protocol.ts";

type Content = { type:string; text?:string; resolution?:string; processing?:string;
  asset?: { path:string; sha256?:string; mime_type:string } };
export interface DecisionRequest {
  kind:"decision"; settings:Network; model:ModelEntry;
  input:string | Content | Content[]; questions:Record<string, {type:string; instructions:unknown; criteria?:unknown}>;
}

export async function decide(request:DecisionRequest) {
  const entry=requireModel(request.model,"decision");
  const transport=makeTransport(request.settings,entry);
  let remaining=100_000_000;
  const encode=async ({type,text,resolution,processing,asset}:Content)=>{
    if(type==="text") return {type,text};
    if(!asset) throw Error("判断输入缺少已授权素材。");
    const {path,mime_type,sha256}=asset;
    const size=(await stat(path)).size;
    if(size>remaining || (type==="document" && size>50_000_000)) throw Error("判断素材超过上传上限。");
    const bytes=await readFile(path);
    if(bytes.length!==size || (sha256 && createHash("sha256").update(bytes).digest("hex")!==sha256)) throw Error("素材已变化。");
    remaining-=size;
    return {type,mime_type,resolution,processing,data:bytes.toString("base64")};
  };
  let input:unknown=request.input;
  if(Array.isArray(request.input)){
    const items=[];
    for(const part of request.input) items.push(await encode(part));
    input=items;
  }else if(typeof request.input!=="string") input=await encode(request.input);
  const reply=await transport.fetch(transport.baseUrl+"/decisions",{
    method:"POST",signal:AbortSignal.timeout(180_000),redirect:"error",
    headers:{"x-goog-api-key":transport.apiKey,"content-type":"application/json"},
    body:JSON.stringify({model:entry.id.slug,input,questions:request.questions})
  });
  if(!reply.ok) throw Error("判断失败 HTTP "+reply.status+(reply.status===400?"，请检查输入格式、问题选项及内容限制。":"。"));
  const {answers,usage}=await reply.json() as {answers:Record<string,{type:string}>;usage?:unknown};
  if(!answers || Object.entries(request.questions).some(([k,q])=>!Object.hasOwn(answers,k)||answers[k]?.type!==q.type))
    throw Error("判断结果缺少问题或答案类型不匹配。");
  return {model:entry.id.slug,answers,usage};
}
