import test from "node:test";
import assert from "node:assert/strict";
import { THEME_LIST } from "./seeds.ts";
import { deriveTheme } from "./engine.ts";
import { hexToOklch, hexToRgb, apcaAbs } from "./oklch.ts";

test("assigned colors keep their exact swatch and hue across all themes, independently of legacy palette caching", () => {
  for (const { id } of THEME_LIST) {
    const theme = deriveTheme({ theme: id });
    for (const hex of ["#38bdf8", "#ef4444", "#22c55e", "#db2777", "#8b5cf6", "#fa7a29", "#000000", "#ffffff", "#888888"]) {
      const legacy = theme.trackTokensFor(hex, 0);
      const actual = theme.trackTokensFor(hex, 0, true);
      assert.notEqual(actual, legacy);
      assert.equal(actual.dot.toLowerCase(), hex, id);
      assert.equal(actual.hue, hexToOklch(hex)!.h);
      assert.equal(theme.trackTokensFor(hex, 4, true).dot, actual.dot);
      assert.notEqual(actual.glassBg, actual.selectedBg);
      assert.ok(apcaAbs(hexToRgb(actual.titleFg)!, theme.optics.panelEffectiveRgb) >= 58, id);
    }
  }
});
