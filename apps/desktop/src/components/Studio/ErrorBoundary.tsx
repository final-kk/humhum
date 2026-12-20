import { tr } from "../../i18n/index.ts";
import { dialogs, showBlockingError } from "../../services/dialogs";
import { resetLayout } from "../../services/uiSettings";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AlertTriangle, ArrowDownToLine, Copy, Minus, RotateCcw, Square, X } from "lucide-react";
import React from "react";
import { isTauriRuntime } from "../../services/bridge";
import { emitDetachedWindowError, emitDockBack } from "../../services/windows";
import type { BottomTab } from "../../store/projectStore";

export type WindowErrorContext =
  | { kind: "main" }
  | { kind: "dock"; tab: BottomTab; label: string }
  | { kind: "preferences" };

export interface UiErrorReport {
  title: string;
  summary: string;
  hint: string;
  rawMessage: string;
  stack?: string;
  componentStack?: string;
}

export function formatRuntimeErrorMessage(error: unknown): string {
  if (error instanceof Error) return error.message || error.name;
  if (typeof error === "string") return error;
  try {
    return JSON.stringify(error);
  } catch {
    return String(error ?? tr("errors.runtime"));
  }
}

export function describeUiError(error: unknown, componentStack?: string): UiErrorReport {
  const err = error instanceof Error ? error : new Error(typeof error === "string" ? error : tr("errors.ui"));
  const raw = err.message || String(error ?? "Unknown error");
  const lower = raw.toLowerCase();

  let title = tr("errors.render");
  let summary = tr("errors.renderSummary");
  let hint = tr("errors.renderHint");

  if (lower.includes("maximum update depth") || lower.includes("#185")) {
    title = tr("errors.loop");
    summary = tr("errors.loopSummary");
    hint = tr("errors.loopHint");
  } else if (lower.includes("rendered more hooks") || lower.includes("fewer hooks") || lower.includes("#310")) {
    title = tr("errors.hooks");
    summary = tr("errors.hooksSummary");
    hint = tr("errors.hooksHint");
  } else if (lower.includes("failed to fetch") || lower.includes("network") || lower.includes("econnrefused")) {
    title = tr("errors.connection");
    summary = tr("errors.connectionSummary");
    hint = tr("errors.connectionHint");
  }

  return {
    title,
    summary,
    hint,
    rawMessage: raw,
    stack: err.stack,
    componentStack,
  };
}

async function closeCurrentWindow(): Promise<void> {
  if (!isTauriRuntime()) {
    window.close();
    return;
  }
  const win = getCurrentWindow();
  try {
    await win.close();
  } catch {
    try {
      await win.destroy();
    } catch {
      window.close();
    }
  }
}

async function resetAppearanceCaches(): Promise<void> {
  try {
    await resetLayout();
    window.location.reload();
  } catch (error) {
    await showBlockingError(() => ({ title: tr("errors.layout"), message: tr("errors.layoutSummary"), detail: String(error) }));
  }
}

function buildDiagnosticsText(scope: string, report: UiErrorReport): string {
  return [
    `[humhum UI Diagnostics] scope=${scope}`,
    `title=${report.title}`,
    `message=${report.rawMessage}`,
    report.stack ? `\n--- Stack ---\n${report.stack}` : "",
    report.componentStack ? `\n--- Component Stack ---\n${report.componentStack}` : "",
  ]
    .filter(Boolean)
    .join("\n");
}

interface RootState {
  error: unknown;
  componentStack?: string;
  copied: boolean;
  showDetails: boolean;
}

export class RootErrorBoundary extends React.Component<
  { children: React.ReactNode; windowContext?: WindowErrorContext },
  RootState
