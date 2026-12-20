import { item, openMenu } from "./menuActions";
import { fileActions } from "./fileMenus";
import { failureFeedback } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { useState } from "react";
import { ChevronDown, ChevronRight, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useProjectStore } from "../../store/projectStore";
import type { AppSettingsSnapshot, Vst3ScanThreads } from "../../types/schema";
import { Select } from "./Select";
import { Switch } from "./Switch";
import { VstPluginCatalog } from "./VstPluginCatalog";
import { scanThreadCount, validThreadCount } from "./vstCatalog";

interface Feedback {
  text: string;
  error?: boolean;
}

export function VstPreferences({ snapshot, openKnowledge }: { snapshot: AppSettingsSnapshot; openKnowledge: (term: string) => void }) {
  const scanning = useProjectStore((s) => s.isScanningVst3);
  const scan = useProjectStore((s) => s.vst3Scan);
  const { settings } = snapshot;
  const [expanded, setExpanded] = useState(true);
  const [paths, setPaths] = useState(settings.paths.vst3_search_paths);
  const [includeDefaults, setIncludeDefaults] = useState(settings.paths.include_default_vst3_paths);
  const [includeSounds, setIncludeSounds] = useState(!settings.paths.skip_instrument_scan);
  const [newPath, setNewPath] = useState("");
  const [pending, setPending] = useState(false);
  const [feedback, setFeedback] = useState<Feedback>();
  const busy = pending || scanning;
  const savedThreads = settings.preferences.vst3_scan_threads;
  const cores = snapshot.vst3_scan_cores ?? 1;
  const [threadMode, setThreadMode] = useState(savedThreads.mode);
  const [manual, setManual] = useState(String(savedThreads.mode === "manual" ? savedThreads.threads : scanThreadCount(savedThreads, cores)));
  const unchangedManual = savedThreads.mode === "manual" && String(savedThreads.threads) === manual;
  const valid = threadMode !== "manual" || unchangedManual || validThreadCount(manual, cores);
  const draft: Vst3ScanThreads = threadMode === "manual" ? { mode: threadMode, threads: Number(manual) } : { mode: threadMode };
  const effective = scanThreadCount(draft, cores);
  const changed = savedThreads.mode !== draft.mode || (threadMode === "manual" && !unchangedManual);

  function addPath() {
    const path = newPath.trim().replace(/^["']+|["']+$/g, "").trim();
    if (!path || busy) return;
    if (!paths.some((existing) => existing.toLowerCase() === path.toLowerCase())) setPaths([...paths, path]);
    setNewPath("");
    setFeedback(undefined);
  }

  async function save(rescan: boolean | "full", patch?: Partial<AppSettingsSnapshot["settings"]["preferences"]>) {
    const store = useProjectStore.getState();
    const base = store.settingsSnapshot?.settings;
    if (!base || busy || (!patch && !valid)) return false;
    setPending(true);
    setFeedback(undefined);
    try {
      const saved = await store.updateSettings({
        ...base,
        preferences: { ...base.preferences, ...(patch ?? { vst3_scan_threads: draft }) },
        paths: patch ? base.paths : { ...base.paths, vst3_search_paths: paths, include_default_vst3_paths: includeDefaults, skip_instrument_scan: !includeSounds },
      });
      if (!saved) {
        setFeedback(failureFeedback(useProjectStore.getState().errorMessage, "vst.saveFailed"));
        return false;
      }
      if (rescan && !await store.scanVst3Plugins([], rescan === "full")) {
        const state = useProjectStore.getState();
        if (state.vst3Scan?.status !== "cancelled") setFeedback(failureFeedback(state.errorMessage, "vst.busy"));
        return false;
      }
      if (!rescan) setFeedback({ get text() { return tr("vst.saved"); } });
      return true;
    } finally { setPending(false); }
  }

  async function refresh(ids: string[]) {
    if (!ids.length || pending || !valid) return;
    if (changed && !await save(false, { vst3_scan_threads: draft })) return;
    setFeedback(undefined);
    const ok = await useProjectStore.getState().scanVst3Plugins([], false, ids);
    const current = useProjectStore.getState();
    if (!ok && current.errorMessage) setFeedback(failureFeedback(current.errorMessage, "vst.busy"));
  }

  function removePath(path: string) {
    setPaths(paths.filter(existing => existing !== path));
    setFeedback(undefined);
  }

  return <div className="set-stack vst-preferences">
    <section className="set-group vst-settings"
      onContextMenu={event => openMenu(event, [
        [item(ChevronRight, tr(expanded ? "context.collapseDetails" : "context.expand"), () => setExpanded(!expanded))],
        [
          item(RefreshCw, tr("vst.saveScan"), () => save(true), { disabled: busy || !valid }),
          item(RefreshCw, tr("vst.force"), () => save("full"), { disabled: busy || !valid }),
        ],
      ])}>
      <button type="button" className="vst-settings-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        {expanded ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
        <strong>{tr("settings.vst")}</strong>
        {!expanded && <span className="ui-fs-xs ui-text-3">{valid ? tr("vst.threads", { count: effective }) : tr("vst.checkThreads")} · {includeSounds ? tr("vst.scanSounds") : tr("vst.pluginsOnly")}</span>}
      </button>
      {expanded && <>
      <div className="set-row">
        <span>{tr("vst.defaults")}</span>
        <Switch checked={includeDefaults} disabled={busy}
          onChange={(checked) => { setIncludeDefaults(checked); setFeedback(undefined); }} aria-label={tr("vst.defaults")} />
      </div>
      <div className="set-row">
        <div>
          <div className="text-xs font-medium">{tr("vst.indexSounds")}</div>
          <div className="ui-fs-xs ui-text-3">{tr("vst.shared")}</div>
        </div>
        <Switch checked={includeSounds} disabled={busy} onChange={setIncludeSounds} aria-label={tr("vst.indexSounds")} />
      </div>
      <div className="set-row vst-threads">
        <div>
          <div className="text-xs font-medium">{tr("vst.threadCount")}</div>
          <div className="ui-fs-xs ui-text-3" role="status">
            {snapshot.vst3_scan_cores ? tr("vst.cores", { cores }) : tr("vst.oneThread")}
            {valid && tr("vst.effective", { count: effective })}
            {unchangedManual && draft.mode === "manual" && draft.threads > cores && tr("vst.adjusted")}
          </div>
        </div>
        <div className="vst-actions">
          <Select<Vst3ScanThreads["mode"]> label={tr("vst.threadMode")} variant="compact" width="132px" disabled={busy}
            value={threadMode} onChange={value => { setThreadMode(value); setFeedback(undefined); }}
            options={[
              { value: "auto", label: tr("vst.auto") + Math.max(1, Math.floor(cores / 2)) },
              { value: "manual", label: tr("common.manual") },
              { value: "all", label: tr("vst.allCores") + cores },
            ]} />
          {threadMode === "manual" && <input type="number" className="input-box vst-thread-count"
            min={1} max={cores} step={1} aria-label={tr("vst.manualThreads")} aria-invalid={!valid} disabled={busy}
            value={manual} onChange={event => { setManual(event.target.value); setFeedback(undefined); }}
            onKeyDown={event => { if (event.key === "Enter" && valid && changed) void save(false, { vst3_scan_threads: draft }); }} />}
          {changed && <button type="button" className="pill-btn compact" disabled={busy || !valid}
            onClick={() => void save(false, { vst3_scan_threads: draft })}>{tr("common.apply")}</button>}
          {!valid && <span className="ui-text-danger ui-fs-xs" role="alert">{tr("vst.range", { cores })}</span>}
        </div>
      </div>
      <div className="set-row">
        <div>
          <div className="text-xs font-medium">{tr("vst.background")}</div>
          <div className="ui-fs-xs ui-text-3">{tr("vst.backgroundHint")}</div>
        </div>
        <Switch checked={settings.preferences.vst3_progressive_load ?? true} disabled={busy}
          onChange={(checked) => void save(false, { vst3_progressive_load: checked })} aria-label={tr("vst.background")} />
      </div>
      <div className="set-row">
        <div>
          <div className="text-xs font-medium">{tr("vst.sleep")}</div>
          <div className="ui-fs-xs ui-text-3">{tr("vst.sleepHint")}</div>
        </div>
        <Switch checked={settings.preferences.vst3_lazy_dormant_load ?? true} disabled={busy}
          onChange={(checked) => void save(false, { vst3_lazy_dormant_load: checked })} aria-label={tr("vst.sleep")} />
      </div>
      <div className="set-row">
        <div>
          <div className="text-xs font-medium">{tr("vst.recovery")}</div>
          <div className="ui-fs-xs ui-text-3">{tr("vst.recoveryHint")}</div>
        </div>
        <Switch checked={settings.preferences.vst3_auto_recover ?? true} disabled={busy}
          onChange={(checked) => void save(false, { vst3_auto_recover: checked })} aria-label={tr("vst.recovery")} />
      </div>
      <div className="flex items-center gap-2 pt-1">
        <input className="input-box flex-1" aria-label={tr("vst.custom")} placeholder={tr("vst.custom")} value={newPath} disabled={busy}
          onChange={(event) => setNewPath(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter" && !event.nativeEvent.isComposing) addPath(); }} />
        <button className="pill-btn" disabled={busy || !newPath.trim()} onClick={addPath}><Plus size={14} />{tr("storage.addFolder")}</button>
      </div>
      {paths.length > 0 && <ul className="pref-list set-action-row vst-paths" aria-label={tr("vst.folders")}>{paths.map((path) => <li key={path}
        className="pref-list-card"
            onContextMenu={event => openMenu(event, [
              fileActions(path),
              [item(Trash2, tr("common.remove"), () => removePath(path), { disabled: busy, danger: true })],
            ])}>
        <code className="mono ui-fs-xs ui-truncate" title={path}>{path}</code>
        <button className="icon-btn" title={tr("common.removeFolder", { path })} aria-label={tr("common.removeFolder", { path })} disabled={busy}
          onClick={() => removePath(path)}><Trash2 size={14} /></button>
      </li>)}</ul>}
      <div className="vst-actions">
        <button className="pill-btn cta" disabled={busy || !valid} onClick={() => void save(false)}>{tr("vst.save")}</button>
        <button className="pill-btn" disabled={busy || !valid} onClick={() => void save(true)}><RefreshCw size={14} />{tr("vst.saveScan")}</button>
        <button className="pill-btn" disabled={busy || !valid} onClick={() => void save("full")} title={tr("vst.forceHint")}>{tr("vst.force")}</button>
      </div>
      </>}
      {!scanning && scan?.status === "failed" && !feedback &&
        <div className="ui-fs-xs ui-text-danger" role="alert">{scan.error ?? tr("errors.scanFailed")}</div>}
      {feedback && <div className={feedback.error ? "ui-fs-xs ui-text-danger" : "ui-fs-xs ui-text-2"} role={feedback.error ? "alert" : "status"}>{feedback.text}</div>}
    </section>
    <VstPluginCatalog openKnowledge={openKnowledge} snapshot={snapshot} refresh={refresh} disabled={pending || !valid} scan={scan} scanning={scanning} />
  </div>;
}
