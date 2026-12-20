import { item, openMenu } from "./menuActions";
import { ProjectNotice } from "./ProjectNotice";
import { tr } from "../../i18n/index.ts";
import {useMonitorSync} from "../../store/studioLink";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AlertTriangle, ArrowDownToLine, Copy, Minus, Pin, RotateCcw, Settings, Square, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { useShallow } from "zustand/react/shallow";
import { isTauriRuntime } from "../../services/bridge";
import {
  emitDetachedWindowError,
  emitDetachedWindowReady,
  emitDockBack,
  onPreferencesTab,
  openPreferencesWindow,
  type RgbTuple,
} from "../../services/windows";
import { useProjectStore, type BottomTab } from "../../store/projectStore";
import { useAgentStore } from "../Agent/agentStore";
import { useAppearance } from "./Appearance";
import { ShortcutHost } from "../../shortcuts/ShortcutHost";
import { creationCommands, panelActions } from "../../shortcuts/commands";
import { dockMeta, DockPanel } from "./DockRegistry";
import { formatRuntimeErrorMessage, PaneErrorBoundary } from "./ErrorBoundary";
import { ProjectLoadingDialog } from "./ProjectLoadingDialog";
import { PreferencesContent, type PreferencesTab } from "./StudioDialogs";
import { WindowToolbarTarget } from "./WindowToolbar";

function currentShellBgRgb(): RgbTuple {
  const { r, g, b } = useAppearance.getState().derived.optics.shellRgb;
  const clampByte = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  return [clampByte(r), clampByte(g), clampByte(b)];
}

