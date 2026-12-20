// SIWC supports stateless HTTP streaming. SDK calls for compaction and probes still expect a single response.
const unsupported = ["background", "conversation", "max_output_tokens", "max_tool_calls", "metadata", "moderation", "multi_agent", "prompt",
  "prompt_cache_retention", "safety_identifier", "temperature", "top_logprobs", "top_p", "truncation", "user", "previous_response_id"];
export function subscriptionRequest(body: Record<string, unknown>) {
  const request: Record<string, unknown> = { ...body, stream: true, store: false };
  for (const key of unsupported) delete request[key];
  if (!Array.isArray(body.input)) throw new Error("订阅对话须提供完整历史。");
  request.input = body.input.map(item => {
    if (Array.isArray(item.content) && item.content.some((part: {type:string}) => ["input_audio", "input_video"].includes(part.type))) throw new Error("订阅不支持音频和视频输入。");
    if (item.role === "system") return { ...item, role: "developer" };
    if (item.type === "function_call") return { ...item, namespace: "humhum" };
    return item;
  });
  if (Array.isArray(body.tools) && body.tools.length) {
    const hosted=body.tools.every(t=>t.type==="web_search" || t.type==="web_search_preview");
    if(hosted) {
      request.tool_choice="auto";
      return JSON.stringify(request);
    }
    if (body.tools.some(t => t.type !== "function")) throw new Error("订阅不支持此工具类型。");
    request.tools = [{ type: "namespace", name: "humhum", description: "Control the active HumHum music project.", tools: body.tools }];
    if (typeof request.tool_choice === "object" && request.tool_choice) request.tool_choice = "required";
  }
  return JSON.stringify(request);
}
export async function completedResponse(response: Response) {
  if (!response.ok || !response.body) return response;
  let pending = "";
  const decoder = new TextDecoder();
  const reader = response.body.getReader();
  try {
    while (true) {
      const {done, value} = await reader.read();
      pending += decoder.decode(value, { stream: !done });
      const records = pending.split(/\r?\n\r?\n/);
      pending = done ? "" : records.pop()!;
      for (const record of records) {
        const data = record.split(/\r?\n/).filter(s => s.startsWith("data:")).map(s => s.slice(5).trimStart()).join("\n");
        if (!data || data === "[DONE]") continue;
        const event = JSON.parse(data);
        if (event.type === "response.completed" && event.response) return Response.json(event.response);
        if (["response.failed", "error", "response.incomplete"].includes(event.type)) throw new Error("订阅请求未能完整执行。");
      }
      if (done) break;
    }
  } finally { await reader.cancel(); }
  throw new Error("订阅流缺少完成事件。");
}
