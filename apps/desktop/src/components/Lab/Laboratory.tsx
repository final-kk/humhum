import { currentLocale, tr } from "../../i18n/index.ts";
import { useEffect, useRef, useState } from "react";
import {
  BarChart3,
  BookOpen,
  ChevronLeft,
  ChevronRight,
  ClipboardList,
  Copy,
  FileText,
  FlaskConical,
  FolderOpen,
  Headphones,
  PanelRight,
  Pause,
  RotateCw,
  Square,
  Play,
  Plus,
  Settings2,
} from "lucide-react";
import { copyText, item, openMenu } from "../Studio/menuActions";
import { Select } from "../Studio/Select";
import { useProjectStore } from "../../store/projectStore";
import { sessionDraftKey, useAgentStore } from "../Agent/agentStore";
import { joinPath, projectCollection } from "../../services/projectPaths";
import { confirmAction } from "../../services/dialogs";
import { Designer } from "./Designer";
import { Compare, Music, Process, metricLabel, display } from "./Compare";
import {
  describe,
  design,
  editProject,
  editTrial,
  intentNames,
  lab,
  label,
  pages,
  request,
  setLab,
  stageNames,
  statusNames,
  useLab,
  type Detail,
  type Row,
  type Snapshot,
  type Study,
  type Trial,
} from "./client";
import "./lab.css";

const icons = [FlaskConical, ClipboardList, Play, FolderOpen, BarChart3, Headphones, BookOpen, Settings2];
type Act = (type: string, data?: Row) => Promise<void>;
const finished = (t: Trial) => ["done", "failed", "interrupted", "stopped"].includes(t.status);
function status(s: Snapshot, t: Trial) {
  return s.requested[t.id]
    ? tr(s.requested[t.id] === "paused" ? "lab.pauseAfter" : "lab.stopAfter")
    : statusNames[t.status];
}
function toggle(id: string) {
  const { selected } = lab();
  setLab({
    selected: selected.includes(id)
      ? selected.filter((v) => v !== id)
      : selected.length < 6
        ? [...selected, id]
        : selected,
  });
}
function compareAction(ids: string[], id: string) {
  return item(BarChart3, tr("lab.compare"), () => toggle(id), {
    checked: ids.includes(id), disabled: ids.length >= 6 && !ids.includes(id),
  });
}

