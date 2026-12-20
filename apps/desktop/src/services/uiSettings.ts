import { checkEditNumbers } from "../types/numeric";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppearancePrefs } from "../design/seeds";
import type { PersistedTimelinePrefs } from "../store/timelinePrefsStore";
import type { BottomTab } from "../store/projectStore";
import { tr, type Locale } from "../i18n/index.ts";

interface UiPreferences {
  appearance: AppearancePrefs;
  timeline: PersistedTimelinePrefs;
  tabs: BottomTab[];
  chatWidth: number;
  dockHeight: number;
  collapsed: boolean;
  creationTool: string;
}
export type Snapshot = { revision: number; locale?: Locale } & Partial<UiPreferences>;
type Field = keyof UiPreferences;
type Change = { field: Field; value: UiPreferences[Field] } | { field: "resetLayout" };

let snapshot: Snapshot = { revision: 0 };
const pending = new Map<Change["field"], Change>();
const listeners = new Set<(snapshot: Snapshot) => void>();
let timer: ReturnType<typeof setTimeout> | undefined;
let inflight: Promise<void> | undefined;

export function uiSettings(): Readonly<Snapshot> { return snapshot; }
export function onUiSettings(fn: (snapshot: Snapshot) => void) {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}
function adopt(next: Snapshot) {
  if (next.revision < snapshot.revision) return;
  snapshot = next;
  for (const change of pending.values()) {
    if ("value" in change) Object.assign(snapshot, { [change.field]: change.value });
  }
  for (const notify of listeners) notify(snapshot);
}
export async function initializeUiSettings() {
  if (!isTauri()) return;
  await listen<Snapshot>("humhum://ui", ({ payload }) => adopt(payload));
  adopt(await invoke<Snapshot>("get_ui_settings"));
}

// First launch has no workbench to report a deferred write failure. Only publish
// a selected language after the host commits it, even when other fields are pending.
export async function saveLocale(locale: Locale) {
  if (snapshot.locale === locale) return;
  if (!isTauri()) {
    adopt({ ...snapshot, locale });
    return;
  }
  await flushUiSettings();
  while (snapshot.locale !== locale) {
    const [ok, result] = await invoke<[boolean, Snapshot]>("update_ui_settings", {
      revision: snapshot.revision, changes: [{ field: "locale", value: locale }],
    });
    adopt(result);
    if (ok) return;
  }
}

export function setUiField<K extends Field>(field: K, value: UiPreferences[K]) {
  if (JSON.stringify(snapshot[field]) === JSON.stringify(value)) return;
  snapshot = { ...snapshot, [field]: value };
  if (!isTauri()) return;
  pending.set(field, { field, value });
  clearTimeout(timer);
  timer = setTimeout(() => void flushUiSettings().catch((e) => {
    window.dispatchEvent(new CustomEvent("humhum-config-error", { detail: String(e) }));
  }), 160);
}

async function writePending() {
  while (pending.size) {
    const changes = [...pending.values()];
    const [applied, result] = await invoke<[boolean, Snapshot]>("update_ui_settings", { revision: snapshot.revision, changes: checkEditNumbers(changes) });
    if (applied) for (const change of changes) {
      if (pending.get(change.field) === change) pending.delete(change.field);
    }
    adopt(result);
  }
}
export async function flushUiSettings(): Promise<void> {
  clearTimeout(timer);
  if (!isTauri()) return;
  if (!inflight) inflight = writePending().finally(() => { inflight = undefined; });
  await inflight;
  if (pending.size) await flushUiSettings();
}
export async function resetLayout() {
  pending.set("resetLayout", { field: "resetLayout" });
  await flushUiSettings();
}

export async function replaceUiSettings(next:Snapshot) {
  await flushUiSettings();
  const [ok, result]=await invoke<[boolean, Snapshot]>("update_ui_settings", { revision:snapshot.revision, changes:[{field:"replace",value:checkEditNumbers(next)}] });
  adopt(result);
  if (!ok) throw new Error(tr("common.settingsConflict"));
}
