import { lab } from "./host.mjs";
import { readFile, readdir } from "node:fs/promises";
import { join } from "node:path";
const [base, prefix] = process.argv.slice(2);
if (!base || !prefix) throw Error("Pass project collection and run prefix");
async function optional(path, defaultValue) {
  try {
    return await readFile(path, "utf8");
  } catch (e) {
    if (e.code !== "ENOENT") throw e;
    return defaultValue;
  }
}
const sum = (a, f) => a.reduce((total, v) => total + (f(v) ?? 0), 0);
const size = (x) => Buffer.byteLength(JSON.stringify(x) ?? "null");
const results = [];
for (const name of (await readdir(lab)).filter((n) => n.startsWith(prefix))) {
  const dir = join(lab, name);
  const session = JSON.parse(await optional(join(dir, "session.json"), "null"));
  if (!session) continue;
  const report = JSON.parse(await optional(join(dir, "report.json"), "null"));
  const text = await optional(
    join(base, name, "agent", "tool-results", session.id, "script", "events.jsonl"),
    "",
  );
  const journal = text
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l));
  const recorded = journal.some(e => e.kind === "model");
  const tools = recorded ? journal.filter((e) => e.kind === "tool") : session.turns.flatMap((t) => t.trace);
  const actions = tools.flatMap((t) => t.actions ?? []);
  const usage = recorded
    ? journal
        .filter((e) => e.kind === "model")
        .map((e) => ({
          input: e.usage.inputTokens,
          cached: e.usage.inputTokenDetails?.cacheReadTokens,
          output: e.usage.outputTokens,
          ms: e.ms,
        }))
    : session.turns.flatMap((t) => t.usage);
  const input = sum(usage, (u) => u.input),
    cached = sum(usage, (u) => u.cached);
  const replies = session.history.turns
    .flatMap((t) => t.replies)
    .filter((m) => m.role === "tool")
    .flatMap((m) => m.content.filter((c) => c.type === "tool-result"));
  const tracks = report?.tracks ?? [];
  const audio = report?.render?.telemetry;
  results.push({
    name,
    mode: session.mode,
    switches: journal.filter(e => e.kind === "mode_switch").length,
    modelStepsByMode: [1,2].map(mode => journal.filter(e => e.kind === "model" && e.harnessMode === mode).length),
    done: !!report,
    steps: usage.length,
    input,
    cached,
    hit: +((100 * cached) / input).toFixed(1),
    output: sum(usage, (u) => u.output),
    modelSeconds: Math.round(sum(usage, (u) => u.ms) / 1000),
    calls: tools.length,
    errors: tools.filter((t) => t.error || t.result?.error || t.state === "failed").length,
    actions: actions.length,
    hostErrors: actions.filter((a) => a.error).length,
    returnsBytes: recorded ? sum(tools, (t) => t.stats.outputBytes) : sum(replies, (r) => size(r.output.value)),
    maxBytes: Math.max(
      0,
      ...(recorded ? tools.map((t) => t.stats.outputBytes) : replies.map((r) => size(r.output.value))),
    ),
    tracks: tracks.filter((t) => t.notes).length,
    notes: sum(tracks, (t) => t.notes),
    end: Math.max(0, ...tracks.map((t) => t.end)),
    lufs: audio?.integrated_lufs?.toFixed(2),
    peak: audio?.true_peak_dbtp?.toFixed(2),
    seconds: audio?.duration_sec?.toFixed(1),
    audible: audio?.track_metrics?.filter((m) => m.peak_dbfs > -80).length,
    references: actions
      .filter((a) => ["native_search", "find_sources", "read_source", "inspect_source"].includes(a.tool))
      .map((a) => a.tool + (a.error ? "!" : "")),
    retries: journal.filter((e) => e.kind === "interrupted").length,
  });
}
console.log(JSON.stringify(results, null, 2));
