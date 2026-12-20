import {executionFailure} from "../../runtime/recovery/outcome.ts";
import { soundEvidence } from "../../media/soundCards.ts";
import { renderAssets } from "../../media/renderAssets.ts";
import { InvalidPage } from "../../references/store.ts";
import { observe,registerHearing,listeningContext } from "../../media/verification.ts";
import { toHost, fromHost } from "../../composition/shared/musicContract.ts";
import type { BatchRepair } from "../../runtime/recovery/batchRepair.ts";
import type { Workspace } from "../../runtime/memory/workspace.ts";
import { createHash, randomUUID } from "node:crypto";
import { actionAudit,locateHearing,type AudioOrigin } from "./audit.ts";
import { SourceChecks, probe, compare } from "../../media/review.ts";
import {includeSource} from "../../runtime/scripting/include.ts";
import { library } from "./library.ts";
import {changed,fingerprintForm,type Dependency,type Form} from "../../composition/shared/form.ts";
import { argumentTypes } from "../../runtime/scripting/schemaTypes.ts";
import { dispatcher } from "./batch.ts";
import { Executor } from "../../runtime/scripting/executor.ts";
import { describe, extras, methods } from "./types.ts";
import { runDraft } from "./draft.ts";
import { hydrate, type Call } from "./project.ts";
import {
  bytes,
  camel,
  snake,
  transform,
  stamp,
  summarize,
  type Row,
  type Emit,
  type Invoke,
} from "../../runtime/receipts/data.ts";
import { describeError } from "../../runtime/recovery/modelRequests.ts";
import { ReferenceReads, type ReferenceTools } from "../../references/tools.ts";
import { InterruptedListening, listenModel, listenTransport, type Hearing } from "../../media/listen.ts";
import { readListenInput } from "../../media/listenFiles.ts";
import type { NativeListening, QueuedListening } from "../../media/nativeListening.ts";
import { readToolResult, archiveReceipt,scriptResult } from "../../runtime/receipts/toolResults.ts";
import type { StartRequest, ToolSpec, Snapshot } from "../../protocol.ts";
import type { ModelMessage } from "ai";

