import { formatCosts, formatMoney } from "../../i18n/format.ts";
import { currentLocale, tr } from "../../i18n/index.ts";
import { costs, groupServices, estimate, type Role } from "../../../agent/runtime/telemetry/cost";
import { useAgentStore } from "../Agent/agentStore";

const labels: Record<Role, string> = {
  get chat() { return tr("memory.primary"); },
  get summary() { return tr("memory.compress"); },
  get search() { return tr("common.search"); },
  get fetch() { return tr("common.fetch"); },
  get speech() { return tr("memory.speech"); },
  get music() { return tr("memory.music"); },
  get decision() { return tr("memory.decision"); },
  get listen() { return tr("models.listen"); },
};
import { useState, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BookMarked, CalendarDays, ChartNoAxesCombined, Copy, Pencil, Pin, Trash2 } from "lucide-react";
import { copyText, item, openMenu } from "../Studio/menuActions";
import { confirmAction } from "../../services/dialogs";
import { useProjectStore } from "../../store/projectStore";
import type { Ledger, Memo } from "../../../agent/protocol";
import type { Service } from "../../../agent/runtime/telemetry/cost";
import type { ProjectVersion } from "../../types/schema";
import { Switch } from "../Studio/Switch";
import { Select } from "../Studio/Select";
import { StudioDialog } from "../Studio/StudioDialogs";
import "./personal.css";

