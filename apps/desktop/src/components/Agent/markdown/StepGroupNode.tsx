import { currentLocale, tr, useLocale } from "../../../i18n/index.ts";
import {
  Activity,
  BarChart3,
  CheckCircle2,
  ChevronRight,
  Copy,
  Clock,
  FileText,
  GitBranch,
  Loader2,
  Mic,
  Music,
  Pencil,
  Plug,
  Search,
  Sliders,
  Terminal,
  XCircle,
} from "lucide-react";
import { copyText, item, openMenu } from "../../Studio/menuActions";
import { memo, useMemo, useState } from "react";
import type { ProjectVersion } from "../../../types/schema";
import { useAgentStore, type Trace } from "../agentStore";
import { EffectCard } from "../EffectCard";
import { inspectStep } from "../../../store/studioLink";
import { effectTitle,actions } from "../receipt";
import { ProposalReview } from "../ProposalAudio";
import { approvalTitle } from "../approvalTitle";
import { ApprovalChanges } from "../ApprovalChanges";
import type { ChatNode } from "../turnDocument";
import { formatToolCall, summarizeStep, type ToolCategory } from "./toolFormatter";

type StepChatNode = Extract<ChatNode, { kind: "step" }>;

function CategoryIcon({ category, running }: { category: ToolCategory; running?: boolean }) {
  if (running) return <Loader2 size={13} className="chat-spin" />;
  switch (category) {
    case "read":
      return <FileText size={13} />;
    case "search":
      return <Search size={13} />;
    case "edit":
      return <Pencil size={13} />;
    case "notes":
      return <Music size={13} />;
    case "mix":
      return <Sliders size={13} />;
    case "plugin":
      return <Plug size={13} />;
    case "vocal":
      return <Mic size={13} />;
    case "history":
      return <GitBranch size={13} />;
    case "audio":
      return <Activity size={13} />;
    case "chart":
      return <BarChart3 size={13} />;
    default:
      return <Terminal size={13} />;
  }
}

function resolveEffectiveState(
  tool: Trace,
  active: boolean,
  projectVersion: ProjectVersion | null
): Trace["state"] {
  const reviewed = tool.reviewedVersion;
  if (
    active &&
    tool.state === "pending" &&
    reviewed &&
    projectVersion &&
    (reviewed.session_id !== projectVersion.session_id || reviewed.sequence !== projectVersion.sequence)
  ) {
    return "stale";
  }
  return tool.state;
}

// Streaming markdown may remount a step. Preserve disclosure state for this visible transcript.
const disclosures = new Map<string,boolean>();
function useDisclosure(key:string){
  const [current,setOpen]=useState(()=>({key, open:disclosures.get(key)??false}));
  const open = current.key === key ? current.open : disclosures.get(key) ?? false;
  return [open,()=>{
    disclosures.set(key,!open);
    if(disclosures.size>2048)disclosures.delete(disclosures.keys().next().value!);
    setOpen({key, open:!open});
  }] as const;
}

function stepActions(tool: Trace) {
  return [
    [item(Activity, tr("effects.details"), () => inspectStep({ call: tool.callId, step: tool.step }))],
    [
      item(Copy, tr("context.toolsInfo"), () => copyText(tool.name)),
      item(Copy, tr("context.copyId"), () => copyText(tool.callId)),
      !!tool.summary && item(FileText, tr("context.copySummary"), () => copyText(tool.summary!)),
    ],
  ];
}


type NoteRow = { id:string; pitch:number; start_beat:number; global_start_beat?:number; duration_beats:number; velocity:number; channel?:number };
type ClipRow = { name?:string; clip_name?:string; start_beat?:number; clip_start_beat?:number;
  notes?:NoteRow[]; content?:{notes?:NoteRow[]} };