function focus(id: string) {
  setLab({ focus: id });
}
const complain = (e: unknown) => setLab({ error: String(e) });
async function run(act: Act, g: Study, id?: string, comment?: string) {
  const paid = g.stages.some((v) => v.kind === "agent");
  if (
    !(await confirmAction(() => ({
      title: id ? tr("lab.continueTitle") : tr("lab.startTitle"),
      message: g.name + " · " + tr("lab.stageCount", { count: g.stages.length }),
      detail: [paid && tr("lab.cost"), tr("lab.consent")].filter(Boolean).join(" "),
      confirmLabel: id ? tr("lab.confirmContinue") : tr("lab.start"),
    })))
  )
    return;
  await act("control", { command: id ? "resume" : "start", group: g.id, id, comment });
}
function queueButton(act: Act, g: Study, t: Trial, comment: string) {
  const command = (v: string) => void act("control", { command: v, id: t.id });
  return (
    <>
      {!finished(t) && (
        <>
          {t.status === "running" ? (
            <button className="pill-btn" onClick={() => command("pause")}>
              {tr("lab.pauseAfter")}
            </button>
          ) : (
            <button className="pill-btn cta" onClick={() => void run(act, g, t.id, comment)}>
              {t.status === "queued" ? tr("lab.startOne") : tr("lab.resume")}
            </button>
          )}
          {t.status === "queued" && (
            <button className="pill-btn" onClick={() => command("pause")}>
              {tr("common.pause")}
            </button>
          )}
          <button className="pill-btn" onClick={() => command("stop")}>
            {t.status === "running" ? tr("lab.stopAfter") : tr("common.stop")}
          </button>
        </>
      )}
      <button className="pill-btn" onClick={() => command("retry")}>
        {tr("lab.retest")}
      </button>
      <button className="pill-btn" onClick={() => design({ kind: "trial", id: t.id }, g.id)}>
        {tr("lab.followUp")}
      </button>
    </>
  );
}
function Extract({ s, t }: { s: Snapshot; t: Trial }) {
  const [name, rename] = useState("");
  const [path, complete] = useState("");
  const [busy, pending] = useState(false);
  const parent = projectCollection();
  const extract = async () => {
    pending(true);
    try {
      complete(await request<string>("extract", { id: t.id, head: t.head, name: name.trim() }, s.instance));
    } finally {
      pending(false);
    }
  };
  return (
    <details>
      <summary>{tr("lab.extract")}</summary>
      <div className="lab-flow">
        <small>{tr("lab.extractHint", { hash: t.head.slice(0, 8) })}</small>
        <input
          aria-label={tr("lab.extractName")}
          placeholder={tr("create.newName")}
          className="input-box"
          disabled={busy}
          value={name}
          onChange={(e) => {
            rename(e.target.value);
            complete("");
          }}
        />
        {path ? (
          <>
            <small role="status">{tr("lab.extracted", { path })}</small>
            <button className="pill-btn" onClick={() => void editProject(path).catch(complain)}>
              {tr("lab.openExtracted")}
            </button>
          </>
        ) : (
          <>
            {parent && <small>{joinPath(parent, name.trim())}</small>}
            <button
              className="pill-btn"
              disabled={busy || !name.trim() || !parent}
              onClick={() => void extract().catch(complain)}
            >
              {busy ? tr("lab.extracting") : tr("lab.copy")}
            </button>
          </>
        )}
      </div>
    </details>
  );
}
function Inspector({ s, t, act }: { s: Snapshot; t: Trial; act: Act }) {
  const [comment, text] = useState(""),
    [detail, set] = useState<Detail>(),
    [error, fail] = useState("");
  const g = s.book.studies.find((g) => g.id === t.group)!;
  const stage = g.stages[t.stage];
  const current = useProjectStore((v) => v.activeProject);
  const [opened,setOpened]=useState(false);
  useEffect(()=>{
    let live=true;
    setOpened(false);
    if(current)void request<{opened:string|null}>("project_location",{id:t.id},s.instance)
      .then(r=>{if(live)setOpened(r.opened===current.instance_id)}).catch(complain);
    return ()=>{live=false};
  },[current?.instance_id,s.instance,t.id]);
  const [refresh, update] = useState(0);
  useEffect(() => {
    let live = true;
    const get = () =>
      request<Detail>("detail", { id: t.id }, s.instance)
        .then((v) => {
          if (live) {
            set(v);
            fail("");
          }
        })
        .catch((e) => {
          if (live) fail(String(e));
        });
    void get();
    const timer = t.status === "running" ? setInterval(get, 2500) : undefined;
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [t.updated, s.instance, t.id, refresh, t.status]);
  const action = async () => {
    if (!opened && t.status === "queued") await act("control", { command: "pause", id: t.id });
    await editTrial(s.instance, t.id, opened);
  };
  return (
    <div className="lab-flow">
      <div className="lab-line">
        <h3>{tr("lab.inspector")}</h3>
        <button title={tr("lab.collapse")} className="icon-btn" onClick={() => setLab({ focus: undefined })}>
          <PanelRight size={14} />
        </button>
      </div>
      <b>{describe(t)}</b>
      <small>{t.folder}</small>
      <div className="lab-kv">
        <span>{tr("lab.execution")}</span>
        <b>{status(s, t)}</b>
        <span>{tr("lab.elapsed")}</span>
        <b>{tr("sources.duration", { seconds: (t.elapsed_ms / 1000).toFixed(1) })}</b>
        <span>{tr("lab.build")}</span>
        <b>{t.build.slice(0, 8)}</b>
        <span>{tr("lab.startPoint")}</span>
        <b>{t.initial.slice(0, 8)}</b>
        <span>{tr("lab.revision")}</span>
        <b>{t.head.slice(0, 8)}</b>
        {t.retry_of && (
          <>
            <span>{tr("lab.retestSource")}</span>
            <b>{t.retry_of.slice(0, 8)}</b>
          </>
        )}
      </div>
      {t.error && <p role="alert">{t.error}</p>}
      {stage && !finished(t) && (
        <>
          <b>{stageNames[stage.kind]}</b>
          <p>
            {"instruction" in stage
              ? stage.instruction
              : "prompt" in stage
                ? stage.prompt
                : "source" in stage
                  ? stage.source
                  : ""}
          </p>
        </>
      )}
      {["paused", "manual", "review"].includes(t.status) && (
        <>
          <small>{tr("lab.editHint")}</small>
          <textarea
            className="input-box"
            placeholder={tr("lab.review")}
            value={comment}
            onChange={(e) => text(e.target.value)}
          />
        </>
      )}
      <div className="lab-wrap">
        <button
          className="pill-btn"
          disabled={t.status === "running"}
          onClick={() => void action().catch(complain)}
        >
          {opened ? tr("lab.saveClose") : finished(t) ? tr("common.openProject") : tr("lab.arrange")}
        </button>
        {queueButton(act, g, t, comment)}
      </div>
      {t.status !== "running" && <Extract key={t.id + t.head} s={s} t={t} />}
      <details>
        <summary>{tr("lab.details")}</summary>
        <pre>{JSON.stringify(g.stages, null, 2)}</pre>
      </details>
      {error && <p role="alert">{error}</p>}
      <div className="lab-line">
        <b>{tr("lab.recordings")}</b>
        <button className="pill-btn compact" onClick={() => update(refresh + 1)}>
          {tr("common.refresh")}
        </button>
      </div>
      {detail && (
        <>
          <Process data={detail} />
          <details>
            <summary>{tr("lab.snapshot")}</summary>
            <Music data={detail} />
          </details>
        </>
      )}
    </div>
  );
}
function Records({ s, act }: { s: Snapshot; act: Act }) {
  const [list, show] = useState<{ runs: Row[]; issues: string[] }>();
  const [filter, search] = useState("");
  const [selected, choose] = useState<Row[]>([]);
  const [loading, wait] = useState(false);
  const [peek, view] = useState<string>();
  const [result, set] = useState<Detail>();
  const ids = useLab((l) => l.selected);
  async function load() {
    wait(true);
    try {
      show(await request("catalog"));
    } catch (e) {
      complain(e);
    } finally {
      wait(false);
    }
  }
  async function viewReport(id: string) {
    try {
      set(await request<Detail>("detail", { id }, s.instance));
      view(id);
    } catch (e) {
      complain(e);
    }
  }

  return (
    <section>
      <div className="lab-line">
        <h3>{tr("lab.imports", { count: s.book.imports.length })}</h3>
        <button className="pill-btn" disabled={loading} onClick={() => void load()}>
          {loading ? tr("lab.reading") : tr("lab.register")}
        </button>
      </div>
      <small>{tr("lab.registerHint")}</small>
      {list && (
        <>
          <div className="lab-wrap">
            <input
              className="input-box"
              placeholder={tr("lab.search")}
              value={filter}
              onChange={(e) => search(e.target.value)}
            />
            <button
              className="pill-btn"
              onClick={() => {
                show(undefined);
                choose([]);
              }}
            >
              {tr("common.cancel")}
            </button>
            <button
              disabled={!selected.length}
              className="pill-btn cta"
              onClick={async () => {
                await act("register", { records: selected.map((r) => [r.folder, r.id]) });
                show(undefined);
                choose([]);
              }}
            >
              {tr("lab.registerCount", { count: selected.length })}
            </button>
          </div>
          {list.issues.map((issue) => (
            <p role="alert" key={issue}>
              {issue}
            </p>
          ))}
          <div className="lab-pick">
            {list.runs
              .filter((r) =>
                (r.key.folder + " " + r.report.spec.build?.commit)
                  .toLowerCase()
                  .includes(filter.toLowerCase()),
              )
              .map((r) => (
                <label key={r.key.folder + r.key.id} className="lab-option">
                  <input
                    type="checkbox"
                    checked={selected.includes(r.key)}
                    onChange={(e) =>
                      choose(e.target.checked ? [...selected, r.key] : selected.filter((t) => t !== r.key))
                    }
                  />
                  {r.key.folder}
                </label>
              ))}
          </div>
        </>
      )}
      {s.book.imports.map((i) => (
        <div className="lab-line" key={i.id}
          onContextMenu={event => openMenu(event, [
            [
              item(FileText, tr("lab.viewReport"), () => viewReport(i.id)),
              item(FolderOpen, tr("common.openProject"), () => editTrial(s.instance, i.id).catch(complain)),
              compareAction(ids, i.id),
            ],
            [
              item(Copy, tr("context.copyTitle"), () => copyText(i.title)),
              item(Copy, tr("context.copyHash"), () => copyText(i.head)),
            ],
          ])}>
          <label className="lab-option">
            <input
              type="checkbox"
              checked={ids.includes(i.id)}
              disabled={ids.length >= 6 && !ids.includes(i.id)}
              onChange={() => toggle(i.id)}
            />
            {i.title} · {i.head.slice(0, 8)}
          </label>
          <div className="lab-wrap">
            <button
              className="pill-btn"
                onClick={() => void viewReport(i.id)}
            >
              {tr("lab.viewReport")}
            </button>
            <button
              className="pill-btn"
              onClick={() => void editTrial(s.instance,i.id).catch(complain)}
            >
              {tr("common.openProject")}
            </button>
          </div>
        </div>
      ))}
      {peek && result && (
        <>
          <div className="lab-wrap">
            <button
              className="pill-btn"
              onClick={() => {
                const a = useAgentStore.getState(),
                  key = sessionDraftKey(a.activeId);
                if (!a.activeId && !useProjectStore.getState().activeProject)
                  return complain(tr("lab.openProject"));
                if (a.drafts[key]?.trim()) return complain(tr("lab.draft"));
                a.setDraft(key, result.import!.spec.prompt);
                setLab({ showing: false });
              }}
            >
              {tr("lab.copyTask")}
            </button>
            <button className="pill-btn" onClick={() => view(undefined)}>
              {tr("common.collapse")}
            </button>
          </div>
          <Process data={result} />
        </>
      )}
    </section>
  );
}
function Trials({ s, g, act, projects }: { s: Snapshot; g?: Study; act: Act; projects: boolean }) {
  const [query, search] = useState(""),
    [sort, order] = useState("created"),
    [filter, include] = useState("");
  const ids = useLab((l) => l.selected);
  const list = s.book.trials
    .filter(
      (t) =>
        (!g || t.group === g.id) &&
        (!filter || filter === t.status) &&
        [describe(t), t.folder, t.build, t.condition.route, t.condition.execution, t.condition.intent]
          .join(" ")
          .toLowerCase()
          .includes(query.toLowerCase()),
    )
    .sort((a, b) =>
      sort === "elapsed"
        ? b.elapsed_ms - a.elapsed_ms
        : sort === "route"
          ? a.condition.route.localeCompare(b.condition.route)
          : b.created - a.created,
    );
  async function openTrial(t: Trial) {
    if (t.status === "running") return;
    if (t.status === "queued") await act("control", { command: "pause", id: t.id });
    await editTrial(s.instance, t.id);
  }

  function trialMenu(t: Trial) {
    const study = s.book.studies.find(entry => entry.id === t.group);
    const command = (name: string) => act("control", { command: name, id: t.id });
    return [
      [
        item(FileText, tr("lab.details"), () => focus(t.id)),
        item(FolderOpen, tr("common.openProject"), () => openTrial(t).catch(complain), { disabled: t.status === "running" }),
        compareAction(ids, t.id),
      ],
      [
        !!study && !finished(t) && t.status !== "running" && item(Play, tr(t.status === "queued" ? "lab.startOne" : "lab.resume"),
          () => run(act, study, t.id)),
        (t.status === "running" || t.status === "queued") && item(Pause, tr(t.status === "running" ? "lab.pauseAfter" : "common.pause"),
          () => command("pause")),
        item(RotateCw, tr("lab.retest"), () => command("retry")),
        item(FlaskConical, tr("lab.followUp"), () => design({ kind: "trial", id: t.id }, t.group)),
      ],
      [item(Copy, tr("context.copyId"), () => copyText(t.id))],
      [!finished(t) && item(Square, tr(t.status === "running" ? "lab.stopAfter" : "common.stop"),
        () => command("stop"), { danger: true })],
    ];
  }

  return (
    <div className="lab-flow">
      {g && (
        <details>
          <summary>{tr("lab.stages", { name: g.name })}</summary>
          <pre>{JSON.stringify(g.stages, null, 2)}</pre>
        </details>
      )}
      <div className="lab-wrap">
        <input
          className="input-box"
          value={query}
          placeholder={tr("lab.searchTrials")}
          onChange={(e) => search(e.target.value)}
        />
        <Select
          label={tr("lab.state")}
          value={filter}
          onChange={include}
          options={[
            { value: "", label: tr("lab.all") },
            ...Object.entries(statusNames).map(([value, label]) => ({ value, label })),
          ]}
        />
        <Select
          label={tr("lab.sort")}
          value={sort}
          onChange={order}
          options={[
            { value: "created", label: tr("lab.newest") },
            { value: "elapsed", label: tr("lab.longest") },
            { value: "route", label: tr("designer.organization") },
          ]}
        />
        {g && (
          <button
            className="pill-btn cta"
            disabled={!s.book.trials.some((t) => t.group === g.id && t.status === "queued")}
            onClick={() => void run(act, g)}
          >
            <Play size={13} />
            {tr("lab.runGroup")}
          </button>
        )}
      </div>
      {!projects && (
        <div className="lab-wrap">
          <b>{tr("lab.filtered", { total: list.length })}</b>
          {Object.entries(statusNames).map(([key, name]) => {
            const n = list.filter((t) => t.status === key).length;
            return n ? (
              <span key={key}>
                {name} {n}
              </span>
            ) : null;
          })}
        </div>
      )}
      <div className="lab-table">
        <table>
          <thead>
            <tr>
              <th>{tr("lab.compare")}</th>
              <th>{tr("lab.trial")}</th>
              <th>{tr("lab.mode")}</th>
              <th>{tr("lab.currentStage")}</th>
              <th>{tr("lab.status")}</th>
              <th>{tr("lab.elapsed")}</th>
              <th>{tr("lab.version")}</th>
            </tr>
          </thead>
          <tbody>
            {list.map((t) => {
              const steps = s.book.studies.find((g) => g.id === t.group)!.stages,
                p = s.progress[t.id];
              return (
                <tr
                  key={t.id}
                  data-current={lab().focus === t.id}
                  onClick={() => focus(t.id)}
                  onDoubleClick={() => void openTrial(t).catch(complain)}
                  onContextMenu={event => openMenu(event, trialMenu(t))}
                >
                  <td>
                    <input
                      aria-label={tr("lab.select") + describe(t)}
                      type="checkbox"
                      checked={ids.includes(t.id)}
                      disabled={ids.length >= 6 && !ids.includes(t.id)}
                      onClick={(e) => e.stopPropagation()}
                      onChange={() => toggle(t.id)}
                    />
                  </td>
                  <td>
                    <button className="lab-link" onClick={() => focus(t.id)}>
                      {describe(t)}
                    </button>
                    {t.retry_of && <small>{tr("lab.retestTag")}</small>}
                  </td>
                  <td>
                    {t.condition.execution} / {intentNames[t.condition.intent]}
                  </td>
                  <td>
                    {Math.min(t.stage + 1, steps.length)}/{steps.length}　
                    {steps[t.stage] && !finished(t) ? stageNames[steps[t.stage].kind] : ""}
                    {p && t.status === "running" && (
                      <small> · {(p.step ? tr("labMetrics.steps", { step: p.step }) : "") + (p.name ?? p.kind)}</small>
                    )}
                  </td>
                  <td data-status={t.status} title={t.error}>
                    {status(s, t)}
                  </td>
                  <td>
                    {(
                      (t.elapsed_ms + (t.status === "running" ? Math.max(0, Date.now() - t.updated) : 0)) /
                      1000
                    ).toFixed(1)}{" "}
                    {tr("lab.seconds")}
                  </td>
                  <td className="mono">{t.build.slice(0, 7)}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {!list.length && <p>{tr("lab.noResults")}</p>}
      <div className="lab-wrap">
        <button className="pill-btn" onClick={() => setLab({ selected: [] })}>
          {tr("lab.clear")}
        </button>
        <button className="pill-btn" onClick={() => setLab({ page: "lab.results" })}>
          {tr("lab.selected", { total: ids.length })}
        </button>
        <button className="pill-btn" onClick={() => setLab({ page: "lab.blind" })}>
          {tr("proposals.blind")}
        </button>
      </div>
      {projects && <Records s={s} act={act} />}
    </div>
  );
}
function Research({ s, g, act }: { s: Snapshot; g?: Study; act: Act }) {
  const ids = useLab((l) => l.selected);
  const [note, edit] = useState<Row>({
    question: g?.question ?? "",
    observation: "",
    alternatives: "",
    hypothesis: "",
  });
  if (!g) return <p>{tr("lab.selectFirst")}</p>;
  return (
    <div className="lab-flow">
      <section>
        <h3>{tr("lab.notesTitle", { name: g.name })}</h3>
        <small>
          {tr("lab.link")}{" "}
          {ids.length ? ids.map((id) => label(s, id)).join(" / ") : tr("lab.groupHint")}
        </small>
        <div className="lab-wrap">
          {s.book.trials
            .filter((t) => t.group === g.id)
            .map((t) => (
              <label key={t.id} className="lab-option">
                <input
                  type="checkbox"
                  checked={ids.includes(t.id)}
                  disabled={ids.length === 6 && !ids.includes(t.id)}
                  onChange={() => toggle(t.id)}
                />
                {describe(t)}
              </label>
            ))}
          <button className="pill-btn" onClick={() => setLab({ selected: [] })}>
            {tr("lab.clear")}
          </button>
        </div>
        {Object.entries({
          question: tr("designer.question"),
          observation: tr("lab.observations"),
          alternatives: tr("lab.causes"),
          hypothesis: tr("lab.next"),
        }).map(([k, label]) => (
          <label key={k}>
            {label}
            <textarea
              className="input-box"
              rows={2}
              value={note[k]}
              onChange={(e) => edit({ ...note, [k]: e.target.value })}
            />
          </label>
        ))}
        <div>
          <button
            className="pill-btn cta"
            disabled={!note.observation.trim()}
            onClick={() => void act("note", { ...note, group: g.id, related: ids })}
          >
            {tr("lab.save")}
          </button>
        </div>
      </section>
      {s.notes
        .filter((n) => n.group === g.id)
        .map((n) => (
          <section key={n.at}>
            <small>
              {new Date(n.at).toLocaleString(currentLocale())} ·{" "}
              {n.related?.length
                ? n.related
                    .map((id: string, i: number) => label(s, id) + " · " + n.heads[i].slice(0, 8))
                    .join(" / ")
                : tr("lab.wholeGroup")}
            </small>
            <b>{n.question}</b>
            <p>{typeof n.observation === "string" ? n.observation : JSON.stringify(n.observation)}</p>
            <p>{n.alternatives}</p>
            <b>{n.hypothesis}</b>
            <div>
              <button
                className="pill-btn"
                onClick={() => design({ kind: "base", group: g.id }, g.id, n.hypothesis)}
              >
                {tr("lab.followFromBase")}
              </button>
            </div>
          </section>
        ))}
    </div>
  );
}
function Settings({ s, act }: { s: Snapshot; act: Act }) {
  const [limits, set] = useState(s.book.resources);
  const names = {
    workers: tr("lab.concurrent"),
    models: tr("lab.tasks"),
    renders: tr("lab.render"),
    instruments: tr("lab.external"),
    vocals: tr("lab.singing"),
  };
  return (
    <section className="lab-flow">
      <h3>{tr("lab.concurrency")}</h3>
      <small>
        {tr("lab.concurrencyHint")}
      </small>
      {Object.entries(limits).map(([k, n]) => (
        <label className="lab-line" key={k}>
          {names[k as keyof typeof limits]}
          <input
            className="input-box"
            type="number"
            min={1}
            max={64}
            value={n}
            onChange={(e) => set({ ...limits, [k]: +e.target.value })}
          />
        </label>
      ))}
      <div>
        <button className="pill-btn cta" onClick={() => void act("resources", { resources: limits })}>
          {tr("lab.saveSettings")}
        </button>
      </div>
      <p>{tr("lab.location", { path: s.root })}</p>
      <small>{tr("lab.buildId", { build: s.build })}</small>
    </section>
  );
}

export function Laboratory() {
  const { snapshot: s, page, group, focus: id, error, selected, start, generation } = useLab();
  const [busy, wait] = useState(false),
    [collapsed, collapse] = useState(false);
  const [exported,setExported]=useState("");
  const seq = useRef(0),
    body = useRef<HTMLDivElement>(null);
  const work = s?.instance;
  useEffect(() => setExported(""), [work]);
  useEffect(() => {
    body.current?.scrollTo(0, 0);
  }, [page, group]);
  useEffect(() => {
    if (!work) return;
    let live = true,
      pending = false;
    const reload = async () => {
      if (pending) return;
      pending = true;
      const n = seq.current;
      try {
        const next = await request("snapshot", {}, work);
        if (live && n === seq.current) setLab({ snapshot: next });
      } catch (e) {
        if (live) complain(e);
      } finally {
        pending = false;
      }
    };
    void reload();
    const timer = setInterval(() => {
      if (lab().snapshot?.running) void reload();
    }, 900);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [work]);
  if (!s) return null;
  const g = s.book.studies.find((g) => g.id === group),
    t = s.book.trials.find((t) => t.id === id);
  const side = t && (page === "lab.projects" || page === "lab.jobs");
  const trials = s.book.trials.filter((t) => !g || t.group === group);
  const action = async (type: string, params: Row = {}) => {
    const n = ++seq.current;
    wait(true);
    setLab({ error: undefined });
    try {
      const next = await request(type, params, s.instance);
      if (lab().snapshot?.instance !== s.instance || n !== seq.current) return;
      seq.current++;
      setLab({ snapshot: next });
      if (type === "design")
        setLab({ page: "lab.jobs", start: undefined, focus: undefined, group: next.book.studies.at(-1)?.id });
    } catch (e) {
      complain(e);
      if (type === "vote") throw e;
    } finally {
      wait(false);
    }
  };
  return (
    <main className="lab-shell" data-domain="daw" data-small={collapsed} data-side={!!side}>
      <nav className="glass-surface">
        <button className="lab-nav" title={tr("lab.collapseNavigation")} onClick={() => collapse(!collapsed)}>
          {collapsed ? <ChevronRight size={15} /> : <ChevronLeft size={15} />}
          <span>{tr("lab.modeTitle")}</span>
        </button>
        {pages.map((p, i) => {
          const Icon = icons[i];
          return (
            <button
              key={p}
              title={tr(p)}
              className="lab-nav"
              aria-pressed={p === page}
              onClick={() => setLab({ page: p })}
            >
              <Icon size={15} />
              <span>{tr(p)}</span>
            </button>
          );
        })}
        <button className="lab-nav" title={tr("lab.newGroup")} onClick={() => design()}>
          <Plus size={15} />
          <span>{tr("lab.newGroup")}</span>
        </button>
      </nav>
      <div className="glass-surface lab-center">
        <header className="lab-line">
          <h2>{tr(page)}</h2>
          <div className="lab-wrap">
            {page !== "lab.design" && (
              <Select
                label={tr("usage.experiment")}
                value={group ?? ""}
                options={[
                  { value: "", label: tr("lab.groups") },
                  ...s.book.studies.map((g) => ({ value: g.id, label: g.name })),
                ]}
                onChange={(v) => setLab({ group: v || undefined, focus: undefined })}
              />
            )}
            <button
              className="pill-btn"
              onClick={() => void action("control", { command: s.queuePaused ? "continue" : "hold" })}
            >
              {s.queuePaused ? tr("lab.resumeQueue") : tr("lab.pauseQueue")}
            </button>
            {page !== "lab.design" && (
              <button className="pill-btn cta" onClick={() => design()}>
                <Plus size={13} />
                {tr("lab.newGroup")}
              </button>
            )}
          </div>
        </header>
        {(error || s.fault) && (
          <div className="lab-line" role="alert">
            {error ?? s.fault}
            <button className="pill-btn compact" onClick={() => setLab({ error: undefined })}>
              {tr("common.close")}
            </button>
          </div>
        )}
        <div className="lab-body" ref={body}>
          <div hidden={page !== "lab.design"}>
            <Designer
              key={work + JSON.stringify(start) + generation}
              s={s}
              busy={busy}
              submit={(design) => action("design", { design })}
            />
          </div>
          {page === "lab.overview" && (
            <div className="lab-flow">
              <section>
                <h2>{s.book.name}</h2>
                <small>{s.root}</small>
                <div className="lab-counts">
                  {[
                    [tr("usage.experiment"), s.book.studies.length],
                    [tr("lab.selection"), trials.length],
                    [tr("lab.complete"), trials.filter((t) => t.status === "done").length],
                    [
                      tr("lab.interrupted"),
                      trials.filter((t) => t.status === "failed" || t.status === "interrupted").length,
                    ],
                    [tr("lab.registered"), s.book.imports.length],
                  ].map(([k, n]) => (
                    <div key={k}>
                      <small>{k}</small>
                      <strong>{n}</strong>
                    </div>
                  ))}
                </div>
                <span>{tr("lab.summary")}</span>
              </section>
              <button className="pill-btn" disabled={!!s.running} onClick={()=>void request<string>("export_reports",{},s.instance)
                .then(path=>{if(lab().snapshot?.instance===s.instance)setExported(path)}).catch(complain)}>{tr("lab.export")}</button>
              {exported && <span role="status">{exported}</span>}
              {s.reports.length > 0 && (
                <section>
                  <h3>{tr("lab.reports")}</h3>
                  <small>
                    {tr("lab.archives")}
                  </small>
                  {s.reports.map((r) => (
                    <details key={r.at}>
                      <summary>
                        {new Date(r.at).toLocaleString(currentLocale())}　
                        {r.records.map((item: Row) => label(s, item.id)).join(" / ")}
                      </summary>
                      <div className="lab-table">
                        <table>
                          <thead>
                            <tr>
                              <th>{tr("lab.metrics")}</th>
                              {r.records.map((v: Row) => (
                                <th key={v.id}>
                                  {v.study?.name} · {label(s, v.id)} · {v.head.slice(0, 8)}
                                </th>
                              ))}
                            </tr>
                          </thead>
                          <tbody>
                            {Array.from(
                              new Set<string>(r.records.flatMap((v: Row) => Object.keys(v.metrics))),
                            ).map((k) => (
                              <tr key={k}>
                                <td>{metricLabel(k)}</td>
                                {r.records.map((v: Row) => (
                                  <td key={v.id}>{display(v.metrics[k])}</td>
                                ))}
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                      <button
                        className="pill-btn"
                        onClick={() =>
                          setLab({ page: "lab.results", selected: r.records.map((v: Row) => v.id) })
                        }
                      >
                        {tr("lab.compareLatest")}
                      </button>
                    </details>
                  ))}
                </section>
              )}
              {s.book.studies
                .slice()
                .reverse()
                .map((st) => (
                  <section key={st.id}
                    onContextMenu={event => openMenu(event, [
                      [
                        item(ClipboardList, tr("lab.view", { count: s.book.trials.filter(t => t.group === st.id).length }),
                          () => setLab({ page: "lab.jobs", group: st.id, focus: undefined })),
                        item(FlaskConical, tr("lab.sameBase"), () => design({ kind: "base", group: st.id })),
                        item(BookOpen, tr("lab.notes"), () => setLab({ page: "lab.notebook", group: st.id })),
                      ],
                      [
                        item(Copy, tr("context.copyName"), () => copyText(st.name)),
                        item(Copy, tr("context.copyId"), () => copyText(st.id)),
                      ],
                    ])}>
                    <div className="lab-line">
                      <h3>{st.name}</h3>
                      <small>{new Date(st.created).toLocaleString(currentLocale())}</small>
                    </div>
                    <p>{st.question}</p>
                    <small>
                      {tr("lab.origin", { name: st.origin.name, revision: st.origin.commit.slice(0, 8), base: st.base.commit.slice(0, 8) })}{" "}
                      {st.parent && tr("lab.derived") + s.book.studies.find((a) => a.id === st.parent)?.name}
                    </small>
                    <div className="lab-wrap">
                      <button
                        className="pill-btn"
                        onClick={() => setLab({ page: "lab.jobs", group: st.id, focus: undefined })}
                      >
                        {tr("lab.view", { count: s.book.trials.filter((t) => t.group === st.id).length })}
                      </button>
                      <button className="pill-btn" onClick={() => design({ kind: "base", group: st.id })}>
                        {tr("lab.sameBase")}
                      </button>
                      <button className="pill-btn" onClick={() => setLab({ page: "lab.notebook", group: st.id })}>
                        {tr("lab.notes")}
                      </button>
                    </div>
                  </section>
                ))}
            </div>
          )}
          {(page === "lab.jobs" || page === "lab.projects") && (
            <Trials s={s} g={g} act={action} projects={page === "lab.projects"} />
          )}
          {(page === "lab.results" || page === "lab.blind") && (
            <Compare s={s} blind={page === "lab.blind"} act={action} />
          )}
          {page === "lab.notebook" && <Research key={g?.id} s={s} g={g} act={action} />}
          {page === "lab.settings" && <Settings s={s} act={action} />}
        </div>
        <footer className="lab-line">
          <span>
            {busy
              ? tr("common.processing")
              : s.queuePaused
                ? tr("lab.paused")
                : tr("lab.queue", {
                    running: s.running,
                    workers: s.book.resources.workers,
                    waiting: s.book.trials.filter((t) => t.status === "queued").length,
                  })}
          </span>
          <button className="pill-btn compact" onClick={() => setLab({ page: "lab.results" })}>
            {tr("compare.selected", { total: selected.length })}
          </button>
        </footer>
      </div>
      {side && (
        <aside className="glass-surface">
          <Inspector key={t.id} s={s} t={t} act={action} />
        </aside>
      )}
    </main>
  );
}
