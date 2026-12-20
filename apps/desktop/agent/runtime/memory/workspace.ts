import type { AgentExecution } from "../../protocol.ts";
import {executionFailure} from "../recovery/outcome.ts";
import { ApiUsage } from "../telemetry/apiUsage.ts";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import type { Calibration, WirePrefix } from "../context/context.ts";
import {
  digest,
  directory,
  journal,
  load,
  storeFile,
  summarize,
  type Row,
  type Invoke,
} from "../receipts/data.ts";
import { reviewHearing, verification, sameHead, type Verification } from "../../media/verification.ts";
import { updateWork } from "../context/conversation.ts";
import { ShortIds } from "../receipts/shortIds.ts";
import {retrieve,scopeOf} from "./intent.ts";
import type { Snapshot } from "../../protocol.ts";

type Book = import("../../media/soundCards.ts").SoundBook & {
  jobs?: Row[];
  feedback?: Row[];
  brief?:{request:string;branch:string;version:Snapshot["version"];turn?:string}[];
  hearings?:Record<string,string>;
  actions?: Row[];
  verification?: Verification;
  operations?: Record<string, { digest: string; commits: number[]; partial: boolean }>;
  forms?: Record<string, import("../../composition/shared/form.ts").Form>;
  evidence?: Row[];
  memoryScope?:string;
  scripts: Record<string, string>;
  bindings?: Record<string, string>;
  recent: Row[];
  failures: Row[];
  wire?: WirePrefix;
  calibration?: Partial<Record<AgentExecution, Calibration>>;
};