const NoteDetails = memo(function NoteDetails({ tool }: { tool:Trace }) {
  useLocale();
  if (!["get_clip","get_vocal_clip","query_notes"].includes(tool.name)) return null;
  const data = tool.result as (ClipRow & {clip?:ClipRow; tracks?:{clips?:ClipRow[]}[]}) | undefined;
  if (!data) return null;
  const clips = data.tracks?.flatMap(t => t.clips ?? []) ?? [data.clip ?? data];
  const notes = clips.flatMap(c => {
    const offset = c.start_beat ?? c.clip_start_beat;
    const entries = c.notes ?? c.content?.notes;
    return Array.isArray(entries) ? entries
      .filter(n => typeof n?.id === "string" && [n.start_beat,n.duration_beats,n.velocity].every(Number.isFinite))
      .map(n => ({ ...n, absolute: n.global_start_beat ?? (offset == null ? undefined : offset + n.start_beat),
        clip: c.name ?? c.clip_name })) : [];
  });
  if (!notes.length) return null;
  const beat = (v:number) => Number(v.toFixed(5));
  return <details className="chat-step-raw">
    <summary>{tr("agent.notes", { total: notes.length })}</summary>
    <div className="chat-note-grid"><table>
      <thead><tr><th>{tr("common.note")}</th><th>{tr("common.pitch")}</th><th>{tr("agent.clipBeat")}</th><th>{tr("agent.projectBeat")}</th><th>{tr("agent.duration")}</th><th>{tr("common.velocity")}</th><th>{tr("common.channel")}</th></tr></thead>
      <tbody>{notes.map(n => <tr key={n.id} title={n.clip}>
        <td title={n.id}>{n.id.slice(-6)}</td><td>{n.pitch}</td><td>{beat(n.start_beat)}</td>
        <td>{n.absolute == null ? "—" : beat(n.absolute)}</td><td>{beat(n.duration_beats)}</td>
        <td title={String(n.velocity)}>{Number(n.velocity.toFixed(4))}</td><td>{n.channel ?? 1}</td>
      </tr>)}</tbody>
    </table></div>
  </details>;
});

function ToolDetailBlock({ tool }: { tool: Trace }) {
  const formatted = formatToolCall(tool);
  const receipt = tool.result as { diffs?: Trace["diffs"] } | undefined;
  const changes = receipt?.diffs ?? tool.diffs;
  const hasPayload = tool.input != null || tool.result != null;
  if (!formatted.errorNote && !changes?.length && !hasPayload) return null;

  return (
    <div className="chat-step-detail">
      {formatted.errorNote && (
        <p className="chat-step-error-note" data-failed={tool.state === "failed" || tool.state === "partial" || undefined}>
          {formatted.errorNote}
        </p>
      )}
      {changes?.length ? (
        <details className="chat-step-raw">
          <summary>{tr("proposals.reviewOriginal", { n: changes.length })}</summary>
          <ul className="chat-step-diffs">
            {changes.map((diff, idx) => <li key={idx}>{diff.summary}</li>)}
          </ul>
        </details>
      ) : null}
      {tool.name==="execute_script"&&<small>{tr("inspector.plan", { summary: (tool.input as {summary?:string})?.summary??tr("agent.execute") })}</small>}
      <EffectCard tool={tool} expanded/>
      <button className="ux-details-link" onClick={()=>inspectStep({call:tool.callId,step:tool.step})}>{tr("effects.details")}</button>
      <NoteDetails tool={tool} />
      {hasPayload && (
        <details className="chat-step-raw">
          <summary>{tr("agent.details")}</summary>
          {tool.startedAt != null && tool.queuedAt != null && <div>{tr("agent.queueTime", { ms: tool.startedAt - tool.queuedAt })}
            {tool.finishedAt != null && <>{tr("agent.runTime", { ms: tool.finishedAt - tool.startedAt })}</>}</div>}
          {tool.bytes && <div>{tr("agent.bytes", { raw: tool.bytes.raw.toLocaleString(currentLocale()), model: tool.bytes.model.toLocaleString(currentLocale()) })}</div>}
          {tool.input != null && <pre>{JSON.stringify(tool.input, null, 2)}</pre>}
          {tool.questionAnswer != null && <pre>{JSON.stringify(tool.questionAnswer,null,2)}</pre>}
          {tool.result != null && <pre>{JSON.stringify(tool.result, null, 2)}</pre>}
        </details>
      )}
    </div>
  );
}

function hasApproval(tool: Trace) {
  return tool.approvalId != null || Boolean(tool.proposal);
}

