import { tr } from "../../i18n/index.ts";
import type { Trace } from "./agentStore";
import { readableSummary, toolSpec } from "./markdown/toolFormatter.ts";
import { actionLabel } from "./receipt.ts";
import { categories } from "./approvalReview.ts";

type ApprovalTitle = { title: string; description?: string; warnings: string[] };

function fields(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

function text(value: unknown) {
  return typeof value === "string" ? value.trim() : "";
}

function historyTarget(value: unknown) {
  const { type, name, hash } = fields(value);
  if (type === "checkpoint" && text(name)) return tr("actions.targetCheckpoint", { name });
  if (type === "commit" && text(hash)) return tr("actions.targetCommit", { hash: text(hash).slice(0, 12) });
  if (type === "branch") return text(name);
  return text(value);
}

function deletionWarning(tool: Trace, input: Record<string, unknown>) {
  // Group selection can change. The host review owns counts for the selected edits.
  if (tool.proposal || tool.review) return;
  const steps = tool.name === "apply_project_edits" && Array.isArray(input.steps)
    ? input.steps : [{ tool: tool.name, args: input }];
  const items = new Set<string>();
  for (const step of steps) {
    const args = fields(step?.args);
    const kind = step?.tool === "edit_arrangement" ? args.type : step?.tool;
    if (kind === "delete_track" || kind === "delete_section" || kind === "delete_clip" || kind === "delete_notes") {
      const label = actionLabel(kind);
      if (label) items.add(label);
    } else if (kind === "edit_timeline_range" && fields(args.operation).action === "delete") {
      items.add(tr("actions.deleteRange"));
    }
  }
  if (items.size) return tr("actions.deletions", { items: [...items].join(tr("common.listSeparator")) });
}

export function approvalTitle(tool: Trace): ApprovalTitle {
  const { name, reviewedVersion: version } = tool;
  const input = fields(tool.input);
  const title = actionLabel(name) ?? toolSpec(name).noun;
  const branch = version?.branch || tr("actions.currentBranch");
  const summary = readableSummary(tool.summary, name);
  const warnings: string[] = [];

  if (name === "create_checkpoint") {
    const target = historyTarget(input.target) ||
      (version ? `${branch} · r${version.revision}` : tr("actions.currentVersion"));
    const label = text(input.name) ? tr("actions.namedCheckpoint", { name: text(input.name), target }) : target;
    if (input.persist === true) warnings.push(tr("actions.saveCheckpoint"));
    return { title, description: [label, text(input.description)].filter(Boolean).join(" · "), warnings };
  }
  if (name === "move_branch_head") {
    const movement = tool.diffs?.[0]?.movement;
    const target = historyTarget(input.target);
    if (movement) {
      warnings.push(tr("actions.moveVersion", {
        branch: movement.branch, from: movement.from.slice(0, 12), to: movement.to.slice(0, 12),
      }));
      return { title, description: fields(input.target).type === "checkpoint" ? target : undefined, warnings };
    }
    warnings.push(summary ?? tr("actions.moveTarget", { branch, to: target }));
    return { title, warnings };
  }
  if (name === "branch_replace") {
    warnings.push(tr("actions.overwriteBranch", { source: text(input.source_branch), branch }));
    return { title, warnings };
  }
  if (name === "branch_switch" || name === "branch_create" || name === "branch_merge") {
    const target = name === "branch_merge" ? [text(input.source_branch), branch] : [historyTarget(input.from), text(input.name)];
    return { title, description: target.filter(Boolean).join(" → "), warnings };
  }

  // These host disclosures carry the actual model, resend policy, fees and storage choice.
  if (name === "judge_audio" || name === "listen") {
    warnings.push(summary ?? tr(name === "listen" ? "actions.sendAudio" : "actions.billableDecision"));
    return { title, warnings };
  }
  if (name === "synthesize_speech" || name === "generate_music_clip") {
    const disclosure = text(tool.diffs?.[0]?.summary);
    if (disclosure) warnings.push(disclosure);
    else {
      warnings.push(tr("actions.billableGeneration"));
      const music = fields(input.music);
      if (music.reference_id) warnings.push(tr("actions.sendReference"));
      if (music.store === true) warnings.push(tr("actions.storeRequest"));
    }
    return { title, warnings };
  }

  const deletion = deletionWarning(tool, input);
  if (deletion) warnings.push(deletion);
  if (name === "apply_project_edits") {
    const subset = tool.proposal && tool.reviewSelection && tool.reviewSelection.length !== tool.proposal.groups.length;
    const intent = subset ? undefined : summary ?? readableSummary(input.summary, name);
    if (intent && intent.length <= (/[\u3000-\u9fff]/u.test(intent) ? 20 : 42)) return { title: intent, warnings };
    if (tool.review) {
      const labels = categories(tool.review).map(c => c.label);
      const items = labels.join(tr("common.listSeparator"));
      if (labels.length && labels.length <= 3 && items.length <= 32) {
        return { title: tr("proposals.reviewTitle", { items }), description: intent, warnings };
      }
    }
    return { title: tr("actions.reviewEdits"), description: intent, warnings };
  }
  const destination = text(input.path) || text(input.destination_path);
  return { title, description: destination || (summary !== title ? summary : undefined), warnings };
}