export function PersonalTools({ version }: { version: ProjectVersion }) {
  const [tab, show] = useState<"memory" | "usage">();
  return (
    <>
      <button type="button" className="icon-btn compact" title={tr("memory.manage")} onClick={() => show("memory")}>
        <BookMarked size={14} />
      </button>
      <button type="button" className="icon-btn compact" title={tr("memory.usage")} onClick={() => show("usage")}>
        <ChartNoAxesCombined size={14} />
      </button>
      {tab && (
        <StudioDialog title={tr("memory.title")} close={() => show(undefined)}>
          <div className="personal-tools">
            <nav className="ui-row-tight">
              <button
                className={"pill-btn" + (tab === "memory" ? " cta" : "")}
                onClick={() => show("memory")}
              >
                {tr("memory.creative")}
              </button>
              <button className={"pill-btn" + (tab === "usage" ? " cta" : "")} onClick={() => show("usage")}>
                {tr("common.usage")}
              </button>
            </nav>
            <div className="personal-body" key={version.session_id + version.branch}>
              <div hidden={tab !== "memory"}>
                <Memory version={version} />
              </div>
              <div hidden={tab !== "usage"}>
                <Usage />
              </div>
            </div>
          </div>
        </StudioDialog>
      )}
    </>
  );
}
const names = {
  get user() { return tr("memory.user"); },
  get project() { return tr("common.project"); },
  get branch() { return tr("memory.branch"); },
  get section() { return tr("common.section"); },
  get candidate() { return tr("memory.candidate"); },
};
function localTime(ms: number) {
  const d = new Date(ms);
  return new Date(ms - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}
function DatePicker({ stamp, onChange }: { stamp?: number; onChange: (ms?: number) => void }) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="ui-row-tight">
      <input
        aria-label={tr("memory.chooseDate")}
        ref={input}
        className="input-box personal-date"
        type="datetime-local"
        value={stamp ? localTime(stamp) : ""}
        min={localTime(Date.now())}
        onChange={(e) => onChange(e.target.value ? Date.parse(e.target.value) : undefined)}
      />
      <button className="pill-btn" title={tr("memory.openCalendar")} onClick={() => input.current?.showPicker()}>
        <CalendarDays size={14} />
        {tr("memory.calendar")}
      </button>
    </div>
  );
}
export function Memory({ version }: { version?: ProjectVersion }) {
  const blank: Memo = { key: "", value: "", scope: version ? "branch" : "user", pinned: false };
  const [draft, edit] = useState(blank),
    [ledger, set] = useState<Ledger>(),
    [expires, expire] = useState("never"),
    [busy, wait] = useState(false),
    [editing, lock] = useState(false);
  const [error, fail] = useState(""),
    [choices, fill] = useState<{ id: string; created: number }[]>([]);
  const sections = useProjectStore((s) => s.globalContext?.sections);
  const last = useAgentStore((s) => s.sessions.find((x) => x.id === s.activeId)?.turns.at(-1));
  const bound = { instanceId: version?.session_id, branch: version?.branch ?? "" };
  function editNote(note: Memo) {
    edit(note);
    lock(true);
    expire(note.expires_at ? "custom" : "never");
  }

  async function removeNote(note: Memo) {
    if (await confirmAction(() => ({
      title: tr("context.removeMemory"), message: note.key, danger: true, confirmLabel: tr("common.delete"),
    }))) await save({ ...note, value: "" });
  }

  function reset() {
    edit(blank);
    expire("never");
    lock(false);
  }
  useEffect(() => {
    let live = true;
    invoke<Ledger>("creative_memory", bound)
      .then((v) => {
        if (live) set(v);
      })
      .catch((e) => fail(String(e)));
    if (version)
      invoke<typeof choices>("agent_candidates", { version })
        .then((v) => {
          if (live) fill(v);
        })
        .catch((e) => fail(String(e)));
    return () => {
      live = false;
    };
  }, [version?.session_id, version?.branch]);
  async function save(note: Memo) {
    wait(true);
    fail("");
    try {
      set(await invoke<Ledger>("creative_memory", { ...bound, note, revision: ledger?.revision }));
      reset();
    } catch (e) {
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  const targeted = draft.scope === "section" || draft.scope === "candidate";
  const targets =
    draft.scope === "section"
      ? sections
      : choices.map((c) => ({ name: new Date(c.created).toLocaleString(currentLocale()), id: c.id }));
  return (
    <section className="set-group personal">
      <h3>{version ? tr("memory.creative") : tr("memory.allProjects")}</h3>
      <span>{tr("memory.hint")}</span>
      {version && (
        <details>
          <summary>{tr("memory.recent")}</summary>
          {last?.memoryKeys
            ? last.memoryKeys.length
              ? last.memoryKeys.map((k, i) => <p key={i}>{k}</p>)
              : tr("memory.unused")
            : tr("memory.empty")}
        </details>
      )}
      {error && <p role="alert">{error}</p>}
      <div className="personal-row">
        {version && (
          <Select
            label={tr("memory.scope")}
            disabled={editing}
            value={draft.scope}
            onChange={(scope) => edit({ ...draft, scope: scope as Memo["scope"], target: undefined })}
            options={Object.entries(names).map(([value, label]) => ({ value, label }))}
          />
        )}
        {targeted && (
          <Select
            label={tr("memory.item")}
            disabled={editing}
            value={draft.target ?? ""}
            options={[
              { value: "", label: tr("memory.choose") },
              ...(targets ?? []).map((t) => ({ value: t.id, label: t.name + " · " + t.id.slice(-6) })),
            ]}
            onChange={(target) => edit({ ...draft, target })}
          />
        )}
        <span>{tr("memory.pin")}</span>
        <Switch
          checked={draft.pinned}
          aria-label={tr("memory.pin")}
          onChange={(pinned) => {
            expire("never");
            edit({ ...draft, pinned, expires_at: undefined });
          }}
        />
      </div>
      <input
        className="input-box"
        placeholder={tr("memory.placeholder")}
        aria-label={tr("memory.name")}
        readOnly={editing}
        value={draft.key}
        onChange={(e) => edit({ ...draft, key: e.target.value })}
      />
      <textarea
        className="input-box"
        rows={3}
        maxLength={1200}
        placeholder={tr("memory.content")}
        value={draft.value}
        onChange={(e) => edit({ ...draft, value: e.target.value })}
      />
      {!draft.pinned && (
        <div className="personal-row">
          <span>{tr("memory.expires")}</span>
          <Select
            label={tr("memory.expiration")}
            value={expires}
            options={[
              ["never", tr("memory.never")],
              ["1", tr("memory.day")],
              ["7", tr("memory.week")],
              ["30", tr("memory.month")],
              ["custom", tr("memory.date")],
            ].map(([value, label]) => ({ value, label }))}
            onChange={(v) => {
              expire(v);
              const d = new Date();
              if (v === "30") d.setMonth(d.getMonth() + 1);
              else d.setDate(d.getDate() + (Number(v) || 1));
              edit({ ...draft, expires_at: v === "never" ? undefined : d.getTime() });
            }}
          />
          {expires === "custom" ? (
            <DatePicker stamp={draft.expires_at} onChange={(expires_at) => edit({ ...draft, expires_at })} />
          ) : (
            draft.expires_at && <small>{new Date(draft.expires_at).toLocaleString(currentLocale())}</small>
          )}
        </div>
      )}
      <div className="ui-row-end">
        <button className="pill-btn" onClick={reset}>
          {tr("memory.clear")}
        </button>
        <button
          className="pill-btn cta"
          disabled={
            !ledger ||
            busy ||
            !draft.key.trim() ||
            !draft.value.trim() ||
            (targeted && !draft.target) ||
            (expires === "custom" && (!draft.expires_at || draft.expires_at <= Date.now()))
          }
          onClick={() => void save(draft)}
        >
          {editing ? tr("memory.saveChanges") : tr("memory.save")}
        </button>
      </div>
      {ledger?.entries.map(({ note, source, updated_at }) => (
        <article key={JSON.stringify([note.scope, note.key, note.target])}
          onContextMenu={event => openMenu(event, [
            [
              item(Pencil, tr("common.edit"), () => editNote(note), { disabled: busy }),
              item(Pin, tr("memory.pinned"), () => save({ ...note, pinned: !note.pinned }), { checked: note.pinned, disabled: busy || editing }),
              item(Copy, tr("common.copy"), () => copyText(note.value)),
            ],
            [item(Trash2, tr("common.delete"), () => removeNote(note), { disabled: busy, danger: true })],
          ])}>
          <div className="set-row">
            <b>{note.key}</b>
            <span>
              {names[note.scope]} {note.target?.slice(-6)} {note.pinned ? tr("memory.pinned") : ""}
            </span>
          </div>
          <p>{note.value}</p>
          <div className="personal-row">
            <small>
              {source === "user" ? tr("memory.me") : "Agent"} · {new Date(updated_at).toLocaleString(currentLocale())}{" "}
              {note.expires_at ? tr("memory.deadline") + new Date(note.expires_at).toLocaleString(currentLocale()) : ""}
            </small>
            <button
              className="pill-btn compact"
              onClick={() => editNote(note)}
            >
              {tr("common.edit")}
            </button>
            <button
              disabled={busy}
              className="pill-btn compact"
              onClick={() => void removeNote(note)}
            >
              {tr("common.delete")}
            </button>
          </div>
        </article>
      ))}
    </section>
  );
}
type Item = { id: string; createdAt: number; services: Service[]; project?: string; group?: string };
export function Usage({ global = false }: { global?: boolean }) {
  const [scope, change] = useState(global ? "all" : "session"),
    [data, set] = useState<{ rows: Item[]; issues: string[] }>(),
    [problem, error] = useState("");
  const [provider, pick] = useState(""),
    [model, select] = useState(""),
    [role, service] = useState(""),
    [group, choose] = useState(""),
    [days, filter] = useState("0");
  const session = useAgentStore((s) => s.sessions.find((x) => x.id === s.activeId));
  const sessions = useAgentStore((s) => s.sessions);
  const config = useAgentStore((s) => s.settings?.settings);
  const full = scope === "all" || scope === "group";
  useEffect(() => {
    let active = true;
    if (full)
      invoke<typeof data>("agent_usage")
        .then((d) => {
          if (active) set(d);
        })
        .catch((e) => error(String(e)));
    return () => {
      active = false;
    };
  }, [scope]);
  const turns = (scope === "project" ? sessions.flatMap((s) => s.turns) : (session?.turns ?? [])).filter(
    (t) => !t.inherited,
  );
  const rows: Item[] = full
    ? (data?.rows ?? [])
    : (scope === "last" ? turns.slice(-1) : turns).map((t) => ({ ...t, services: t.services ?? [] }));
  const recent = rows.filter(
    (t) =>
      (days === "0" || t.createdAt >= Date.now() - Number(days) * 86400000) &&
      (scope !== "group" || (t.group && (!group || t.group === group))),
  );
  const all = recent.flatMap((t) => t.services);
  const services = all.filter(
    (s) =>
      (!role || s.role === role) &&
      (!model || s.id.slice(s.id.indexOf("/") + 1) === model) &&
      (!provider || s.id.split("/")[0] === provider),
  );
  const options = (items: string[], name: string, title?: (v: string) => string) => [
    { value: "", label: name },
    ...Array.from(new Set(items)).map((value) => ({ value, label: title?.(value) ?? value })),
  ];
  return (
    <section className="set-group personal">
      <div className="personal-row">
        <Select
          label={tr("usage.scope")}
          value={scope}
          onChange={(v) => {
            change(v);
            pick("");
            select("");
            service("");
            choose("");
          }}
          options={[
            ...(!global
              ? [
                  { value: "last", label: tr("usage.last") },
                  { value: "session", label: tr("usage.session") },
                  { value: "project", label: tr("common.currentProject") },
                ]
              : []),
            { value: "group", label: tr("usage.experiment") },
            { value: "all", label: tr("usage.projects") },
          ]}
        />
        {scope === "group" && (
          <Select
            label={tr("usage.experiment")}
            value={group}
            onChange={choose}
            menuWidth={300}
            options={options(
              rows.flatMap((r) => (r.group ? [r.group] : [])),
              tr("usage.experiments"),
            )}
          />
        )}
        <Select
          label={tr("usage.period")}
          value={days}
          onChange={filter}
          options={["0", "1", "7", "30", "90"].map((value) => ({
            value,
            label: value === "0" ? tr("usage.all") : tr("usage.days", { count: Number(value) }),
          }))}
        />
      </div>
      <div className="personal-row">
        <Select
          label={tr("models.provider")}
          value={provider}
          onChange={pick}
          options={options(
            all.map((s) => s.id.split("/")[0]),
            tr("usage.providers"),
            (v) => config?.providers.find((p) => p.id === v)?.name ?? v,
          )}
        />
        <Select
          label={tr("models.model")}
          value={model}
          onChange={select}
          menuWidth={250}
          options={options(
            all.map((s) => s.id.slice(s.id.indexOf("/") + 1)),
            tr("usage.models"),
          )}
        />
        <Select
          label={tr("usage.service")}
          value={role}
          onChange={service}
          options={options(
            all.map((s) => s.role),
            tr("usage.services"),
            (v) => labels[v as Role],
          )}
        />
      </div>
      <small>
        {tr("usage.hint", { scope: full
          ? tr("usage.full")
          : tr("usage.partial") })}
      </small>
      {full && problem && <p role="alert">{problem}</p>}
      {full && !!data?.issues.length && (
        <details>
          <summary>{tr("usage.unreadable", { count: data.issues.length })}</summary>
          {data.issues.join("\n")}
        </details>
      )}
      {!services.length ? (
        <p>{full && !data && !problem ? tr("usage.loading") : tr("usage.empty")}</p>
      ) : (
        <ServiceTotals services={services} />
      )}
      {scope === "session" &&
        recent.map((t, i) => (
          <details key={t.id}>
            <summary>
              {tr("usage.turn", { number: rows.indexOf(t) + 1 || i + 1, date: new Date(t.createdAt).toLocaleString(currentLocale()) })}
            </summary>
            {t.services
              .filter((s) => services.includes(s))
              .map((s, k) => (
                <p key={k}>
                  {tr("usage.attempt", { role: labels[s.role], id: s.id.split("/").at(-1), attempt: s.attempt, state: s.ok ? tr("common.done") : tr("common.failed") })}{" "}
                  {s.ms} ms · {s.rates ? formatMoney(estimate(s).cost, s.rates.currency) : tr("models.unpriced")}
                </p>
              ))}
          </details>
        ))}
    </section>
  );
}
export function ServiceTotals({ services }: { services: Service[] }) {
  return (
    <>
      <h3>
        {tr("usage.cost", { count: services.length, cost: formatCosts(costs(services)) })}
      </h3>
      {groupServices(services).map((g) => (
        <section key={JSON.stringify([g.id, g.role, g.from])}>
          <b>
            {labels[g.role]} · {g.id.split("/").at(-1)}
          </b>{" "}
          <small>{g.id.split("/")[0].slice(-8)}</small>
          <p>
            {tr("usage.stats", { calls: g.calls, failed: g.failed, retries: g.retries, seconds: (g.ms / 1000).toFixed(1) })}
          </p>
          {tr("usage.tokens", { input: g.input ?? "—", cache: g.cached ?? "—", output: g.output ?? "—", cost: formatCosts(g.cost) })}
          {g.from && <p>{tr("usage.reference", { source: g.from })}</p>}
        </section>
      ))}
    </>
  );
}
