import { tr } from "../../i18n/index.ts";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Loader2, Plug } from "lucide-react";
import { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { bridge } from "../../services/bridge";
import { joinPath, projectCollection } from "../../services/projectPaths";
import { useProjectStore, prepareProjectSwitch } from "../../store/projectStore";
import type { DawProjectReceipt, Vst3PluginConfig } from "../../types/schema";
import { Select } from "./Select";
import { StudioDialog } from "./StudioDialogs";

type Mode = "dawproject-import" | "dawproject-export" | "dawproject-plugins";

const DAWPROJECT_FILTER = { name: "DAWproject", extensions: ["dawproject"] };

function withExtension(path: string, extension: string) {
  return path.toLowerCase().endsWith(`.${extension}`) ? path : `${path}.${extension}`;
}

function filename(name: string) {
  return name.replace(/[<>:"/\\|?*\x00-\x1F]/g, "_").trim().replace(/[. ]+$/, "") || "HumHum";
}

export function DawProjectDialog({ mode, close }: { mode: Mode; close(): void }) {
  const {
    hasProject,
    projectName,
    trackIds,
    trackMetaById,
    dspByTrackId,
    masterDspChain,
    plugins,
    isDirty,
  } = useProjectStore(
    useShallow((state) => ({
      hasProject: Boolean(state.project),
      projectName: state.project?.name ?? null,
      trackIds: state.trackIds,
      trackMetaById: state.trackMetaById,
      dspByTrackId: state.dspByTrackId,
      masterDspChain: state.masterDspChain,
      plugins: state.vst3Plugins,
      isDirty: state.isDirty,
    }))
  );
  const [activeMode, setActiveMode] = useState<Mode>(mode);
  const [result, setResult] = useState<DawProjectReceipt>();
  const [busyLabel, setBusyLabel] = useState<string>();
  const [error, setError] = useState<string>();
  const [selection, setSelection] = useState<Record<string, string>>({});

  const busy = Boolean(busyLabel);
  const importing = activeMode === "dawproject-import";
  const reconnecting = activeMode === "dawproject-plugins";
  const title = reconnecting ? tr("commands.relink") : importing ? tr("commands.importDaw") : tr("commands.exportDaw");

  const run = async (label: string, operation: () => Promise<void>) => {
    if (busy) return;
    setBusyLabel(label);
    setError(undefined);
    try {
      await operation();
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusyLabel(undefined);
    }
  };

  const discard = async () => {
    if (result?.preparation_id) {
      await bridge.dawProjectOperation({ operation: "discard_import", preparation_id: result.preparation_id });
    }
  };

  const chooseSource = () =>
    run(tr("dawProject.analyze"), async () => {
      const source = await open({ filters: [DAWPROJECT_FILTER], title });
      if (typeof source !== "string") return;
      await discard();
      setResult(undefined);
      const version = useProjectStore.getState().projectVersion ?? undefined;
      setResult(await bridge.dawProjectOperation({ operation: "preflight", source_path: source }, version));
    });

  const confirmOrExport = () =>
    run(importing ? tr("dawProject.importing") : tr("dawProject.exporting"), async () => {
      const version = useProjectStore.getState().projectVersion ?? undefined;
      const name=filename(result?.report.name ?? projectName ?? "HumHum");
      const destinationPath=importing ? await save({
        title: tr("dawProject.create"), defaultPath: joinPath(projectCollection() ?? "",name)
      }) : withExtension(name,"dawproject");
      if(!destinationPath) return;
      if (importing) {
        if (!result?.preparation_id) return;
        await prepareProjectSwitch();
        const confirmed = await bridge.dawProjectOperation(
          {
            operation: "confirm_import",
            preparation_id: result.preparation_id,
            destination_path: destinationPath,
          },
          version
        );
        setResult(confirmed);
        await useProjectStore.getState().refreshProjectState(confirmed.destination_path ?? undefined);
      } else {
        setResult(await bridge.dawProjectOperation({ operation: "export", destination_path: destinationPath }, version));
      }
    });

  const reconnect = (instance: Vst3PluginConfig, installation: string) =>
    run(tr("dawProject.linking", { name: instance.plugin_name }), async () => {
      const version = useProjectStore.getState().projectVersion ?? undefined;
      await bridge.dawProjectOperation(
        {
          operation: "reconnect_vst3",
          instance_id: instance.instance_id,
          installation_id: installation,
        },
        version
      );
      await useProjectStore.getState().refreshProjectState();
    });

  const pending: { owner: string; config: Vst3PluginConfig }[] = [];
  const missing = (config: Vst3PluginConfig) =>
    !config.installation_id || !plugins.some((p) => p.installation_id === config.installation_id);
  if (reconnecting && hasProject) {
    for (const tid of trackIds) {
      const track = trackMetaById[tid];
      if (!track) continue;
      if (track.source.type === "external_vst3" && missing(track.source)) {
        pending.push({ owner: track.name, config: track.source });
      }
      for (const slot of dspByTrackId[tid] ?? []) {
        if (slot.kind.type === "external_vst3" && missing(slot.kind)) pending.push({ owner: track.name, config: slot.kind });
      }
    }
    for (const slot of masterDspChain) {
      if (slot.kind.type === "external_vst3" && missing(slot.kind)) pending.push({ owner: tr("common.master"), config: slot.kind });
    }
  }

  const resolvedMatches = pending
    .map(({ config }) => {
      const candidates = plugins.filter(
        (plugin) =>
          plugin.installation_id &&
          plugin.class_id &&
          plugin.class_id.toLowerCase() === config.class_id?.toLowerCase() &&
          plugin.is_instrument === config.is_instrument
      );
      const chosen = selection[config.instance_id] ?? (candidates.length === 1 ? candidates[0].installation_id : undefined) ?? "";
      return { config, candidates, chosen };
    });

  const batchReady = resolvedMatches.filter((item) => Boolean(item.chosen));

  const reconnectAll = () =>
    run(tr("dawProject.batch"), async () => {
      for (const item of batchReady) {
        const version = useProjectStore.getState().projectVersion ?? undefined;
        await bridge.dawProjectOperation(
          {
            operation: "reconnect_vst3",
            instance_id: item.config.instance_id,
            installation_id: item.chosen,
          },
          version
        );
      }
      await useProjectStore.getState().refreshProjectState();
    });

  const closeDialog = () => {
    if (busy) return;
    if (result?.preparation_id && !result.destination_path) {
      void run(tr("dawProject.cleanup"), async () => {
        try {
          await discard();
        } catch {
          // Best-effort cleanup; always allow closing the dialog.
        } finally {
          close();
        }
      });
    } else {
      close();
    }
  };

  return (
    <StudioDialog title={title} close={closeDialog} size={activeMode === "dawproject-export" && !result ? "compact" : "default"}>
      <div className="dialog-body">
        {!result && !reconnecting && (
          <div className="studio-notice" data-tone="info">
            {importing ? (
              <>
                <strong>{tr("dawProject.import")}</strong>
                <span>{tr("dawProject.importHint")}</span>
              </>
            ) : (
              <>
                <strong>{tr("dawProject.export")}</strong>
                <span>
                  {tr("dawProject.exportHint", { name: projectName ?? tr("common.currentProject"), count: trackIds.length })}
                </span>
              </>
            )}
          </div>
        )}

        {result && (
          <div className="set-group">
            <div className="studio-row-between-wrap">
              <strong>{result.report.name}</strong>
              <div className="dawproj-badges">
                <span className="badge mono">{tr("common.tracks", { count: result.report.tracks })}</span>
                <span className="badge mono">{tr("common.clips", { count: result.report.clips })}</span>
                <span className="badge mono">{tr("dawProject.lanes", { count: result.report.automation_lanes })}</span>
                <span className="badge badge-accent mono">{tr("dawProject.plugins", { count: result.report.vst3_devices })}</span>
              </div>
            </div>
            {result.destination_path && (
              <div className="mono ui-fs-2xs ui-text-2 ui-break-anywhere">
                {result.destination_path}
              </div>
            )}
            {result.report.issues.length > 0 ? (
              <ul className="dawproj-issues">
                {result.report.issues.map((entry, index) => (
                  <li key={index}>
                    <strong>{entry.object}</strong> · {entry.detail}
                  </li>
                ))}
              </ul>
            ) : (
              <div className="ui-fs-xs ui-text-2">{tr("dawProject.noIssues")}</div>
            )}
            {importing && result.preparation_id && !result.destination_path && isDirty && (
              <div className="studio-notice" data-tone="danger">
                {tr("dawProject.unsaved")}
              </div>
            )}
          </div>
        )}

        {reconnecting && (
          <>
            {pending.length === 0 ? (
              <div className="studio-empty">{tr("dawProject.noMissing")}</div>
            ) : (
              resolvedMatches.map(({ config, candidates, chosen }, idx) => {
                const owner = pending[idx].owner;
                return (
                  <div className="set-group" key={config.instance_id}>
                    <div className="ui-row-between">
                      <strong>
                        {owner} · {config.plugin_name}
                      </strong>
                      <span className="badge mono">{config.class_id}</span>
                    </div>
                    {candidates.length > 0 ? (
                      <div className="ui-row">
                        <div className="ui-flex-1">
                          <Select
                            label={config.plugin_name}
                            width="100%"
                            menuWidth={340}
                            disabled={busy}
                            value={chosen}
                            options={[
                              { value: "", label: tr("dawProject.select") },
                              ...candidates.map((plugin) => ({
                                value: plugin.installation_id!,
                                label: plugin.name,
                                description: plugin.path,
                              })),
                            ]}
                            onChange={(next) => setSelection((prior) => ({ ...prior, [config.instance_id]: next }))}
                          />
                        </div>
                        <button type="button" className="pill-btn compact cta" disabled={busy || !chosen} onClick={() => void reconnect(config, chosen)}>
                          {tr("dawProject.link")}
                        </button>
                      </div>
                    ) : (
                      <div className="studio-notice" data-tone="warn">
                        {tr("dawProject.noMatch")}
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </>
        )}

        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {error}
          </div>
        )}
        {busyLabel && (
          <div className="badge badge-accent studio-self-start" role="status">
            <Loader2 size={12} className="vocal-spin" />
            <span>{busyLabel}</span>
          </div>
        )}
      </div>

      <div className="dialog-footer">
        {reconnecting && pending.length > 0 && (
          <>
            <button
              type="button"
              className="pill-btn"
              disabled={busy}
              onClick={() =>
                void run(tr("dawProject.scanning"), async () => {
                  await useProjectStore.getState().scanVst3Plugins();
                })
              }
            >
              {tr("dawProject.scan")}
            </button>
            {batchReady.length > 1 && (
              <button type="button" className="pill-btn active" disabled={busy} onClick={() => void reconnectAll()}>
                {tr("dawProject.linkAll", { total: batchReady.length })}
              </button>
            )}
          </>
        )}
        <button type="button" className="pill-btn" disabled={busy} onClick={closeDialog}>
          {result?.destination_path || reconnecting ? tr("common.close") : tr("common.cancel")}
        </button>
        {importing && !result?.destination_path && (
          <button type="button" className="pill-btn" disabled={busy} onClick={() => void chooseSource()}>
            {result?.preparation_id ? tr("dawProject.reselect") : tr("dawProject.choose")}
          </button>
        )}
        {importing && result?.destination_path && result.report.vst3_devices > 0 && (
          <button type="button" className="pill-btn active" disabled={busy} onClick={() => setActiveMode("dawproject-plugins")}>
            <Plug size={13} />
            <span>{tr("commands.relink")}</span>
          </button>
        )}
        {((!importing && !reconnecting) || (importing && result?.preparation_id && !result?.destination_path)) && (
          <button type="button" className="pill-btn cta" disabled={busy} onClick={() => void confirmOrExport()}>
            {importing ? tr("dawProject.create") : tr("dawProject.exportTo")}
          </button>
        )}
      </div>
    </StudioDialog>
  );
}
