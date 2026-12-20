import { useMessage } from "../../i18n/useMessage.ts";
import { useKeymap, withHint } from "../../shortcuts/commands";
import { currentLocale, tr } from "../../i18n/index.ts";
import { useStudioFocus } from "../../store/studioLink";
import { Bookmark, ChevronRight, Copy, Eye, GitBranch, Hash, History, Loader2, Play, RefreshCw } from "lucide-react";
import { copyText, item, openMenu, type MenuGroups } from "./menuActions";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { CommitSummary, HeadMoveReview, HistoryComparison, HistoryTarget, ProjectHistory } from "../../types/schema";
import { StudioAudioPlayer } from "./StudioAudioPlayer";

const ROW = 36;
const relations = { get same() { return tr("history.atVersion"); }, get backward() { return tr("history.rewind"); }, get fast_forward() { return tr("history.fastForward"); }, get diverged() { return tr("history.diverge"); } };
const moveKinds: Record<string, string> = { get edit() { return tr("common.edit"); }, get undo() { return tr("common.undo"); }, get redo() { return tr("common.redo"); }, get merge() { return tr("history.merge"); }, get replace() { return tr("history.replace"); }, get jump() { return tr("history.jump"); } };
const fields: Record<string, string> = {
  get name() { return tr("common.projectName"); }, get global() { return tr("common.projectSettings"); }, get master() { return tr("common.bus"); }, get constraints() { return tr("common.constraints"); }, get automation() { return tr("common.automation"); }, get track_order() { return tr("history.trackOrder"); },
};
const short = (hash: string) => hash.slice(0, 10);
const target = (hash: string): HistoryTarget => ({ type: "commit", hash });

function buildGraph(commits: CommitSummary[]) {
  const pending: (string | null)[] = [];
  const nodes = new Map<string, { lane: number; row: number }>();
  let lanes = 1;
  for (const [row, commit] of commits.entries()) {
    let lane = pending.indexOf(commit.hash);
    if (lane < 0) lane = pending.indexOf(null);
    if (lane < 0) lane = pending.length;
    pending[lane] = null;
    nodes.set(commit.hash, { lane, row });
    for (const [index, parent] of commit.parents.entries()) {
      if (pending.includes(parent)) continue;
      const free = index === 0 ? lane : pending.indexOf(null);
      pending[free < 0 ? pending.length : free] = parent;
    }
    lanes = Math.max(lanes, pending.length);
  }
  return { nodes, width: 16 * lanes + 8 };
}

function CommitGraph({ history, selected, select, menu }: {
  history: ProjectHistory; selected: string; select(hash: string): void; menu(commit: CommitSummary): MenuGroups;
}) {
  const { nodes, width } = useMemo(() => buildGraph(history.commits), [history.commits]);
  return <div className="project-history-graph">
    <svg width={width} height={history.commits.length * ROW} aria-hidden="true">
      {history.commits.flatMap((commit) => {
        const node = nodes.get(commit.hash);
        if (!node) return [];
        const x = 12 + node.lane * 16;
        const y = node.row * ROW + ROW / 2;
        return commit.parents.map((parent) => {
          const before = nodes.get(parent);
          const nextX = before ? 12 + before.lane * 16 : x;
          const nextY = before ? before.row * ROW + ROW / 2 : y + ROW / 2;
          return <path key={`${commit.hash}-${parent}`} d={`M ${x},${y} C ${x},${y + 18} ${nextX},${Math.max(y + 18, nextY - 18)} ${nextX},${nextY}`}
            stroke={`var(--history-lane-${(before?.lane ?? node.lane) % 3})`} fill="none" strokeWidth={2}
            strokeDasharray={before ? undefined : "3 3"} />;
        });
      })}
      {history.commits.map(commit => {
        const { hash } = commit;
        const node = nodes.get(hash);
        return node && <circle key={hash} cx={12 + node.lane * 16} cy={node.row * ROW + ROW / 2}
          r={hash === history.head ? 6 : 4} fill={`var(--history-lane-${node.lane % 3})`}
          stroke={hash === selected ? "var(--text-1)" : "var(--inner-card-bg)"} strokeWidth="2"
          className="project-history-node" onContextMenu={e => openMenu(e, menu(commit))} onClick={() => select(hash)} />;
      })}
    </svg>
    <div className="project-history-rows">
      {history.commits.map((commit) => {
        const branches = history.branches.filter((branch) => branch.head === commit.hash);
        const checkpoints = history.checkpoints.filter((checkpoint) => checkpoint.commit === commit.hash);
        return <button type="button" className="project-history-row" key={commit.hash} aria-pressed={selected === commit.hash}
          onContextMenu={e => openMenu(e, menu(commit))}
          onClick={() => select(commit.hash)} title={`${commit.summary} · ${commit.hash}`}>
          <code>{short(commit.hash)}</code>
          <span className="project-history-summary">{commit.summary}</span>
          {commit.hash === history.head && <span className="badge badge-accent">HEAD</span>}
          {branches.map((branch) => <span key={branch.name} className="badge badge-sec">{branch.name}</span>)}
          {checkpoints.map((point) => <span key={point.name} className="badge badge-ai" title={point.description}>{point.name}</span>)}
        </button>;
      })}
    </div>
  </div>;
}

