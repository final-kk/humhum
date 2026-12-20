// Only the dispatch envelope describes execution. Phrase diagnostics, history
// and errors found while reading a receipt are data inside a successful result.
export function executionFailure(value: any): string | undefined {
  if (!value || value.ok === true) return;
  if (value.denied) return "Permission denied";
  if (value.stale) return "Reviewed project changed";
  if (value.deferred) return value.reason ?? "Operation deferred";
  if (value.error) return String(value.error);
  if (value.ok === false || value.error_code) return value.error_code ?? "Operation failed";
}