const digest = (value: unknown) => createHash("sha256").update(JSON.stringify(value)).digest("hex");
export class Session {
  private executor?: Executor;
  close() { this.executor?.close(); }
  readonly images: ModelMessage[] = [];
  api: Record<string, ToolSpec>;
  private origins=new Map<string,AudioOrigin>();
  private view?: { version: string; project: Row };
  private pendingViews=new Map<string,Promise<Row>>();
  readonly ids: Workspace["ids"];
  private log: Workspace["log"];
  private book: Workspace["book"];
  private start: StartRequest;
  specs: ToolSpec[];
  private signatures:ReturnType<typeof argumentTypes>;
  private host: Invoke;
  private event: Emit;
  private refs: ReferenceTools;
  private workspace: Workspace;
  private repairs: BatchRepair;
  constructor(
    start: StartRequest,
    specs: ToolSpec[],
    host: Invoke,
    event: Emit,
    refs: ReferenceTools,
    workspace: Workspace,
    repairs: BatchRepair,
  ) {
    this.start = start;
    this.specs = specs;
    this.signatures=argumentTypes(specs);
    this.host = host;
    this.event = event;
    this.refs = refs;
    this.workspace = workspace;
    this.repairs = repairs;
    this.ids = workspace.ids;
    this.log = workspace.log;
    this.book = workspace.book;
    this.api = methods(specs);
  }
  replaceApi(specs: ToolSpec[]) {
    this.specs = specs;
    this.signatures = argumentTypes(specs);
    this.api = methods(specs);
  }
  async project(s: Snapshot) {
    const version = s.project_id + ":" + stamp(s.version);
    if (this.view?.version === version) return this.view.project;
    const pending = this.pendingViews.get(version);
    if (pending) return pending;
    const job = this.hydrateSnapshot(s, version);
    this.pendingViews.set(version, job);
    try {
      return await job;
    } finally {
      this.pendingViews.delete(version);
    }
  }
  private async hydrateSnapshot(s:Snapshot,version:string){
    let size = 0,
      reads = 0;
    const started = Date.now();
    const project = await hydrate(async (batch: Call[]) => {
      const result = await this.host("reads", {
        calls: batch.map((q) => ({ ...q, callId: "script-read:" + randomUUID() })),
      });
      size += bytes(result);
      reads += batch.length;
      return result;
    });
    if (
      project.revision !== s.version.revision ||
      project.branch !== s.version.branch ||
      project.id !== s.project_id
    )
      throw Error("Project changed. Inspect the current revision and retry.");
    this.view = { version, project: this.ids.short(JSON.parse(JSON.stringify(project))) };
    await this.log({ kind: "snapshot", version, reads, bytes: size, ms: Date.now() - started });
    return this.view.project;
  }
  async execute(name: string, input: Row, snapshot: Snapshot, step: number, callId: string,
    onAudioReady?: () => void, native?: NativeListening) {
    const task=name==="execute_script"?input.task:undefined;
    let taskExecutor:Executor|undefined;
    let exported=false;
    const started = Date.now(),
      actions: Row[] = [];
    const book = this.book;
    const dispatch = dispatcher((method,data)=>this.workspace.dispatch(this.host,snapshot,method,data,
      {script:callId,operation,fingerprint}),this.specs);
    const snapshotKey = stamp(snapshot.version);
    const probes = new SourceChecks();
    let operation: string | undefined,
      fingerprint = "";
    const reviewed:Record<string,Form>={};
    let stale: string[] = [];
    let auditView: Row | undefined;
    let result: Row,
      compileMs = 0,
      seed: number | undefined,
      printedBytes = 0;
    let nextListen = 0;
    const invoke = async (tool: string, args: Row, expose = false) => {
      const begin = Date.now();
      let dispatched = begin;
      const id = "script-call:" + randomUUID();
      let full = this.ids.full(args);
      if(tool==="judge_audio") full.questions=args.questions;
      if (tool === "apply_project_edits") {
        const repair = this.repairs.resolve(full);
        if (repair.error) throw Error(repair.error);
        full = repair.input;
      }
      const hearing:Hearing[]=[];
      let queued: QueuedListening | undefined;
      const stages:Record<string,string>={apply_project_edits:"校验并提交工程编辑",set_track_source:"载入音源",load_instruments:"批量载入音源",set_vst3_parameters:"批量设置插件参数",render_and_analyze:"离线渲染与测量",probe_instrument:"隔离测试键位和力度",listen:"准备听辨",vocal_status:"核对全工程歌声进度",render_vocal:"检查歌声",export_audio:"导出音频"};
      if(stages[tool]) {
        const plan = tool === "apply_project_edits" ? full.steps ?? []
          : tool === "load_instruments" && Array.isArray(full.assignments)
            ? full.assignments.map((args: Row) => ({ args }))
            : [{ args: full }];
        const targets=plan.map(({args:a}:Row)=>({track:a?.track_id,clip:a?.clip_id,start:a?.start_beat??a?.clip_start_beat,end:a?.end_beat})).filter((t:Row)=>t.track||t.clip||t.start!=null);
        this.event("tool_running",{step,callId,name,phase:"executing",summary:full.preview?"预览编辑":stages[tool],targets});
      }
      let output: Row;
      try {
        if (ReferenceReads.has(tool)) {
          output = (await this.refs.call(tool, full, (media, reference) => {
            if (this.images.length >= 4) throw Error("本步最多读取四张图片。");
            if (Array.isArray(media))
              this.images.push({
                role: "user",
                content: [
                  {
                    type: "text",
                    text: this.ids.encode(JSON.stringify({ humhum_host: "source_image", ...reference })),
                  },
                  ...media,
                ],
              });
          })) as Row;
        } else if (tool === "read_tool_result")
          output = (await readToolResult(this.start.resultDirectory!, full)) as Row;
        else {
          const nativeListen = tool === "listen" && this.start.settings.nativeListen;
          if (nativeListen && !native) throw Error("本轮无法使用主模型听辨。");
          const ordinal = nativeListen ? nextListen++ : undefined;
          if (tool === "listen" && !nativeListen) listenModel(this.start.settings);
          output = await dispatch(tool, full, id, () => { dispatched = Date.now(); });
          if (tool === "listen" && output.privateListenInput){
            const prepared = listeningContext(this.workspace.verification,
              await readListenInput(this.start.resultDirectory!, output.privateListenInput));
            onAudioReady?.();
            if (nativeListen && native) {
              queued = native.queue(callId, prepared, snapshot);
              queued.ordinal = ordinal;
              hearing.push(...queued.windows);
              output = { status: "queued" };
            } else {
              output = {
                text: await listenTransport(
                  this.start.settings, prepared,
                  (summary) => this.event("tool_running", { step, callId, name, phase: "executing", summary }),
                  item=>hearing.push(item),this.workspace.hearingCache(snapshot,this.start.settings.listen?.id),
                ),
              };
            }
          }
        }
      } catch (e) {
        output = { error: describeError(e), ...(e instanceof InterruptedListening && {completed:e.completed}),
          ...(e instanceof InvalidPage && {error_code:e.code}) };
      }
      if(tool==="listen" && hearing.length)output={...output,windows:hearing};
      if (tool !== "read_tool_result" && output && typeof output === "object" && !Array.isArray(output as unknown)) {
        try {
          soundEvidence(book,tool,output);
          const { receiptId } = await archiveReceipt(this.start.resultDirectory!, tool, output);
          observe(this.workspace.verification,snapshot,tool,full,output,receiptId);
          output = { ...output, receipt_id: receiptId };
          if (tool === "apply_project_edits" && this.repairs.remember(full, output))
            output.error += " Retry with retry_batch=" + this.ids.encode(receiptId) + " and replace_steps.";

        } catch (e) {
          // Keep the host commit visible even if the auxiliary journal is unavailable.
          output = { ...output, receipt_warning: describeError(e) };
        }
      }
      if (queued) queued.receipt = output.receipt_id;
      else if (hearing.length) registerHearing(this.workspace.verification, hearing, output.receipt_id, snapshot);
      const revision = output?.replayed ? undefined : output?.committed_version?.revision;
      const error = executionFailure(output);
      if (revision !== undefined) {
        this.view = undefined;
        if (tool === "load_instruments") {
          for (const row of output.instruments) probes.set(this.ids.encode(row.track_id), row.probe);
        }
        const steps = tool === "apply_project_edits" ? (full.steps ?? []) : [{ tool, args: full }];
        for (const [i, s] of steps.entries()) {
          const row = output.steps?.[i] ?? output;
          const track =
            s.tool === "add_track" && s.args.kind === "instrument" && s.args.preset
              ? row.track_id
              : s.tool === "set_track_source"
                ? (row.track_id ?? s.args.track_id)
                : null;
          if (track && !track.startsWith("$")) {
            if(s.tool==="set_track_source" && !["instrument","plugin","native_synth"].includes(s.args.source?.type)){
              probes.remove(this.ids.encode(track));
              continue;
            }
            const measured = row.probe ?? (s.args.source?.type === "instrument"
              ? { status: "unavailable", error: "Host returned no instrument probe. Request a range preview if needed." }
              : undefined);
            probes.set(this.ids.encode(track), measured);
          }
        }
      }
      let audit;
      try {
        audit=actionAudit(tool,full,output,auditView,this.ids.decode);
        const render=output?.audio_render;
        if(render?.id&&auditView)for(const x of [render,...render.stems??[]]){
          this.origins.set(x.id,{start:render.range?.start_beat??0,track:x.track_id,tempo:auditView.tempoMap});
        }
        for(const item of hearing)Object.assign(item,{location:locateHearing(item,this.origins,auditView,this.ids.decode)});
      } catch(e) {
        audit={error:describeError(e)};
      }
      actions.push({
        tool,
        ...(tool === "render_and_analyze" && !error && { renderAudio: renderAssets(output) }),
        ...(queued && { status: "queued" }),
        ...(tool === "listen" && { hostCallId: id, blind: args.blind, windows: this.ids.short(args.samples) }),
        candidateId:output?.candidate_id,receiptId:output?.receipt_id, audit,hearing:hearing.length?hearing:undefined,resources:!output?.batch_call_id||output.batch_call_id===id?output?.resources:undefined,resourceWarning:output?.resource_warning,
        revision,
        error: this.ids.short(error),
        inputBytes: bytes(args),
        outputBytes: bytes(output),
        queueMs: dispatched - begin,
        hostMs: Date.now() - dispatched,
        renderMs: output?.render_ms,
        loads:output?.instruments?.map((x:Row)=>({track:x.track_id,timing:x.timing}))??output?.timing,
        stages:output?.analysis?{...output.analysis,windows:output.analysis.windows?.length}:undefined,
        ms: Date.now() - begin,
      });
      if (error) throw Error(this.ids.encode(String(error)));
      if(tool==="judge_audio")return output;
      return transform(this.ids.short(expose ? fromHost(tool,output) : output), camel);
    };
    try {
      if (name === "inspect_api") {
        const info = this.ids.short(describe(input.query, this.specs));
        result = { info };
      } else if (name === "library") {
        result=await library(book,this.start.resultDirectory!,input,async keys=>fingerprintForm(await this.project(snapshot),keys));
      } else if (ReferenceReads.has(name) && this.start.searchAsTools) {
        result = { data: summarize(await invoke(name, input,true)) };
      } else if (name === "execute_script") {
        const { summary = "Script", code, include = [], mode = "run" } = input;
        if (
          typeof code !== "string" ||
          !Array.isArray(include) ||
          !["run", "check", "preview"].includes(mode)
        )
          throw Error("Expected code and optional include:string[], mode: run|check|preview");
        if(task!==undefined && (mode!=="run" || !["listen","export"].includes(task))) throw Error("Use task listen or export in run mode");
        const source = [...includeSource(book,include),code].join("\n");
        if (mode === "run" && input.operationId !== undefined) {
          if (typeof input.operationId !== "string" || !input.operationId.trim())
            throw Error("Provide a non-empty operationId");
          operation = digest([snapshot.project_id, snapshot.version.branch, input.operationId]);
          fingerprint = digest([source, input.seed]);
        }
        if(operation && book.actions?.some(a=>a.operation===operation && a.status==="unconfirmed"))
          throw Error("Operation has an unconfirmed action. Inspect memory and project history before retrying.");
        const previous = operation ? book.operations?.[operation] : undefined;
        if (previous) {
          if (previous.digest !== fingerprint)
            throw Error(
              "operationId previously committed different code at r" + previous.commits.join(", r"),
            );
          result = {
            replayed: true,
            previousCommits: previous.commits,
            partial: previous.partial,
            hint: "No new edit. Check current state and submit remaining work separately.",
          };
        } else {
          const view = mode === "check" ? {} : await this.project(snapshot);
          auditView = view;
          if (mode !== "check") {
            for (const ref of include) {
              const key = typeof ref === "string" ? ref : ref.key;
              const saved = book.forms?.[key];
              if (!saved) continue;
              const current = fingerprintForm(view, Object.keys(saved) as Dependency[]);
              const fields = changed(saved, current);
              if (fields.length) {
                reviewed[key] = current;
                stale.push(key + " (" + fields.join(", ") + ")");
              }
            }
            if (stale.length && mode === "run" && !input.acceptFormChange)
              throw Error(
                "Form changed. Check library entries " +
                  stale.join(", ") +
                  " then adapt them or pass acceptFormChange:true after review.",
              );
          }
          const rpc: Invoke = async (method, args) => {
            if (!args || typeof args !== "object" || Array.isArray(args))
              throw Error("Pass a single options object");
            if (task && method !== "result" && method !== "page") {
              if (task === "listen" && method === "listen") {
                // The host resolves visible IDs (including candidates and stems) and
                // binds live project audio to the same version as this independent task.
                if(!Array.isArray(args.samples)||!args.samples.length||args.samples.some((s:Row)=>typeof s?.id!=="string"))
                  throw Error("Pass a visible sample, candidate, track, clip or project id");
              } else if (task === "export" && method === "exportAudio" && !exported) {
                exported = true;
                const current: Snapshot = await this.host("snapshot", {});
                if (stamp(current.version) !== snapshotKey || snapshot.project_id !== current.project_id)
                  throw Error("Project changed before export");
              } else throw Error("Independent " + task + " task cannot run " + method);
            }
            if (method === "performance") return this.host("performance", {});
            if (method === "page") {
              const page = await readToolResult(this.start.resultDirectory!,{
                ...transform(args,snake),receipt_id:this.ids.full(args.receiptId),
                path:typeof args.path==="string"?this.ids.decode(args.path):undefined
              });
              return transform(this.ids.page(page),camel);
            }
            if (method === "result") {
              if (args.tool !== undefined && !this.api[args.tool])
                throw Error("Use the studio method name as tool");
              const stored = await scriptResult(
                this.start.resultDirectory!,
                this.ids.full(args.receiptId),
                this.api[args.tool]?.name, args.outcome === true,
              );
              return transform(this.ids.short(stored), camel);
            }
            const fields = toHost(method,transform(args, snake),this.api[method === "transaction" ? "applyProjectEdits" : method==="review"?"renderAndAnalyze":method],this.specs);
            if (method === "judgeAudio") fields.questions=args.questions;
            if (method === "review") {
              const render = await invoke(
                "render_and_analyze", fields, true,
              );
              const { master, tracks, audioRender, version, range:renderRange } = render;
              if (!master) throw Error("No telemetry returned");
              if(version && (version.revision!==view.revision || version.branch!==view.branch))
                throw Error("Review rendered a newer version. Reuse the render receipt and refresh the draft.");
              const bounds=audioRender?.range ?? renderRange;
              return {
                ...render,
                revision: view.revision,
                range: bounds,
                tracks: view.tracks.map((t: Row) => {
                  const notes = t.clips.flatMap((c: Row) =>
                    c.notes.filter(
                      (n: Row) =>
                        c.start + n.start < (bounds?.end ?? fields.end_beat ?? Infinity) &&
                        c.start + n.start + n.duration > (bounds?.start ?? fields.start_beat ?? 0),
                    ),
                  );
                  const range = notes.reduce(
                    ([a, b]: number[], n: Row) => [Math.min(a, n.pitch), Math.max(b, n.pitch)],
                    [127, 0],
                  );
                  const m = tracks.find((m: Row) => m.id === t.id);
                  return {
                    id: t.id,
                    name: t.name,
                    muted: t.muted,
                    notes: notes.length,
                    range: notes.length ? range : null,
                    ...m,
                  };
                }),
              };
            }
            if (method === "experiment") {
              return compare(invoke, fields);
            }
            const spec = this.api[method === "transaction" ? "applyProjectEdits" : method];
            if (!spec) throw Error("Unavailable method " + method);
            if (
              mode === "preview" &&
              !spec.parallelRead && spec.name!=="probe_instrument" &&
              !ReferenceReads.has(spec.name) &&
              !(spec.name === "apply_project_edits" && fields.preview)
            )
              throw Error("Preview cannot execute " + method);
            return invoke(spec.name, fields, true);
          };
          const {response, steps} = await runDraft(
            task ? (taskExecutor = new Executor()) : (this.executor ??= new Executor()),
            view, this.specs, this.signatures, [...Object.keys(this.api), ...Object.keys(extras)],
            rpc, source, mode === "check", input.seed, book.bindings, this.start.settings.nativeListen,
          );
          compileMs = response.compileMs;
          seed = response.seed;
          printedBytes = bytes(response.printed);
          result = { mode, ...(response.undefinedPrints && {undefinedPrints:response.undefinedPrints}),printed: summarize(response.printed), steps: steps.length };
          if (printedBytes > 3600 || result.printed?.truncated) {
            const {receiptId}=await archiveReceipt(this.start.resultDirectory!,"script_print",{printed:response.printed});
            result.fullOutput = {receiptId:this.ids.encode(receiptId),bytes:printedBytes,
              hint:"(await studio.result({receiptId})).printed or studio.page({receiptId,path:'/result/printed/0',cursor:0})"};
          }
          if (response.checked) result.checked = true;
          if(task && steps.length)throw Error("Independent tasks cannot commit edits");
          if (steps.length) {
            if (actions.some((a) => a.revision !== undefined))
              throw Error("Direct calls committed. Draft discarded. Read the new state before editing.");
            if (steps.length > 1024)
              throw Error(steps.length + " steps exceed 1024 per atomic transaction. Split by part.");
            const vocalReads = new Set<string>();
            for (const s of steps) {
              const dest =
                s.tool === "submit_vocal_score" && s.args.destination?.type === "replace_clip"
                  ? s.args.destination
                  : s.tool === "edit_vocal_score"
                    ? s.args
                    : undefined;
              if (dest?.clip_id && !dest.clip_id.startsWith("$") && !vocalReads.has(dest.clip_id)) {
                await invoke("get_vocal_clip", { track_id: dest.track_id, clip_id: dest.clip_id });
                vocalReads.add(dest.clip_id);
              }
            }
            const current: Snapshot = await this.host("snapshot", {});
            if (snapshotKey !== stamp(current.version))
              throw Error("Project changed before commit. Draft discarded.");
            const response = await invoke("apply_project_edits", {
              summary,
              steps,
              preview: mode === "preview",
              ...(operation ? { operation_id:input.operationId } : {}),
            });
            result.revision = response.committedVersion?.revision;
            result.changes = summarize(
              response.diffs?.map((d: Row) => this.ids.encode(d.summary ?? "")),
              1000,
            );
            const rows = response.normalizedSteps ?? response.steps;
            const repairs = (Array.isArray(rows) ? rows : []).flatMap((row: Row, i: number) =>
              row.normalization ? [{ step: row.step ?? i + 1, ...row.normalization }] : []);
            if (repairs.length) result.normalization = summarize(repairs, 600);
            if (response.preview) result.preview = true;
          }
          if (mode === "run" && !task) book.bindings = response.bindings;
        }
      } else throw Error("Unknown tool " + name);
    } catch (e) {
      result = { error: this.ids.encode(describeError(e, 1800).split("\n    at ")[0]) };
    }finally{taskExecutor?.close();}
    if (probes.size) {
      try {
        result.probe = await probes.results(async (ids) => {
          return probe(invoke,ids);
        });
      } catch (e) {
        result.probe = { error: describeError(e) };
      }
    }
    const commits = [...new Set(actions.filter((a) => a.revision !== undefined).map((a) => a.revision))];
    if (commits.length) result.committed = commits;
    if (stale.length) result.formChangedSinceLibrarySave = stale;
    const receipts = actions.filter(a=>a.receiptId).map(a=>({tool:a.tool,id:a.receiptId, ...(a.status && { status: a.status })}));
    if (actions.some(a => a.status === "queued")) result.status = "queued";
    if(receipts.length)
      result.receipts = this.ids.short(receipts.slice(-8));
    const failedAction = actions.some((a) => a.error);
    if (failedAction)
      result.failures = summarize(
        actions.filter((a) => a.error).map(({ tool, error, receiptId }) => ({ tool, error, receiptId:this.ids.short(receiptId) })),
        900,
      );
    const failed = !!result.error || failedAction || !!result.probe?.error;
    if (!failed && (input.mode ?? "run") === "run" && input.acceptFormChange === true && stale.length) {
      Object.assign(book.forms!, reviewed);
      result.acknowledged = Object.keys(reviewed);
    }
    if (commits.length && failed) {
      result.partial = true;
      result.recovery = "Inspect the listed commits. Retry only the missing actions.";
    }
    if (operation && commits.length)
      (book.operations ??= {})[operation] = { digest: fingerprint, commits, partial: !!result.partial };
    const measured=actions.filter(a=>a.resources);
    if(measured.length)result.resources={...measured.at(-1)!.resources,
      privateDeltaMiB:measured.reduce((sum,a)=>sum+a.resources.privateDeltaMiB,0),
      xruns:measured.reduce((sum,a)=>sum+a.resources.xruns,0)};
    result.ok = !failed;
    const stats = {
      task,
      ms: Date.now() - started,
      compileMs,
      seed,
      inputBytes: bytes(input),
      printedBytes,
      outputBytes: bytes(result),
      operations: actions.length,
      api:this.workspace.usage.record(name,input,result.error ?? result.failures),
    };
    const evidence = actions.filter(a => ["listen","render_and_analyze","render_vocal","vocal_status"].includes(a.tool));
    const failureId = this.workspace.record(snapshot, String(input.summary ?? name), commits,
      failed ? result.error ?? result.probe?.error ?? result.failures : undefined,
      result.probe || evidence.length ? {
        probe: summarize(result.probe, 500), observations: summarize(result.printed, 800),
        receipts: evidence.slice(-6).map(a => a.receiptId),
        listened: evidence.filter(a => a.tool === "listen" && a.status !== "queued" && !a.error).length,
      } : undefined,result.replayed?undefined:[name,input]);
    if (failureId) result.failureId = failureId;
    await this.log({
      kind: "tool", harnessMode: "script",
      turn: this.start.turnId,
      step,
      callId,
      name,
      input,
      stats,
      actions,
      result,
    });
    this.event("tool_result", { step, callId, name, result: { ...result, stats, actions, baseVersion: snapshot.version } });
    return result;
  }
}