function ApprovalBlock({
  tool,
  active,
  projectVersion,
}: {
  tool: Trace;
  active: boolean;
  projectVersion: ProjectVersion | null;
}) {
  const decide = useAgentStore((state) => state.decide);
  const stopping = useAgentStore((state) => state.run?.cancelRequested);
  const effectiveState = resolveEffectiveState(tool, active, projectVersion);
  const actionable = active && effectiveState === "pending" && tool.approvalId != null;
  const submitting = Boolean(stopping || tool.decisionRequested !== undefined);

  const formatted = formatToolCall({ ...tool, state: effectiveState });
  const { title, description, warnings } = approvalTitle(tool);
  const badgeText =
    effectiveState === "pending"
      ? tr("agent.waitingConfirmation")
      : effectiveState === "stale"
        ? tr("agent.stale")
        : effectiveState === "running" && tool.proposal && (!tool.proposalPreview || tool.proposalPreview.loading)
          ? tr("agent.preview")
          : effectiveState === "complete"
            ? tr("agent.accepted")
            : effectiveState === "denied"
              ? tr("agent.rejected")
              : effectiveState === "cancelled"
                ? tr("common.cancelled")
                : effectiveState === "failed" || effectiveState === "partial"
                  ? tr("agent.failed")
                  : formatted.statusLabel;

  return (
    <div className="chat-approval-card" data-state={effectiveState}>
      <div className="chat-approval-head">
        <span>{title}</span>
        <span className="review-status">{badgeText}</span>
      </div>
      {!tool.proposal && <ApprovalChanges tool={tool} description={description} warnings={warnings} />}
      {formatted.errorNote && <p className="chat-step-error-note">{formatted.errorNote}</p>}
      {tool.proposal ? (
        <ProposalReview tool={tool} actionable={actionable} submitting={submitting} />
      ) : actionable ? (
        <div className="chat-approval-actions">
          <button
            type="button"
            className="pill-btn compact danger"
            disabled={submitting}
            onClick={() => void decide(tool.approvalId!, false)}
          >
            {tr("proposals.reject")}
          </button>
          <button
            type="button"
            className="pill-btn compact cta"
            disabled={submitting}
            onClick={() => void decide(tool.approvalId!, true)}
          >
            {tr("agent.approve")}
          </button>
        </div>
      ) : null}
      {!actionable && tool.result != null && <div className="review-receipt">
        <EffectCard tool={tool} expanded />
        <button className="ux-details-link" onClick={() => inspectStep({ call: tool.callId, step: tool.step })}>{tr("effects.details")}</button>
      </div>}
    </div>
  );
}

function StepToolRow({
  single,
  tool,
  active,
  projectVersion,
}: {
  tool: Trace;
  active: boolean;
  projectVersion: ProjectVersion | null;
  single: boolean;
}) {
  const [open, toggle] = useDisclosure("row:"+tool.callId);
  const effectiveState = resolveEffectiveState(tool, active, projectVersion);
  const formatted = formatToolCall({ ...tool, state: effectiveState });
  const isError = effectiveState === "failed" || effectiveState === "partial";

  return (
    <div className="chat-step-item" data-state={effectiveState}
      onContextMenu={event => openMenu(event, [
        [!single && item(ChevronRight, tr(open ? "context.collapseDetails" : "context.expand"), toggle)],
        ...stepActions(tool),
      ])}>
      <button
        type="button"
        style={single ? { display: "none" } : undefined}
        className="chat-step-row"
        aria-expanded={open}
        onClick={toggle}
      >
        <span className="chat-step-row-icon" aria-hidden="true">
          {effectiveState === "running" ? (
            <Loader2 size={12} className="chat-spin" />
          ) : isError || tool.listening?.status === "unconfirmed" ? (
            <XCircle size={12} />
          ) : effectiveState === "pending" || tool.listening?.status === "queued" ? (
            <Clock size={12} />
          ) : (
            <CheckCircle2 size={12} />
          )}
        </span>
        <span className="chat-step-row-title" data-source={tool.name === "set_track_source" || undefined} title={formatted.title}>
          {effectTitle(tool)??formatted.title}
        </span>
        {formatted.errorNote && !open && (
          <span className="chat-step-row-err" title={formatted.errorNote}>
            {formatted.errorNote}
          </span>
        )}
        <span className="chat-step-row-meta mono">
          {formatted.meta ?? formatted.statusLabel}
        </span>
      </button>
      {(single || open) && <ToolDetailBlock tool={tool} />}
    </div>
  );
}

