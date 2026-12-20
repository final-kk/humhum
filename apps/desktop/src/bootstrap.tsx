import { NoteToolsHost } from "./components/Studio/NoteTools";
import { DialogHost } from "./components/Studio/DialogSurface";
import { ContextMenuHost } from "./components/Studio/ContextMenu";
import { confirmUnsavedChanges, dialogs, showBlockingError } from "./services/dialogs";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useAppearance } from "./components/Studio/Appearance";
import { flushUiSettings } from "./services/uiSettings";
import { useAgentStore } from "./components/Agent/agentStore";
import { useProjectStore, flushProjectView, flushProjectSaves, prepareProjectSwitch, registerAgentFlush } from "./store/projectStore";
import React from "react";
import { tr, useLocale } from "./i18n/index.ts";
import App from "./App";
import { DetachedDockWindow, DetachedPreferencesWindow } from "./components/Studio/DetachedWindowShell";
import { dockMeta, isBottomTab } from "./components/Studio/DockRegistry";
import { RootErrorBoundary, type WindowErrorContext } from "./components/Studio/ErrorBoundary";
import { isPreferencesTab } from "./components/Studio/StudioDialogs";

registerAgentFlush(() => useAgentStore.getState().flushForSwitch());
const params = new URLSearchParams(window.location.search);
const windowKind = params.get("window");
const tabParam = params.get("tab");

const windowContext: WindowErrorContext =
  windowKind === "dock" && isBottomTab(tabParam)
    ? { kind: "dock", tab: tabParam, get label() { return dockMeta[this.tab].label; } }
    : windowKind === "preferences" || windowKind === "dock"
      ? { kind: "preferences" }
      : { kind: "main" };

function InvalidDetachedRoute({ tab }: { tab: string | null }): React.ReactElement {
  throw new Error(tr("errors.invalidPanel", { tab: tab ?? "(empty)" }));
}

function RootView() {
  if (windowKind === "dock") {
    if (isBottomTab(tabParam)) {
      return <DetachedDockWindow tab={tabParam} />;
    }
    return <InvalidDetachedRoute tab={tabParam} />;
  }
  if (windowKind === "preferences") {
    return (
      <DetachedPreferencesWindow
        initialTab={isPreferencesTab(tabParam) ? tabParam : "appearance"}
      />
    );
  }
  return <App />;
}

export function Desktop() {
  const locale = useLocale();
  React.useEffect(() => {
    const title = windowContext.kind === "main" ? tr("common.studioTitle")
      : (windowContext.kind === "dock" ? windowContext.label : tr("common.preferences")) + " — humhum";
    document.title = title;
    if (isTauri()) void getCurrentWindow().setTitle(title).catch(error =>
      dialogs.notifyError(() => tr("errors.windowTitle") + " · " + String(error)));
  }, [locale]);
  return (
    <>
      <RootErrorBoundary windowContext={windowContext}>
        <RootView />
        <NoteToolsHost detached={windowContext.kind !== "main"} />
      </RootErrorBoundary>
      <DialogHost />
      <ContextMenuHost />
    </>
  );
}

if (isTauri()) {
  const current = getCurrentWindow();
  if (windowContext.kind === "main") {
    void invoke<string | null>("take_startup_warning").then(warning => {
      if (warning) dialogs.notifyError(() => tr("errors.cacheCleanup") + " · " + warning);
    }).catch(error => dialogs.notifyError(() => tr("errors.startupNotice") + String(error)));
  }
  window.addEventListener("pagehide", dialogs.cancelAll);
  let closing = false;
  void current.onCloseRequested(async (event) => {
    event.preventDefault();
    const pending = dialogs.current();
    if (pending) {
      dialogs.answer(pending.id, false);
      return;
    }
    const form = document.querySelector<HTMLDialogElement>(".hh-dialog[open]");
    if (form) {
      form.requestClose();
      return;
    }
    if (closing) return;
    closing = true;
    try {
      if (windowContext.kind === "main") await flushProjectSaves();
      const project = useProjectStore.getState();
      if (windowContext.kind === "main" && project.isDirty &&
          !await confirmUnsavedChanges("quit", project.activeProject?.name)) return;
      if (project.activeProject?.instance_id !== useProjectStore.getState().activeProject?.instance_id) return;
      useAppearance.getState().commit();
      await flushUiSettings();
      if (windowContext.kind === "main") {
        await prepareProjectSwitch();
      } else await flushProjectView();
      await current.destroy();
    } catch (error) {
      await showBlockingError(() => ({ title: tr("errors.closeWindow"), message: tr("errors.closeFailed"), detail: String(error) }));
    }
    finally { closing = false; }
  });
  window.addEventListener("humhum-config-error", (event) => {
    const detail = (event as CustomEvent<string>).detail;
    dialogs.notifyError(() => tr("errors.savePreferences") + " " + detail);
  });
}