> {
  state: RootState = {
    error: null,
    componentStack: undefined,
    copied: false,
    showDetails: false,
  };

  private handleWindowError = (event: ErrorEvent) => {
    const ctx = this.props.windowContext ?? { kind: "main" };
    if (ctx.kind === "main") return;
    event.preventDefault();
    const message = formatRuntimeErrorMessage(event.error ?? event.message);
    void emitDetachedWindowError({
      kind: ctx.kind,
      tab: ctx.kind === "dock" ? ctx.tab : null,
      message,
      fatal: false,
    });
  };

  private handleUnhandledRejection = (event: PromiseRejectionEvent) => {
    const ctx = this.props.windowContext ?? { kind: "main" };
    if (ctx.kind === "main") return;
    event.preventDefault();
    const message = formatRuntimeErrorMessage(event.reason);
    void emitDetachedWindowError({
      kind: ctx.kind,
      tab: ctx.kind === "dock" ? ctx.tab : null,
      message,
      fatal: false,
    });
  };

  componentDidMount(): void {
    const ctx = this.props.windowContext ?? { kind: "main" };
    if (ctx.kind !== "main" && typeof window !== "undefined") {
      window.addEventListener("error", this.handleWindowError);
      window.addEventListener("unhandledrejection", this.handleUnhandledRejection);
    }
  }

  componentWillUnmount(): void {
    if (typeof window !== "undefined") {
      window.removeEventListener("error", this.handleWindowError);
      window.removeEventListener("unhandledrejection", this.handleUnhandledRejection);
    }
  }

  static getDerivedStateFromError(error: unknown): Partial<RootState> {
    return { error };
  }

  componentDidCatch(error: unknown, info: React.ErrorInfo): void {
    dialogs.cancelAll();
    console.error("humhum RootErrorBoundary caught error:", error, info);
    this.setState({ componentStack: info.componentStack ?? undefined });
    const ctx = this.props.windowContext ?? { kind: "main" };
    if (ctx.kind !== "main") {
      const report = describeUiError(error, info.componentStack ?? undefined);
      void emitDetachedWindowError({
        kind: ctx.kind,
        tab: ctx.kind === "dock" ? ctx.tab : null,
        message: report.rawMessage,
        fatal: true,
      });
    }
  }

  private copyReport = async () => {
    const ctx = this.props.windowContext ?? { kind: "main" };
    const scope = ctx.kind === "dock" ? `dock:${ctx.tab}` : ctx.kind;
    const report = describeUiError(this.state.error, this.state.componentStack);
    const text = buildDiagnosticsText(scope, report);
    try {
      await navigator.clipboard.writeText(text);
      this.setState({ copied: true });
      setTimeout(() => this.setState({ copied: false }), 2000);
    } catch {
      // ignore clipboard errors
    }
  };

  render() {
    if (!this.state.error) {
      return this.props.children;
    }

    const ctx = this.props.windowContext ?? { kind: "main" };
    const isDetached = ctx.kind !== "main";
    const report = describeUiError(this.state.error, this.state.componentStack);
    const tauri = isTauriRuntime();

    const headerCrumb = isDetached
      ? tr("errors.isolated")
      : tr("errors.safeMode");
    const summaryText = isDetached
      ? tr("errors.isolationSummary", { panel: ctx.kind === "dock" ? ctx.label : tr("common.preferences") })
      : report.summary;

    return (
      <div className="crash-shell" data-domain="daw">
        <div className="ambient-corner-layer" aria-hidden="true" />
        <header className="studio-titlebar crash-titlebar" data-tauri-drag-region="deep">
          <div className="tb-left">
            <span className="brand-trigger static-brand">
              <span className="brand-icon-wrap">
                <AlertTriangle size={14} />
              </span>
              <span className="project-crumb">{headerCrumb}</span>
            </span>
          </div>
          <div className="tb-right">
            {tauri ? (
              <div className="win-controls" aria-label={tr("shell.windowControls")}>
                <button
                  type="button"
                  className="win-ctrl-btn"
                  title={tr("shell.minimize")}
                  onClick={() => void getCurrentWindow().minimize()}
                >
                  <Minus size={14} />
                </button>
                <button
                  type="button"
                  className="win-ctrl-btn"
                  title={tr("shell.maximize")}
                  onClick={() => void getCurrentWindow().toggleMaximize()}
                >
                  <Square size={12} />
                </button>
                <button
                  type="button"
                  className="win-ctrl-btn close"
                  title={tr("shell.closeWindow")}
                  onClick={() => void closeCurrentWindow()}
                >
                  <X size={14} />
                </button>
              </div>
            ) : (
              <button
                type="button"
                className="pill-btn compact danger"
                onClick={() => void closeCurrentWindow()}
              >
                <X size={12} />
                <span>{tr("common.close")}</span>
              </button>
            )}
          </div>
        </header>

        <main className="crash-stage">
          <section className="floating-card crash-card" role="alert">
            <div className="crash-header">
              <div className="crash-badge">
                <AlertTriangle size={16} />
              </div>
              <div className="crash-title-group">
                <h1 className="crash-title">{report.title}</h1>
                <p className="crash-summary">{summaryText}</p>
              </div>
            </div>

            <div className="inner-card crash-hint-box">
              <p className="crash-hint-text">{report.hint}</p>
            </div>

            <div className="crash-raw-box">
              <code className="crash-raw-code">{report.rawMessage}</code>
            </div>

            <div className="crash-actions">
              <button
                type="button"
                className="pill-btn cta"
                onClick={() => window.location.reload()}
              >
                <RotateCcw size={13} />
                <span>{isDetached ? tr("errors.reloadWindow") : tr("errors.reloadUi")}</span>
              </button>
              {ctx.kind === "dock" && (
                <button
                  type="button"
                  className="pill-btn"
                  onClick={() => void emitDockBack(ctx.tab)}
                >
                  <ArrowDownToLine size={13} />
                  <span>{tr("shell.dockBack")}</span>
                </button>
              )}
              {!isDetached && (
                <button
                  type="button"
                  className="pill-btn"
                  onClick={resetAppearanceCaches}
                >
                  <span>{tr("errors.resetReload")}</span>
                </button>
              )}
              <button
                type="button"
                className="pill-btn"
                onClick={() => void this.copyReport()}
              >
                <Copy size={12} />
                <span>{this.state.copied ? tr("errors.diagnosticsCopied") : tr("errors.copyDiagnostics")}</span>
              </button>
              <button
                type="button"
                className="pill-btn ghost"
                onClick={() => this.setState((s) => ({ showDetails: !s.showDetails }))}
              >
                <span>{this.state.showDetails ? tr("errors.hideStack") : tr("errors.showStack")}</span>
              </button>
              <button
                type="button"
                className="pill-btn danger ml-auto"
                onClick={() => void closeCurrentWindow()}
              >
                <X size={12} />
                <span>{isDetached ? tr("errors.closeDetached") : tr("errors.exit")}</span>
              </button>
            </div>

            {this.state.showDetails && (report.stack || report.componentStack) && (
              <pre className="crash-stack">
                {[report.stack, report.componentStack].filter(Boolean).join("\n\n")}
              </pre>
            )}
          </section>
        </main>
      </div>
    );
  }
}