export class Workspace {
  readonly log: ReturnType<typeof journal>;
  private file: string;
  readonly ids: ShortIds;
  readonly book: Book;
  readonly writes=new Set(["apply_project_edits","set_vst3_parameters","load_instruments","create_checkpoint","undo","redo","move_branch_head"]);
  readonly usage = new ApiUsage();
  private constructor(dir: string, ids: ShortIds, book: Book) {
    this.ids = ids;
    this.book = book;
    for (const job of book.jobs ?? []) if (job.status === "running" || job.status === "queued") job.status = "interrupted";
    for(const a of book.actions??[])if(a.status==="unconfirmed")a.interrupted=true;
    this.file = join(dir, "work.json");
    this.log = journal(dir);
  }
  static async open(path: string) {
    const base = await directory(path);
    const dir = await directory(join(base, "script"));
    return new Workspace(
      dir,
      await ShortIds.open(base),
      await load<Book>(join(dir, "work.json"), { scripts: {}, recent: [], failures: [] }),
    );
  }
  private pending = Promise.resolve();
  flush() {
    const write = this.pending.then(async () => {
      await this.ids.save();
      await storeFile(this.file, this.book);
    });
    this.pending = write.catch(() => {});
    return write;
  }
  hearingCache(snapshot: Snapshot,model:unknown){
    const scope=JSON.stringify([model,snapshot.project_id,snapshot.version.branch,snapshot.version.head_commit||snapshot.version.sequence]);
    const cache=this.book.hearings??={};
    return {scope,read:(key:string)=>cache[key],write:async(key:string,text:string)=>{
      cache[key]=text;
      while(Object.keys(cache).length>80)delete cache[Object.keys(cache)[0]];
      await this.flush();
    }};
  }
  get verification() {
    return (this.book.verification ??= { measurements: [], vocal: {} });
  }
  private snapshot?: Snapshot;
  sync(snapshot: Snapshot) {
    const scope=scopeOf(snapshot);
    if (this.book.memoryScope && this.book.memoryScope!==scope) {
      this.book.feedback=[];
      this.book.brief=[];
      this.book.recent=[];
      this.book.evidence=[];
      for(const issue of this.book.failures){delete issue.note;delete issue.summary;}
    }
    this.book.memoryScope=scope;
    this.snapshot = snapshot;
  }
  status() {
    return this.snapshot && this.ids.short(verification(this.verification, this.snapshot));
  }
  async mediaJob<T>(
    snapshot: Snapshot,
    id: string,
    kind: string,
    run: () => Promise<T>,
    inspect: (result: T) => Row | undefined,
  ): Promise<T> {
    const jobs = (this.book.jobs ??= []);
    const job: Row = {
      id,
      kind,
      project: snapshot.project_id,
      version: snapshot.version,
      status: "running",
      started: Date.now(),
    };
    jobs.push(job);
    this.book.jobs = jobs.filter((x, i) => x.status === "running" || i >= jobs.length - 24);
    await this.flush();
    try {
      const result = await run();
      const value = inspect(result);
      job.status = executionFailure(value) ? "failed" : value?.status === "queued" ? "queued" : "complete";
      job.receipts = value?.receipts ?? (value?.receipt_id ? [{ id: value.receipt_id }] : []);
      return result;
    } catch (e) {
      job.status = "interrupted";
      throw e;
    } finally {
      job.ms = Date.now() - job.started;
      await this.flush();
      await this.log({ kind: "media_job", job });
    }
  }
  // Wrap the actual dispatch, after batching. Awaiting a disk write inside
  // each studio call would split Promise.all into separate transactions.
  async dispatch(
    host: Invoke,
    snapshot: Snapshot,
    method: string,
    data: Row,
    context?: { script: string; operation?: string; fingerprint: string },
  ) {
    if (!["tool", "edits", "prepares", "reads"].includes(method)) return host(method, data);
    const calls: Row[] = method === "tool" ? [data] : data.calls;
    if (method === "reads" && !calls.some((c) => c.name === "render_and_analyze")) return host(method, data);
    const actions = (this.book.actions ??= []);
    const batch = calls.map(
      ({ callId, name, input }) =>
        ({
          id: randomUUID(),
          callId,
          tool: name,
          script: context?.script,
          operation: context?.operation,
          project: snapshot.project_id,
          base: snapshot.version,
          started: Date.now(),
          inputHash: digest(JSON.stringify(input ?? {})),
          track: input?.track_id ?? (typeof input?.target === "string" ? input.target : undefined),
          clip: input?.clip_id,
          status: "unconfirmed",
        }) as Row,
    );
    const blocked=batch.some((item,i)=>{
      if(method==="reads"||method==="prepares"||calls[i].input?.preview===true)return false;
      if(item.tool==="apply_project_edits"&&calls[i].input?.operation_id)return false;
      if(method==="tool"&&!this.writes.has(item.tool))return false;
      return actions.some(a=>a.project===item.project&&a.base.branch===item.base.branch&&a.status==="unconfirmed"&&a.interrupted&&a.tool===item.tool&&a.inputHash===item.inputHash);
    });
    if(blocked)
      throw Error("结果待核对。请先查历史及目标实体，勿重复提交同一写入。");
    actions.push(...batch);
    await this.flush();
    let result;
    try{result=await host(method,data)}catch(e){
      for(const a of batch)a.interrupted=true;
      await this.flush();throw e;
    }
    const rows = method === "tool" ? [result] : result;
    if (!Array.isArray(rows) || rows.length !== batch.length) throw Error("Incomplete batch receipts");
    for (const [index, item] of batch.entries()) {
      const row = rows[index];
      const version = row?.committed_version;
      item.version = version;
      item.status = version ? "committed" : executionFailure(row) ? "failed" : "returned";
      item.reason=executionFailure(row)?.slice(0,300);
      if(row?.error_code==="outcome_unknown"){item.status="unconfirmed";item.interrupted=true;}
      if(version)for(const a of actions){
        if(a.interrupted&&a.status==="unconfirmed"&&a.tool===item.tool&&a.project===item.project&&a.base.branch===item.base.branch&&a.inputHash===item.inputHash){
          a.status="reconciled";a.version=version;
        }
      }
      item.finished = Date.now();
      if (context?.operation && version) {
        const operations = (this.book.operations ??= {});
        const prior = operations[context.operation]?.commits ?? [];
        operations[context.operation] = {
          digest: context.fingerprint,
          commits: [...new Set([...prior, version.revision])],
          partial: true,
        };
      }
    }
    this.book.actions = this.book.actions.filter(
      (a, i, list) => a.status === "unconfirmed" || i >= list.length - 40,
    );
    await this.flush();
    await this.log({ kind: "dispatch", actions: batch });
    return result;
  }
  recall() {
    const {recent, failures, scripts } = this.book;
    const off=this.snapshot?.composition?.intent==="off";
    return {
      commission:off?undefined:this.book.brief?.filter(b=>b.branch===this.snapshot?.version.branch).slice(0,1),
      userRequests:off?undefined:this.book.brief?.filter(b=>b.branch===this.snapshot?.version.branch).slice(-3),
      preferences:off?undefined:this.book.feedback?.filter(r=>!this.snapshot||r.branch===this.snapshot.version.branch).slice(-4),
      notes:this.snapshot?retrieve(this.snapshot):[],
      recent:off?[]:recent.filter(r=>!this.snapshot||r.branch===this.snapshot.version.branch),
      failures: failures.filter(r=>!this.snapshot||r.branch===this.snapshot.version.branch)
        .filter((f) => !["resolved", "obsolete"].includes(f.status))
        .slice(-6)
        .map(this.publicIssue),
      resolved: failures.filter(r=>!this.snapshot||r.branch===this.snapshot.version.branch)
        .filter((f) => ["resolved", "obsolete"].includes(f.status))
        .slice(-3)
        .map(this.publicIssue),
      evidence: this.book.evidence?.filter(r=>!this.snapshot||r.branch===this.snapshot.version.branch).slice(-4),
      scripts: Object.keys(scripts),
      mediaJobs: this.book.jobs
        ?.filter(
          (j) =>
            j.project === this.snapshot?.project_id && j.version.branch === this.snapshot?.version.branch,
        )
        .slice(-6)
        .map((j) => ({
          id: j.id,
          kind: j.kind,
          revision: j.version.revision,
          status: j.status,
          ms: j.ms,
          receipts: j.receipts?.slice(-2),
        })),
      aliases: this.book.bindings,
      verification: this.status(),
      recovery: this.recovery(),
    };
  }
  recovery(forUi=false) {
    const s = this.snapshot;
    if (!s) return;
    const visible = this.book.actions?.filter(
      (a) => a.project === s.project_id && a.base.branch === s.version.branch,
    );
    if (!visible?.length && !this.book.feedback?.length) return;
    const view={
      head: s.version.revision,
      pending: (visible??[])
        .filter((a) => a.status === "unconfirmed")
        .slice(-8)
        .map((a) => ({
          id: a.id,callId:a.script??a.callId,
          tool: a.tool,
          track: a.track,
          clip: a.clip,
          base: a.base.revision,
          headChanged: !sameHead(a.base, s.version),
          hint: "Outcome unknown. Check history and current state before retry.",
        })),
      feedback:s.composition?.intent==="off"?undefined:this.book.feedback?.filter(r=>r.branch===s.version.branch).slice(-6),
      failed:(visible??[]).filter(a=>a.status==="failed").slice(-5).map(a=>({tool:a.tool,callId:a.script??a.callId,reason:a.reason})),
      recent: (visible??[])
        .filter((a) => a.status === "committed" || (a.tool === "create_checkpoint"&&a.status==="returned"))
        .slice(-5)
        .map((a) => ({
          tool: a.tool,callId:a.script??a.callId,
          status: a.status,
          revision: a.version?.revision,
          current: a.version && sameHead(a.version, s.version),
        })),
    };
    return forUi ? view : this.ids.short(view);
  }

