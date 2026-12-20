import { failureText } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { useImperativeHandle, useState, type Ref } from "react";
import { GitFork } from "lucide-react";
import { useAgentStore, type Turn } from "./agentStore";
import { useProjectStore } from "../../store/projectStore";
import { bridge } from "../../services/bridge";
import { StudioDialog } from "../Studio/StudioDialogs";
import type { HistoryComparison, ProjectVersion } from "../../types/schema";
import { endpoint } from "./fork";

export function ForkButton({ turn, reviewRef }: { turn: Turn; reviewRef?: Ref<() => void> }) {
  const fork = useAgentStore((s) => s.forkAt);
  const running = useAgentStore((s) => !!s.run);
  const [open, show] = useState(false);
  const [busy, wait] = useState(false);
  const [diff, set] = useState("");
  const [error, fail] = useState("");
  const [branch, name] = useState("");
  const [version, bind] = useState<ProjectVersion>();
  const from = endpoint(turn);
  async function review() {
    const v = useProjectStore.getState().projectVersion;
    if (!v) return;
    show(true);
    wait(true);
    fail("");
    set("");
    bind(v);
    try {
      if (!from?.head_commit) set(tr("fork.noBase"));
      else if (!v.head_commit) throw Error(tr("fork.noCommit"));
      else if (from.head_commit === v.head_commit) set(tr("fork.same"));
      else {
        const delta = await bridge.projectHistory<HistoryComparison>({
          type: "compare",
          args: {
            from: { type: "commit", hash: from.head_commit },
            to: { type: "commit", hash: v.head_commit },
          },
        });
        const list = [
          ...delta.added_tracks.map((t) => tr("fork.added") + t.name),
          ...delta.modified_tracks.map((t) => tr("fork.modified") + t.name),
          ...delta.removed_tracks.map((t) => tr("fork.removed") + t.name),
          ...delta.changed_project_fields,
        ];
        set(tr("fork.changes") + (list.join(tr("common.listSeparator")) || tr("fork.noDiff")) + tr("fork.earlier"));
      }
    } catch (e) {
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  async function create(separate: boolean) {
    if (!version) return;
    wait(true);
    fail("");
    try {
      let current = useProjectStore.getState().projectVersion;
      if (
        !current ||
        current.session_id !== version.session_id ||
        current.sequence !== version.sequence ||
        current.branch !== version.branch
      )
        throw Error(tr("fork.stale"));
      if (separate) {
        if (!from?.head_commit || !branch.trim()) throw Error(tr("fork.missing"));
        await useProjectStore.getState().manageBranch({
          type: "create",
          name: branch.trim(),
          from: { type: "commit", hash: from.head_commit },
          switch_to: true,
        });
        current = useProjectStore.getState().projectVersion;
        if (
          !current ||
          current.session_id !== version.session_id ||
          current.branch !== branch.trim() ||
          current.head_commit !== from.head_commit
        )
          throw Error(failureText(useProjectStore.getState().errorMessage) ?? tr("fork.verify"));
      }
      fork(
        turn.id,
        current,
        tr("fork.prefix") +
          current.branch +
          " r" +
          current.revision +
          " · " +
          (separate ? tr("fork.created") : diff) +
          tr("fork.reread"),
      );
      show(false);
    } catch (e) {
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  useImperativeHandle(reviewRef, () => () => { if (!running) void review(); });
  return (
    <>
      <button
        className="icon-btn xs"
        disabled={running}
        title={tr("fork.open")}
        aria-label={tr("fork.open")}
        onClick={() => void review()}
      >
        <GitFork size={13} />
      </button>
      {open && (
        <StudioDialog title={tr("fork.title")} close={() => show(false)}>
          <div className="fork-review">
            <strong>
              {from ? from.branch + " · r" + from.revision : tr("fork.unknown")} → {version?.branch} · r
              {version?.revision}
            </strong>
            <p>{diff}</p>
            <p>{tr("fork.hint")}</p>
            {error && <p role="alert">{error}</p>}
            <button disabled={!diff || busy} onClick={() => void create(false)}>
              {tr("fork.keep")}
            </button>
            {from?.head_commit && (
              <>
                <label>
                  {tr("fork.name")}<input value={branch} onChange={(e) => name(e.target.value)} />
                </label>
                <button
                  disabled={!diff || busy || !branch.trim() || branch.trim() === version?.branch}
                  onClick={() => void create(true)}
                >
                  {tr("fork.branch")}
                </button>
              </>
            )}
          </div>
        </StudioDialog>
      )}
    </>
  );
}
