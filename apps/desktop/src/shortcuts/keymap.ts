import catalogue from "../../../../resources/shortcuts.json" with { type: "json" };
import { tr, type Locale, type MessageKey } from "../i18n/index.ts";
import type {
  AppPreferences,
  ShortcutMacro,
  ShortcutPlatform,
  ShortcutPreset,
  ShortcutProfile,
} from "../types/schema.ts";

export type CommandId = keyof typeof catalogue.commands;
export type ActionId = CommandId | `macro.${string}`;
export type Panel = "arrangement" | "piano" | "mixer";
export type Scope = Panel | "app" | "project" | "editor" | "track" | "selection";
export type CommandGroup = CommandId extends `${infer G}.${string}` ? G : never;
export interface Definition {
  title: string;
  scope: Scope;
  aliases: string;
  keys?: Record<string, string>;
  macro?: boolean;
  risk?: "edit" | "listen" | "confirm";
  repeat?: "step" | "gesture";
}
export interface Binding {
  id: ActionId;
  definition: Definition;
  group: CommandGroup;
  keys: string[];
  origin: "custom" | "preset" | "shared" | "unbound";
  macro?: ShortcutMacro;
}
export type Keymap = Map<ActionId, Binding>;
export const definitions = catalogue.commands as Record<CommandId, Definition>;
export const commandIds = Object.keys(definitions) as CommandId[];
export const presetLabels = {
  humhum: "shortcuts.humhum",
  cubase: "shortcuts.cubase",
  ableton_live: "shortcuts.ableton",
  fl_studio: "shortcuts.fl",
  logic_pro: "shortcuts.logic",
} as const;
export const presets = Object.keys(presetLabels) as ShortcutPreset[];
export const platform: ShortcutPlatform =
  typeof navigator !== "undefined" && /Mac/i.test(navigator.platform) ? "macos" : "windows";
export function emptyProfile(preset: ShortcutPreset, system = platform): ShortcutProfile {
  return { preset, platform: system, bindings: {}, macros: [] };
}
export function activeProfile(
  prefs?: Pick<AppPreferences, "shortcut_preset" | "shortcut_profiles">,
  system = platform
) {
  const preset = prefs?.shortcut_preset ?? "humhum";
  return (
    prefs?.shortcut_profiles?.find((p) => p.platform === system && p.preset === preset) ??
    emptyProfile(preset, system)
  );
}

const macroTitle: MessageKey = "shortcuts.macro";
export function buildKeymap(profile: ShortcutProfile): Keymap {
  const bindings: Keymap = new Map();
  const { preset, platform, macros } = profile;
  const mac = platform === "macos";
  for (const id of commandIds) {
    const definition = definitions[id];
    const group = id.split(".")[0] as CommandGroup;
    const table = definition.keys;
    const native = (mac ? table?.[`mac_${preset}`] : undefined) ?? table?.[preset];
    const common = (mac ? table?.mac : undefined) ?? table?.default ?? "";
    const custom = profile.bindings[id];
    const keys =
      custom ??
      (native ?? common)
        .replaceAll("Mod+", mac ? "Cmd+" : "Ctrl+")
        .split(";")
        .filter(Boolean);
    bindings.set(id, {
      id,
      definition,
      group,
      keys,
      origin: custom ? "custom" : !keys.length ? "unbound" : native !== undefined ? "preset" : "shared",
    });
  }
  for (const macro of macros) {
    const id = macro.id as ActionId;
    bindings.set(id, {
      id,
      macro,
      keys: profile.bindings[id] ?? [],
      origin: "custom",
      group: "piano",
      definition: { title: macroTitle, scope: "piano", aliases: "macro", risk: "edit" },
    });
  }
  return bindings;
}

// Match the same set of possible focus owners as the host-side import check.
const panels: Record<Scope, number> = {
  arrangement: 1,
  piano: 2,
  mixer: 4,
  editor: 3,
  selection: 7,
  track: 5,
  project: 7,
  app: 7,
};
export function inScope(scope: Scope, panel?: Panel) {
  return scope === "app" || scope === "project" || !!(panel && panels[scope] & panels[panel]);
}
export function commandTitle(binding: Binding, locale?: Locale) {
  return binding.macro?.name ?? tr(binding.definition.title as MessageKey, undefined, locale);
}
export function groupTitle(group: CommandGroup, locale?: Locale) {
  return tr(`shortcuts.group_${group}`, undefined, locale);
}
export function scopeTitle(scope: Scope) {
  return tr(`shortcuts.scope_${scope}`);
}

