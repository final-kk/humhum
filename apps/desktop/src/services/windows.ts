import { invoke } from "@tauri-apps/api/core";
import { emit, emitTo, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { AppearancePrefs } from "../design/seeds";
import type { BottomTab } from "../store/projectStore";
import { isTauriRuntime } from "./bridge";
import type { PreferencesTab } from "../components/Studio/StudioDialogs";

export type RgbTuple = [number, number, number];

export interface DetachedWindowReadyPayload {
  kind: "dock" | "preferences";
  tab: string | null;
  label: string;
}

export interface DetachedWindowErrorPayload {
  kind: "dock" | "preferences";
  tab: string | null;
  label: string;
  message: string;
  fatal?: boolean;
}

function currentWindowLabel(): string {
  if (!isTauriRuntime()) return "web";
  try {
    return getCurrentWindow().label;
  } catch {
    return "web";
  }
}

export async function openDockWindow(
  tab: BottomTab,
  title: string,
  bgRgb?: RgbTuple
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("open_dock_window", { tab, title, bgRgb: bgRgb ?? null });
}

export async function focusDockWindow(tab: BottomTab): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("focus_dock_window", { tab });
}

export async function closeDockWindow(tab: BottomTab): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("close_dock_window", { tab });
}

export async function listDockWindows(): Promise<BottomTab[]> {
  if (!isTauriRuntime()) return [];
  return invoke<BottomTab[]>("list_dock_windows");
}

export async function openPreferencesWindow(
  tab?: PreferencesTab,
  bgRgb?: RgbTuple
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("open_preferences_window", { tab: tab ?? null, bgRgb: bgRgb ?? null });
}

export async function emitDockBack(tab: BottomTab): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await emitTo("main", "humhum://dock-window-dockback", { tab });
  } catch {
    // ignore IPC errors so the detached window can still close cleanly
  }
  const win = getCurrentWindow();
  try {
    await win.close();
  } catch {
    await win.destroy().catch(() => {});
  }
}

export async function emitDetachedWindowReady(
  kind: "dock" | "preferences",
  tab: string | null = null
): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await emitTo("main", "humhum://detached-window-ready", {
      kind,
      tab,
      label: currentWindowLabel(),
    } satisfies DetachedWindowReadyPayload);
  } catch {
    // never fail window startup on handshake emit error
  }
}

export function onDetachedWindowReady(
  cb: (payload: DetachedWindowReadyPayload) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  return listen<DetachedWindowReadyPayload>("humhum://detached-window-ready", (e) => {
    cb(e.payload);
  });
}

export async function emitDetachedWindowError(
  payload: Omit<DetachedWindowErrorPayload, "label">
): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await emitTo("main", "humhum://detached-window-error", {
      ...payload,
      label: currentWindowLabel(),
    } satisfies DetachedWindowErrorPayload);
  } catch {
    // never let error reporting itself throw
  }
}

export function onDetachedWindowError(
  cb: (payload: DetachedWindowErrorPayload) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  return listen<DetachedWindowErrorPayload>("humhum://detached-window-error", (e) => {
    cb(e.payload);
  });
}

export function onDockWindowClosed(cb: (tab: BottomTab) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  return listen<{ tab: BottomTab }>("humhum://dock-window-closed", (e) => {
    cb(e.payload.tab);
  });
}

export function onDockWindowDockBack(cb: (tab: BottomTab) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  return listen<{ tab: BottomTab }>("humhum://dock-window-dockback", (e) => {
    cb(e.payload.tab);
  });
}

export function onPreferencesWindowClosed(cb: () => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  return listen("humhum://preferences-window-closed", () => {
    cb();
  });
}

export function onPreferencesTab(cb: (tab: PreferencesTab) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  return listen<PreferencesTab>("humhum://preferences-tab", (e) => {
    cb(e.payload);
  });
}

export function emitSelectionSync(trackId: string | null, clipId: string | null): void {
  if (!isTauriRuntime()) return;
  void emit("humhum://ui-selection", {
    source: currentWindowLabel(),
    trackId,
    clipId,
  }).catch(() => {});
}

export function onSelectionSync(
  cb: (payload: { trackId: string | null; clipId: string | null }) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  const self = currentWindowLabel();
  return listen<{ source: string; trackId: string | null; clipId: string | null }>(
    "humhum://ui-selection",
    (e) => {
      if (e.payload.source === self) return;
      cb({ trackId: e.payload.trackId, clipId: e.payload.clipId });
    }
  );
}

export function emitAppearanceSync(prefs: AppearancePrefs): void {
  if (!isTauriRuntime()) return;
  void emit("humhum://appearance-updated", {
    source: currentWindowLabel(),
    prefs,
  }).catch(() => {});
}

export function onAppearanceSync(cb: (prefs: AppearancePrefs) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return Promise.resolve(() => {});
  const self = currentWindowLabel();
  return listen<{ source: string; prefs: AppearancePrefs }>(
    "humhum://appearance-updated",
    (e) => {
      if (e.payload.source === self) return;
      cb(e.payload.prefs);
    }
  );
}