export const StepGroupNode = memo(function StepGroupNode({
  node,
  trace,
  active,
  projectVersion,
}: {
  node: StepChatNode;
  trace: Trace[];
  active: boolean;
  projectVersion: ProjectVersion | null;
}) {
  useLocale();

  const stepTools = useMemo(() => {
    const map = new Map(trace.map((item) => [item.callId, item]));
    return node.callIds
      .map((id) => map.get(id))
      .filter((item): item is Trace => item !== undefined);
  }, [node.callIds, trace]);
  const approvals = stepTools.filter(hasApproval);
  const pending = approvals.some(t => t.state === "pending" || t.state === "running");
  const [expanded, setExpanded] = useDisclosure("step:" + node.callIds[0] + (pending ? ":approving" : approvals.length ? ":reviewed" : ""));

  if (!stepTools.length) return null;

  const summary = summarizeStep(stepTools);
  const timed = stepTools.filter(t => t.startedAt != null && t.finishedAt != null);
  const start = Math.min(...timed.map(t => t.startedAt!));
  const elapsed = Math.max(1, ...timed.map(t => t.finishedAt! - start));
  const title = summary.isSingle && approvals.length
    ? formatToolCall(stepTools[0]).statusLabel + " · " + approvalTitle(stepTools[0]).title
    : summary.isSingle ? effectTitle(stepTools[0]) ?? summary.title : summary.title;
  const visibleApprovals = approvals.filter(tool => expanded || (active && (tool.state === "pending" || tool.state === "running")));
  const standalone = summary.isSingle && active && pending;

  return (
    <section
      className="chat-step"
      data-running={summary.runningCount > 0 || undefined}
      data-failed={summary.failedCount > 0 || undefined}
      data-expanded={expanded || undefined}
      onContextMenu={event => openMenu(event, [
        ...standalone ? [] : [[item(ChevronRight, tr(expanded ? "context.collapseDetails" : "context.expand"), setExpanded)]],
        ...summary.isSingle ? stepActions(stepTools[0]) : [
          [item(Activity, tr("effects.details"), () => inspectStep({ step: stepTools[0].step }))],
          [item(Copy, tr("context.copySummary"), () => copyText(title))],
        ],
      ])}
    >
      {!standalone && <button
        type="button"
        className="chat-step-head"
        aria-expanded={expanded}
        onClick={setExpanded}
      >
        <span className="chat-step-icon" aria-hidden="true">
          <CategoryIcon category={summary.category} running={summary.runningCount > 0} />
        </span>
        <span
          className="chat-step-title"
          data-source={(summary.isSingle && stepTools[0]?.name === "set_track_source") || undefined}
          title={title}
        >
          {title}
        </span>
        {summary.meta && (
          <span
            className={`chat-step-meta mono${summary.failedCount > 0 ? " has-error" : ""}`}
          >
            {summary.meta}
          </span>
        )}
        <ChevronRight size={13} className="chat-chev" />
      </button>}

      {!expanded && approvals.length === 0 && stepTools.filter(t=>t.name==="execute_script"&&actions(t).some(a=>a.revision!=null||a.audit?.render||a.audit?.listen||a.audit?.checkpoint)).map(t=><EffectCard key={t.callId} tool={t}/>)}
      {expanded && (timed.length > 1 || stepTools.length > approvals.length) && (
        <div className="chat-step-rail">
          {timed.length > 1 && <details className="chat-step-raw">
            <summary>{tr("agent.timeline", { ms: elapsed.toLocaleString(currentLocale()) })}</summary>
            {timed.map(t => {
              const duration = t.finishedAt! - t.startedAt!;
              return <div key={t.callId} title={formatToolCall(t).title}>
                {t.name} · {duration} ms
                <div className="chat-timing-bar" style={{ left: (100 * (t.startedAt! - start) / elapsed) + "%",
                  width: (100 * duration / elapsed) + "%" }} />
              </div>;
            })}
          </details>}
          {stepTools.filter(tool => !hasApproval(tool)).map((tool) => (
              <StepToolRow
                single={summary.isSingle}
                key={tool.callId}
                tool={tool}
                active={active}
                projectVersion={projectVersion}
              />
            ))}
        </div>
      )}

      {visibleApprovals.map((tool) => (
        <ApprovalBlock
          key={tool.callId}
          tool={tool}
          active={active}
          projectVersion={projectVersion}
        />
      ))}
    </section>
  );
});
