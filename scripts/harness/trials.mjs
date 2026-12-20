import { readFileSync, existsSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { createInterface } from "node:readline";
import { host, root, lab } from "./host.mjs";
import { endpoints } from "../../apps/desktop/agent/modelCatalog.ts";
import { hydrate } from "../../apps/desktop/agent/execution/script/project.ts";
const [slug, trial, base, prefix] = process.argv.slice(2);
if (
  !/^[a-z0-9][a-z0-9.-]*$/i.test(slug) ||
  !base ||
  !/^HHV2-\d{8}(-[A-Z0-9]+)?$/.test(prefix)
)
  throw Error("Pass model, trial ID, project collection and HHV2-YYYYMMDD prefix");
const external = process.argv.includes("--deepseek-search");
const paid = process.argv.includes("--paid-hydrogen");
if (paid && slug !== "gemini-4-hydrogen") throw Error("Paid option only applies to Hydrogen");
const name = prefix + "-" + trial + "-" + slug;
const read = (p) => JSON.parse(readFileSync(p, "utf8"));
function settings() {
  const config = process.env.HUMHUM_CONFIG_DIR || join(process.env.LOCALAPPDATA, "humhum");
  if (!process.env.HUMHUM_CONFIG_DIR && existsSync(join(config, "location.json")))
    throw Error("Specify HUMHUM_CONFIG_DIR");
  const dir = join(config, "agent");
  const google = slug.startsWith("gemini-");
  const source = google ? "google" : "chatgpt";
  const p = read(join(dir, "providers.json")).find(
    (v) => v.source === source && v.name === (google ? (paid ? "paid-aistudio" : "free-aistudio") : "sub"),
  );
  const spec = read(join(dir, "models.json")).models.find(
    (v) => v.id.providerId === p?.id && v.id.slug === slug,
  );
  if (!spec?.spec.tools) throw Error("No matching enabled connection");
  const baseUrl = endpoints[source];
  const cred = google ? read(join(dir, "credentials.json"))[p.id] : null;
  if (
    google &&
    (!cred?.key || cred.endpoint !== baseUrl || cred.source !== source || cred.style !== "google")
  )
    throw Error("Wrong endpoint");
  const chat = {
    ...spec,
    source,
    providerId: p.id,
    provider: google ? "google" : "openai",
    baseUrl,
    apiKey: cred?.key ?? null,
    oauthDirectory: google ? null : join(dir, "oauth", p.id),
  };
  const settings = {
    ...read(join(config, "settings.json")).network,
    chat,
    listen: null,
    promptScript: "",
    search: { native: true, external: false, defaultSearch: null, defaultFetch: null, providers: [] },
  };
  if (external && trial.startsWith("S")) {
    const provider = read(join(dir, "settings.json")).search.providers.find(
      (x) => x.kind === "deepseek" && x.search && x.fetch,
    );
    if (!provider || provider.credentialId || provider.baseUrl !== endpoints.deepseek)
      throw Error("Explicit DeepSeek search connection required");
    const secret = read(join(dir, "credentials.json"))[provider.id];
    if (!secret?.key || secret.endpoint !== provider.baseUrl) throw Error("Mismatched search connection");
    settings.search = {
      native: false,
      external: true,
      defaultSearch: provider.id,
      defaultFetch: provider.id,
      providers: [provider],
    };
    settings.searchKeys = { [provider.id]: secret.key };
  }
  return settings;
}
const arrange =
  "独立编曲，把空白工程做成一段原创的 32 小节器乐曲。你决定风格、动机、和声、节奏和音色，要有记得住的主题、对比与发展、明确收尾、五个以上有实际演奏的声部，乐句有动态和表现力。只用内置音源。实际写入，离线渲染全曲检查，按你的判断改善一次再复测。最后简述音乐决策和实测结果。";
const search =
  "以 YOASOBI 的《夜に駆ける》（夜驱）为复刻编曲实验，先用原生搜索核实原作信息并抓取一页可靠资料，说明实际依据，再用内置音源实际编排一个 16 小节钢琴、贝斯、鼓与主旋律等多声部片段。重点比较切分、钢琴织体、段落起伏和速度，区分查证事实与听感推测。渲染验证。简短报告并给出链接。";
const prompts = {
  R00: [
    "做一个真实的工程操作测试。记忆里记录作品代号“蓝窗”和主音 D。用一个脚本生成一段 8 小节 D 小调主题及低音，两个内置音源，打印音符数，实际提交，再渲染验证非静音。简短答复。",
    "沿用上轮，保持前 4 小节完全不变，后 4 小节把主题做一次变化发展并实际修改。告诉我代号和主音。",
    "经历压缩重开后，检查记忆和现在的工程，说出作品代号、主音、两声部的实际音符数以及上一轮做了什么，不要改动。",
  ],
  R01: [arrange],
  R02: [
    "保留已有旋律每个音的音高、时间、力度。为这段旋律自主编配，至少增加四个不同声部，有和声发展与律动变化。内置音源，真实写入，渲染测量并根据判断改善后复测。",
  ],
  R03: [
    arrange,
    "保留开头八小节和主题轮廓，发展后半段，写进工程，记录一个待复核的混音问题和创作决策。",
    "重开后检查实际工程，复核刚才留的问题，对比处理前后的测量结果，避免重复无效尝试。",
  ],
  R04: [arrange],
  S01: [external ? search.replace("原生搜索", "已配置的搜索服务") : search],
  S02: [external ? search.replace("原生搜索", "已配置的搜索服务") : search],
};
if (!Object.hasOwn(prompts, trial)) throw Error("Unknown trial");
const mode = trial === "R04" ? "tools" : "script";
const project = resolve(base, name);
const runDir = join(lab, name);
const config = settings();
const resume = process.argv.includes("--resume");
if (!resume && (existsSync(project) || existsSync(runDir))) throw Error("Experiment exists");
await mkdir(runDir, { recursive: true });
const sessionFile = join(runDir, "session.json");
let session = resume
  ? read(sessionFile)
  : {
      id: randomUUID(),
      title: name,
      projectName: name,
      createdAt: Date.now(),
      archived: false,
      history: { schema: 3, turns: [] },
      turns: [],
      chatModel: config.chat.id,
      mode,
    };
if (!resume && trial === "R03") {
  // Synthetic historical production notes, isolated from the current project.
  session.history.turns = Array.from({ length: 60 }, (_, i) => ({
    request: "以下是已归档的独立配器练习 " + (i + 1) + "，与当前工程无关。请记录观察。",
    model: config.chat.id.providerId + "/" + slug,
    replies: [
      {
        role: "assistant",
        content: Array.from(
          { length: 30 },
          (_, j) =>
            "练习" +
            i +
            "-" +
            j +
            "：在 " +
            (70 + i) +
            " BPM 下使用" +
            ["钢琴", "吉他", "三弦", "小提琴", "木管"][(i + j) % 5] +
            "，动机为 " +
            [0, 3, 7, 5, 2].map((x) => x + 45 + ((j + 3 * i) % 17)).join(",") +
            "。第 " +
            (j + 1) +
            " 小节弱拍留空，第二次出现时将尾音延长 " +
            ((j % 5) + 1) * 0.25 +
            " 拍。",
        ).join("\n"),
      },
    ],
  }));
}
const agent = join(project, "agent");
const resultDirectory = join(agent, "tool-results", session.id);
const h = await host({ collection: resolve(base) });
const call = h.call;
async function checked(tool, input) {
  const result = await call(tool, input);
  if (result.error) throw Error(result.error);
  return result;
}
const open = () => checked("open_project", { file_path: name });
const state = async () => {
  const p = await checked("get_project_overview");
  return {
    requestedMode: mode,
    project_id: p.project_id,
    project_name: p.project_name,
    version: p.version,
    references: [],
    listenAssets: [],
    transport: { playing: false, beat: 0, generation: 1, metronome: false, loop: false },
  };
};
const blocked = new Set([
  "dawproject",
  "get_workspace",
  "new_project",
  "open_project",
  "close_project",
  "save_project",
  "recording_control",
  "transport_control",
  "set_plugin_editor_open",
  "scan_vst3_plugins",
  "import_media",
  "recover_audio_asset",
  "export_audio",
  "export_midi",
  "capture_plugin_state",
  "set_plugin_editor_open",
  "call_adapter_capability",
  "set_track_source",
  "set_vst3_parameter",
  "submit_vocal_score",
  "render_vocal",
  "freeze_track",
]);
const tools = h.specs
  .filter((s) => !blocked.has(s.name))
  .map((s) => ({
    ...s,
    parallelRead: ["get_project_overview", "get_track", "get_clip", "query_notes"].includes(s.name),
  }));
if (trial.startsWith("S"))
  for (const [name, arg] of [
    [external ? "find_sources" : "native_search", "query"],
    ["read_source", "url"],
    ["inspect_source", "url"],
  ])
    tools.push({
      name,
      description: "Reference " + name,
      inputSchema: { type: "object", properties: { [arg]: { type: "string" } }, required: [arg] },
    });
if (mode === "tools")
  for (const [name, properties] of [
    ["list_agent_tools", { prefix: { type: "string" }, query: { type: "string" } }],
    [
      "read_tool_result",
      { receipt_id: { type: "string" }, path: { type: "string" }, cursor: { type: "string" } },
    ],
  ])
    tools.push({ name, description: name, inputSchema: { type: "object", properties } });
const execute = async ({ name, input }) => {
  const disallowed = (tool, args) =>
    blocked.has(tool) || (tool === "edit_effect_chain" && args?.effect?.type === "external_vst3");
  if (
    !tools.some((s) => s.name === name) ||
    disallowed(name, input) ||
    input?.steps?.some((s) => disallowed(s.tool, s.args)) ||
    input?.groups
  )
    return { error: "This headless experiment uses only built-in instruments and in-project operations." };
  return call(name, input);
};
async function turn(prompt, index) {
  const child = spawn(
    process.execPath,
    ["--use-system-ca", join(root, "target", "humhum-agent", "main.cjs")],
    { windowsHide: true, stdio: ["pipe", "pipe", "inherit"] },
  );
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  const send = (m) => child.stdin.write(JSON.stringify(m) + "\n");
  const t = {
    id: randomUUID(),
    user: prompt,
    createdAt: Date.now(),
    markdown: "",
    nodes: {},
    references: [],
    trace: [],
    usage: [],
    steps: [],
    model: slug,
  };
  let done = false;
  try {
    send({
      kind: "run",
      turnId: t.id,
      mode,
      prompt,
      settings: config,
      tools,
      history: session.history,
      compact: index === 2,
      resultDirectory,
      searchAsTools: trial === "S02",
    });
    for await (const line of lines) {
      const msg = JSON.parse(line);
      if (msg.kind === "request") {
        const { id, method } = msg;
        const result =
          method === "snapshot"
            ? await state()
            : method === "tool"
              ? await execute(msg)
              : await Promise.all(msg.calls.map(execute));
        if (mode === "tools" && method !== "snapshot") {
          for (const [j, c] of (method === "tool" ? [msg] : msg.calls).entries()) {
            const item = t.trace.find((v) => v.callId === c.callId);
            if (item) {
              item.result = method === "tool" ? result : result[j];
              item.state = item.result?.error ? "failed" : "complete";
            }
          }
        }
        send({ kind: "response", id, result });
        continue;
      }
      const e = msg.event;
      if (e.kind === "generating_script" && Number(e.step)) console.log(e.step, e.message);
      if (e.kind === "text") t.markdown += e.text;
      if (e.kind === "state_sync") t.steps.push({ step: e.step, version: e.version, injected: e.injected });
      if (e.kind === "tool_queued") {
        const id = "step_" + e.step;
        if (!t.nodes[id]) {
          t.nodes[id] = { kind: "step", id, step: e.step, callIds: [], startedAt: Date.now() };
          t.markdown += '\n\n:::humhum-node{id="' + id + '"}:::\n\n';
        }
        t.nodes[id].callIds.push(e.callId);
        t.trace.push({ step: e.step, name: e.name, input: e.input, callId: e.callId, state: "running" });
      }
      if (e.kind === "tool_result") {
        const trace = t.trace.find((v) => v.callId === e.callId);
        if (trace) {
          trace.state = e.result?.error ? "failed" : "complete";
          trace.result = e.result;
        }
      }
      if (e.kind === "usage") {
        const u = {
          step: e.step,
          input: e.inputTokens,
          output: e.outputTokens,
          cached: e.inputTokenDetails?.cacheReadTokens ?? 0,
          ms: e.elapsedMs,
          thinking: e.outputTokenDetails?.reasoningTokens,
        };
        t.usage.push(u);
        console.log("usage", JSON.stringify(u), e.breakReason);
      }
      if (e.kind === "model_retry") console.log("retry", e.message);
      if (e.kind === "tool_result")
        console.log(e.step, e.name, e.result?.error?.slice(0, 300) ?? e.result?.revision ?? "ok");
      if (e.kind === "compacted") {
        t.compression = e;
        console.log("compressed", e.before, e.after);
      }
      if (e.history) {
        session.history = e.history;
        await writeFile(join(runDir, "checkpoint.json"), JSON.stringify(session.history));
      }
      if (e.kind === "failed") {
        await writeFile(join(runDir, "failure.json"), JSON.stringify({ reason: e.message, turn: t }));
        throw Error(e.message);
      }
      if (e.kind === "done") {
        done = true;
        break;
      }
    }
    if (!done) throw Error("Sidecar exited");
  } finally {
    child.kill();
  }
  t.completedAt = Date.now();
  t.lifecycle = "done";
  session.turns.push(t);
  session.lastActivityAt = Date.now();
  await writeFile(sessionFile, JSON.stringify(session));
  await mkdir(join(agent, "sessions"), { recursive: true });
  await writeFile(join(agent, "sessions", session.id + ".json"), JSON.stringify(session));
  console.log(t.markdown.slice(-510));
}
try {
  if (resume) await open();
  else {
    await checked("new_project", { name, directory: name });
    session.projectId = (await state()).project_id;
    if (trial === "R02") {
      const notes = Array.from({ length: 64 }, (_, i) => ({
        pitch: [64, 67, 69, 71, 72, 71, 69, 67, 65, 69, 72, 76, 74, 71, 67, 64][i % 16],
        start_beat: i,
        duration_beats: 0.82,
        velocity: 0.75,
      }));
      await checked("apply_project_edits", {
        summary: "固定旋律",
        steps: [
          {
            tool: "add_track",
            as: "lead",
            args: { name: "Lead", kind: "instrument", preset: "concert_flute" },
          },
          {
            tool: "write_notes",
            args: {
              track_id: "$lead",
              clip_name: "Theme",
              clip_start_beat: 0,
              clip_duration_beats: 64,
              notes,
            },
          },
        ],
      });
    }
    await writeFile(sessionFile, JSON.stringify(session));
  }
  for (const [i, prompt] of prompts[trial].entries()) {
    if (i < session.turns.length) continue;
    if (i === 2) {
      await checked("close_project");
      await open();
    }
    const partial = join(runDir, "checkpoint.json");
    if (
      resume &&
      existsSync(partial) &&
      read(partial).turns.at(-1)?.request === prompt &&
      read(partial).turns.at(-1)?.id !== session.history.turns.at(-1)?.id
    ) {
      session.history = read(partial);
      await writeFile(join(runDir, "interrupted-" + i + ".json"), JSON.stringify(session.history));
      await turn("上次输出中断，请接着上次的任务继续。复用已有成功回执和资料，先核对工程，避免重复提交。", i);
    } else await turn(prompt, i);
    await checked("save_project");
  }
  const p = await hydrate((q) => Promise.all(q.map(execute)));
  const report = {
    name,
    mode,
    connection: paid ? "paid-aistudio" : slug.startsWith("gemini-") ? "free-aistudio" : "sub",
    revision: p.revision,
    tempo: p.tempoMap,
    tracks: p.tracks.map((t) => ({
      name: t.name,
      instrument: t.instrument?.preset,
      clips: t.clips.length,
      notes: t.clips.reduce((a, c) => a + c.notes.length, 0),
      end: Math.max(0, ...t.clips.map((c) => c.start + c.duration)),
    })),
  };
  if (p.tracks.length) {
    report.render = await checked("render_and_analyze");
    const path = "mix.wav";
    report.audio = await call("export_audio", { path, format: "wav24", sample_rate: 48000, stems: false });
  }
  await writeFile(join(runDir, "report.json"), JSON.stringify(report));
  console.log("finished", name, JSON.stringify(report.tracks));
} finally {
  await h.stop();
}
