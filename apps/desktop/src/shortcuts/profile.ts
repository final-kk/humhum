import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "../services/bridge";
import type { AppPreferences, ShortcutPreset, ShortcutProfile } from "../types/schema";
import { emptyProfile, parseProfile, platform } from "./keymap";

export interface ShortcutSettings {
  preset: ShortcutPreset;
  profiles: ShortcutProfile[];
}

export function preferenceKeys(prefs?: AppPreferences): ShortcutSettings {
  return { preset: prefs?.shortcut_preset ?? "humhum", profiles: prefs?.shortcut_profiles ?? [] };
}
export function editingProfile(draft: ShortcutSettings) {
  return (
    draft.profiles.find((p) => p.platform === platform && p.preset === draft.preset) ?? emptyProfile(draft.preset)
  );
}
export function putProfile(draft: ShortcutSettings, profile: ShortcutProfile): ShortcutSettings {
  const profiles = draft.profiles.filter((p) => p.platform !== profile.platform || p.preset !== profile.preset);
  if (profile.macros.length || Object.keys(profile.bindings).length) profiles.push(profile);
  return { preset: profile.preset, profiles };
}
export async function exportProfile(value: ShortcutProfile) {
  const profile = parseProfile(value);
  if (isTauriRuntime()) return invoke<boolean>("export_shortcuts", { profile });
  const url = URL.createObjectURL(new Blob([JSON.stringify(profile, null, 2)], { type: "application/json" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = "humhum.shortcuts.json";
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  return true;
}
