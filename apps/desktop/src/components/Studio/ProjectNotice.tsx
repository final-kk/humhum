import { AlertTriangle, Check, X } from "lucide-react";
import { tr, type MessageKey } from "../../i18n/index.ts";
import type { Failure } from "../../i18n/failure.ts";

export function Diagnostics({ detail, summary = "errors.detailsLabel" }: {
  detail: string;
  summary?: Extract<MessageKey, `errors.${string}`>;
}) {
  return (
    <details className="ui-diagnostics">
      <summary>{tr(summary)}</summary>
      <pre>{detail}</pre>
    </details>
  );
}

export function ProjectNotice({ error, notice, dismiss }: {
  error: Failure | null;
  notice: { message: string; detail?: string } | null;
  dismiss(): void;
}) {
  const summary = typeof error === "string" ? error : error ? tr(error.summary) : notice?.message;
  const diagnostic = error ? typeof error === "object" && error.detail : notice?.detail;
  return (
    <div className="toast glass-surface project-notice" data-error={!!error} role={error ? "alert" : "status"}>
      {error ? <AlertTriangle size={13} className="ui-text-danger" /> : <Check size={13} className="ui-text-accent" />}
      <div>
        <span>{summary}</span>
        {diagnostic && <Diagnostics detail={diagnostic} />}
      </div>
      <button type="button" className="icon-btn xs" title={tr("shell.dismiss")} onClick={dismiss}>
        <X size={12} />
      </button>
    </div>
  );
}
