import { openMenu } from "./menuActions";
import { fileActions } from "./fileMenus";
import { failureFeedback } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { ResourcePreferences,StorageUsage } from "./StoragePreferences";
import { useState } from "react";
import { useProjectStore } from "../../store/projectStore";
import type { AppSettingsSnapshot } from "../../types/schema";

export function EngineStoragePreferences({ snapshot }: { snapshot: AppSettingsSnapshot }) {
  const [target, setTarget] = useState<string>();
  const [migrating, setMigrating] = useState(false);
  const [feedback, setFeedback] = useState<{ text: string; error?: boolean }>();
  const { active_config_dir: active, default_config_dir: defaultPath, app_local_config_dir: local } = snapshot;
  const path = target ?? active;
  const update = (next: string) => { setTarget(next); setFeedback(undefined); };

  async function switchDirectory() {
    if (!path.trim() || migrating) return;
    setMigrating(true);
    setFeedback(undefined);
    try {
      const report = await useProjectStore.getState().switchConfigDir(path);
      if (!report) {
        setFeedback(failureFeedback(useProjectStore.getState().errorMessage, "storage.switchFailed"));
        return;
      }
      setTarget(undefined);
      setFeedback({ text: report.message });
    } finally { setMigrating(false); }
  }

  return <div className="set-stack">
    <ResourcePreferences snapshot={snapshot}/>
    <div className="set-group">
      <h3 className="text-xs font-semibold">{tr("storage.data")}</h3>
      <dl className="flex flex-col gap-2 text-xs">
        <div className="set-row" onContextMenu={event => openMenu(event, [fileActions(active)])}><dt className="ui-text-2">{tr("storage.current")}</dt><dd className="mono text-[11px] truncate max-w-[360px]" title={active}>{active}</dd></div>
        <div className="set-row" onContextMenu={event => openMenu(event, [fileActions(defaultPath)])}><dt className="ui-text-2">{tr("storage.default")}</dt><dd className="mono text-[11px] truncate max-w-[360px]" title={defaultPath}>{defaultPath}</dd></div>
        {local && <div className="set-row" onContextMenu={event => openMenu(event, [fileActions(local)])}><dt className="ui-text-2">{tr("storage.app")}</dt><dd className="mono text-[11px] truncate max-w-[360px]" title={local}>{local}</dd></div>}
      </dl>
      <p className="ui-fs-xs ui-text-3 ui-m-0">
        {tr("storage.switchHint")}
      </p>
      {snapshot.config_override&&<small>{tr("storage.override")}</small>}
      <div className="flex items-center gap-2 pt-1">
        <input className="input-box flex-1" aria-label={tr("storage.newFolder")} value={path} disabled={snapshot.config_override || migrating}
          onChange={(event) => update(event.target.value)} />
        <button className="pill-btn cta" disabled={snapshot.config_override || migrating || !path.trim()} onClick={() => void switchDirectory()}>
          {migrating ? tr("storage.switching") : tr("storage.switch")}
        </button>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <button className="pill-btn" disabled={snapshot.config_override || migrating} onClick={() => update(defaultPath)}>{tr("storage.useDefault")}</button>
        {local && <button className="pill-btn" disabled={snapshot.config_override || migrating} onClick={() => update(local)}>{tr("storage.portable")}</button>}
        {feedback && <span className={feedback.error ? "ui-fs-xs ui-text-danger" : "ui-fs-xs ui-text-2"}
          role={feedback.error ? "alert" : "status"}>{feedback.text}</span>}
      </div>
    </div>
    <StorageUsage/>
  </div>;
}