function DetachedWindowShell({
  kind,
  tab = null,
  title,
  icon,
  onDockBack,
  showProjectLoading = false,
  externalError = null,
  onClearExternalError,
  children,
}: {
  kind: "dock" | "preferences";
  tab?: BottomTab | null;
  title: string;
  icon: ReactNode;
  onDockBack?: () => void;
  showProjectLoading?: boolean;
  externalError?: string | null;
  onClearExternalError?: () => void;
  children: ReactNode;
}) {
  const project = useProjectStore(
    useShallow((s) => ({
      projectId: s.project?.id ?? null,
      projectName: s.project?.name ?? null,
      daemonStatus: s.daemonStatus,
      errorMessage: s.errorMessage,
      saveNotice: s.saveNotice,
      projectLoading: s.projectLoading,
      clearError: s.clearError,
      clearSaveNotice: s.clearSaveNotice,
    }))
  );
  const [pinned, setPinned] = useState(false);
  const [toolbar, setToolbar] = useState<HTMLDivElement | null>(null);
  const [maximized, setMaximized] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);

  useEffect(() => {
    const onError = (event: ErrorEvent) => {
      event.preventDefault();
      const message = formatRuntimeErrorMessage(event.error ?? event.message);
      setLocalError(message);
      void emitDetachedWindowError({ kind, tab, message, fatal: false });
    };
    const onRejection = (event: PromiseRejectionEvent) => {
      event.preventDefault();
      const message = formatRuntimeErrorMessage(event.reason);
      setLocalError(message);
      void emitDetachedWindowError({ kind, tab, message, fatal: false });
    };
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onRejection);
    return () => {
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onRejection);
    };
  }, [kind, tab]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const win = getCurrentWindow();
    let mounted = true;
    void win.isAlwaysOnTop().then((val) => {
      if (mounted) setPinned(val);
    }).catch(() => {});
    void win.isMaximized().then((val) => {
      if (mounted) setMaximized(val);
    }).catch(() => {});
    const unlistenPromise = win.onResized(() => {
      void win.isMaximized().then((val) => {
        if (mounted) setMaximized(val);
      }).catch(() => {});
    });
    return () => {
      mounted = false;
      void unlistenPromise.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);

  useEffect(() => {
    const notice = project.saveNotice;
    if (!notice || project.errorMessage) return;
    const timer = window.setTimeout(() => {
      const current = useProjectStore.getState();
      if (current.saveNotice === notice) current.clearSaveNotice();
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [project.saveNotice, project.errorMessage]);

  const togglePin = async () => {
    if (!isTauriRuntime()) return;
    const next = !pinned;
    try {
      await getCurrentWindow().setAlwaysOnTop(next);
      setPinned(next);
    } catch {
      // ignore unsupported window state error
    }
  };

  const toggleMaximize = async () => {
    if (!isTauriRuntime()) return;
    const win = getCurrentWindow();
    try {
      await win.toggleMaximize();
      setMaximized(await win.isMaximized());
    } catch {
      // ignore
    }
  };

  const startupLoading =
    project.daemonStatus.starting ||
    (isTauriRuntime() && !project.projectId && !project.errorMessage && !project.daemonStatus.error);
  const loadingProject = Boolean(showProjectLoading && (startupLoading || project.projectLoading));
  const activeLocalError = localError || externalError;
  const dismissLocalError = () => {
    setLocalError(null);
    onClearExternalError?.();
  };

  return (
    <div className="studio-shell detached-shell" data-domain="daw" data-window={tab ?? kind}>
      <div className="ambient-corner-layer" aria-hidden="true" />

      <header className="studio-titlebar detached-titlebar" data-tauri-drag-region="deep"
        onContextMenu={event => openMenu(event, [
          [
            onDockBack && item(ArrowDownToLine, tr("shell.dockBack"), onDockBack),
            isTauriRuntime() && item(Pin, tr(pinned ? "dock.unpin" : "dock.pin"), togglePin, { checked: pinned }),
          ],
          isTauriRuntime() ? [
            item(Minus, tr("shell.minimize"), () => getCurrentWindow().minimize()),
            item(maximized ? Copy : Square, tr(maximized ? "dock.restore" : "dock.maximize"), toggleMaximize),
            item(X, tr("shell.closeWindow"), () => getCurrentWindow().close()),
          ] : [],
        ])}>
        <div className="tb-left" inert={loadingProject}>
          <div className="brand-trigger static-brand">
            <span className="brand-icon-wrap">{icon}</span>
            <span className="project-crumb">{title}</span>
          </div>
          {project.projectName && (
            <span className="badge ui-truncate detached-project-badge" title={project.projectName}>
              {project.projectName}
            </span>
          )}
          <span
            className={`badge detached-engine ${project.daemonStatus.connected ? "badge-accent" : "badge-danger"}`}
            title={
              startupLoading
                ? tr("dock.starting")
                : project.daemonStatus.connected
                  ? tr("dock.ready")
                  : project.daemonStatus.error || tr("dock.offline")
            }
          >
            <span className={`engine-dot ${project.daemonStatus.connected ? "ready" : ""}`} />
            <span>
              {startupLoading ? tr("dock.launching") : project.daemonStatus.connected ? tr("shell.ready") : tr("shell.offline")}
            </span>
          </span>
        </div>

        <div className="window-toolbar-target" ref={setToolbar} inert={loadingProject} data-tauri-drag-region="false" />
        <div className="tb-right">
          {onDockBack && (
            <button
              type="button"
              className="pill-btn compact detached-dock-back"
              aria-label={tr("shell.dockBack")}
              title={tr("dock.dockBack")}
              onClick={onDockBack}
            >
              <ArrowDownToLine size={12} />
              <span>{tr("shell.dockBack")}</span>
            </button>
          )}
          {isTauriRuntime() && (
            <>
              <button
                type="button"
                className={`icon-btn compact ${pinned ? "active" : ""}`}
                aria-pressed={pinned}
                title={pinned ? tr("dock.unpin") : tr("dock.pin")}
                onClick={() => void togglePin()}
              >
                <Pin size={13} />
              </button>
              <div className="win-controls" aria-label={tr("shell.windowControls")}>
                <button
                  type="button"
                  className="win-ctrl-btn"
                  title={tr("shell.minimize")}
                  onClick={() => void getCurrentWindow().minimize().catch(() => {})}
                >
                  <Minus size={14} />
                </button>
                <button
                  type="button"
                  className="win-ctrl-btn"
                  title={maximized ? tr("dock.restore") : tr("dock.maximize")}
                  onClick={() => void toggleMaximize()}
                >
                  {maximized ? <Copy size={12} /> : <Square size={12} />}
                </button>
                <button
                  type="button"
                  className="win-ctrl-btn close"
                  title={tr("shell.closeWindow")}
                  onClick={() => void getCurrentWindow().close().catch(() => getCurrentWindow().destroy().catch(() => {}))}
                >
                  <X size={14} />
                </button>
              </div>
            </>
          )}
        </div>
      </header>

      {(activeLocalError || project.errorMessage || project.saveNotice) && (
        <div className="toast-container" inert={loadingProject}>
          {activeLocalError && (
            <div className="toast glass-surface" data-error="true" role="alert">
              <AlertTriangle size={13} className="ui-text-danger" />
              <span>{tr("dock.error", { detail: activeLocalError })}</span>
              <button
                type="button"
                className="pill-btn compact"
                title={tr("dock.reloadWindow")}
                onClick={() => window.location.reload()}
              >
                <RotateCcw size={11} />
                <span>{tr("common.reload")}</span>
              </button>
              {onDockBack && (
                <button
                  type="button"
                  className="pill-btn compact"
                  title={tr("shell.dockBack")}
                  onClick={onDockBack}
                >
                  <ArrowDownToLine size={11} />
                  <span>{tr("dock.dock")}</span>
                </button>
              )}
              <button
                type="button"
                className="icon-btn xs"
                title={tr("shell.dismiss")}
                onClick={dismissLocalError}
              >
                <X size={12} />
              </button>
            </div>
          )}
          {(project.errorMessage || project.saveNotice) && (
            <ProjectNotice error={project.errorMessage} notice={project.saveNotice}
              dismiss={project.errorMessage ? project.clearError : project.clearSaveNotice} />
          )}
        </div>
      )}

      <main className="detached-window-stage" inert={loadingProject}>
        <WindowToolbarTarget.Provider value={toolbar}>
          {children}
        </WindowToolbarTarget.Provider>
      </main>

      {showProjectLoading &&
        (startupLoading ? (
          <ProjectLoadingDialog startup={project.daemonStatus} />
        ) : (
          project.projectLoading && <ProjectLoadingDialog {...project.projectLoading} />
        ))}
    </div>
  );
}

export function DetachedDockWindow({ tab }: { tab: BottomTab }) {
  useMonitorSync();
  const meta = dockMeta[tab];
  const [initError, setInitError] = useState<string | null>(null);
  const initialize = useProjectStore(s => s.initialize);

  useEffect(() => {
    void emitDetachedWindowReady("dock", tab);
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void initialize()
      .then((fn) => {
        if (disposed) fn();
        else cleanup = fn;
      })
      .catch((err: unknown) => {
        if (!disposed) {
          const message = formatRuntimeErrorMessage(err);
          setInitError(message);
          void emitDetachedWindowError({ kind: "dock", tab, message, fatal: false });
        }
      });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [initialize, tab]);


  return (
    <DetachedWindowShell
      kind="dock"
      tab={tab}
      title={meta.label}
      icon={meta.icon}
      showProjectLoading
      externalError={initError}
      onClearExternalError={() => setInitError(null)}
      onDockBack={() => void emitDockBack(tab)}
    >
      <ShortcutHost
        main={tab === "creation" ? () => panelActions(creationCommands, useProjectStore.getState().setCreationTool) : undefined}
        preferences={next => openPreferencesWindow(next, currentShellBgRgb())
          .catch((err: unknown) => setInitError(formatRuntimeErrorMessage(err)))} />
      <PaneErrorBoundary name={meta.label} domain="daw">
        <DockPanel tab={tab} detached />
      </PaneErrorBoundary>
    </DetachedWindowShell>
  );
}

export function DetachedPreferencesWindow({ initialTab }: { initialTab: PreferencesTab }) {
  const initializeProject = useProjectStore((s) => s.initialize);
  const initializeAgentSettings = useAgentStore((s) => s.initializeSettingsOnly);
  const [tab, setTab] = useState<PreferencesTab>(initialTab);
  const [initError, setInitError] = useState<string | null>(null);

  useEffect(() => {
    void emitDetachedWindowReady("preferences", initialTab);
    let disposed = false;
    const cleanups: (() => void)[] = [];
    for (const init of [initializeProject, initializeAgentSettings]) {
      void init()
        .then((fn) => {
          if (disposed) fn();
          else cleanups.push(fn);
        })
        .catch((err: unknown) => {
          if (!disposed) {
            const message = formatRuntimeErrorMessage(err);
            setInitError(message);
            void emitDetachedWindowError({ kind: "preferences", tab: initialTab, message, fatal: false });
          }
        });
    }
    void onPreferencesTab((next) => {
      if (!disposed) setTab(next);
    })
      .then((fn) => {
        if (disposed) fn();
        else cleanups.push(fn);
      })
      .catch((err: unknown) => {
        if (!disposed) setInitError(formatRuntimeErrorMessage(err));
      });
    return () => {
      disposed = true;
      cleanups.forEach((fn) => fn());
    };
  }, [initializeProject, initializeAgentSettings, initialTab]);

  return (
    <DetachedWindowShell
      kind="preferences"
      tab={null}
      title={tr("common.preferences")}
      icon={<Settings size={15} />}
      externalError={initError}
      onClearExternalError={() => setInitError(null)}
    >
      <PaneErrorBoundary name={tr("common.preferences")} domain="daw">
        <PreferencesContent initialTab={tab} />
      </PaneErrorBoundary>
    </DetachedWindowShell>
  );
}
