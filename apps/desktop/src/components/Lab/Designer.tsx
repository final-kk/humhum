import { tr } from "../../i18n/index.ts";
import { useState } from "react";
import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { Select, type SelectOption } from "../Studio/Select";
import { modelOption } from "../ProviderLogo";
import { Switch } from "../Studio/Switch";
import { useAgentStore } from "../Agent/agentStore";
import { useProjectStore } from "../../store/projectStore";
import { candidates, modelKey, type ModelRef } from "../../../agent/modelCatalog";
import {
  request,
  stageNames,
  routeOptions,
  routes,
  saved,
  intentNames,
  describe,
  lab,
  type Condition,
  type Row,
  type Start,
  type Stage,
  type Snapshot,
} from "./client";

const examples = {
  get H01() { return tr("designer.chord"); },
  get H02() { return tr("designer.transition"); },
  get H03() { return tr("designer.ambiguous"); },
  get H04() { return tr("designer.timing"); },
  get H11() { return tr("designer.bars24"); },
  get H20() { return tr("designer.bars16"); },
};
const templates = () => Object.entries(examples).map(([id, label]) => ({ value: id, label: id + " · " + label }));
// Editing the prompt replaces the default stage with plain user text.
function exampleStage(id: keyof typeof examples): Stage {
  return { kind: "agent", get prompt() { return tr(`scenario.${id}`); } };
}
function Checks({
  items,
  values,
  change,
}: {
  items: SelectOption<string>[];
  values: string[];
  change: (values: string[]) => void;
}) {
  return (
    <div className="lab-wrap">
      {items.map((o) => (
        <label className="lab-option" key={o.value}>
          <input
            type="checkbox"
            checked={values.includes(o.value)}
            onChange={(e) =>
              change(e.target.checked ? [...values, o.value] : values.filter((v) => v !== o.value))
            }
          />
          {o.icon}{o.label}
        </label>
      ))}
    </div>
  );
}
export function Designer({
  s,
  submit,
  busy,
}: {
  s: Snapshot;
  submit: (design: Row) => Promise<void>;
  busy: boolean;
}) {
  const initial = lab().start;
  const parent =
    initial?.kind === "base"
      ? initial.group
      : initial?.kind === "trial"
        ? s.book.trials.find((t) => t.id === initial.id)?.group
        : undefined;
  const prior = s.book.studies.find((g) => g.id === parent);
  const active = useProjectStore((p) => p.activeProject);
  const settings = useAgentStore((a) => a.settings?.settings);
  const models = settings ? candidates(settings, "chat") : [];
  const options = models.map(m => modelOption(settings!, m));
  const resolve = (key: string) => models.find((m) => modelKey(m.id) === key)?.id;
  const [start, source] = useState<Start>(initial ?? { kind: "template", scenario: "H01" });
  const [name, title] = useState(prior ? prior.name + tr("designer.followUp") : "");
  const [question, ask] = useState(lab().hypothesis || prior?.question || "");
  const [commits, history] = useState<{ hash: string; summary: string }[]>([]);
  const [error, fail] = useState("");
  const [matrix, all] = useState(true);
  const [rows, custom] = useState<Condition[]>([]);
  const [rs, routesOf] = useState(["score", "linked"]),
    [exec, modes] = useState(["script"]),
    [intent, preferences] = useState(["context"]);
  const [ms, choose] = useState<string[]>([modelKey(settings?.bindings.chat) || ""]);
  const [n, repeat] = useState(1);
  const [stages, set] = useState<Stage[]>(
    prior?.stages ?? [
      initial ? { kind: "agent", prompt: "" } : exampleStage("H01"),
      { kind: "verify", min_tracks: 1, min_notes: 1, preserve_expression: false },
      { kind: "render" },
    ],
  );
  const [simple, easy] = useState(!prior);
  const [next, kind] = useState<string>("agent");
  const [which, pick] = useState("template");
  const hasModel = stages.some((t) => t.kind === "agent");
  const conditions = matrix
    ? rs.flatMap((r) =>
        exec.flatMap((ex) =>
          intent.flatMap((i) =>
            ms.map((m) => ({ route: r, execution: ex, intent: i, model: resolve(m) ?? null })),
          ),
        ),
      )
    : rows;
  const count = conditions.length * n;
  const needsModel =
    hasModel &&
    stages.find((st) => st.kind === "model" || st.kind === "agent")?.kind === "agent" &&
    conditions.some((c) => !c.model);
  function localExample() {
    source({ kind: "template", scenario: "H04" });
    all(true);
    routesOf(["score", "linked"]);
    modes(["script"]);
    preferences(["context"]);
    choose([""]);
    repeat(1);
    title(tr("designer.localTitle"));
    ask(tr("designer.localQuestion"));
    set([
      { kind: "script", source: "track('Keys').clips[0].notes[0].velocity = 57;" },
      { kind: "verify", min_tracks: 1, min_notes: 1, preserve_expression: false },
      { kind: "render" },
    ]);
    easy(false);
  }
  function replace(index: number, stage: Stage) {
    set(stages.map((v, i) => (i === index ? stage : v)));
  }
  function move(index: number, d: number) {
    const a = stages.slice();
    [a[index], a[index + d]] = [a[index + d], a[index]];
    set(a);
  }
  function template(id: string) {
    source({ kind: "template", scenario: id });
    const first = stages.findIndex((s) => s.kind === "agent");
    if (first >= 0) replace(first, exampleStage(id as keyof typeof examples));
  }
  async function selectProject(path: string, head?: string) {
    if (!path) return;
    const data = await request<{ head: string; commits: { hash: string; summary: string }[] }>("history", {
      path,
    });
    source({ kind: "project", path, commit: head ?? data.head });
    history(data.commits);
  }
  async function changeStart(v: string) {
    fail("");
    try {
      if (v === "project") {
        const path = await open({ directory: true, title: tr("designer.choose") });
        if (typeof path !== "string") return;
        await selectProject(path);
      } else if (v === "current") {
        const p = await saved();
        if (!p.activeProject) throw Error(tr("designer.openFirst"));
        await selectProject(p.activeProject.root, p.projectVersion?.head_commit);
      } else if (v === "template") template("H01");
      else if (v === "empty") source({ kind: "empty" });
      else if (v === "trial") source({ kind: "trial", id: s.book.trials.at(-1)!.id });
      else if (v === "base") source({ kind: "base", group: s.book.studies.at(-1)!.id });
      pick(v);
    } catch (e) {
      fail(String(e));
    }
  }
  const defaults: Record<string, Stage> = {
    agent: { kind: "agent", prompt: "" },
    script: { kind: "script", source: "print(project.tracks.length)" },
    manual: { kind: "manual", instruction: tr("designer.edit") },
    model: { kind: "model", model: models[0]?.id },
    checkpoint: { kind: "checkpoint", name: tr("labMetrics.stage", { index: stages.length + 1 }) },
    render: { kind: "render" },
    verify: { kind: "verify", min_tracks: 1, min_notes: 1, preserve_expression: false },
    review: { kind: "review", instruction: tr("designer.listen") },
  };
  const selector = (value: ModelRef | null, change: (m: ModelRef | null) => void, local: boolean) => (
    <Select
      label={tr("designer.model")}
      menuWidth={330}
      options={local ? [{ value: "", label: tr("designer.local") }, ...options] : options}
      value={modelKey(value ?? undefined)}
      onChange={(key) => change(resolve(key) ?? null)}
    />
  );
  const intentOptions = Object.entries(intentNames).map(([value, label]) => ({ value, label }));
  const agentOptions = [
    { value: "script", label: tr("designer.script") },
    { value: "tools", label: tr("designer.tools") },
  ];
  const startOptions = [
    { value: "template", label: tr("designer.presets") },
    { value: "empty", label: tr("designer.empty") },
    { value: "project", label: tr("designer.chooseRevision") },
    ...(active ? [{ value: "current", label: tr("common.currentProject") }] : []),
    ...(s.book.trials.length
      ? [
          { value: "trial", label: tr("designer.result") },
          { value: "base", label: tr("designer.existing") },
        ]
      : []),
  ];
  return (
    <div className="lab-flow">
      <div className="lab-line">
        <div className="lab-wrap">
          <button
            className="pill-btn"
            aria-pressed={simple}
            disabled={
              !simple &&
              (!matrix ||
                rs.join() !== "score,linked" ||
                ms.length !== 1 ||
                exec.join() !== "script" ||
                intent.join() !== "context" ||
                n !== 1 ||
                stages[0]?.kind !== "agent" ||
                stages.length !== 3 ||
                stages[1]?.kind !== "verify" ||
                stages[2]?.kind !== "render")
            }
            onClick={() => easy(!simple)}
          >
            {simple ? tr("designer.advanced") : tr("designer.collapse")}
          </button>
          {simple && <small>{tr("designer.defaults")}</small>}
        </div>
        {!initial && (
          <button className="pill-btn" onClick={localExample}>
            {tr("designer.example")}
          </button>
        )}
      </div>
      <section>
        <h3>{tr("designer.questionHeading")}</h3>
        <label>
          {tr("designer.name")}
          <input
            className="input-box"
            placeholder={tr("designer.exampleName")}
            value={name}
            onChange={(e) => title(e.target.value)}
          />
        </label>
        <label>
          {tr("designer.question")}
          <input
            className="input-box"
            value={question}
            placeholder={tr("designer.questionHint")}
            onChange={(e) => ask(e.target.value)}
          />
        </label>
        <div className="lab-wrap">
          <Select
            label={tr("designer.start")}
            options={startOptions}
            value={start.kind === "project" && which === "current" ? "current" : start.kind}
            onChange={(v) => void changeStart(v)}
          />
          {start.kind === "template" && (
            <Select
              label={tr("designer.presets")}
              value={start.scenario}
              options={templates()}
              onChange={template}
              menuWidth={230}
            />
          )}
          {start.kind === "project" && (
            <>
              <span>{start.path}</span>
              {commits.length ? (
                <Select
                  label={tr("designer.revision")}
                  menuWidth={360}
                  value={start.commit ?? ""}
                  options={commits.map((c) => ({
                    value: c.hash,
                    label: c.hash.slice(0, 8) + " · " + c.summary,
                  }))}
                  onChange={(commit) => source({ ...start, commit })}
                />
              ) : (
                <button
                  className="pill-btn"
                  onClick={() => void selectProject(start.path, start.commit).catch((e) => fail(String(e)))}
                >
                  {tr("designer.revisionId", { hash: start.commit?.slice(0, 8) })}
                </button>
              )}
            </>
          )}
          {start.kind === "trial" && (
            <Select
              label={tr("designer.result")}
              options={s.book.trials.map((t) => ({ value: t.id, label: describe(t) }))}
              value={start.id}
              onChange={(id) => source({ ...start, id })}
            />
          )}
          {start.kind === "base" && (
            <Select
              label={tr("designer.base")}
              options={s.book.studies.map((t) => ({ value: t.id, label: t.name }))}
              value={start.group}
              onChange={(group) => source({ ...start, group })}
            />
          )}
        </div>
        <small>
          {tr("designer.capture")}
          {prior && tr("designer.source") + prior.name}
        </small>
        {error && <p role="alert">{error}</p>}
      </section>
      <section hidden={simple}>
        <div className="lab-line">
          <h3>{tr("designer.variables")}</h3>
          <button
            className="pill-btn"
            onClick={() => {
              if (matrix && rows.length === 0) custom(conditions as Condition[]);
              all(!matrix);
            }}
          >
            {matrix ? tr("designer.custom") : tr("designer.all")}
          </button>
        </div>
        {matrix ? (
          <div className="lab-factors">
            <b>{tr("designer.organization")}</b>
            <Checks items={routeOptions()} values={rs} change={routesOf} />
            <b>{tr("designer.execution")}</b>
            <Checks items={agentOptions} values={exec} change={modes} />
            <b>{tr("designer.history")}</b>
            <Checks items={intentOptions} values={intent} change={preferences} />
            <b>{tr("designer.model")}</b>
            <Checks
              items={[{ value: "", label: tr("designer.local") }, ...options]}
              values={ms}
              change={choose}
            />
          </div>
        ) : (
          <>
            {rows.map((r, i) => {
              const update = (data: Partial<Condition>) =>
                custom(rows.map((row, j) => (i === j ? { ...row, ...data } : row)));
              return (
                <div className="lab-wrap" key={i}>
                  <Select
                    label={tr("designer.organization")}
                    value={r.route}
                    options={Object.keys(routes).map((k) => ({
                      value: k,
                      label: routes[k as keyof typeof routes][0],
                    }))}
                    onChange={(v) => update({ route: v as Condition["route"] })}
                  />
                  <Select
                    label={tr("designer.execution")}
                    value={r.execution}
                    options={agentOptions}
                    onChange={(v) => update({ execution: v as Condition["execution"] })}
                  />
                  <Select
                    label={tr("designer.strategy")}
                    value={r.intent}
                    options={intentOptions}
                    onChange={(v) => update({ intent: v as Condition["intent"] })}
                  />
                  {selector(r.model, (model) => update({ model }), true)}
                  <button
                    className="icon-btn"
                    aria-label={tr("designer.remove")}
                    onClick={() => custom(rows.filter((_, j) => i !== j))}
                  >
                    <Trash2 size={14} />
                  </button>
                </div>
              );
            })}
            <div>
              <button
                className="pill-btn"
                onClick={() =>
                  custom([
                    ...rows,
                    {
                      route: "score",
                      execution: "script",
                      intent: "context",
                      model: settings?.bindings.chat ?? null,
                    },
                  ])
                }
              >
                <Plus size={14} />
                {tr("designer.add")}
              </button>
            </div>
          </>
        )}
        <div className="lab-wrap">
          {tr("designer.repeat")}
          <input
            aria-label={tr("designer.runs")}
            className="input-box"
            type="number"
            min={1}
            value={n || ""}
            onChange={(e) => repeat(Number(e.target.value))}
          />
          <small>
            {tr("designer.total", { conditions: conditions.length, runs: n })}
          </small>
        </div>
      </section>
      {simple && (
        <section>
          <div className="lab-line">
            <h3>{tr("designer.taskHeading")}</h3>
            {selector(resolve(ms[0]) ?? null, (m) => choose([modelKey(m)]), true)}
          </div>
          {stages[0]?.kind === "agent" ? (
            <textarea
              aria-label={tr("designer.task")}
              className="input-box"
              rows={5}
              value={stages[0].prompt}
              onChange={(e) => replace(0, { kind: "agent", prompt: e.target.value })}
            />
          ) : (
            <p>{tr("designer.configured")}</p>
          )}
          <small>
            {stages.map((st) => stageNames[st.kind]).join(" → ")}{tr("designer.summary", { conditions: conditions.length, runs: n })}
          </small>
        </section>
      )}
      <section hidden={simple}>
        <h3>{tr("designer.stages")}</h3>
        {stages.map((st, i) => (
          <div key={i} className="lab-stage">
            <div className="lab-line">
              <b>
                {i + 1}　{stageNames[st.kind]}
              </b>
              <div className="ui-row-tight">
                <button className="icon-btn" title={tr("designer.moveUp")} disabled={!i} onClick={() => move(i, -1)}>
                  <ArrowUp size={14} />
                </button>
                <button
                  className="icon-btn"
                  title={tr("designer.moveDown")}
                  disabled={i === stages.length - 1}
                  onClick={() => move(i, 1)}
                >
                  <ArrowDown size={14} />
                </button>
                <button
                  className="icon-btn"
                  aria-label={tr("designer.removeNamedStage", { stage: stageNames[st.kind] })}
                  onClick={() => set(stages.filter((_, j) => i !== j))}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            </div>
            {("prompt" in st || "instruction" in st || "source" in st) && (
              <textarea
                spellCheck={false}
                className={"input-box" + (st.kind === "script" ? " mono" : "")}
                rows={st.kind === "script" ? 5 : 3}
                aria-label={stageNames[st.kind]}
                value={"source" in st ? st.source : "prompt" in st ? st.prompt : st.instruction}
                onChange={(e) =>
                  replace(i, {
                    ...st,
                    ["source" in st ? "source" : "prompt" in st ? "prompt" : "instruction"]: e.target.value,
                  })
                }
              />
            )}
            {st.kind === "model" &&
              selector(
                st.model,
                (m) => {
                  if (m) replace(i, { ...st, model: m });
                },
                false,
              )}
            {st.kind === "checkpoint" && (
              <input
                className="input-box"
                value={st.name}
                onChange={(e) => replace(i, { ...st, name: e.target.value })}
              />
            )}
            {st.kind === "verify" && (
              <div className="lab-wrap">
                {tr("designer.atLeast")}
                <input
                  className="input-box"
                  type="number"
                  aria-label={tr("designer.minTracks")}
                  min={0}
                  value={st.min_tracks}
                  onChange={(e) => replace(i, { ...st, min_tracks: +e.target.value })}
                />
                {tr("designer.tracks")}
                <input
                  type="number"
                  className="input-box"
                  min={0}
                  aria-label={tr("designer.minNotes")}
                  value={st.min_notes}
                  onChange={(e) => replace(i, { ...st, min_notes: +e.target.value })}
                />
                {tr("common.note")}
                <Switch
                  aria-label={tr("designer.preserve")}
                  checked={st.preserve_expression}
                  onChange={(v) => replace(i, { ...st, preserve_expression: v })}
                />
                {tr("designer.verify")}
              </div>
            )}
          </div>
        ))}
        <div className="lab-wrap">
          <Select
            label={tr("designer.newStage")}
            options={Object.entries(stageNames).map(([value, label]) => ({ value, label }))}
            value={next}
            onChange={kind}
          />
          <button
            className="pill-btn"
            disabled={next === "model" && !models.length}
            onClick={() => set([...stages, defaults[next]])}
          >
            <Plus size={14} />
            {tr("designer.addStage")}
          </button>
        </div>
      </section>
      <footer className="lab-line">
        <small>
          {needsModel ? tr("designer.requireModel") : tr("designer.consent")}
        </small>
        <button
          className="pill-btn cta"
          disabled={
            busy ||
            needsModel ||
            !count ||
            !Number.isSafeInteger(count) ||
            n < 1 ||
            !name.trim() ||
            !stages.length
          }
          onClick={() => void submit({ name, question, start, conditions, stages, repeats: n, parent })}
        >
          {tr("designer.create", { count })}
        </button>
      </footer>
    </div>
  );
}