export function ProjectHistoryPanel() {
  const keymap = useKeymap();
  const projectId = useProjectStore((state) => state.project?.id);
  const activeBranch = useProjectStore((state) => state.activeBranch);
  const revision = useProjectStore((state) => state.revision);
  const sequence = useProjectStore((state) => state.projectVersion?.sequence);
  const activity = useProjectStore((state) => state.activityLog);
  const [history, setHistory] = useState<ProjectHistory>();
  const [selection, setSelection] = useState("");
  const [comparison, setComparison] = useState<HistoryComparison>();
  const [review, setReview] = useState<HeadMoveReview>();
  const [mode, setMode] = useState<"checkpoint" | "branch">();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useMessage();
  const [startBeat, setStartBeat] = useState("0");
  const [endBeat, setEndBeat] = useState("16");
  const [audio, setAudio] = useState<{ hash: string; url: string }>();
  const generation = useRef(0);
  const selected = selection || history?.head || "";

  const refresh = useCallback(async (cursor?: string) => {
    const request = ++generation.current;
    const page = await bridge.projectHistory<ProjectHistory>({ type: "list", args: { cursor, limit: 60 } });
    if (request !== generation.current) return;
    setHistory((previous) => ({
      ...page,
      commits: cursor && previous ? [...previous.commits, ...page.commits] : page.commits,
    }));
  }, []);

  useEffect(() => {
    setHistory(undefined);
    setSelection("");
    setAudio(undefined);
    setReview(undefined);
  }, [projectId]);

  const focus=useStudioFocus(s=>s.target);
  const historyTarget = focus?.commit ? focus : undefined;
  useEffect(()=>{
    if(focus?.commit){setReview(undefined);setSelection(focus.commit)}
  },[focus]);
  const lastRefreshContext = useRef<{ projectId: string | null; activeBranch: string }>({
    projectId: null,
    activeBranch: "",
  });

  useEffect(() => {
    if (!projectId) {
      lastRefreshContext.current = { projectId: null, activeBranch: "" };
      return;
    }
    let mounted = true;
    const contextChanged =
      lastRefreshContext.current.projectId !== projectId ||
      lastRefreshContext.current.activeBranch !== activeBranch;
    lastRefreshContext.current = { projectId, activeBranch };

    const runRefresh = () => {
      void refresh().catch((reason) => {
        if (mounted) setError(String(reason));
      });
    };

    if (contextChanged) {
      runRefresh();
      return () => {
        mounted = false;
        ++generation.current;
      };
    }

    const timer = window.setTimeout(runRefresh, 250);
    return () => {
      mounted = false;
      window.clearTimeout(timer);
      ++generation.current;
    };
  }, [activeBranch, projectId, refresh, revision, sequence, historyTarget]);

  useEffect(() => {
    setComparison(undefined);
    if (!selected || !history || selected === history.head) return;
    let current = true;
    void bridge.projectHistory<HistoryComparison>({ type: "compare", args: { from: target(selected), to: target(history.head) } })
      .then((diff) => { if (current) setComparison(diff); })
      .catch((reason) => { if (current) setError(String(reason)); });
    return () => { current = false; };
  }, [history, selected]);

  useEffect(() => () => { if (audio) URL.revokeObjectURL(audio.url); }, [audio]);

  async function act(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    setNotice("");
    try { await action(); }
    catch (reason) { setError(String(reason)); }
    finally { setBusy(false); }
  }

  async function create() {
    if (!mode || !name.trim() || !selected) return;
    if (mode === "checkpoint") {
      await bridge.projectHistory({ type: "checkpoint", args: { name: name.trim(), target: target(selected) } });
      setNotice(() => tr("history.checkpointSaved"));
    } else {
      await bridge.manageBranch({ type: "create", name: name.trim(), from: { type: "commit", hash: selected }, switch_to: false });
      setNotice(() => tr("history.branchCreated"));
    }
    setMode(undefined);
    setName("");
    await refresh();
  }

  const previewMove = (hash = selected) => act(async () => {
    setReview(await bridge.projectHistory<HeadMoveReview>({ type: "inspect_move", args: { target: target(hash) } }));
  });
  const confirmMove = () => act(async () => {
    if (!review) return;
    setReview(undefined);
    await bridge.projectHistory({ type: "move", args: { target: target(review.movement.to) } }, review.version);
    setNotice(() => tr("history.moved"));
    await refresh();
  });
  const listen = (hash = selected) => act(async () => {
    const range = { start_beat: Number(startBeat), end_beat: Number(endBeat) };
    const bytes = await bridge.historyAudio({ target: target(hash), range });
    setAudio({ hash, url: URL.createObjectURL(new Blob([bytes], { type: "audio/wav" })) });
  });
  const rangeValid = startBeat.trim() && endBeat.trim() && Number(startBeat) >= 0
    && Number(endBeat) > Number(startBeat) && Number(endBeat) - Number(startBeat) <= 128;

  function select(hash: string) {
    setSelection(hash); setReview(undefined); setMode(undefined); setError(""); setAudio(undefined);
  }

  function commitMenu(commit: CommitSummary): MenuGroups {
    const { hash, summary } = commit;
    const show = () => select(hash);
    return [
      [
        item(Eye, tr("context.viewVersion"), show, { checked: selected === hash }),
        item(Play, tr("history.audition"), () => { show(); return listen(hash); }, { disabled: busy || !rangeValid }),
      ],
      [
        item(Bookmark, tr("history.checkpoint"), () => { show(); setMode("checkpoint"); setName(""); }, {
          command: hash === history?.head ? "history.checkpoint" : undefined, disabled: busy,
        }),
        item(GitBranch, tr("history.branchFrom"), () => { show(); setMode("branch"); setName(""); }, { disabled: busy }),
        item(History, tr("history.move"), () => { show(); return previewMove(hash); }, { disabled: busy || hash === history?.head }),
      ],
      [
        item(Hash, tr("context.copyHash"), () => copyText(hash)),
        item(Copy, tr("context.copySummary"), () => copyText(summary)),
        item(RefreshCw, tr("common.refresh"), () => act(() => refresh()), { disabled: busy }),
      ],
    ];
  }


  const selectedCommit = history?.commits.find((commit) => commit.hash === selected);

  return <section className="tel-panel project-history">
    <header className="project-history-actions">
      <strong>{tr("history.graph")}</strong>
      <button type="button" className="pill-btn compact" disabled={busy || !projectId} onClick={() => void act(() => refresh())}>{tr("common.refresh")}</button>
    </header>
    {history && <>
      <CommitGraph history={history} selected={selected} select={select} menu={commitMenu} />
      {history.next_cursor && <button type="button" className="pill-btn compact" disabled={busy}
        onClick={() => void act(() => refresh(history.next_cursor ?? undefined))}>{tr("history.earlier")}</button>}
      {selectedCommit && (
        <div className="project-history-selected" onContextMenu={e => openMenu(e, commitMenu(selectedCommit))}>
          <span className="badge badge-accent mono">{short(selectedCommit.hash)}</span>
          <span className="project-history-summary" title={selectedCommit.summary}>{selectedCommit.summary}</span>
        </div>
      )}
      <div className="project-history-actions">
        <button type="button" className="pill-btn compact" disabled={busy}
          title={selected === history.head ? withHint(keymap, "history.checkpoint", tr("history.checkpoint")) : undefined}
          onClick={() => { setMode("checkpoint"); setName(""); }}>{tr("history.checkpoint")}</button>
        <button type="button" className="pill-btn compact" disabled={busy} onClick={() => { setMode("branch"); setName(""); }}>{tr("history.branchFrom")}</button>
        <button type="button" className="pill-btn compact active" disabled={busy || selected === history.head} onClick={() => void previewMove()}>{tr("history.move")}</button>
      </div>
      {mode && <form className="project-history-actions" onSubmit={(event) => { event.preventDefault(); void act(create); }}>
        <input aria-label={mode === "checkpoint" ? tr("history.checkpointName") : tr("history.branchName")} className="input-box" value={name}
          placeholder={mode === "checkpoint" ? tr("history.checkpointHint") : tr("history.branchHint")}
          maxLength={100} onChange={(event) => setName(event.target.value)} />
        <button className="pill-btn compact cta" disabled={busy || !name.trim()}>{tr("common.create")}</button>
        <button type="button" className="pill-btn compact" onClick={() => setMode(undefined)}>{tr("common.cancel")}</button>
      </form>}
      {review && <div className="studio-notice project-history-review" data-tone="warn">
        <span>{relations[review.movement.relation]} · {review.movement.branch} · <code className="mono">{short(review.movement.from)} → {short(review.movement.to)}</code></span>
        <div className="project-history-actions">
          <button type="button" className="pill-btn compact cta" disabled={busy || review.movement.relation === "same"} onClick={() => void confirmMove()}>{tr("history.confirmMove")}</button>
          <button type="button" className="pill-btn compact" onClick={() => setReview(undefined)}>{tr("common.cancel")}</button>
        </div>
      </div>}
      {comparison && <div className="project-history-comparison">
        <strong>{tr("history.compare")}</strong>
        {comparison.changed_project_fields.length > 0 && <span>{comparison.changed_project_fields.map((field) => fields[field] ?? field).join(tr("common.listSeparator"))}</span>}
        {([[tr("common.add"), comparison.added_tracks], [tr("common.remove"), comparison.removed_tracks], [tr("history.modify"), comparison.modified_tracks]] as const)
          .filter(([, tracks]) => tracks.length)
          .map(([label, tracks]) => <span key={label}>{tr("history.track", { action: label })}{tracks.map((track) => track.name).join(tr("common.listSeparator"))}</span>)}
        {!comparison.changed_project_fields.length && !comparison.added_tracks.length && !comparison.removed_tracks.length
          && !comparison.modified_tracks.length && <span>{tr("history.identical")}</span>}
      </div>}
      <div className="project-history-actions project-history-audio">
        <label className="studio-field">{tr("history.start")}<input className="input-box studio-field-num no-spin mono" type="number" min="0" value={startBeat} onChange={(event) => setStartBeat(event.target.value)} /></label>
        <label className="studio-field">{tr("history.end")}<input className="input-box studio-field-num no-spin mono" type="number" min="0" value={endBeat} onChange={(event) => setEndBeat(event.target.value)} /></label>
        <button type="button" className="pill-btn compact" disabled={busy || !rangeValid} onClick={() => void listen()}>
          {busy && <Loader2 size={12} className="vocal-spin" />}
          <span>{tr("history.audition")}</span>
        </button>
      </div>
      {!rangeValid && (
        <span className="ui-fs-2xs ui-text-danger">
          {tr("history.auditionHint")}
        </span>
      )}
      {audio?.hash === selected && <StudioAudioPlayer src={audio.url} ariaLabel={tr("history.play")} compact />}
      {!!history.recent_moves.length && <details className="studio-disclosure">
        <summary className="studio-disclosure-head">
          <span className="studio-disclosure-title">
            <ChevronRight size={13} className="studio-disclosure-chev" />
            <span>{tr("history.recent")}</span>
          </span>
        </summary>
        <div className="studio-disclosure-body ui-fs-xs">
          {history.recent_moves.map((entry) => <div key={entry.revision}>
            {entry.branch} · {moveKinds[entry.kind] ?? entry.kind} · <code className="mono">{short(entry.from)} → {short(entry.to)}</code>
          </div>)}
        </div>
      </details>}
      {!!activity.length && <details className="studio-disclosure">
        <summary className="studio-disclosure-head">
          <span className="studio-disclosure-title">
            <ChevronRight size={13} className="studio-disclosure-chev" />
            <span>{tr("history.activity")}</span>
          </span>
        </summary>
        <div className="studio-disclosure-body ui-fs-xs">
          {activity.map((entry) => <div key={entry.id}>
            <code className="mono">r{entry.revision} · {entry.branch} · {new Date(entry.timestamp).toLocaleTimeString(currentLocale())}</code> · {typeof entry.summary === "string" ? entry.summary : entry.summary()}
          </div>)}
        </div>
      </details>}
    </>}
    {!history && !error && <span className="badge" role="status">{tr("history.loading")}</span>}
    {notice && <div className="studio-notice" data-tone="info" role="status">{notice}</div>}
    {error && <div className="studio-notice" data-tone="danger" role="alert">{error}</div>}
  </section>;
}
