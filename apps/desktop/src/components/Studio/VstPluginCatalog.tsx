import { currentLocale, tr } from "../../i18n/index.ts";
import { useEffect, useRef, useState } from "react";
import { AlertTriangle, CircleCheck, CircleX, Clock3, Copy, LoaderCircle, RefreshCw, Search, X } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { fileActions } from "./fileMenus";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { AppSettingsSnapshot, SoundPage, SoundScanTask, Vst3PluginDescriptor, Vst3ScanProgress } from "../../types/schema";
import { Select } from "./Select";
import { adapterState, catalogStatus, categoriesOf, categoryLabels, emptyFilters, matchesFilters, statusLabels, type CatalogFilters, type CatalogStatus } from "./vstCatalog";

type BrowserTarget = { id: string; name: string };
type PluginRow = { plugin: Vst3PluginDescriptor; status: CatalogStatus; task?: SoundScanTask["status"] };
const statusColors: Record<CatalogStatus, string> = {
  ready: "ui-text-run", partial: "ui-text-warn", failed: "ui-text-danger", unindexed: "ui-text-3",
  queued: "ui-text-2", running: "ui-text-accent", standard: "ui-text-3",
};

function Status({ status }: { status: CatalogStatus }) {
  const Icon = status === "ready" ? CircleCheck : status === "partial" ? AlertTriangle : status === "failed" ? CircleX :
    status === "queued" ? Clock3 : status === "running" ? LoaderCircle : undefined;
  return <span className={"vst-status " + statusColors[status]}>
    {Icon && <Icon size={13} className={status === "running" ? "animate-spin" : undefined} />}
    {statusLabels[status]}
  </span>;
}

function PluginCard({ row, disabled, onRefresh, onBrowse, onCancel }: {
  row: PluginRow; disabled: boolean;
  onRefresh: (id: string) => void; onBrowse: (target: BrowserTarget) => void; onCancel: (id: string) => void;
}) {
  const { plugin, status, task } = row;
  const { name, catalog, installation_id: id } = plugin;
  const tags = categoriesOf(plugin).filter(tag => tag !== "other").map(tag => categoryLabels[tag] ?? tag);
  const busy = task === "running" || task === "queued";
  const error = plugin.adapter_error ?? plugin.scan_error;
  const warning = catalog?.warning;
  const canBrowse = plugin.catalog_id && catalog && catalog.instruments + catalog.presets > 0;
  const counts = catalog && [
    catalog.instruments > 0 && tr("vst.instruments", { count: catalog.instruments }),
    catalog.presets > 0 && tr("vst.presets", { count: catalog.presets }),
  ].filter(Boolean).join(" · ");

  return <li className="pref-list-card vst-plugin" onContextMenu={event => openMenu(event, [
    [
      !!canBrowse && item(Search, tr("vst.browse"), () => onBrowse({ id: plugin.catalog_id!, name })),
      !!id && (busy
        ? item(X, tr("vst.cancelRefresh"), () => onCancel(id))
        : !!plugin.can_refresh_sounds && item(RefreshCw, tr("vst.refresh"), () => onRefresh(id), { disabled: disabled || !!task })),
    ],
    [
      item(Copy, tr("context.copyName"), () => copyText(name)),
      !!error && item(Copy, tr("context.copyError"), () => copyText(error)),
      ...fileActions(plugin.path),
    ],
  ])}>
    <div className="pref-item-info">
      <div className="vst-plugin-line">
        <strong className="ui-fs-sm ui-truncate" title={name}>{name}</strong>
        <span className="ui-fs-xs ui-text-3">{plugin.vendor}</span>
        <span className={plugin.is_instrument ? "badge badge-ai" : "badge"}>{plugin.is_instrument ? tr("common.instrument") : tr("common.effect")}</span>
        {tags.length > 0 && <span className="ui-fs-xs ui-text-2">{tags.join(" / ")}</span>}
        {adapterState(plugin) === "supported" && <span className="badge badge-accent" title={plugin.adapter_id}>{tr("common.adapter")}</span>}
        {plugin.adapter_error && <span className="ui-fs-xs ui-text-danger">{tr("vst.adapterError")}</span>}
        {plugin.version && <span className="ui-fs-2xs mono ui-text-3">{plugin.version}</span>}
      </div>
      {(counts || error || warning || catalog?.notice || task === "cancelled") && <div className="vst-plugin-detail ui-fs-xs ui-text-2">
        {counts && <span>{counts}</span>}
        {task === "cancelled" && <span>{tr("vst.cancelled")}</span>}
        {catalog?.notice && <span className="ui-break-anywhere">{catalog.notice}</span>}
        {(error || warning) && <details className={"vst-diagnostic " + (error ? "ui-text-danger" : "ui-text-warn")}>
          <summary>{error ? (catalog ? tr("vst.refreshFailed") : tr("vst.reason")) :
            catalog?.skipped ? tr("vst.skipped", { count: catalog.skipped }) : tr("vst.warnings")}</summary>
          {error && <div className="ui-break-anywhere">{error}</div>}
          {warning && <div className="ui-break-anywhere ui-text-warn">{warning}</div>}
        </details>}
      </div>}
      <code className="mono ui-fs-2xs ui-truncate ui-text-3" title={plugin.path}>{plugin.path}</code>
    </div>
    <div className="vst-actions vst-card-actions">
      <Status status={status} />
      {canBrowse && <button className="pill-btn compact" aria-label={tr("vst.browseNamed", { name })}
        onClick={() => onBrowse({ id: plugin.catalog_id!, name })}>{tr("vst.browse")}</button>}
      {id && busy ? <button className="pill-btn compact" aria-label={tr("vst.cancelRefresh") + name} onClick={() => onCancel(id)}>{tr("common.cancel")}</button> :
        id && plugin.can_refresh_sounds && <button className="pill-btn compact" disabled={disabled || !!task}
          aria-label={tr("vst.refreshNamed", { name })} onClick={() => onRefresh(id)}>
          {task === "complete" ? tr("vst.refreshed") : tr("vst.refresh")}
        </button>}
    </div>
  </li>;
}