  private publicIssue({ signature, ...record }: Row) {
    return record;
  }
  memory(input: Row, task: Record<string, string> = {}) {
    const { key, value, issue, status } = input;
    if (input.hearing !== undefined) {
      if (issue || !this.snapshot) throw Error("Choose a hearing receipt on the active project");
      return { task, result: reviewHearing(this.verification, this.snapshot, this.ids.full(input.hearing), status, value) };
    }
    if (issue || status) {
      const failure = this.book.failures.find((f) => f.id === issue);
      if (!["open", "investigating", "blocked", "bypassed", "resolved", "obsolete"].includes(status))
        throw Error("Choose open, investigating, blocked, bypassed, resolved or obsolete");
      if (!failure || typeof value !== "string" || !value.trim())
        throw Error("Provide an issue ID and evidence as value");
      failure.status = status;
      failure.note = value.slice(0, 400);
      return { task, result: { ok: true, issue: this.publicIssue(failure) } };
    }
    if (key === undefined && value === undefined)
      return { task, result: { ...this.recall(), task_notes: task } };
    if (typeof key !== "string" || !key.trim() || Object.hasOwn(Object.prototype, key))
      throw Error("Invalid key");
    const structured = ["goal", "constraints", "phase", "decisions", "open_issues", "next"].includes(key);
    if (!structured || input.scope) throw Error("Use a scoped creative note");
    if (value === undefined)
      return {task,result:{key,value:task[key]??null}};
    if (typeof value !== "string") throw Error("Provide key and value");
    task = updateWork(task, { [key]: value });
    return { task, result: { key, saved: !!value.trim() } };
  }

