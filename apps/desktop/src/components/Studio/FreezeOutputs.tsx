import { tr } from "../../i18n/index.ts";
import { ChevronRight, Flame, Snowflake, Loader2 } from "lucide-react";
import { item, openMenu } from "./menuActions";
import { useEffect, useState } from "react";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { FreezePort, FreezeStatus } from "../../types/schema";

const portKey = (port: FreezePort) => (port.bus_index ? `${port.instance_id}/${port.bus_index}` : "main");

export function FreezeOutputs({ trackId }: { trackId: string }) {
  const version = useProjectStore((s) => s.projectVersion);
  const trackSource = useProjectStore((s) => s.trackMetaById[trackId]?.source);
  const dspChain = useProjectStore((s) => s.dspByTrackId[trackId]);
  const [status, setStatus] = useState<FreezeStatus>();
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    setLoading(true);
    bridge
      .freezeTrack({ action: "status", track_id: trackId })
      .then((v) => {
        if (active) {
          setStatus(v);
          setError("");
        }
      })
      .catch((e) => {
        if (active) setError(String(e));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [trackId, version?.sequence, version?.session_id]);

  const pluginNames = new Map<string, string>();
  if (trackSource?.type === "external_vst3") {
    pluginNames.set(trackSource.instance_id, trackSource.plugin_name);
  }
  for (const slot of dspChain ?? []) {
    if (slot.kind.type === "external_vst3") {
      pluginNames.set(slot.kind.instance_id, slot.kind.plugin_name);
    }
  }

  async function change(action: "freeze" | "thaw", port?: FreezePort) {
    setBusy(true);
    setError("");
    try {
      setStatus(
        await bridge.freezeTrack({
          action,
          track_id: trackId,
          outputs: port ? (port.bus_index ? [port] : [{ bus_index: 0 }]) : undefined,
        })
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const allEntries = status
    ? [...new Map([...status.ports, ...status.routed].map((p) => [portKey(p), p])).values()]
    : [];
  const hasStale = Boolean(status?.ports.some((p) => p.stale));

  return (
    <details className="studio-disclosure" open>
      <summary className="studio-disclosure-head">
        <span className="studio-disclosure-title">
          <ChevronRight size={13} className="studio-disclosure-chev" />
          <span>{tr("common.freeze")}</span>
        </span>
        {hasStale ? (
          <span className="badge badge-warn">{tr("freeze.changed")}</span>
        ) : (
          !!status?.ports.length && <span className="badge badge-accent">{tr("freeze.outputs", { count: status.ports.length })}</span>
        )}
      </summary>
      <div className="studio-disclosure-body">
        {loading && !status && (
          <div className="ui-fs-xs ui-text-3">{tr("freeze.loading")}</div>
        )}
        {status && allEntries.length === 0 && (
          <div className="ui-fs-xs ui-text-3">{tr("freeze.empty")}</div>
        )}
        {status && allEntries.length > 0 && (
          <>
            {allEntries.map((key) => {
              const port = status.ports.find((p) => portKey(p) === portKey(key));
              const canFreeze = status.routed.some((p) => portKey(p) === portKey(key));
              const pluginLabel = key.instance_id ? pluginNames.get(key.instance_id) ?? tr("freeze.plugin") : tr("freeze.plugin");
              return (
                <div className="set-row" key={portKey(key)}
                  onContextMenu={event => openMenu(event, [
                    [
                      canFreeze && item(Snowflake, tr(port ? "freeze.refreeze" : "freeze.freeze"), () => change("freeze", key), { disabled: busy }),
                      !!port && item(Flame, tr("freeze.unfreeze"), () => change("thaw", key), { disabled: busy }),
                    ],
                    [
                      status.routed.length > 1 && item(Snowflake, tr("freeze.freezeAll"), () => change("freeze"), { disabled: busy }),
                      status.ports.length > 1 && item(Flame, tr("freeze.unfreezeAll"), () => change("thaw"), { disabled: busy }),
                    ],
                  ])}>
                  <div className="studio-inline-row ui-min-w-0">
                    <span className="ui-truncate">
                      {key.bus_index ? tr("freeze.bus", { plugin: pluginLabel, bus: key.bus_index }) : tr("common.master")}
                    </span>
                    {port?.stale ? (
                      <span className="badge badge-warn">{tr("freeze.changed")}</span>
                    ) : port ? (
                      <span className="badge badge-accent">{tr("freeze.frozen")}</span>
                    ) : null}
                  </div>
                  <div className="studio-inline-tight ui-shrink-0">
                    {canFreeze && (
                      <button
                        type="button"
                        className={`pill-btn compact ${port ? "" : "active"}`}
                        disabled={busy}
                        onClick={() => void change("freeze", key)}
                      >
                        {port ? tr("freeze.refreeze") : tr("freeze.freeze")}
                      </button>
                    )}
                    {port && (
                      <button
                        type="button"
                        className="pill-btn compact"
                        disabled={busy}
                        onClick={() => void change("thaw", key)}
                      >
                        {tr("freeze.unfreeze")}
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
            {(status.routed.length > 1 || status.ports.length > 1) && (
              <div className="ui-row-end">
                {status.ports.length > 1 && (
                  <button
                    type="button"
                    className="pill-btn compact"
                    disabled={busy}
                    onClick={() => void change("thaw")}
                  >
                    {tr("freeze.unfreezeAll")}
                  </button>
                )}
                {status.routed.length > 1 && (
                  <button
                    type="button"
                    className="pill-btn compact cta"
                    disabled={busy}
                    onClick={() => void change("freeze")}
                  >
                    {tr("freeze.freezeAll")}
                  </button>
                )}
              </div>
            )}
          </>
        )}
        {busy && (
          <span className="badge badge-accent studio-self-start" role="status">
            <Loader2 size={11} className="vocal-spin" />
            <span>{tr("freeze.busy")}</span>
          </span>
        )}
        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {error}
          </div>
        )}
      </div>
    </details>
  );
}
