import { useMessage } from "../../i18n/useMessage.ts";
import { currentLocale, tr } from "../../i18n/index.ts";
import { useCallback, useEffect, useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { BookOpen, Check, Copy, Download, FileUp, RefreshCw, Search, Trash2 } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { bridge, isTauriRuntime } from "../../services/bridge";
import { confirmAction } from "../../services/dialogs";
import type { KnowledgeAction, KnowledgeDetail, KnowledgeHit, KnowledgePreview, KnowledgeStatus, KnowledgeText, Resolution } from "../../types/knowledge";
import type { SoundPage } from "../../types/schema";
import { Select } from "./Select";
import "./knowledge.css";

const types = { get guide() { return tr("knowledge.arranging"); }, get instrument() { return tr("common.instrument"); }, get snapshot() { return tr("knowledge.snapshot"); }, get preset() { return tr("knowledge.preset"); }, get plugin() { return tr("common.plugin"); } };
const kindOptions = [{ value: "", get label() { return tr("common.allTypes"); } }, ...Object.entries(types).map(([value, label]) => ({ value, label }))];
const views = [{ value: "", get label() { return tr("knowledge.all"); } }, { value: "edited", get label() { return tr("knowledge.edited"); } }, { value: "unbound", get label() { return tr("knowledge.unlinked"); } }];
const labels: Record<string,string> = { get title() { return tr("common.name"); }, get category() { return tr("common.category"); }, get tags() { return tr("knowledge.tags"); }, get aliases() { return tr("knowledge.aliases"); }, get roles() { return tr("knowledge.roles"); }, get description() { return tr("knowledge.description"); }, get deleted() { return tr("knowledge.removed"); } };
const pageSize = 20;
export const discardKnowledgeDraft = () => confirmAction(() => ({
  title: tr("knowledge.discardTitle"), message: tr("knowledge.discardHint"), confirmLabel: tr("connection.discard"), danger: true,
}));
const count = (n: number) => n.toLocaleString(currentLocale());

type Pending = { preview: KnowledgePreview; path: string };
type Submit = (action: KnowledgeAction, message?: string) => Promise<void>;

function ImportPreview({ pending, busy, cancel, submit }: { pending: Pending; busy: boolean; cancel(): void; submit: Submit }) {
  const { preview: p, path } = pending;
  const [choices, setChoices] = useState<Record<string, Resolution>>({});
  const chooseAll = (side: Resolution) => setChoices(Object.fromEntries(p.conflicts.map(c => [c.id + "." + c.field, side])));
  const left = p.conflicts.length - Object.keys(choices).length;
  return <section className="set-group kb-preview">
    <div className="set-row"><strong>{tr("knowledge.importTitle", { pack: p.pack.id, version: p.pack.version })}</strong><button disabled={busy} className="pill-btn compact" onClick={cancel}>{tr("common.cancel")}</button></div>
    <div className="kb-metrics">
      <span>{tr("knowledge.added", { total: count(p.added) })}</span><span>{tr("knowledge.changed", { total: count(p.changed) })}</span><span>{tr("knowledge.removedCount", { total: count(p.removed) })}</span>
      <span>{tr("knowledge.retained", { total: count(p.retained) })}</span><span>{tr("knowledge.matched", { total: count(p.matched) })}</span>
    </div>
    <p className="ui-text-3">{tr("knowledge.embedding", { model: p.pack.model, dimensions: p.pack.dimensions, revision: p.pack.revision.slice(0, 10) })}</p>
    {p.conflicts.length > 0 && <>
      <div className="kb-row">
        <strong className="ui-text-warn">{tr("knowledge.conflicts", { count: left })}</strong>
        <button className="pill-btn compact" disabled={busy} onClick={() => chooseAll("local")}>{tr("knowledge.keepAll")}</button>
        <button className="pill-btn compact" disabled={busy} onClick={() => chooseAll("incoming")}>{tr("knowledge.useAll")}</button>
      </div>
      <div className="kb-conflicts">{p.conflicts.map(c => {
        const key = c.id + "." + c.field;
        return <div className="set-group" key={key}>
          <strong>{c.title} · {labels[c.field]}</strong>
          <span className="ui-text-3">{tr("knowledge.original", { content: JSON.stringify(c.base) })}</span>
          {(["local", "incoming"] as const).map(side => <label className="kb-row" key={side}>
            <input type="radio" name={key} disabled={busy} checked={choices[key] === side} onChange={() => setChoices({ ...choices, [key]: side })}/>
            <span>{side === "local" ? tr("knowledge.local") : tr("knowledge.incoming")}　{c[side] === null ? tr("knowledge.delete") : JSON.stringify(c[side])}</span>
          </label>)}
        </div>;
      })}</div>
    </>}
    <div className="kb-row">
      <button className="pill-btn primary" disabled={busy || !!left}
        onClick={() => void submit({ action: "import", path, ticket: p.ticket, choices }, tr("knowledge.imported"))}>
        <Check size={13}/>{tr("knowledge.confirm")}
      </button>
      <span className="ui-text-3">{tr("knowledge.importHint")}</span>
    </div>
  </section>;
}

function BindingEditor({ detail, submit, busy }: { detail: KnowledgeDetail; submit: Submit; busy: boolean }) {
  const [term, setTerm] = useState(detail.hit.title);
  const [results, setResults] = useState<SoundPage>();
  const [error, setError] = useState("");
  const [working, setWorking] = useState(false);
  async function search() {
    setWorking(true);
    setError("");
    try { setResults(await bridge.searchVst3Sounds(detail.hit.plugin ?? "", term)); }
    catch (e) { setError(String(e)); }
    finally { setWorking(false); }
  }
  return <details className="kb-links">
    <summary>{tr("knowledge.matches", { matched: detail.sounds.length, manual: detail.manual.length })}</summary>
    <div className="set-stack">
      <span>{tr("knowledge.matchesHint")}</span>
      {[...new Set([...detail.sounds, ...detail.manual])].map(sound => <div className="kb-row" key={sound}>
        <code>{sound}</code>
        {detail.manual.includes(sound)
          ? <button disabled={busy} className="pill-btn compact" onClick={() => void submit({ action: "bind", sound, id: null }, tr("knowledge.restoredMatching"))}>{tr("knowledge.restoreMatching")}</button>
          : <span className="ui-text-run">{tr("knowledge.auto")}</span>}
      </div>)}
      <div className="kb-row"><input className="input-box" aria-label={tr("knowledge.soundName")} value={term} onChange={e => setTerm(e.target.value)}/>
        <button className="pill-btn compact" disabled={working || busy} onClick={() => void search()}>{tr("knowledge.findLocal")}</button></div>
      {error && <p className="ui-text-danger">{error}</p>}
      {results?.diagnostics?.map((d,i) => <span key={i} className="ui-text-warn">{d.message}</span>)}
      {results?.instruments.length === 0 && <span>{tr("knowledge.noMatch")}</span>}
      {results?.instruments.map(s => <div className="set-row" key={s.id}><span>{s.name} · {s.library} <code>{s.id}</code></span>
        <button className="pill-btn compact" disabled={busy || detail.sounds.includes(s.id)} onClick={async () => {
          if (await confirmAction(() => ({ title: tr("knowledge.linkTitle"), message: s.name + tr("knowledge.link") + detail.hit.title, detail: tr("knowledge.linkHint"), confirmLabel: tr("knowledge.saveLink") })))
            await submit({ action: "bind", sound: s.id, id: detail.hit.id }, tr("knowledge.linked"));
        }}>{tr("common.link")}</button>
      </div>)}
    </div>
  </details>;
}

const fields = ["title", "category", "aliases", "tags", "roles", "description"] as const;
const listFields = ["tags", "aliases", "roles"] as const;
function EditPanel({ detail, busy, submit, onDirty }: { detail: KnowledgeDetail; busy: boolean; submit: Submit; onDirty(dirty: boolean): void }) {
  const [draft, setDraft] = useState(() => Object.fromEntries(fields.map(k => {
    const v = detail.current[k];
    return [k, Array.isArray(v) ? v.join("\n") : v ?? ""];
  })));
  const [changed, setChanged] = useState(false);
  const hit = detail.hit;
  function apply(restore: boolean) {
    const text: KnowledgeText = restore ? detail.original : {
      title: draft.title.trim(), category: draft.category.trim(), description: draft.description.trim(),
      ...Object.fromEntries(listFields.map(k => [k, [...new Set(draft[k].split(/\r?\n/).map(v => v.trim()).filter(Boolean))]])),
    };
    void submit({ action: "edit", id: hit.id, revision: detail.revision, text }, restore ? (detail.retired ? tr("knowledge.removedLocal") : tr("knowledge.restoredText")) : tr("knowledge.saved"));
  }
  return <article className="kb-detail" aria-label={tr("knowledge.details")}>
    <div className="kb-row"><strong>{hit.title}</strong>{hit.edited && <span className="ui-text-accent">{tr("knowledge.edited")}</span>}</div>
    <p className="ui-text-3">{[hit.plugin, detail.observed_version, hit.library, detail.library_version, hit.source].filter(Boolean).join(" · ")}</p>
    {detail.retired && <p className="ui-text-warn">{tr("knowledge.removedHint")}</p>}
    {hit.profile_hint && <p>{tr("knowledge.profile")}<code>{hit.profile_hint}</code>{tr("knowledge.verifyOnly")}</p>}
    <details><summary>{tr("knowledge.source")}</summary><div className="ui-text-3">
      <p>{detail.pack} · {detail.version}</p><p>{tr("knowledge.knowledgeId", { id: hit.id })}</p>
      {detail.vendor_id && <p>{tr("knowledge.vendorId", { id: detail.vendor_id })}</p>}{detail.parent && <p>{tr("knowledge.parent", { name: detail.parent })}</p>}
      {hit.edited && <pre>{JSON.stringify(detail.original, null, 2)}</pre>}
    </div></details>
    {["instrument", "preset", "snapshot"].includes(hit.kind) && <BindingEditor detail={detail} busy={busy || changed} submit={submit}/>}
    <div className="kb-fields">{fields.map(k => <label key={k}>
      <span>{labels[k]}</span>
      {k !== "title" && k !== "category" ? <textarea rows={k === "description" ? 4 : 2} className="input-box" placeholder={k === "description" ? "" : tr("knowledge.lines")} disabled={busy} value={draft[k]}
        onChange={e => { setDraft({ ...draft, [k]: e.target.value }); onDirty(true); setChanged(true); }} />
        : <input className="input-box" disabled={busy} value={draft[k]}
          onChange={e => { setDraft({ ...draft, [k]: e.target.value }); onDirty(true); setChanged(true); }}/>}
    </label>)}</div>
    <div className="kb-row">
      <button disabled={busy || !changed || !draft.title.trim()} className="pill-btn primary" onClick={() => apply(false)}>{tr("knowledge.save")}</button>
      <button disabled={busy || (!hit.edited && !changed)} className="pill-btn" onClick={async () => {
        if (await confirmAction(() => (detail.retired
          ? { title: tr("knowledge.deleteTitle"), message: tr("knowledge.deleteHint"), confirmLabel: tr("common.delete"), danger: true }
          : { title: tr("knowledge.restoreTitle"), message: tr("knowledge.restoreHint"), confirmLabel: tr("knowledge.restore") }))) apply(true);
      }}>{detail.retired ? tr("knowledge.deleteLocal") : tr("knowledge.restoreOriginal")}</button>
    </div>
  </article>;
}

export function KnowledgePreferences({ initialTerm, dirtyRef }: { initialTerm: string; dirtyRef?: { current: boolean } }) {
  const [status, setStatus] = useState<KnowledgeStatus>();
  const [term, setTerm] = useState(initialTerm);
  const [kind, setKind] = useState("");
  const [view, setView] = useState("");
  const [offset, setOffset] = useState(0);
  const [hits, setHits] = useState<KnowledgeHit[]>([]);
  const [pending, setPending] = useState<Pending>();
  const [detail, setDetail] = useState<KnowledgeDetail>();
  const [busy, setBusy] = useMessage();
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [loading, setLoading] = useState(false);
  const [serial, setSerial] = useState(0);
  const [searchNotice, setSearchNotice] = useState("");
  const localDirty = useRef(false);
  const dirty = dirtyRef ?? localDirty;
  const querySerial = useRef(0);

  const allowDiscard = async () => !dirty.current || discardKnowledgeDraft();
  const getDetail = useCallback(async (id: string) => {
    const r = await bridge.manageKnowledge({ action: "detail", id });
    if (r.type === "detail") {
      dirty.current = false;
      setDetail(r.data);
      setSerial(n => n + 1);
    }
  }, []);

  async function submit(action: KnowledgeAction, message?: string) {
    const keep = action.action === "bind" || (action.action === "edit" && !(detail?.retired && action.text === detail.original));
    const reload = action.action !== "status" && action.action !== "export_edits";
    if (action.action !== "edit" && reload && !(await allowDiscard())) return;
    setError(""); setNotice("");
    setBusy(() => action.action === "import" ? tr("knowledge.importing") : action.action === "preview" ? tr("knowledge.analyzing") : tr("common.processing"));
    try {
      const reply = await bridge.manageKnowledge(action);
      if (reply.type === "preview" && action.action === "preview") {
        dirty.current = false;
        setPending({ preview: reply.data, path: action.path });
      } else if (reply.type === "status") {
        setStatus(reply.data);
        if (reload) {
          dirty.current = false;
          setDetail(undefined);
          setPending(undefined);
          if (keep && detail) await getDetail(detail.hit.id);
        }
      }
      if (message) setNotice(message);
    } catch (e) { setError(String(e)); }
    finally { setBusy(""); }
  }

  useEffect(() => { if (isTauriRuntime()) void submit({ action: "status" }); }, []);
  useEffect(() => {
    setSearchNotice("");
    if (!status || pending || !status.packs.length) { setHits([]); setLoading(false); return; }
    const seq = ++querySerial.current;
    let active = true;
    setLoading(true);
    const timer = window.setTimeout(() => {
      bridge.manageKnowledge({ action: "browse", args: { query: term.trim(), kind: kind || undefined, limit: pageSize },
        edited_only: view === "edited", unbound_only: view === "unbound", offset })
        .then(r => {
          if (!active || seq !== querySerial.current || r.type !== "results") return;
          setSearchNotice(r.data.notice ?? "");
          setHits(r.data.hits);
        })
        .catch(e => { if (active) setError(String(e)); })
        .finally(() => { if (active) setLoading(false); });
    }, 200);
    return () => { active = false; window.clearTimeout(timer); };
  }, [term, kind, view, offset, status, pending]);

  if (!isTauriRuntime()) return <div className="studio-empty">{tr("knowledge.desktop")}</div>;
  const locked = !!busy || !!pending;
  async function uninstall(pack: KnowledgeStatus["packs"][number]) {
    if (await confirmAction(() => ({
      title: tr("knowledge.uninstallTitle"), message: pack.id, detail: tr("knowledge.uninstallHint"),
      confirmLabel: tr("knowledge.uninstall"), danger: true,
    }))) await submit({ action: "remove_pack", pack: pack.id, version: pack.version }, tr("knowledge.uninstalled"));
  }

  async function showHit(hit: KnowledgeHit) {
    if (!(await allowDiscard())) return;
    setBusy(() => tr("knowledge.loading"));
    setError("");
    setNotice("");
    try { await getDetail(hit.id); }
    catch (e) { setError(String(e)); }
    finally { setBusy(""); }
  }

  const isReady = status?.packs.length && status.model_installed && !status.notice;
  const pick = async (type: "model" | "pack" | "export") => {
    try {
      if (type === "model") {
        const directory = await open({ directory: true, title: tr("knowledge.chooseFolder") });
        if (directory) await submit({ action: "install_model", directory }, tr("knowledge.installed"));
      } else if (type === "pack") {
        const path = await open({ filters: [{ name: tr("knowledge.pack"), extensions: ["hkb"] }] });
        if (path) await submit({ action: "preview", path });
      } else {
        const path = await save({ defaultPath: "overrides.json", filters: [{ name: tr("knowledge.corrections"), extensions: ["json"] }] });
        if (path) await submit({ action: "export_edits", path }, tr("knowledge.exported"));
      }
    } catch (e) { setError(String(e)); }
  };

  return <div className="kb-page set-stack text-xs">
    <section className="set-group">
      <div className="kb-row">
        <BookOpen size={15}/><strong>{tr("settings.knowledge")}</strong>
        <span className={"kb-mode " + (isReady ? "ui-text-run" : "ui-text-3")}>
          {isReady ? tr("knowledge.hybrid") : status?.packs.length ? tr("knowledge.fullText") : tr("knowledge.pending")}
        </span>
        <div className="kb-spacer"/>
        <button className="pill-btn compact" disabled={locked} onClick={() => void submit({ action: "status" })} title={tr("knowledge.refresh")}><RefreshCw size={12}/>{tr("common.refresh")}</button>
        <button className="pill-btn compact" disabled={locked} onClick={() => void pick("model")}>{status?.model_installed ? tr("knowledge.reinstall") : tr("knowledge.importModel")}</button>
        <button className="pill-btn primary" disabled={locked} onClick={() => void pick("pack")}><FileUp size={13}/>{tr("knowledge.importPack")}</button>
      </div>
      {status && <>
        <div className="kb-metrics">
          <span>{tr("knowledge.bound", { bound: count(status.bound), total: count(status.sounds) })}</span>
          <span>{tr("knowledge.vectors", { total: count(status.vectors) })}</span><span>{tr("knowledge.edits", { total: count(status.edited) })}</span>
          <span>{tr("knowledge.size", { mb: (status.db_bytes / 1048576).toFixed(1) })}</span>
        </div>
        {status.packs.map(p => <div className="kb-row kb-pack" key={p.id}
            onContextMenu={event => openMenu(event, [
              [
                item(Copy, tr("context.copyId"), () => copyText(p.id)),
                item(Copy, tr("context.copyHash"), () => copyText(p.revision)),
              ],
              [item(Trash2, tr("knowledge.uninstall"), () => uninstall(p), { disabled: locked, danger: true })],
            ])}>
          <div className="kb-spacer"><strong>{p.id}</strong>{tr("knowledge.entries", { version: p.version, entries: count(p.entries) })}
            <div className="ui-text-3" title={p.revision}>{tr("knowledge.model", { model: p.model, dimensions: p.dimensions, revision: p.revision.slice(0, 10) })}</div>
          </div>
            <button className="pill-btn compact" disabled={locked} title={tr("knowledge.uninstallNamed") + p.id}
              onClick={() => void uninstall(p)}><Trash2 size={12}/>{tr("knowledge.uninstall")}</button>
        </div>)}
        {status.notice && <p className="ui-text-warn">{status.notice}</p>}
        <div className="kb-row">
          <span className="kb-spacer ui-text-3">{status.model_installed ? tr("knowledge.localModel") : tr("knowledge.modelHint")}</span>
          {status.model_installed && <button className="pill-btn compact" disabled={locked} onClick={async () => {
            if (await confirmAction(() => ({ title: tr("knowledge.removeTitle"), message: tr("knowledge.removeHint"), confirmLabel: tr("common.remove"), danger: true })))
              await submit({ action: "remove_model" }, tr("knowledge.modelRemoved"));
          }}>{tr("knowledge.removeModel")}</button>}
          <button className="pill-btn compact" disabled={locked || !status.edited} onClick={() => void pick("export")}><Download size={12}/>{tr("knowledge.export")}</button>
        </div>
      </>}
    </section>
    {error && <p className="ui-text-danger ui-break-anywhere" role="alert">{error}</p>}
    {(notice || busy) && <p role="status" className="ui-text-2">{busy || notice}</p>}
    {pending ? <ImportPreview key={pending.preview.ticket} pending={pending} submit={submit} busy={!!busy} cancel={() => {setPending(undefined);setError("");}}/>
      : status && !status.packs.length ? <div className="studio-empty">{tr("knowledge.empty")}</div>
      : status && <section className="set-group kb-browser">
        <div className="kb-row">
          <label className="kb-query"><Search size={14}/><input className="input-box" placeholder={tr("knowledge.placeholder")} value={term}
            onChange={e => { setTerm(e.target.value); setOffset(0); }} aria-label={tr("knowledge.search")}/></label>
          <Select value={kind} options={kindOptions} label={tr("knowledge.type")} onChange={v => { setKind(v); setOffset(0); }}/>
          <Select value={view} options={views} label={tr("knowledge.status")} onChange={v => { setView(v); setOffset(0); }}/>
        </div>
        {searchNotice && !status.notice && <p className="ui-text-warn">{searchNotice}</p>}
        <div className="kb-columns">
          <div className="kb-list-pane">
            <div className="kb-list" aria-busy={loading}>{hits.map(hit => <button key={hit.id} disabled={!!busy}
                    aria-pressed={hit.id === detail?.hit.id} onClick={() => void showHit(hit)}
                    onContextMenu={event => openMenu(event, [
                      [item(BookOpen, tr("context.expand"), () => showHit(hit), { disabled: !!busy })],
                      [
                        item(Copy, tr("context.copyTitle"), () => copyText(hit.title)),
                        item(Copy, tr("context.copyId"), () => copyText(hit.id)),
                      ],
                    ])}>
              <strong>{hit.title} {hit.edited && <span className="ui-text-accent">{tr("knowledge.modified")}</span>}</strong>
              <span>{[types[hit.kind as keyof typeof types], hit.plugin, hit.library].filter(Boolean).join(" · ")}</span>
            </button>)}
            {!loading && hits.length === 0 && <div className="studio-empty">{tr("knowledge.noResults")}</div>}</div>
            <div className="set-row">
              <button className="pill-btn compact" disabled={loading || !offset} onClick={() => setOffset(n => Math.max(0,n-pageSize))}>{tr("common.previousPage")}</button>
              <span className="ui-text-3">{loading ? tr("knowledge.searching") : hits.length ? (offset+1)+"–"+(offset+hits.length) : "0"}</span>
              <button className="pill-btn compact" disabled={loading || hits.length < pageSize} onClick={() => setOffset(n => n+pageSize)}>{tr("common.nextPage")}</button>
            </div>
          </div>
          {detail ? <EditPanel key={serial} detail={detail} busy={!!busy} submit={submit} onDirty={v => { dirty.current = v; }}/>
            : <div className="studio-empty">{tr("knowledge.select")}</div>}
        </div>
      </section>}
  </div>;
}
