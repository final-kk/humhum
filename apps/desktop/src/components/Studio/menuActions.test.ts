import test from "node:test";
import assert from "node:assert/strict";
import { Copy, Trash2 } from "lucide-react";
import { item, menuPosition, submenu, visibleGroups } from "./menuActions.ts";

test("context menus drop empty groups and recursively empty submenus, but retain disabled actions", () => {
  const copy = item(Copy, "Copy", () => {});
  const remove = item(Trash2, "Remove", () => {}, { disabled: true, danger: true });
  const empty = submenu(Copy, "Unavailable", [[false, null, undefined]]);
  const root = submenu(Copy, "Nested", [[empty]]);
  assert.deepEqual(visibleGroups([[], [copy, false], [root, empty], [remove, null]]), [[copy], [remove]]);
});

test("context menus fit on the screen and nested popups flip toward the left edge", () => {
  assert.deepEqual(menuPosition(9, 12, 200, 300, 640, 480), { left: 9, top: 12 });
  assert.deepEqual(menuPosition(639, 479, 200, 300, 640, 480), { left: 434, top: 174 });
  assert.deepEqual(menuPosition(630, -5, 200, 300, 640, 480, 420), { left: 222, top: 6 });
  assert.deepEqual(menuPosition(215, 400, 288, 468, 300, 480, 10), { left: 6, top: 6 });
});