const labels: Record<string, string> = {
  ArrowLeft: "←",
  ArrowRight: "→",
  ArrowUp: "↑",
  ArrowDown: "↓",
  Escape: "Esc",
  PageUp: "PgUp",
  PageDown: "PgDn",
  Minus: "-",
  Equal: "=",
  Semicolon: ";",
  Comma: ",",
  Period: ".",
  BracketLeft: "[",
  BracketRight: "]",
  Slash: "/",
  Backslash: "\\",
  Backquote: "`",
  Quote: "'",
  NumDivide: "Num /",
  NumMultiply: "Num *",
  NumAdd: "Num +",
  NumSubtract: "Num -",
  NumDecimal: "Num .",
  NumEnter: "Num Enter",
};
const macLabels: Record<string, string> = {
  Cmd: "⌘",
  Ctrl: "⌃",
  Alt: "⌥",
  Shift: "⇧",
  Enter: "Return",
  Delete: "⌦",
  Backspace: "⌫",
};
export function keyLabel(key: string, system = platform) {
  const mac = system === "macos";
  return key
    .split(",")
    .map((stroke) => {
      const tokens = stroke.split("+");
      if (mac && tokens.includes("Cmd") && tokens.includes("Shift")) {
        // Apple's menus put Shift before Command, independent of storage order.
        const i = tokens.indexOf("Cmd"),
          j = tokens.indexOf("Shift");
        [tokens[i], tokens[j]] = [tokens[j], tokens[i]];
      }
      return tokens
        .map((token) => (mac ? macLabels[token] : undefined) ?? labels[token] ?? token)
        .join(mac ? "" : "+");
    })
    .join(" → ");
}
export const primary = platform === "macos" ? "Cmd" : "Ctrl";
export const optionKey = keyLabel("Alt");

// Text fields keep the webview's editing keys even when the project binding is removed.
const textKeys = { undo: "Z", redo: "Y", cut: "X", copy: "C", paste: "V", selectAll: "A" };
export type TextEdit = keyof typeof textKeys;
export function textEditHint(edit: TextEdit, system = platform) {
  const mac = system === "macos";
  const key = mac && edit === "redo" ? "Shift+Z" : textKeys[edit];
  return keyLabel((mac ? "Cmd+" : "Ctrl+") + key, system);
}

export function hint(map: Keymap, id: ActionId, system = platform) {
  return (
    map
      .get(id)
      ?.keys.map((k) => keyLabel(k, system))
      .join(" / ") ?? ""
  );
}

type KeyEvent = Pick<KeyboardEvent, "key" | "code" | "shiftKey" | "ctrlKey" | "metaKey" | "altKey"> &
  Partial<Pick<KeyboardEvent, "isComposing" | "keyCode" | "getModifierState">>;
const simple = /^(?:[A-Z0-9]|F(?:[1-9]|1\d|2[0-4])|Num\d)$/;
const isKey = (key: string) => simple.test(key) || catalogue.keys.includes(key);
const modifiers = ["Ctrl", "Alt", "Cmd", "Shift"];
export function eventStroke(e: KeyEvent, system = platform): string | undefined {
  if (
    e.isComposing ||
    e.keyCode === 229 ||
    e.key === "Process" ||
    e.key === "Dead" ||
    (system === "windows" && (e.metaKey || e.getModifierState?.("AltGraph")))
  )
    return;
  let key = e.key === " " ? "Space" : e.key;
  if (e.code.startsWith("Numpad")) {
    key = e.code.replace("Numpad", "Num");
  } else if (/^[a-zA-Z0-9]$/.test(key)) {
    key = key.toUpperCase();
  } else if (key.length === 1) {
    // Option can produce a symbol instead of the letter printed on the key.
    key = e.code.replace(/^(?:Digit|Key)/, "");
  }
  if (!isKey(key)) return;
  return (
    (e.ctrlKey ? "Ctrl+" : "") +
    (e.altKey ? "Alt+" : "") +
    (e.metaKey ? "Cmd+" : "") +
    (e.shiftKey ? "Shift+" : "") +
    key
  );
}
function keyProblem(key: string, system: ShortcutPlatform) {
  const strokes = key.split(",");
  if (key.length > 80 || strokes.length > 2 || strokes[1] === "Escape")
    return tr("shortcuts.invalid", { name: key });
  for (const stroke of strokes) {
    const parts = stroke.split("+");
    const token = parts.pop()!;
    if (
      !isKey(token) ||
      (system === "windows" && parts.includes("Cmd")) ||
      modifiers.filter((m) => parts.includes(m)).join("+") !== parts.join("+") ||
      parts.some((p) => !p)
    )
      return tr("shortcuts.invalid", { name: key });
    if (catalogue.reserved[system].includes(stroke))
      return tr("shortcuts.reserved", { key: keyLabel(stroke, system) });
  }
}

