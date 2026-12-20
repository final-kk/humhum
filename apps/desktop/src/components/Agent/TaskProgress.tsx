import { tr } from "../../i18n/index.ts";
import { useState } from "react";
import { StudioDialog } from "../Studio/StudioDialogs";
import { useAgentStore, type Turn } from "./agentStore";

export function TaskProgress({ turn }: { turn: Turn }) {
  const p = turn.progress;
  const r = p?.recovery;
  const [receipt, show] = useState<string>();
  const record = useAgentStore((s) =>
    receipt
      ? s.sessions
          .flatMap((x) => x.turns)
          .flatMap((t) => t.trace)
          .find((t) => t.callId === receipt)
      : undefined,
  );
  const hasActivity = r && (r.pending.length || r.failed.length || r.recent.length);
  if (!p?.warning && !hasActivity && !receipt) return null;
  return (
    <div className="turn-progress">
      {p?.warning && <p role="status">{p.warning}</p>}
      {!!hasActivity && (
        <details>
          <summary>
            {tr("status.branch", { completed: r.recent.length, failed: r.failed.length, pending: r.pending.length })}
          </summary>
          {(
            [
              [tr("status.pending"), r.pending],
              [tr("common.failed"), r.failed],
              [tr("status.confirmed"), r.recent],
            ] as const
          ).map(([label, rows]) =>
            rows.map((a, i) => (
              <div key={label + i}>
                {label} · {a.tool} {a.revision != null ? " r" + a.revision : ""} {a.reason}
                <button onClick={() => show(a.callId)}>{tr("status.receipt")}</button>
              </div>
            )),
          )}
        </details>
      )}
      {receipt && (
        <StudioDialog title={tr("status.actions")} close={() => show(undefined)}>
          <pre>
            {record
              ? JSON.stringify(record.result ?? record, null, 2)
              : tr("status.noReceipt")}
          </pre>
        </StudioDialog>
      )}
    </div>
  );
}
