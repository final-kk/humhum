import { tr, useLocale } from "../../i18n/index.ts";
import {
  Activity,
  Download,
  Copy, GitMerge,
  GitBranch,
  Layers,
  Music,
  Sliders,
  Sparkles,
  TrendingUp,
} from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { memo, useState, type ReactNode } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore, type BottomTab } from "../../store/projectStore";
import { Overview } from "../Timeline/Overview";
import { ExecutionInspector } from "../Agent/ExecutionInspector";
import { PerformancePanel } from "./PerformancePanel";
import { MixerConsole } from "../Mixer/MixerConsole";
import { PianoRollEditor } from "../PianoRoll/PianoRollEditor";
import { TelemetryPanel } from "../Telemetry/TelemetryPanel";
import { CreationWorkspace } from "./CreationWorkspace";
import { AutomationPanel, ConstraintsPanel, ExportPanel, SoundLibrary } from "./ExtendedDock";
import { ProjectHistoryPanel } from "./ProjectHistoryPanel";

export const dockMeta: Record<BottomTab, { label: string; desc: string; icon: ReactNode }> = {
  overview: { get label() { return tr("dock.overview"); }, get desc() { return tr("dock.overviewHint"); }, icon: <Layers size={13} /> },
  inspector: { get label() { return tr("dock.inspector"); }, get desc() { return tr("dock.inspectorHint"); }, icon: <GitBranch size={13} /> },
  performance: { get label() { return tr("dock.performance"); }, get desc() { return tr("dock.performanceHint"); }, icon: <Activity size={13} /> },
  creation: { get label() { return tr("dock.creative"); }, get desc() { return tr("dock.creativeHint"); }, icon: <Sparkles size={13} /> },
  "piano-roll": { get label() { return tr("dock.pianoRoll"); }, get desc() { return tr("dock.pianoRollHint"); }, icon: <Music size={13} /> },
  mixer: { get label() { return tr("dock.mixer"); }, get desc() { return tr("dock.mixerHint"); }, icon: <Sliders size={13} /> },
  telemetry: { get label() { return tr("dock.analysis"); }, get desc() { return tr("dock.analysisHint"); }, icon: <Activity size={13} /> },
  "sound-library": { get label() { return tr("dock.sounds"); }, get desc() { return tr("dock.soundsHint"); }, icon: <Music size={13} /> },
  constraints: { get label() { return tr("dock.constraints"); }, get desc() { return tr("dock.constraintsHint"); }, icon: <Layers size={13} /> },
  history: { get label() { return tr("dock.history"); }, get desc() { return tr("dock.historyHint"); }, icon: <GitBranch size={13} /> },
  automation: { get label() { return tr("dock.automation"); }, get desc() { return tr("dock.automationHint"); }, icon: <TrendingUp size={13} /> },
  "export-master": { get label() { return tr("dock.master"); }, get desc() { return tr("dock.masterHint"); }, icon: <Download size={13} /> },
};

export const DOCK_TABS = Object.keys(dockMeta) as BottomTab[];

export function isBottomTab(value: string | null): value is BottomTab {
  return value !== null && Object.hasOwn(dockMeta, value);
}

export function dockLabels() {
  return Object.fromEntries(DOCK_TABS.map((id) => [id, dockMeta[id].label])) as Record<BottomTab, string>;
}

export const dockIcons = Object.fromEntries(
  DOCK_TABS.map((id) => [id, dockMeta[id].icon])
) as Record<BottomTab, ReactNode>;

export function BranchPanel() {
  const project = useProjectStore(
    useShallow((s) => ({
      branches: s.branches,
      activeBranch: s.activeBranch,
      manageBranch: s.manageBranch,
    }))
  );
  const [name, setName] = useState("");
  return (
    <div className="ui-col">
      {project.branches.map((branch) => (
        <div
          className={`set-row branch-row ${branch === project.activeBranch ? "active" : ""}`}
          key={branch}
          onContextMenu={e => openMenu(e, [
            [
              item(GitBranch, tr("dock.switch"), () => project.manageBranch({ type: "switch", name: branch }),
                { checked: project.activeBranch === branch, disabled: project.activeBranch === branch }),
              branch !== project.activeBranch && item(GitMerge, tr("dock.merge", { branch: project.activeBranch }),
                () => project.manageBranch({ type: "merge", source_branch: branch })),
            ],
            [item(Copy, tr("context.copyName"), () => copyText(branch))],
          ])}
        >
          <span className="mono ui-row-tight ui-fw-bold">
            <GitBranch size={13} />
            {branch}
          </span>
          <div className="ui-row-tight">
            {branch === project.activeBranch ? (
              <span className="badge badge-accent">{tr("dock.current")}</span>
            ) : (
              <button className="pill-btn compact" onClick={() => void project.manageBranch({ type: "switch", name: branch })}>
                {tr("dock.switch")}
              </button>
            )}
            {branch !== project.activeBranch && (
              <button
                className="pill-btn compact active"
                onClick={() => void project.manageBranch({ type: "merge", source_branch: branch })}
              >
                {tr("dock.merge", { branch: project.activeBranch })}
              </button>
            )}
          </div>
        </div>
      ))}
      <form
        className="ui-row ui-mt-1"
        onSubmit={(event) => {
          event.preventDefault();
          if (!name.trim()) return;
          void project.manageBranch({ type: "create", name: name.trim(), switch_to: false });
          setName("");
        }}
      >
        <input
          aria-label={tr("dock.branchName")}
          placeholder={tr("dock.branchPlaceholder")}
          className="input-box mono ui-flex-1"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
        <button className="pill-btn cta" disabled={!name.trim()}>
          {tr("dock.createBranch")}
        </button>
      </form>
    </div>
  );
}

export const BranchRevisionBadge = memo(function BranchRevisionBadge() {
  useLocale();
  const { activeBranch, revision } = useProjectStore(
    useShallow((s) => ({
      activeBranch: s.activeBranch,
      revision: s.revision,
    }))
  );
  return (
    <span className="mono">
      {activeBranch} · r{revision}
    </span>
  );
});

export const DockPanel = memo(function DockPanel({
  tab,
  detached = false,
}: {
  tab: BottomTab;
  detached?: boolean;
}) {
  useLocale();
  if (tab === "overview") return <Overview />;
  if (tab === "inspector") return <ExecutionInspector />;
  if (tab === "performance") return <PerformancePanel />;
  if (tab === "creation") return <CreationWorkspace />;
  if (tab === "piano-roll") return <PianoRollEditor />;
  if (tab === "mixer") return <MixerConsole mode={detached ? "detached" : "docked"} />;
  if (tab === "telemetry") return <TelemetryPanel />;
  if (tab === "history") {
    return (
      <div className="tel-layout">
        <div className="tel-panel">
          <strong className="ui-fs-md">{tr("dock.manageBranches")}</strong>
          <BranchPanel />
        </div>
        <ProjectHistoryPanel />
      </div>
    );
  }
  if (tab === "constraints") return <ConstraintsPanel />;
  if (tab === "sound-library") return <SoundLibrary />;
  if (tab === "export-master") return <ExportPanel />;
  return <AutomationPanel />;
});