interface CatalogProps {
  openKnowledge: (term: string) => void;
  snapshot: AppSettingsSnapshot;
  refresh: (ids: string[]) => void;
  disabled: boolean;
  scan: Vst3ScanProgress | null;
  scanning: boolean;
}

export function VstPluginCatalog({ openKnowledge, snapshot, refresh, disabled, scan, scanning }: CatalogProps) {
  const plugins = useProjectStore(s => s.vst3Plugins);
  const cancel = useProjectStore(s => s.cancelVst3Scan);
  const [browser, setBrowser] = useState<BrowserTarget>();
  const [filters, setFilters] = useState<CatalogFilters>(emptyFilters);
  const list = useRef<HTMLUListElement>(null);
  const update = (patch: Partial<CatalogFilters>) => {
    setFilters(current => ({ ...current, ...patch }));
    if (list.current) list.current.scrollTop = 0;
  };
  const tasks = new Map(scanning ? scan?.sound_tasks?.map(t => [t.installation_id, t.status]) : []);
  const rows: PluginRow[] = plugins.map(plugin => {
    const task = plugin.installation_id ? tasks.get(plugin.installation_id) : undefined;
    return { plugin, status: catalogStatus(plugin, task), task };
  });
  const filterActive = Object.entries(emptyFilters).some(([key, value]) => value !== filters[key as keyof CatalogFilters]);
  const filtered = rows.filter(row => matchesFilters(row.plugin, row.status, filters));
  const refreshing = scanning && scan?.refresh_only;
  const stopping = scan?.status === "cancelling";
  const blockRefresh = disabled || (scanning && !refreshing) || stopping;
  const targets = (items: PluginRow[]) => items.flatMap(({ plugin, task }) =>
    plugin.can_refresh_sounds && plugin.installation_id && !task ? [plugin.installation_id] : []);
  const allIds = targets(rows);
  const filteredIds = targets(filtered);
  const warnings = plugins.filter(p => catalogStatus(p) === "partial").length;
  const errors = plugins.filter(p => catalogStatus(p) === "failed").length;
  const instruments = plugins.reduce((sum, p) => sum + (p.catalog?.instruments ?? 0), 0);
  const presets = plugins.reduce((sum, p) => sum + (p.catalog?.presets ?? 0), 0);
  const categories = [...new Set(plugins.flatMap(categoriesOf))].sort();
  const vendors = [...new Set(plugins.map(p => p.vendor).filter(Boolean))].sort((a, b) => a.localeCompare(b));
  const failures = scan?.items.filter(item => item.error && !plugins.some(p => p.path === item.path && p.scan_error)) ?? [];
  const currentPlugin = plugins.find(p => p.catalog_id === browser?.id);
  const toggleStatus = (status: CatalogStatus) => update({ ...emptyFilters, status: filters.status === status ? "all" : status });

  return <section className="set-group vst-catalog" aria-label={tr("vst.catalog")}>
    <div className="vst-catalog-head">
      <div className="vst-actions">
        <strong className="text-xs">{filterActive ? tr("vst.showing", { shown: filtered.length, total: plugins.length }) : tr("vst.found", { count: plugins.length })}</strong>
        <span className="ui-fs-xs ui-text-3">{tr("vst.stats", { instruments: instruments.toLocaleString(currentLocale()), presets: presets.toLocaleString(currentLocale()) })}</span>
        {warnings > 0 && <button aria-pressed={filters.status === "partial"} className="vst-shortcut ui-text-warn"
          onClick={() => toggleStatus("partial")}><AlertTriangle size={13} />{tr("vst.warningCount", { count: warnings })}</button>}
        {errors > 0 && <button aria-pressed={filters.status === "failed"} className="vst-shortcut ui-text-danger"
          onClick={() => toggleStatus("failed")}><CircleX size={13} />{tr("vst.errorCount", { count: errors })}</button>}
      </div>
      <div className="vst-actions">
        {filterActive && <button className="pill-btn compact" disabled={blockRefresh || !filteredIds.length}
          onClick={() => refresh(filteredIds)}>{tr("vst.refreshFiltered", { total: filteredIds.length })}</button>}
        <button className="pill-btn compact" disabled={blockRefresh || !allIds.length} title={tr("vst.refreshHint")}
          onClick={() => refresh(allIds)}><RefreshCw size={13} />{tr("vst.refreshAll")}</button>
        {scanning && scan && <button className="pill-btn compact" disabled={stopping} onClick={() => void cancel()}>{tr("common.cancelAll")}</button>}
      </div>
    </div>
    {scanning && scan && <div className="vst-progress ui-fs-xs ui-text-accent" role="status">
      {stopping ? tr("vst.cancelling") : scan.status === "enumerating" ? tr("vst.searching") :
        scan.index_total ? tr("vst.progress", { indexed: scan.indexed, total: scan.index_total, running: [...tasks.values()].filter(s => s === "running").length, queued: [...tasks.values()].filter(s => s === "queued").length, threads: scan.threads }) :
          tr("vst.paths", { checked: scan.items.length, total: scan.total })}
      <progress value={scan.index_total ? scan.indexed : scan.items.length} max={scan.index_total || scan.total || 1} />
    </div>}
    {!scanning && scan?.status === "cancelled" && <div className="ui-fs-xs ui-text-2" role="status">{tr("vst.stopped")}</div>}
    {!!failures.length && <details className="ui-fs-xs ui-text-danger">
      <summary>{tr("vst.failures", { count: failures.length })}</summary>
      <ul className="mt-1 max-h-[140px] overflow-y-auto">
        {failures.map((item, i) => <li key={i} className="ui-break-anywhere">{item.path} · {item.error}</li>)}
      </ul>
    </details>}
    <div className="vst-filters">
      <div className="vst-query">
        <Search size={14} aria-hidden />
        <input className="input-box" aria-label={tr("vst.filter")} placeholder={tr("vst.filterHint")}
          value={filters.text} onChange={e => update({ text: e.target.value })} />
        {filters.text && <button className="icon-btn" aria-label={tr("common.clearSearch")} onClick={() => update({ text: "" })}><X size={13} /></button>}
      </div>
      <Select<CatalogFilters["type"]> label={tr("vst.type")} value={filters.type} variant="compact" width="100%"
        options={[{ value: "all", label: tr("common.allTypes") }, { value: "instrument", label: tr("common.instrument") }, { value: "effect", label: tr("common.effect") }]}
        onChange={type => update({ type })} />
      <Select label={tr("vst.category")} value={filters.category} variant="compact" width="100%"
        options={[{ value: "", label: tr("vst.allCategories") }, ...categories.map(value => ({ value, label: categoryLabels[value] ?? value }))]}
        onChange={category => update({ category })} />
      <Select<CatalogFilters["status"]> label={tr("vst.status")} value={filters.status} variant="compact" width="100%" searchable={false}
        options={[{ value: "all", label: tr("vst.allStatuses") }, { value: "issues", label: tr("common.issues") },
          ...(Object.keys(statusLabels) as CatalogStatus[]).map(value => ({ value, label: statusLabels[value] }))]}
        onChange={status => update({ status })} />
      <Select<CatalogFilters["adapter"]> label={tr("vst.adapter")} value={filters.adapter} variant="compact" width="100%" menuWidth={175}
        options={[
          { value: "all", label: tr("vst.allAdapters") }, { value: "supported", label: tr("vst.supported") },
          { value: "unsupported", label: tr("vst.unsupported") }, { value: "unavailable", label: tr("vst.adapterError") },
        ]} onChange={adapter => update({ adapter })} />
      <Select label={tr("vst.vendor")} value={filters.vendor} variant="compact" width="100%" menuWidth={205}
        options={[{ value: "", label: tr("vst.allVendors") }, ...vendors.map(value => ({ value, label: value }))]}
        onChange={vendor => update({ vendor })} />
      <button disabled={!filterActive} className="pill-btn compact" onClick={() => update(emptyFilters)}>{tr("common.reset")}</button>
    </div>
    <div className={"vst-list-area" + (browser && currentPlugin ? " browsing" : "")}>
      <div className="vst-list-viewport">
        {filtered.length === 0 ? <p className="studio-empty">{plugins.length ? tr("vst.noMatch") : scanning ? tr("vst.waiting") : tr("vst.empty")}</p> :
          <ul className="pref-list vst-plugin-list" aria-label={tr("vst.discovered")} ref={list}>
            {filtered.map(row => <PluginCard key={row.plugin.installation_id ?? row.plugin.plugin_id} row={row}
              disabled={blockRefresh} onBrowse={setBrowser} onRefresh={id => refresh([id])} onCancel={id => void cancel(id)} />)}
          </ul>}
      </div>
      {browser && currentPlugin && <SoundBrowser openKnowledge={openKnowledge} key={browser.id} plugin={browser} close={() => setBrowser(undefined)}
        updated={scan && !scanning ? scan.id : undefined} />}
    </div>
    <div className="vst-scan-time ui-fs-2xs ui-text-3">
      {snapshot.last_vst3_scan_epoch_secs ? tr("vst.lastScan") + new Date(snapshot.last_vst3_scan_epoch_secs * 1000).toLocaleString(currentLocale()) : tr("vst.never")}
    </div>
  </section>;
}