  async memo(input:Row, task:Record<string,string>={},request:Invoke) {
    if(!input.scope && (!input.key || input.issue || input.hearing || ["goal","constraints","phase","decisions","open_issues","next"].includes(input.key)))
      return this.memory(input,task);
    const s=this.snapshot;
    if(!s?.creativeMemory || s.composition?.intent==="off")throw Error("Creative memory unavailable");
    const {key,value,scope="branch",expires_at}=input;
    const target=input.target?this.ids.full(input.target):undefined;
    const entries=s.creativeMemory.entries.filter(e=>e.note.scope===scope&&e.note.target===target);
    if(value===undefined) {
      const note=entries.find(e=>e.note.key===key)?.note;
      const result=key?{key,value:note?.value??null}:{keys:entries.map(e=>e.note.key)};
      return {task,result};
    }
    if(typeof key!=="string"||typeof value!=="string")throw Error("Specify a key and a plain text value");
    const updated=await request("memo",{revision:s.creativeMemory.revision,note:{scope,key,value,target,expires_at,pinned:false}});
    s.creativeMemory=updated;
    await this.log({kind:"memory",scope,action:updated.action,entries:updated.entries.length});
    return {task,result:{key,scope,action:updated.action}};
  }
  record(
    snapshot: Snapshot,
    summary: string,
    commits: number[],
    error?: unknown,
    evidence?: Row,
    retry?: unknown,
  ) {
    const { book } = this;
    const record = {
      summary: summary.slice(0, 220),
      branch: snapshot.version.branch,
      revision: commits.at(-1) ?? snapshot.version.revision,
    };
    if (commits.length) book.recent = [...book.recent, record].slice(-6);
    const signature =
      retry && !commits.length
        ? digest(
            JSON.stringify([
              snapshot.project_id,
              record.branch,
              snapshot.version.head_commit ?? [snapshot.version.session_id, snapshot.version.sequence],
              retry,
            ]),
          )
        : undefined;
    const prior = signature
      ? [...book.failures]
          .reverse()
          .find((f) => f.signature === signature && !["resolved", "obsolete"].includes(f.status))
      : undefined;
    let id;
    if (error) {
      id = prior?.id ?? randomUUID().slice(0, 8);
      if (prior) book.failures.splice(book.failures.indexOf(prior), 1);
      book.failures.push({
        ...prior,
        ...record,
        id,
        signature,
        status: prior?.status ?? "open",
        attempts: (prior?.attempts ?? 0) + 1,
        error: summarize(error, 800),
      });
      if(book.failures.length>64) {
        const retired=book.failures.findIndex(f=>["obsolete","resolved"].includes(f.status));
        book.failures.splice(Math.max(0,retired),1);
      }
    } else if (prior) {
      prior.status = "resolved";
      prior.note = "Identical operation succeeded on the same project version.";
    }
    if (evidence) book.evidence = [...(book.evidence ?? []), { ...record, ...evidence }].slice(-8);
    return id;
  }
}
