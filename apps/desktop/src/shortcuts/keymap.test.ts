import assert from "node:assert/strict";
import test from "node:test";
import {
  activeProfile,
  buildKeymap,
  commandTitle,
  conflicts,
  emptyProfile,
  eventStroke,
  hint,
  keyLabel,
  matches,
  parseProfile,
  presets,
  resolveKey,
} from "./keymap.ts";
import type { ShortcutPlatform } from "../types/schema.ts";
const event = (key: string, code: string, extra: Partial<KeyboardEvent> = {}) => ({
  key,
  code,
  ctrlKey: false,
  metaKey: false,
  shiftKey: false,
  altKey: false,
  ...extra,
});

for (const os of ["windows", "macos"] as ShortcutPlatform[]) {
  const mod = os === "macos" ? "Cmd" : "Ctrl";
  test(os + " · all presets, all commands, no ambiguous dispatch", () => {
    for (const preset of presets) {
      const profile = emptyProfile(preset, os);
      const map = buildKeymap(profile);
      assert.deepEqual(conflicts(profile, map), []);
      for (const entry of map.values()) {
        for (const lang of ["en", "zh-CN"] as const)
          assert.notEqual(commandTitle(entry, lang), entry.definition.title);
        for (const key of entry.keys) {
          const scope = entry.definition.scope;
          const panel = scope === "piano" || scope === "mixer" ? scope : "arrangement";
          assert.equal(resolveKey(map, panel, key)?.binding?.id, entry.id, key);
          assert.ok(hint(map, entry.id, os).includes(keyLabel(key, os)));
        }
      }
      const get = (s: string) => resolveKey(map, "piano", s)?.binding?.id;
      assert.equal(
        get(mod + "+D"),
        preset === "fl_studio"
          ? "selection.clear"
          : preset === "logic_pro"
            ? undefined
            : "editor.duplicateSelection"
      );
      assert.equal(
        get("F9"),
        {
          cubase: "tool.previous",
          fl_studio: "workspace.mixer",
          ableton_live: "transport.record",
          logic_pro: undefined,
          humhum: undefined,
        }[preset]
      );
      for (const panel of ["arrangement", "mixer"] as const) {
        assert.equal(resolveKey(map, panel, mod + "+Shift+D")?.binding?.id, "track.duplicateOptions");
        const key = preset === "fl_studio" ? mod + "+B" : preset === "logic_pro" ? mod + "+R" : mod + "+D";
        assert.equal(resolveKey(map, panel, key)?.binding?.id, "editor.duplicateSelection");
      }
      assert.equal(get(mod + "+K"), "workspace.commands");
      assert.equal(get("Delete"), "piano.delete");
      assert.equal(resolveKey(map, "arrangement", "Delete")?.binding?.id, "arrangement.delete");
      assert.equal(
        get(
          preset === "fl_studio"
            ? os === "macos"
              ? "Alt+Cmd+Q"
              : "Ctrl+Q"
            : preset === "ableton_live"
              ? mod + "+U"
              : "Q"
        ),
        "piano.quantize"
      );
      assert.equal(
        get(preset === "fl_studio" ? mod + "+B" : preset === "logic_pro" ? mod + "+R" : mod + "+D"),
        "editor.duplicateSelection"
      );
      assert.ok(map.get("transport.record")!.keys.some((k) => !k.includes("Num")));
    }
  });
  test(os + " · chord conflicts, explicit unbinding and macros", () => {
    const p = emptyProfile("logic_pro", os);
    assert.equal(resolveKey(buildKeymap(p), "piano", "T")?.candidates?.length, 5);
    assert.equal(resolveKey(buildKeymap(p), "arrangement", "T,P")?.binding?.id, "tool.draw");
    p.bindings["editor.copy"] = ["T"];
    assert.ok(conflicts(p).some((e) => e.other === "tool.draw"));
    assert.throws(() => parseProfile(p));
    p.bindings["editor.copy"] = [];
    p.macros.push({ id: "macro.a", name: "A", commands: ["piano.quantize", "piano.up"] });
    p.bindings["macro.a"] = [mod + "+C"];
    assert.equal(resolveKey(buildKeymap(parseProfile(p)), "piano", mod + "+C")?.binding?.id, "macro.a");
    assert.equal(resolveKey(buildKeymap(p), "arrangement", mod + "+C"), undefined);
    p.macros[0].commands.push("file.close");
    assert.throws(() => parseProfile(p));
  });
}
test("macOS has independent Command, Control, Option, Return, delete and keypad paths", () => {
  const key = event("d", "KeyD", { metaKey: true });
  assert.equal(eventStroke(key, "windows"), undefined);
  assert.equal(eventStroke(key, "macos"), "Cmd+D");
  assert.equal(eventStroke(event("m", "KeyM", { ctrlKey: true }), "macos"), "Ctrl+M");
  assert.equal(eventStroke(event("œ", "KeyQ", { altKey: true, metaKey: true }), "macos"), "Alt+Cmd+Q");
  assert.equal(eventStroke(event("Enter", "NumpadEnter"), "macos"), "NumEnter");
  assert.equal(eventStroke(event("*", "NumpadMultiply"), "windows"), "NumMultiply");
  assert.equal(eventStroke(event("1", "Numpad1"), "windows"), "Num1");
  assert.equal(eventStroke(event("d", "KeyD", { ctrlKey: true, isComposing: true })), undefined);
  assert.equal(eventStroke(event("Process", "KeyD", { keyCode: 229 })), undefined);
  assert.equal(
    eventStroke(event("q", "KeyQ", { ctrlKey: true, altKey: true, getModifierState: () => true }), "windows"),
    undefined
  );
  assert.equal(keyLabel("Alt+Cmd+Q", "macos"), "⌥⌘Q");
  assert.equal(keyLabel("Cmd+Shift+Z", "macos"), "⇧⌘Z");
  const p = emptyProfile("humhum", "macos");
  const map = buildKeymap(p);
  assert.equal(resolveKey(map, "arrangement", "Backspace")?.binding?.id, "arrangement.delete");
  assert.equal(resolveKey(map, "arrangement", "Ctrl+D"), undefined);
  assert.equal(resolveKey(map, "piano", "Cmd+Shift+Z")?.binding?.id, "editor.redo");
  assert.equal(resolveKey(map, "piano", "Cmd+Y"), undefined);
});
test("invalid imports rejected, profile overrides scoped per preset and platform", () => {
  const p = emptyProfile("humhum", "macos");
  for (const key of ["Cmd+H", "Cmd+Space", "Cmd+Q", "Shift+Cmd+K", "A,B,C", "K,Escape", "Alt+", "K,A", "K,"]) {
    p.bindings["file.save"] = [key];
    if (key === "K,A") assert.deepEqual(parseProfile(p), p);
    else assert.throws(() => parseProfile(p));
  }
  p.bindings["file.save"] = [];
  assert.equal(activeProfile({ shortcut_profiles: [p], shortcut_preset: "humhum" }, "macos"), p);
  assert.deepEqual(activeProfile({ shortcut_profiles: [p], shortcut_preset: "humhum" }, "windows").bindings, {});
  assert.throws(() => parseProfile({ ...p, bindings: { unknown: [] } }));
  assert.throws(() => parseProfile({ ...p, extra: 1 }));
});
test("bilingual aliases, initials and displayed keys are searchable", () => {
  const map = buildKeymap(emptyProfile("humhum", "macos"));
  const redo = map.get("editor.redo")!;
  for (const q of ["Shift+Cmd+Z", "Command+Shift+Z", "⇧⌘Z"]) assert.ok(matches(redo, q, "macos"));
  const dup = map.get("editor.duplicateSelection")!;
  for (const q of ["Ctrl+D", "Duplicate", "repeat", "复制一遍", "cf", "Cmd+D", "⌘D"]) {
    assert.equal(matches(dup, q, "macos"), q !== "Ctrl+D", q);
  }
});