export interface KeyProblem {
  id: ActionId;
  message: string;
  other?: ActionId;
}
export function conflicts(profile: ShortcutProfile, map = buildKeymap(profile)) {
  const problems: KeyProblem[] = [];
  const seen = new Map<string, { binding: Binding; key: string }[]>();
  for (const binding of map.values()) {
    const { id, keys, definition } = binding;
    for (const key of keys) {
      const issue = keyProblem(key, profile.platform);
      if (issue) problems.push({ id, message: issue });
      const prefix = key.split(",")[0];
      const group = seen.get(prefix) ?? [];
      for (const { binding: old, key: prev } of group) {
        if (!(panels[old.definition.scope] & panels[definition.scope])) continue;
        if (prev !== key && prev !== prefix && key !== prefix) continue;
        for (const [one, other] of [
          [binding, old],
          [old, binding],
        ]) {
          problems.push({
            id: one.id,
            other: other.id,
            message: tr("shortcuts.conflict", {
              key: keyLabel(prev === key ? key : prefix, profile.platform),
              other: commandTitle(other),
            }),
          });
          if (binding === old) break;
        }
      }
      group.push({ binding, key });
      seen.set(prefix, group);
    }
  }
  return problems;
}

function record(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}
export function parseProfile(value: unknown): ShortcutProfile {
  const invalid = () => new Error(tr("shortcuts.invalidProfile"));
  if (
    !record(value) ||
    Object.keys(value).some((k) => !["preset", "platform", "bindings", "macros"].includes(k)) ||
    !presets.includes(value.preset as ShortcutPreset) ||
    (value.platform !== "windows" && value.platform !== "macos") ||
    !record(value.bindings) ||
    !Array.isArray(value.macros) ||
    value.macros.length > 32
  )
    throw invalid();
  const ids = new Set<string>(commandIds);
  for (const m of value.macros) {
    if (
      !record(m) ||
      Object.keys(m).some((k) => !["id", "name", "commands"].includes(k)) ||
      typeof m.id !== "string" ||
      !/^macro\.[a-zA-Z0-9-]{1,64}$/.test(m.id) ||
      ids.has(m.id) ||
      typeof m.name !== "string" ||
      !m.name.trim() ||
      [...m.name].length > 64 ||
      /\p{Cc}/u.test(m.name) ||
      !Array.isArray(m.commands) ||
      !m.commands.length ||
      m.commands.length > 16 ||
      !m.commands.every(
        (id) => typeof id === "string" && Object.hasOwn(definitions, id) && definitions[id as CommandId].macro
      )
    )
      throw invalid();
    ids.add(m.id);
  }
  for (const [id, keys] of Object.entries(value.bindings)) {
    if (!ids.has(id) || !Array.isArray(keys) || keys.length > 4 || !keys.every((k) => typeof k === "string"))
      throw new Error(tr("shortcuts.invalid", { name: id }));
  }
  const profile = value as unknown as ShortcutProfile;
  const errors = conflicts(profile);
  if (errors.length) throw new Error(errors.map((p) => p.message).join(" · "));
  return profile;
}

function compact(raw: string) {
  return raw
    .toLowerCase()
    .replaceAll("command+", "cmd+")
    .replaceAll("option+", "alt+")
    .replaceAll("control+", "ctrl+")
    .replace(/\s/g, "")
    .replaceAll("shift+cmd+", "cmd+shift+")
    .replaceAll("cmd+alt+", "alt+cmd+");
}
export function searchText(binding: Binding, system = platform) {
  const { id, keys, definition, group } = binding;
  const titles = (["zh-CN", "en"] as const).map(
    (locale) => commandTitle(binding, locale) + " " + groupTitle(group, locale)
  );
  return compact([id, definition.aliases, ...titles, ...keys, ...keys.map((k) => keyLabel(k, system))].join(" "));
}
export function matches(binding: Binding, query: string, system = platform) {
  const index = searchText(binding, system);
  return query
    .trim()
    .split(/\s+/)
    .every((q) => index.includes(compact(q)));
}

export function resolveKey(map: Keymap, panel: Panel | undefined, sequence: string) {
  const candidates: { key: string; binding: Binding }[] = [];
  for (const binding of map.values()) {
    if (!inScope(binding.definition.scope, panel)) continue;
    for (const key of binding.keys) {
      if (sequence === key) return { binding };
      if (key.startsWith(sequence + ",")) candidates.push({ key, binding });
    }
  }
  return candidates.length ? { candidates } : undefined;
}
