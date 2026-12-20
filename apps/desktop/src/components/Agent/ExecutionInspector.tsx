import { ChevronRight, Copy, Download, FileText, ListTree, LocateFixed, X } from "lucide-react";
import { copyText, item, openMenu } from "../Studio/menuActions";
import { useMessage } from "../../i18n/useMessage.ts";
import { turnStatus } from "./turnStatus.ts";
import { currentLocale, tr, useLocale } from "../../i18n/index.ts";
import { Select } from "../Studio/Select";
import { DetailTabs, InspectorLayout, MetricRow } from "../Studio/InspectorLayout";
import { useLayoutEffect, useEffect, useMemo, useRef, useState } from "react";
import { useProjectStore } from "../../store/projectStore";
import { useAgentStore, type Trace } from "./agentStore";
import {
  type Target,
  type Report,
  type Inspect,
  type Events,
  studio,
  useStudio,
  useStudioFocus,
} from "../../store/studioLink";
import { actions, entities, changesFor, effectTitle, metrics, receipt, related, targets } from "./receipt";
import { confirmedHearing } from "./listeningState";
import { formatToolCall } from "./markdown/toolFormatter";
import { EffectCard } from "./EffectCard";

const kinds = ["inspector.all", "inspector.failures", "inspector.writes", "common.audio"] as const;
const state = (t: Trace) => t.state === "failed" || t.state === "partial" || t.state === "unconfirmed" || t.listening?.status === "unconfirmed";
const write = (t: Trace) => actions(t).some((a) => a.revision != null);
const audio = (t: Trace) =>
  /listen|audio|render|audition/.test(t.name) ||
  actions(t).some((a) => /listen|audio|render|audition/.test(a.tool));