interface PaneProps {
  name: string;
  domain?: "daw" | "agent";
  children: React.ReactNode;
}

interface PaneState {
  error: unknown;
  componentStack?: string;
  copied: boolean;
  showDetails: boolean;
}

export class PaneErrorBoundary extends React.Component<PaneProps, PaneState> {
  state: PaneState = {
    error: null,
    componentStack: undefined,
    copied: false,
    showDetails: false,
  };

  static getDerivedStateFromError(error: unknown): Partial<PaneState> {
    return { error };
  }

  componentDidCatch(error: unknown, info: React.ErrorInfo): void {
    console.error(`humhum PaneErrorBoundary(${this.props.name}) caught error:`, error, info);
    this.setState({ componentStack: info.componentStack ?? undefined });
  }

  private retry = () => {
    this.setState({ error: null, componentStack: undefined, showDetails: false });
  };

  private copyReport = async () => {
    const report = describeUiError(this.state.error, this.state.componentStack);
    try {
      await navigator.clipboard.writeText(buildDiagnosticsText(this.props.name, report));
      this.setState({ copied: true });
      setTimeout(() => this.setState({ copied: false }), 2000);
    } catch {
      // ignore clipboard errors
    }
  };

  render() {
    if (!this.state.error) {
      return this.props.children;
    }

    const report = describeUiError(this.state.error, this.state.componentStack);

    return (
      <div className="pane-crash-card" data-domain={this.props.domain ?? "daw"} role="alert">
        <div className="crash-header">
          <div className="crash-badge">
            <AlertTriangle size={15} />
          </div>
          <div className="crash-title-group">
            <div className="crash-title">
              {this.props.name} · {report.title}
            </div>
            <div className="crash-summary">{report.summary}</div>
          </div>
        </div>

        <div className="crash-raw-box">
          <code className="crash-raw-code">{report.rawMessage}</code>
        </div>

        <div className="crash-actions">
          <button type="button" className="pill-btn compact active" onClick={this.retry}>
            <RotateCcw size={12} />
            <span>{tr("errors.retryPanel")}</span>
          </button>
          <button type="button" className="pill-btn compact" onClick={() => void this.copyReport()}>
            <Copy size={11} />
            <span>{this.state.copied ? tr("common.copied") : tr("errors.copy")}</span>
          </button>
          {(report.stack || report.componentStack) && (
            <button
              type="button"
              className="pill-btn compact ghost"
              onClick={() => this.setState((s) => ({ showDetails: !s.showDetails }))}
            >
              <span>{this.state.showDetails ? tr("errors.hideDetails") : tr("common.details")}</span>
            </button>
          )}
        </div>

        {this.state.showDetails && (report.stack || report.componentStack) && (
          <pre className="crash-stack compact">
            {[report.stack, report.componentStack].filter(Boolean).join("\n\n")}
          </pre>
        )}
      </div>
    );
  }
}