function SoundBrowser({ plugin, close, updated, openKnowledge }: { openKnowledge: (term: string) => void; plugin: BrowserTarget; close: () => void; updated?: string }) {
  const [term, setTerm] = useState("");
  const [page, setPage] = useState<SoundPage>();
  const [cursor, setCursor] = useState<string>();
  const [error, setError] = useState("");
  const [loaded, setLoaded] = useState(updated);
  useEffect(() => {
    if (updated && updated !== loaded) {
      setLoaded(updated);
      setCursor(undefined);
      setPage(undefined);
    }
  }, [updated, loaded]);
  useEffect(() => {
    let active = true;
    setError("");
    const timer = window.setTimeout(() => {
      bridge.searchVst3Sounds(plugin.id, term, cursor).then(result => {
        if (active) setPage(prev => cursor && prev
          ? { ...result, instruments: [...prev.instruments, ...result.instruments] } : result);
      }).catch(reason => { if (active) setError(String(reason)); });
    }, 160);
    return () => { active = false; window.clearTimeout(timer); };
  }, [plugin.id, term, cursor, loaded]);
  return <div className="set-stack vst-sound-browser">
    <div className="set-row">
      <strong className="text-xs">{tr("vst.sounds", { plugin: plugin.name, total: page?.total ?? "…" })}</strong>
      <button className="pill-btn compact" onClick={close}>{tr("vst.close")}</button>
    </div>
    <input className="input-box w-full" value={term} placeholder={tr("vst.search")} aria-label={tr("vst.searchSounds")}
      onChange={event => { setTerm(event.target.value); setCursor(undefined); setPage(undefined); }} />
    {error && <div role="alert" className="ui-text-danger text-xs">{error}</div>}
    {page?.diagnostics?.map((d, i) => <div className="ui-text-warn ui-break-anywhere text-xs" key={i}>{d.message}</div>)}
    <ul className="pref-list vst-sound-list">
      {page?.instruments.map(sound => <li key={sound.id} className="set-row text-xs"
        onContextMenu={event => openMenu(event, [
          [item(Search, tr("vst.knowledge"), () => openKnowledge(sound.name))],
          [
            item(Copy, tr("context.copyName"), () => copyText(sound.name)),
            item(Copy, tr("context.copyId"), () => copyText(sound.id)),
          ],
        ])}>
        <span>{sound.name}</span><span className="ui-text-3">{sound.library}</span>
        <button className="pill-btn compact" onClick={() => openKnowledge(sound.name)}>{tr("vst.knowledge")}</button>
      </li>)}
    </ul>
    {page?.next_cursor && <button className="pill-btn compact" disabled={cursor === page.next_cursor}
      onClick={() => setCursor(page.next_cursor)}>{tr("common.loadMore")}</button>}
  </div>;
}
