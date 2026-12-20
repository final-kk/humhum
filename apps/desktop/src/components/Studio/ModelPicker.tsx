import { tr } from "../../i18n/index.ts";
import { useState } from "react";
import { Check, Copy, Plus } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import type { CatalogItem } from "../../../agent/modelCatalog.ts";
import type { Account } from "./connections";
import { DialogSurface } from "./DialogSurface";
import { ProviderLogo } from "../ProviderLogo";

export function ModelPicker({ account, catalog, close, apply }: {
  account: Account; catalog: CatalogItem[]; close(): void; apply(items: CatalogItem[]): void;
}) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState("common.all");
  const [manual, setManual] = useState("");
  const [extra, setExtra] = useState<CatalogItem[]>([]);
  const [selection, setSelection] = useState(() => new Set(account.models.map(m => m.id.slug)));
  const entries = new Map([...extra, ...catalog].map(item => [item.slug, item]));
  for (const m of [...account.models,...account.inactive]) {
    if (!entries.has(m.id.slug)) entries.set(m.id.slug, { slug: m.id.slug, label: m.label });
  }
  const filtered = [...entries.values()].filter(m =>
    (filter === "common.all" || (filter === "common.enabled") === selection.has(m.slug)) &&
    (m.label + " " + m.slug).toLowerCase().includes(query.trim().toLowerCase()));
  function toggle(ids: string[], enabled: boolean) {
    const next = new Set(selection);
    for (const id of ids) enabled ? next.add(id) : next.delete(id);
    setSelection(next);
  }
  function add() {
    const slug = manual.trim();
    if (!slug) return;
    if (!entries.has(slug)) setExtra([{ slug, label: slug }, ...extra]);
    toggle([slug], true);
    setFilter("common.all"); setQuery(""); setManual("");
  }
  return <DialogSurface title={tr("connection.configure")} description={tr("models.forProvider", { name: account.provider.name, count: entries.size })} close={close}
    footer={<><small>{tr("models.selection", { total: selection.size })}</small><div className="agent-actions">
      <button className="pill-btn" onClick={close}>{tr("common.cancel")}</button>
      <button className="pill-btn cta" onClick={() => apply([...selection].map(id => entries.get(id)!))}><Check size={13}/>{tr("models.applySelection")}</button>
    </div></>}>
    <input className="input-box" aria-label={tr("models.searchModels")} placeholder={tr("models.searchById")} value={query} onChange={e => setQuery(e.target.value)}/>
    <div className="agent-bar">
      <div className="agent-actions">{(["common.all","common.enabled","models.disabled"] as const).map(key =>
        <button className={"pill-btn compact " + (key === filter ? "active" : "ghost")} aria-pressed={key === filter}
          key={key} onClick={() => setFilter(key)}>{tr(key)}</button>)}</div>
      <div className="agent-actions">{[true,false].map(value =>
        <button className="pill-btn ghost compact" key={String(value)} disabled={!filtered.length}
          onClick={() => toggle(filtered.map(m => m.slug), value)}>{value ? tr("models.selectAll") : tr("models.clearAll")}</button>)}</div>
    </div>
    <div className="model-catalog">{filtered.map(m => <label className="model-choice" key={m.slug} data-selected={selection.has(m.slug)}
        onContextMenu={event => openMenu(event, [
          [item(Check, m.label, () => toggle([m.slug], !selection.has(m.slug)), { checked: selection.has(m.slug) })],
          [
            item(Copy, tr("context.copyName"), () => copyText(m.label)),
            item(Copy, tr("context.copyId"), () => copyText(m.slug)),
          ],
        ])}>
      <input type="checkbox" checked={selection.has(m.slug)} onChange={e => toggle([m.slug], e.target.checked)}/>
      <ProviderLogo provider={account.provider} slug={m.slug}/>
      <span>{m.label}</span>{m.label !== m.slug && <small className="mono">{m.slug}</small>}
    </label>)}{!filtered.length && <div className="studio-empty">{entries.size ? tr("models.noMatch") : tr("models.syncFirst")}</div>}</div>
    {account.provider.custom && <div className="agent-actions">
      <input className="input-box mono flex-1" placeholder={tr("models.manual")} aria-label={tr("models.modelId")} value={manual}
        onChange={e => setManual(e.target.value)} onKeyDown={e => { if (!e.nativeEvent.isComposing && e.key === "Enter") add(); }}/>
      <button className="pill-btn" disabled={!manual.trim()} onClick={add}><Plus size={12}/>{tr("models.addEnable")}</button>
    </div>}
  </DialogSurface>;
}