function sanitize(data: unknown) {
  return JSON.stringify(
    data,
    (key, v) => {
      if (
        /authorization|api[_-]?key|token$|cookie|password|credential|privateListenInput|encryptedContent|^wav$|^base64$/i.test(
          key,
        )
      )
        return tr("inspector.removed");
      if (typeof v !== "string") return v;
      return v
        .replace(/Bearer\s+[^\s"']+|\bsk-[\w-]{10,}|data:[^;,]+;base64,[\w+/=]+/gi, tr("inspector.removed"))
        .replace(/(https?:\/\/[^\s?#]+)\?[^\s"]+/gi, "$1");
    },
    2,
  );
}
function formatDuration(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return tr("inspector.seconds", { seconds });
  const minutes = Math.floor(seconds / 60);
  const rem = seconds % 60;
  return rem ? tr("inspector.duration", { minutes, seconds: rem }) : tr("inspector.minutes", { minutes });
}

function RequestDetails({ turn }: { turn: Report["turns"][number] }) {
  const attempts = turn.attempts ?? [];
  const missing = attempts.filter(
    (a) => a.status !== "running" && (a.inputTokens == null || a.outputTokens == null),
  );
  const tools = turn.trace.map(({ name, step, state, phase, queuedAt, startedAt, finishedAt, bytes }) => ({
    name,
    step,
    state,
    phase,
    queuedAt,
    startedAt,
    finishedAt,
    bytes,
  }));
  const measured = tools.filter((t) => t.bytes);
  const raw = measured.reduce((n, t) => n + t.bytes!.raw, 0);
  const model = measured.reduce((n, t) => n + t.bytes!.model, 0);
  function download() {
    const diagnostics = {
      model: turn.model,
      promptVersion: turn.promptVersion,
      compression: turn.compression,
      steps: turn.steps,
      usage: turn.usage,
      attempts: attempts.map(({ draft: _draft, message: _error, ...timing }) => timing),
      tools,
    };
    const url = URL.createObjectURL(
      new Blob([JSON.stringify(diagnostics, null, 2)], { type: "application/json" }),
    );
    const link = document.createElement("a");
    link.href = url;
    link.download = "humhum-diagnostics-" + turn.id + ".json";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  return (
    <div className="ins-requests">
      {attempts.length > 0 && (
        <div>
          {tr("inspector.requests", { total: attempts.length, retries: attempts.filter((a) => a.attempt > 1).length })}
          {missing.length > 0 && <strong>{tr("inspector.missing", { total: missing.length })}</strong>}
        </div>
      )}
      <div>
        {tr("inspector.calls", { total: tools.length, failed: tools.filter((t) => t.state === "failed").length })}{" "}
        {tr("inspector.count", { total: tools.filter((t) => t.name === "read_tool_result").length })}
      </div>
      {measured.length > 0 && (
        <div>
          {tr("inspector.receipts", { total: measured.length, raw: raw.toLocaleString(currentLocale()), model: model.toLocaleString(currentLocale()) })}
        </div>
      )}
      <button className="pill-btn compact" type="button" onClick={download}>
        {tr("inspector.export")}
      </button>
      {attempts.some((a) => a.status === "failed") &&
        attempts.map(
          (a) =>
            a.status === "failed" && (
              <details key={a.step + "-" + a.attempt}>
                <summary>
                  {tr("inspector.draft", { step: a.step, attempt: a.attempt, characters: a.characters ?? 0 })}{a.draft && tr("inspector.viewDraft")}
                </summary>
                {a.message} · {formatDuration(a.elapsedMs ?? 0)}
                {a.draft && <pre className="chat-attempt-draft">{a.draft}</pre>}
              </details>
            ),
        )}
    </div>
  );
}

function projectTurn(t: import("./agentStore").Turn): Report["turns"][number] {
  return {
    id: t.id,
    createdAt: t.createdAt,
    user: t.user,
    trace: t.trace,
    steps: t.steps,
    usage: t.usage,
    attempts: t.attempts,
    retries: t.retries,
    model: t.model,
    effort: t.effort,
    promptVersion: t.promptVersion,
    completedAt: t.completedAt,
    lifecycle: t.lifecycle,
    compression: t.compression,
    status: t.status,
    error: t.error,
    references: [],
  };
}
function snapshot() {
  const { sessions, activeId } = useAgentStore.getState();
  const list: Report[] = sessions.map(({ id, title, turns }) => ({
    id,
    title,
    turns: turns.map(projectTurn),
  }));
  return { sessions: list, active: activeId };
}
const highlightDuration = 2200;
function publishLayers() {
  const { sessions, activeId, run } = useAgentStore.getState();
  const turns = sessions.find((s) => s.id === activeId)?.turns ?? [];
  const branch = useProjectStore.getState().projectVersion?.branch;
  const turn: Target[] = [],
    checkpoint: Target[] = [],
    heard: Target[] = [];
  for (const t of turns)
    for (const trace of t.trace)
      for (const a of actions(trace)) {
        if (a.audit?.version?.branch && a.audit.version.branch !== branch) continue;
        if (a.audit?.checkpoint) checkpoint.length = 0;
        for (const h of a.hearing ?? []) if (h.location && confirmedHearing(trace, h)) heard.push(h.location);
        if (!a.audit?.version || a.audit.preview) continue;
        for (const { kind, track, clip, start, end, unconfirmed } of entities(a)) {
          if (kind === "listen" || unconfirmed || (!track && !clip && start == null)) continue;
          const target = { track, clip, start, end };
          checkpoint.push(target);
          if (t === turns.at(-1)) turn.push(target);
        }
      }
  const { activity, follow } = useStudioFocus.getState();
  let latest = activity;
  // Even a cancelled tool or a result without locations must retire its running marker.
  if (activity && !activity.expiresAt) {
    const owner = turns.find((t) => t.id === run?.id)?.trace.find((t) => t.callId === activity.callId);
    if (owner?.state !== "running" && owner?.state !== "pending") {
      latest = { ...activity, expiresAt: Date.now() + highlightDuration };
    }
  }
  studio("layers", { turn, checkpoint, heard, latest, follow });
}
export function useInspectorPublisher() {
  const until = useRef(0);
  useStudio("request", (kind) => {
    if (kind === "map") publishLayers();
    if (kind !== "report") return;
    until.current = Date.now() + 12000;
    studio("report", snapshot());
    const focus = useStudioFocus.getState().inspect;
    if (focus) studio("inspect", focus);
  });
  useStudio("heartbeat", () => {
    until.current = Date.now() + 12000;
  });
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = useAgentStore.subscribe((s, prev) => {
      if (s.sessions === prev.sessions && s.activeId === prev.activeId && s.run === prev.run) return;
      const running = s.run ?? prev.run;
      const changedSession = s.activeId !== prev.activeId;
      if (changedSession) {
        useStudioFocus.setState({ activity: undefined });
        publishLayers();
      }
      if (!running) {
        if (Date.now() < until.current) studio("report", snapshot());
        return;
      }
      const turn = s.sessions.find((v) => v.id === running.sessionId)?.turns.find((t) => t.id === running.id);
      const prevTurn = prev.sessions
        .find((v) => v.id === running.sessionId)
        ?.turns.find((t) => t.id === running.id);
      if (
        !changedSession &&
        !!s.run &&
        turn?.trace === prevTurn?.trace &&
        turn?.steps === prevTurn?.steps &&
        turn?.usage === prevTurn?.usage &&
        turn?.attempts === prevTurn?.attempts &&
        turn?.retries === prevTurn?.retries &&
        turn?.lifecycle === prevTurn?.lifecycle
      )
        return;
      if (changedSession || !prevTurn || !turn || !s.run) {
        clearTimeout(timer);
        timer = undefined;
        if (Date.now() < until.current) studio("report", snapshot());
      } else if (Date.now() < until.current && !timer)
        timer = setTimeout(() => {
          const latest = useAgentStore
            .getState()
            .sessions.find((a) => a.id === running.sessionId)
            ?.turns.find((t) => t.id === running.id);
          if (latest) studio("turnUpdate", { session: running.sessionId, turn: projectTurn(latest) });
          timer = undefined;
        }, 320);
      const latest = turn?.trace.find((t, i) => t !== prevTurn?.trace[i]);
      if (s.activeId !== running.sessionId) return;
      if (!s.run || (latest && latest.state !== "running" && latest.state !== "pending")) publishLayers();
      if (!latest) return;
      const entries =
        latest.targets ??
        (write(latest)
          ? actions(latest)
              .filter((a) => a.revision != null && !a.audit?.preview)
              .flatMap(entities)
          : targets(latest));
      if (!entries.length) return;
      studio("activity", {
        callId: latest.callId,
        expiresAt: s.run && (latest.state === "running" || latest.state === "pending")
          ? undefined : Date.now() + highlightDuration,
        targets: entries.map(({ track, clip, start, end }) => ({ track, clip, start, end })),
        state: state(latest)
          ? "error"
          : latest.state === "running"
            ? "running"
            : latest.listening?.status === "queued" || actions(latest).some((a) => a.audit?.pending || a.audit?.preview)
              ? "pending"
              : write(latest)
                ? "changed"
                : audio(latest)
                  ? "heard"
                  : "running",
      });
    });
    return () => {
      off();
      clearTimeout(timer);
    };
  }, []);
}
function resolve(sessions: Report[], active: string | null, q: Inspect) {
  const session =
    sessions.find(
      (s) =>
        q.session === s.id ||
        s.turns.some((t) => t.id === q.turn || (q.call && t.trace.some((a) => a.callId === q.call))),
    ) ??
    sessions.find((s) => s.id === active) ??
    sessions[0];
  const turn =
    session?.turns.find((t) => t.id === q.turn || (q.call && t.trace.some((a) => a.callId === q.call))) ??
    session?.turns.at(-1);
  return { session, turn };
}
export function ExecutionInspector() {
  const instance = useProjectStore((s) => s.activeProject?.instance_id);
  const tracks = useProjectStore((s) => s.trackMetaById);
  const [report, setReport] = useState<Events["report"]>({ sessions: [], active: null });
  const [selected, select] = useState<Inspect>({});
  const [follow, trackLive] = useState(true);
  const [search, query] = useState("");
  const [filter, filterBy] = useState(0);
  const [track, trackBy] = useState("");
  const [notice, setNotice] = useMessage();
  const [page, setPage] = useState(0);
  const [summary, summarize] = useState(false);
  const [summaryPage, setSummaryPage] = useState(0);
  useStudio("report", setReport);
  useStudio("turnUpdate", ({ session, turn }) =>
    setReport((r) => ({
      ...r,
      sessions: r.sessions.map((s) =>
        s.id !== session ? s : { ...s, turns: s.turns.map((t) => (t.id === turn.id ? turn : t)) },
      ),
    })),
  );

  useStudio("inspect", (q) => {
    select(q);
    fold({});
    filterBy(0);
    summarize(!!q.changes && !q.clip);
    trackBy(q.track ?? "");
    trackLive(!q.step && !q.changes && !q.clip && !q.call);
    query("");
    setPage(0);
  });
  useEffect(() => {
    select({});
    trackLive(true);
    fold({});
    summarize(false);
    filterBy(0);
    trackBy("");
    query("");
    setPage(0);
    setReport({ sessions: [], active: null });
    studio("request", "report");
    const id = setInterval(() => studio("heartbeat", null), 6000);
    return () => clearInterval(id);
  }, [instance]);
  const { sessions, active } = report;
  const { session, turn } = resolve(sessions, active, follow ? {} : selected);
  const stepNo = (!follow && selected.step) || turn?.steps?.at(-1)?.step || 1;
  const step = turn?.steps?.find((s) => s.step === stepNo);
  const usage = turn?.usage
    .slice()
    .reverse()
    .find((u) => u.step === stepNo);
  const tools = turn?.trace.filter((t) => t.step === stepNo) ?? [];
  const retries = turn?.retries?.filter((r) => r.step === stepNo) ?? [];
  const locale = useLocale();
  const m = useMemo(() => (summary && turn ? metrics(turn) : undefined), [summary, turn]);
  const data = {
    session: session?.id,
    turn: turn?.id,
    model: turn?.model,
    effort: turn?.effort,
    promptVersion: turn?.promptVersion,
    step,
    usage,
    retries,
    tools,
    compression: turn?.compression,
    attempts: turn?.attempts?.filter((a) => a.step === stepNo),
  };
  const selectedTrack = track;

  const rows = useMemo(
    () =>
      sessions.map((s) => ({
        ...s,
        turns: s.turns.map((t) => {
          const group = new Map<number, Trace[]>();
          for (const a of t.trace) {
            const n = a.step ?? 1;
            let arr = group.get(n);
            if (!arr) {
              arr = [];
              group.set(n, arr);
            }
            arr.push(a);
          }
          const steps = (t.steps ?? []).filter((st) => {
            const calls = group.get(st.step) ?? [];
            if (
              filter === 1 &&
              !calls.some(state) &&
              !t.retries?.some((a) => a.step === st.step) &&
              !t.attempts?.some((a) => a.step === st.step && a.status === "failed")
            )
              return false;
            if ((filter === 2 && !calls.some(write)) || (filter === 3 && !calls.some(audio))) return false;
            if (selectedTrack || selected.clip) {
              if (!calls.some((a) => targets(a).some((e) => related(e, selected.clip, selectedTrack))))
                return false;
            }
            if (!search) return true;
            return [
              String(st.step),
              "r" + st.version?.revision,
              ...calls.map((a) =>
                JSON.stringify([a.name, a.summary, a.input, receipt(a).committed?.map((n) => "r" + n)]),
              ),
            ]
              .join(" ")
              .toLowerCase()
              .includes(search.toLowerCase());
          });
          return { ...t, steps, group };
        }),
      })),
    [sessions, filter, search, selectedTrack, selected.clip],
  );
  const choose = (q: Inspect) => {
    select({ ...q, clip: selected.clip });
    summarize(false);
    setPage(0);
    trackLive(false);
  };
  const changed = useMemo(
    () =>
      summary
        ? (turn?.trace.filter(
            (a) =>
              write(a) &&
              ((!selected.clip && !selectedTrack) ||
                targets(a).some((e) => related(e, selected.clip, selectedTrack))),
          ) ?? [])
        : [],
    [summary, turn?.trace, selected.clip, selectedTrack],
  );
  const totals = useMemo(() => changesFor(changed), [changed]);
  function download() {
    const url = URL.createObjectURL(new Blob([sanitize(data)], { type: "application/json" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = "humhum-step-" + stepNo + ".json";
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 3000);
  }

  useEffect(() => setNotice(""), [turn?.id, stepNo, page]);
  const issues = summary ? (turn?.trace.filter(state) ?? []) : [];
  const attempts = data.attempts;
  const [folds, fold] = useState<Record<string, boolean>>({});
  useEffect(() => fold({}), [search, filter, track, selected.clip]);
  const tree = useMemo(() => {
    const result: TreeItem[] = [];
    const expand = !!(search || filter || track || selected.clip);
    for (const s of rows) {
      if (expand && !s.turns.some((t) => t.steps.length)) continue;
      const opened = folds[s.id] ?? (expand || s.id === session?.id);
      result.push({ id: s.id, text: s.title, level: 0, opened });
      if (!opened) continue;
      s.turns.forEach((t, i) => {
        if (expand && !t.steps.length) return;
        const visible = folds[t.id] ?? (expand || t.id === turn?.id);
        result.push({
          id: t.id,
          text: tr("inspector.turnSteps", { turn: i + 1, count: t.steps.length }),
          level: 1,
          opened: visible,
          hint: t.user,
        });
        if (visible)
          for (const st of t.steps) {
            const calls = t.group.get(st.step) ?? [];
            const problem = calls.some(state);
            result.push({
              id: t.id + "-" + st.step,
              level: 2,
              calls,
              text: String(st.step),
              q: { session: s.id, turn: t.id, step: st.step },
              severity: problem
                ? calls.some((a) => a.state === "partial")
                  ? "partial"
                  : "failed"
                : undefined,
            });
          }
      });
    }
    return result;
  }, [rows, folds, session?.id, turn?.id, filter, search, track, selected.clip, locale]);
  useEffect(() => {
    if (
      summary ||
      !(selected.clip || search || filter || track) ||
      tree.some((r) => r.id === turn?.id + "-" + stepNo)
    )
      return;
    const match = tree
      .slice()
      .reverse()
      .find((r) => r.q);
    if (match?.q) choose(match.q);
  }, [tree, stepNo, turn?.id, summary]);
  const selectRow = (r: TreeItem) => {
    if (r.q) choose(r.q);
    else fold((old) => ({ ...old, [r.id]: !r.opened }));
  };
  const scripts = tools.filter((t) => t.name === "execute_script");
  const title = summary ? tr("inspector.turn") : tr("inspector.stepNumber", { number: stepNo });
  const elapsed = (t: Trace) =>
    t.finishedAt != null && t.startedAt != null ? Math.max(0, t.finishedAt - t.startedAt) : undefined;
  const toggleFollow = () => {
    if (!follow) {
      select({});
      filterBy(0);
      trackBy("");
      query("");
      fold({});
      summarize(false);
      setPage(0);
    } else select({ turn: turn?.id, step: stepNo, session: session?.id });
    trackLive(!follow);
  };
  return (
    <section className="ux-inspector" data-domain="daw"
      onContextMenu={event => openMenu(event, [
        [
          item(LocateFixed, tr("inspector.follow"), toggleFollow, { checked: follow }),
          item(ListTree, tr("inspector.turn"), () => summarize(!summary), { checked: summary }),
          !!selected.clip && item(X, tr("inspector.clearClip"), () => select({ ...selected, clip: undefined })),
          !!search && item(X, tr("common.clearSearch"), () => query("")),
        ],
        turn && !summary && tree.length ? [
          item(Copy, tr("inspector.copyStep"), () => copyText(sanitize(data))),
          item(Download, tr("inspector.exportStep"), download),
        ] : [],
      ])}>
      <div className="ins-filters">
        <input
          className="input-box"
          type="search"
          value={search}
          placeholder={tr("inspector.searchHint")}
          aria-label={tr("inspector.search")}
          onChange={(e) => query(e.target.value)}
        />
        <Select
          label={tr("inspector.byResult")}
          value={String(filter)}
          options={kinds.map((key, i) => ({ label: tr(key), value: String(i) }))}
          width="116px"
          onChange={(v) => filterBy(+v)}
        />
        <Select
          label={tr("inspector.byTrack")}
          value={track}
          width="144px"
          onChange={trackBy}
          options={[
            { value: "", label: tr("inspector.allTracks") },
            ...Object.values(tracks).map((t) => ({ value: t.id, label: t.name })),
          ]}
        />
        {selected.clip && (
          <button className="pill-btn" onClick={() => select({ ...selected, clip: undefined })}>
            {tr("inspector.clearClip")}
          </button>
        )}
        <button className="pill-btn ins-follow" aria-pressed={follow} onClick={toggleFollow}>
          {tr("inspector.follow")}
        </button>
        <button className="pill-btn" aria-pressed={summary} onClick={() => summarize(!summary)}>
          {tr("inspector.turn")}
        </button>
      </div>
      <InspectorLayout
        navigation={<StepList items={tree} current={turn?.id + "-" + stepNo} choose={selectRow} />}
      >
        {!turn || (!tree.length && !summary) ? (
          <div className="ins-empty">{!turn ? tr("inspector.empty") : tr("inspector.noSteps")}</div>
        ) : (
          <div className="ins-main">
            <div className="ins-title">
              <strong>{title}</strong>
              <span>
                {turn.model?.split("/").at(-1)} {turn.effort === "persistent" ? tr("agent.persistent") : turn.effort}{" "}
                {turn.promptVersion != null && " · v" + turn.promptVersion}
              </span>
              {!summary && (
                <span>
                  {step?.harnessMode && (step.harnessMode === "tools" ? "Tools" : "Script")}{" "}
                  {step?.version && " · " + step.version.branch + " r" + step.version.revision}
                </span>
              )}
            </div>
            {summary ? (
              <DetailTabs
                labels={[tr("inspector.usage"), tr("inspector.changes"), tr("inspector.retries"), tr("inspector.performance")]}
                value={summaryPage}
                onChange={setSummaryPage}
              />
            ) : (
              <DetailTabs
                labels={[tr("inspector.outcome"), tr("inspector.timing"), scripts.length ? tr("common.script") : tr("models.toolCalls"), tr("inspector.raw")]}
                value={page}
                onChange={setPage}
              />
            )}
            <div
              className="ins-page"
              key={turn.id + "-" + (summary ? "summary" + summaryPage : stepNo + "-" + page)}
            >
              {summary && m ? (
                <>
                  {summaryPage === 0 && (
                    <>
                      <MetricRow label={tr("inspector.tokens")}>
                        {m.input.toLocaleString(currentLocale())} / {m.output.toLocaleString(currentLocale())}
                      </MetricRow>
                      <MetricRow label={tr("inspector.cacheHit")}>
                        {m.cached.toLocaleString(currentLocale())} · {m.rate?.toFixed(1) ?? "—"}%
                      </MetricRow>
                      <MetricRow label={m.measured ? tr("inspector.measured") : tr("inspector.estimate")}>
                        {m.context.toLocaleString(currentLocale())} / {m.budget?.toLocaleString(currentLocale()) || "—"}
                      </MetricRow>
                      <RequestDetails turn={turn} />
                    </>
                  )}
                  {summaryPage === 1 && (
                    <>
                      {totals.map(([k, n]) => (
                        <MetricRow key={k} label={k}>
                          {n.toLocaleString(currentLocale())}
                        </MetricRow>
                      ))}
                      {!changed.length && <p>{tr("inspector.noCommits")}</p>}
                      {changed.map((t) => (
                        <button
                          className="ins-link"
                          key={t.callId}
                          onClick={() => choose({ turn: turn.id, step: t.step })}
                        >
                          {tr("inspector.step", { step: t.step, name: effectTitle(t) ?? t.name })}
                        </button>
                      ))}
                    </>
                  )}
                  {summaryPage === 2 && (
                    <>
                      {!issues.length &&
                        !turn.attempts?.some((a) => a.status === "failed") &&
                        !turn.retries?.length && <p>{tr("inspector.noErrors")}</p>}
                      {issues.map((t) => (
                        <button
                          className="ins-link"
                          key={t.callId}
                          data-severity={t.state}
                          onClick={() => choose({ turn: turn.id, step: t.step })}
                        >
                          {tr("inspector.step", { step: t.step, name: effectTitle(t) ?? formatToolCall(t).title })}
                        </button>
                      ))}
                      {turn.attempts
                        ?.filter((a) => a.status === "failed")
                        .map((a) => (
                          <button
                            key={a.step + "-" + a.attempt}
                            className="ins-link"
                            onClick={() => choose({ turn: turn.id, step: a.step })}
                          >
                            {tr("inspector.attempt", { step: a.step, attempt: a.attempt })}
                            {turn.attempts?.some(
                              (b) => b.step === a.step && b.attempt > a.attempt && b.status === "complete",
                            )
                              ? tr("inspector.recovered")
                              : tr("inspector.interrupted")}{" "}
                            · {a.message}
                          </button>
                        ))}
                      {!turn.attempts?.length &&
                        turn.retries?.map((a, i) => (
                          <button
                            key={i}
                            className="ins-link"
                            onClick={() => choose({ turn: turn.id, step: a.step })}
                          >
                            {a.uncommitted ? tr("agent.uncommitted") : a.message}
                          </button>
                        ))}
                    </>
                  )}
                  {summaryPage === 3 && <PerformanceSummary turn={turn} choose={choose} />}
                </>
              ) : (
                <>
                  {page === 0 && (
                    <>
                      {attempts
                        ?.filter((a) => a.status === "failed")
                        .map((a) => (
                          <details key={a.attempt}>
                            <summary>
                              {tr("inspector.reason", { attempt: a.attempt, message: a.message })}
                            </summary>
                            <pre>{a.draft}</pre>
                          </details>
                        ))}
                      {!attempts?.some((a) => a.status === "failed") &&
                        retries.map((r, i) => (
                          <details key={i}>
                            <summary>
                              {tr("inspector.reason", { attempt: i + 1, message: r.uncommitted ? tr("agent.uncommitted") : r.message })}
                            </summary>
                            <pre>{r.draft}</pre>
                          </details>
                        ))}
                      {!tools.length && (
                        <p>
                          {turn.error ||
                            (turn.lifecycle === "running" && step === turn.steps?.at(-1)
                              ? turnStatus(turn.status)
                              : tr("inspector.noTools"))}
                        </p>
                      )}
                      {tools.map((t) => (
                        <section key={t.callId} className="ins-result">
                          <strong data-severity={t.state}>{effectTitle(t) ?? formatToolCall(t).title}</strong>
                          {elapsed(t) != null && <small>　{elapsed(t)} ms</small>}
                          {t.summary && <p>{tr("inspector.plan", { summary: t.summary })}</p>}
                          {receipt(t).error && <p className="ux-warning">{receipt(t).error}</p>}
                          <EffectCard tool={t} expanded />
                        </section>
                      ))}
                    </>
                  )}
                  {page === 1 && (
                    <>
                      <MetricRow label={tr("inspector.io")}>
                        {usage?.input.toLocaleString(currentLocale()) ?? "—"} / {usage?.output.toLocaleString(currentLocale()) ?? "—"}
                      </MetricRow>
                      <MetricRow label={tr("inspector.attempts")}>{attempts?.length || usage?.attempt || "—"}</MetricRow>
                      <MetricRow label={tr("inspector.latency")}>
                        {usage?.ms ?? "—"} ms / {step?.firstVisibleMs ?? "—"} ms
                      </MetricRow>
                      {attempts?.map((a) => (
                        <MetricRow key={a.attempt} label={tr("inspector.try", { attempt: a.attempt })}>
                          {{
                            running: tr("status.running"),
                            complete: tr("common.done"),
                            failed: tr("inspector.interrupted"),
                            cancelled: tr("common.cancelled"),
                            disconnected: tr("inspector.disconnected"),
                          }[a.status]} ·{" "}
                          {a.elapsedMs ?? "—"} ms
                        </MetricRow>
                      ))}
                      {usage && (
                        <p>
                          {tr("inspector.cached", { tokens: usage.cached.toLocaleString(currentLocale()) })}
                          {usage.commonMessages != null &&
                            [
                              tr("inspector.prefix", { count: usage.commonMessages }),
                              {
                                append: tr("inspector.append"),
                                cold: tr("inspector.first"),
                                model: tr("inspector.modelChange"),
                                instructions: tr("inspector.instructionChange"),
                                history: tr("inspector.historyChange"),
                              }[usage.breakReason ?? ""],
                            ].filter(Boolean).join(" · ")}
                          {usage.wireCommon != null && (
                            <span title={tr("inspector.hint")}>
                              {[
                                tr("inspector.requestPrefix", {
                                  common: usage.wireCommon,
                                  previous: usage.wirePrevious ?? "—",
                                }),
                                {
                                  append: tr("inspector.append"),
                                  cold: tr("inspector.first"),
                                  settings: tr("inspector.configChange"),
                                  history: tr("inspector.historyChange"),
                                }[usage.wireReason ?? ""],
                              ].filter(Boolean).join(" · ")}
                              {" · " + Math.ceil((usage.wireBytes ?? 0) / 1024) + " KiB"}
                              {usage.wireKey && tr("inspector.cacheKey")}
                              {usage.wireGapMs != null &&
                                tr("inspector.interval", { seconds: (usage.wireGapMs / 1000).toFixed(1) })}
                            </span>
                          )}
                        </p>
                      )}
                      {tools.map((a) => (
                        <div key={a.callId} className="ux-action">
                          <strong>
                            {a.name} · {formatToolCall(a).statusLabel}
                          </strong>
                          {actions(a).map((op, i) => (
                            <div key={i} className={op.error ? "ux-warning" : ""}>
                              {op.tool} · {op.ms} ms {op.revision != null && "r" + op.revision}
                              {op.queueMs != null && op.queueMs > 0 && tr("inspector.queue", { ms: op.queueMs })}
                              {op.hostMs != null && tr("inspector.call", { ms: op.hostMs })}
                              {op.renderMs != null && tr("inspector.render", { ms: op.renderMs })}
                            </div>
                          ))}
                        </div>
                      ))}
                    </>
                  )}
                  {page === 2 &&
                    tools.map((t) => (
                      <section key={t.callId}>
                        <strong>{t.name}</strong>
                        <pre>
                          {t.name === "execute_script"
                            ? (t.input as { code?: string })?.code
                            : sanitize(t.input)}
                        </pre>
                      </section>
                    ))}
                  {page === 2 && !tools.length && <p>{tr("inspector.noTools")}</p>}
                  {page === 3 && (
                    <>
                      <div className="ux-line">
                        <button
                          className="pill-btn"
                          onClick={() =>
                            void navigator.clipboard.writeText(sanitize(data)).then(
                              () => setNotice(() => tr("common.copied")),
                              (e) => setNotice(String(e)),
                            )
                          }
                        >
                          {tr("inspector.copyStep")}
                        </button>
                        <button className="pill-btn" onClick={download}>
                          {tr("inspector.exportStep")}
                        </button>
                        {notice}
                      </div>
                      <pre>{sanitize(data)}</pre>
                    </>
                  )}
                </>
              )}
            </div>
          </div>
        )}
      </InspectorLayout>
    </section>
  );
}

interface TreeItem {
  id: string;
  level: number;
  text: string;
  opened?: boolean;
  hint?: string;
  calls?: Trace[];
  q?: Inspect;
  severity?: string;
}
function StepList({
  items,
  current,
  choose,
}: {
  items: TreeItem[];
  current: string;
  choose: (r: TreeItem) => void;
}) {
  const ref = useRef<HTMLElement>(null);
  const [top, setTop] = useState(0),
    [height, setHeight] = useState(600);
  const index = items.findIndex((r) => r.id === current);
  const row = 34;
  useLayoutEffect(() => {
    const el = ref.current!;
    const observer = new ResizeObserver(() => setHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    const el = ref.current!;
    if (index < 0) {
      el.scrollTop = 0;
      setTop(0);
      return;
    }
    if (index * row < el.scrollTop) el.scrollTop = index * row;
    else if ((index + 1) * row > el.scrollTop + el.clientHeight)
      el.scrollTop = (index + 1) * row - el.clientHeight;
    setTop(el.scrollTop);
  }, [current, index, height]);
  const first = Math.max(0, Math.min(items.length - Math.ceil(height / row), Math.floor(top / row)) - 5);
  return (
    <nav ref={ref} aria-label={tr("inspector.navigation")} onScroll={(e) => setTop(e.currentTarget.scrollTop)}>
      {!items.length && <p>{tr("inspector.noMatches")}</p>}
      <div style={{ height: row * items.length }}>
        <div aria-hidden="true" style={{ height: first * row }} />
        {items.slice(first, first + Math.ceil(height / row) + 10).map((r) => {
          const a = r.calls?.[0];
          const label = r.q
            ? r.text +
              "　" +
              (a ? (effectTitle(a) ?? formatToolCall(a).title) : tr("inspector.reply")) +
              (r.calls!.length > 1 ? " ×" + r.calls!.length : "")
            : (r.opened ? "▾ " : "▸ ") + r.text;
          return (
            <button
              key={r.id}
                onContextMenu={event => openMenu(event, [
                  [r.q ? item(FileText, tr("context.selectThis"), () => choose(r))
                    : item(ChevronRight, tr(r.opened ? "context.collapseDetails" : "context.expand"), () => choose(r))],
                  [
                    item(Copy, tr("context.copyTitle"), () => copyText(r.q ? label : r.text)),
                    !!a && item(Copy, tr("context.toolsInfo"), () => copyText(a.name)),
                    !!a && item(Copy, tr("context.copyId"), () => copyText(a.callId)),
                  ],
                ])}
              onClick={() => choose(r)}
              title={r.hint || label}
              aria-current={r.id === current ? "step" : undefined}
              aria-expanded={r.opened}
              data-severity={r.severity}
              data-level={r.level}
              style={{ height: row }}
            >
              {label}
            </button>
          );
        })}
      </div>
    </nav>
  );
}

function PerformanceSummary({
  turn,
  choose,
}: {
  turn: Report["turns"][number];
  choose: (q: Inspect) => void;
}) {
  const model = turn.attempts?.length
    ? turn.attempts.reduce((n, a) => n + (a.elapsedMs ?? 0), 0)
    : turn.usage.reduce((n, u) => n + u.ms, 0);
  const intervals = turn.trace
    .flatMap((t) =>
      t.startedAt != null && t.finishedAt != null ? [{ start: t.startedAt, end: t.finishedAt, t }] : [],
    )
    .sort((a, b) => a.start - b.start);
  let toolMs = 0,
    last = 0;
  for (const v of intervals) {
    toolMs += Math.max(0, v.end - Math.max(last, v.start));
    last = Math.max(last, v.end);
  }
  const resources = turn.trace.flatMap((t) => actions(t).flatMap((a) => (a.resources ? [a.resources] : [])));
  const total = turn.completedAt ? turn.completedAt - turn.createdAt : 0;
  const display = (ms: number) =>
    formatDuration(ms) + (total > 0 ? " · " + ((ms * 100) / total).toFixed(1) + "%" : "");
  return (
    <>
      <MetricRow label={tr("inspector.request")}>{display(model)}</MetricRow>
      <MetricRow label={tr("inspector.tools")}>{intervals.length ? display(toolMs) : "—"}</MetricRow>
      {!!resources.length && (
        <MetricRow label={tr("inspector.minMemory")}>{Math.min(...resources.map((r) => r.availableMiB))} MiB</MetricRow>
      )}
      <h4>{tr("inspector.longest")}</h4>
      {intervals
        .sort((a, b) => b.end - b.start - (a.end - a.start))
        .slice(0, 10)
        .map(({ start, end, t }) => (
          <button key={t.callId} className="ins-link" onClick={() => choose({ turn: turn.id, step: t.step })}>
            {tr("inspector.elapsed", { step: t.step, tool: t.name, ms: end - start })}
          </button>
        ))}
    </>
  );
}
