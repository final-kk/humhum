import assert from "node:assert/strict";
import test from "node:test";
import { applyLocale, currentLocale } from "../i18n/index.ts";
import { deriveTheme, normalizePrefs } from "./engine.ts";
import { distanceDuration, generateSpringLinear } from "./motion.ts";
import { apcaContrast, hexToRgb, oklchToHex, rgbToOklch, wcagContrast } from "./oklch.ts";
import { DEFAULT_APPEARANCE, THEME_LIST, THEME_SEEDS, type Density, type Shape, type ThemeId } from "./seeds.ts";
import { deriveNoteColorForVelocity, guardHarmonicHue, HARMONIC_TRACK_HUES, PRESET_TRACK_SLOTS } from "./trackPalette.ts";

test("defaults lock flagship Midnight Glass + static glow + 8 balanced dark/light themes", () => {
  assert.equal(DEFAULT_APPEARANCE.theme, "night");
  assert.equal(DEFAULT_APPEARANCE.glow, "static");
  assert.equal(DEFAULT_APPEARANCE.shape, "balanced");
  assert.equal(DEFAULT_APPEARANCE.density, "standard");
  assert.deepEqual(
    THEME_LIST.map((t) => t.id),
    ["night", "tokyo", "eva01", "miku", "day", "codex", "frieren", "rhodes"]
  );
  assert.equal(THEME_LIST.filter((t) => t.polarity === "dark").length, 4);
  assert.equal(THEME_LIST.filter((t) => t.polarity === "light").length, 4);
  assert.equal(normalizePrefs({ theme: "invalid" as ThemeId }).theme, "night");
  for (const t of THEME_LIST) {
    assert.equal(normalizePrefs({ theme: t.id }).theme, t.id);
  }
});

test("Chinese theme cards pair each name with its English title only once", () => {
  const previousLocale = currentLocale();
  try {
    applyLocale("zh-CN");
    const subtitles = THEME_LIST.map((theme) => theme.subtitle);
    assert.ok(THEME_LIST.every((theme) => theme.label !== theme.subtitle));
    applyLocale("en");
    assert.deepEqual(THEME_LIST.map((theme) => theme.label), subtitles);
    assert.ok(THEME_LIST.every((theme) => !theme.subtitle));
  } finally {
    applyLocale(previousLocale);
  }
});

test("AT Field-02 uses its red and white swatches and an overridable orange playhead", () => {
  const { cssVars, seed, pianoColors } = deriveTheme({ theme: "rhodes" });
  assert.deepEqual(seed.swatches, ["#e8e9ed", "#fafafc", "#d52b32", "#f28b18"]);
  assert.deepEqual(
    ["--shell-bg", "--panel-bg-solid", "--accent", "--secondary"].map((key) => cssVars[key]),
    seed.swatches
  );
  assert.equal(cssVars["--playhead-color"], cssVars["--secondary"]);
  assert.equal(pianoColors.playhead, cssVars["--playhead-color"]);
  for (const key of ["--sig-rec", "--sig-danger"]) {
    assert.ok(rgbToOklch(hexToRgb(cssVars[key])!).l < rgbToOklch(hexToRgb(cssVars["--accent"])!).l - 0.1);
  }
  for (const theme of THEME_LIST) {
    if (theme.id === "rhodes") continue;
    assert.notEqual(deriveTheme({ theme: theme.id }).pianoColors.playhead, pianoColors.playhead);
  }
  const custom = deriveTheme({ theme: "rhodes", playhead: "#123456", glass: false });
  assert.equal(custom.cssVars["--panel-blur"], "0px");
  assert.equal(custom.cssVars["--ov-playhead"], "#123456");
  assert.equal(custom.pianoColors.playhead, "#123456");
});

test("all 8 optical pipelines satisfy APCA & WCAG contrast and monotonic elevation", () => {
  for (const theme of THEME_LIST) {
    const themeId = theme.id;
    const derived = deriveTheme({ theme: themeId }, 2);
    const { dawTextLc, agentTextLc, onAccentLc, elevationLightness } = derived.optics;

    // DAW text ladder: L1 >= 85, L2 >= 68, L3 >= 54, L4 >= 36
    assert.ok(dawTextLc[0] >= 85, `${themeId} DAW L1 Lc=${dawTextLc[0]}`);
    assert.ok(dawTextLc[1] >= 68, `${themeId} DAW L2 Lc=${dawTextLc[1]}`);
    assert.ok(dawTextLc[2] >= 54, `${themeId} DAW L3 Lc=${dawTextLc[2]}`);
    assert.ok(dawTextLc[3] >= 36, `${themeId} DAW L4 Lc=${dawTextLc[3]}`);

    // Agent text ladder: comfortable reading contrast
    assert.ok(agentTextLc[0] >= 84, `${themeId} Agent L1 Lc=${agentTextLc[0]}`);
    assert.ok(agentTextLc[1] >= 65, `${themeId} Agent L2 Lc=${agentTextLc[1]}`);
    assert.ok(agentTextLc[2] >= 52, `${themeId} Agent L3 Lc=${agentTextLc[2]}`);
    assert.ok(agentTextLc[3] >= 36, `${themeId} Agent L4 Lc=${agentTextLc[3]}`);

    // On-accent readability (both APCA and WCAG)
    assert.ok(onAccentLc >= 60, `${themeId} onAccent Lc=${onAccentLc}`);
    const accentBg = hexToRgb(derived.cssVars["--accent"]);
    const accentFg = hexToRgb(derived.cssVars["--accent-fg"]);
    assert.ok(accentBg && accentFg, `${themeId} valid accent hex`);
    assert.ok(wcagContrast(accentFg, accentBg) >= 4.0, `${themeId} accent WCAG contrast`);

    // Monotonic elevation lightness ladder (strictly increasing in both dark & light themes)
    for (let i = 1; i < elevationLightness.length; i++) {
      assert.ok(
        elevationLightness[i] > elevationLightness[i - 1],
        `${themeId} elevation[${i}] (${elevationLightness[i]}) must exceed [${i - 1}] (${elevationLightness[i - 1]})`
      );
    }

    // Mute (cool slate-blue) vs Record (vermilion red) hue separation >= 60 deg
    const muteRgb = hexToRgb(derived.cssVars["--sig-mute"]);
    const recRgb = hexToRgb(derived.cssVars["--sig-danger"]);
    assert.ok(muteRgb && recRgb, `${themeId} valid mute/rec hex`);
    const muteHue = rgbToOklch(muteRgb).h;
    const recHue = rgbToOklch(recRgb).h;
    const rawDiff = Math.abs(muteHue - recHue);
    const angularDiff = Math.min(rawDiff, 360 - rawDiff);
    assert.ok(angularDiff >= 60, `${themeId} mute(${muteHue.toFixed(1)}) vs rec(${recHue.toFixed(1)}) diff=${angularDiff.toFixed(1)}`);

    // Non-symmetric composer glow & ambient backdrop present
    assert.ok(derived.cssVars["--composer-refraction-bg"].includes("linear-gradient"));
    assert.ok(derived.cssVars["--backdrop-ambient"].includes("radial-gradient"));
  }
});

test("geometry enforces concentric radii, 4px grid, and DPR-aware hairlines", () => {
  for (const shape of ["sharp", "balanced", "soft"] as Shape[]) {
    for (const density of ["compact", "standard", "airy"] as Density[]) {
      const derived = deriveTheme({ shape, density }, 2);
      const g = derived.geometry;

      assert.equal(g.spaceUnit, 4);
      assert.ok(g.radiusIsland > g.radiusInner, `${shape}/${density} island > inner`);
      assert.equal(g.radiusInner, Math.max(6, g.radiusIsland - g.spaceUnit));
      assert.ok(g.radiusCtlSm >= 5 && g.radiusCtlSm <= 12);
      assert.ok(g.radiusCtlMd >= g.radiusCtlSm && g.radiusCtlMd <= g.radiusCtlLg);
      assert.ok(g.ctlDawSm < g.ctlDawMd && g.ctlDawMd < g.ctlDawLg);
      assert.equal(g.hairlinePx, 0.5);
      assert.ok(g.faderVH >= 100 && g.mixerStripW >= 100 && g.mixerStripH >= 252 && g.mixerMasterW > g.mixerStripW);
      assert.equal(derived.cssVars["--fader-v-h"], `${g.faderVH}px`);
      assert.equal(derived.cssVars["--mixer-strip-w"], `${g.mixerStripW}px`);
      assert.equal(derived.cssVars["--mixer-strip-h"], `${g.mixerStripH}px`);
      assert.equal(derived.cssVars["--mixer-master-w"], `${g.mixerMasterW}px`);
    }
  }

  const compactMetrics = deriveTheme({ density: "compact" }, 1).geometry;
  const standardMetrics = deriveTheme({ density: "standard" }, 1).geometry;
  const airyMetrics = deriveTheme({ density: "airy" }, 1).geometry;
  assert.ok(compactMetrics.faderVH < standardMetrics.faderVH && standardMetrics.faderVH < airyMetrics.faderVH);
  assert.ok(compactMetrics.mixerStripW < standardMetrics.mixerStripW && standardMetrics.mixerStripW < airyMetrics.mixerStripW);
  assert.ok(compactMetrics.mixerStripH < standardMetrics.mixerStripH && standardMetrics.mixerStripH < airyMetrics.mixerStripH);
  assert.ok(compactMetrics.mixerMasterW < standardMetrics.mixerMasterW && standardMetrics.mixerMasterW < airyMetrics.mixerMasterW);

  assert.equal(deriveTheme({}, 1).geometry.hairlinePx, 1);
  assert.equal(deriveTheme({}, 1.5).geometry.hairlinePx, 0.667);
});

test("dual-domain typography snaps DAW & Mono to strict integers and compensates dark weights", () => {
  const night = deriveTheme({ theme: "night", uiSize: 12.4, monoSize: 11.6, agentSize: 14 });
  const day = deriveTheme({ theme: "day", uiSize: 12.4, monoSize: 11.6, agentSize: 14 });

  for (const d of [night, day]) {
    for (const sz of d.typography.dawSizes) {
      assert.equal(Number.isInteger(sz), true, `DAW size ${sz} must be integer`);
    }
    assert.equal(Number.isInteger(d.typography.monoSize), true);
    assert.ok(d.typography.dawSizes[0] < d.typography.dawSizes[4]);
    assert.ok(d.typography.agentBase >= 12);
    assert.ok(parseFloat(d.cssVars["--fs-agent-h1"]) > parseFloat(d.cssVars["--fs-agent-h2"]));
  }

  // Dark polarity applies -25 optical font-weight compensation vs Light polarity
  assert.equal(Number(night.cssVars["--fw-regular"]), 375);
  assert.equal(Number(day.cssVars["--fw-regular"]), 400);
  assert.equal(Number(night.cssVars["--fw-bold"]), 675);
  assert.equal(Number(day.cssVars["--fw-bold"]), 700);
});

test("harmonic 16-slot track palette avoids muddy olive zone and guarantees readable clip titles", () => {
  assert.equal(HARMONIC_TRACK_HUES.length, 16);
  assert.ok(Object.keys(PRESET_TRACK_SLOTS).length >= 5);

  // Mud-zone guard pushes 60..115 deg away cleanly
  for (const rawHue of [65, 80, 90, 105, 112]) {
    const guarded = guardHarmonicHue(rawHue);
    assert.ok(guarded < 60 || guarded > 115, `hue ${rawHue} -> ${guarded} must exit 60..115 mud zone`);
  }

  for (const theme of THEME_LIST) {
    const themeId = theme.id;
    const derived = deriveTheme({ theme: themeId });
    for (let slot = 0; slot < HARMONIC_TRACK_HUES.length; slot++) {
      const tokens = derived.trackTokensFor(slot, slot);
      // Must never use pure black as selectedBorder
      assert.notEqual(tokens.selectedBorder.toLowerCase(), "#000000");
      assert.notEqual(tokens.selectedBorder.toLowerCase(), "#ffffff");

      // Title foreground has strong APCA contrast against panel
      const fgRgb = hexToRgb(tokens.titleFg);
      const dotRgb = hexToRgb(tokens.dot);
      assert.ok(fgRgb && dotRgb, `${themeId} slot ${slot} valid titleFg/dot hex`);
      assert.ok(
        Math.abs(apcaContrast(fgRgb, derived.optics.panelEffectiveRgb)) >= 52,
        `${themeId} slot ${slot} titleFg contrast on panel`
      );
      assert.ok(dotRgb.r >= 0 && dotRgb.g >= 0 && dotRgb.b >= 0);

      // Velocity note color differentiates low vs high velocity
      const velLow = deriveNoteColorForVelocity(tokens, 0.2, derived.polarity);
      const velHigh = deriveNoteColorForVelocity(tokens, 1.0, derived.polarity);
      assert.ok(velLow.fill.length > 0 && velHigh.fill.length > 0);
      assert.ok(velHigh.opacity > velLow.opacity);
      assert.notEqual(velLow.fill, velHigh.fill);
    }
  }
});

test("track and MIDI note syntax palette adapts across themes while keeping flagship Night baseline", () => {
  const padHex = "#6366f1";
  const bassHex = "#a855f7";
  const night = deriveTheme({ theme: "night" });
  const tokyo = deriveTheme({ theme: "tokyo" });
  const eva01 = deriveTheme({ theme: "eva01" });
  const miku = deriveTheme({ theme: "miku" });
  const codex = deriveTheme({ theme: "codex" });
  const frieren = deriveTheme({ theme: "frieren" });
  const rhodes = deriveTheme({ theme: "rhodes" });

  // Flagship Night preserves indigo Pad (276°) & purple Bass (304°)
  assert.ok(Math.abs(night.trackTokensFor(padHex).hue - 276) <= 2);
  assert.ok(Math.abs(night.trackTokensFor(bassHex).hue - 304) <= 2);

  // Alternative themes project canonical track colors onto their own syntax palette
  for (const alt of [eva01, miku, codex, frieren, rhodes]) {
    assert.notEqual(
      Math.round(alt.trackTokensFor(padHex).hue),
      Math.round(night.trackTokensFor(padHex).hue),
      `${alt.themeId} must remap Pad note hue away from Night's 276°`
    );
    assert.notEqual(
      Math.round(alt.trackTokensFor(bassHex).hue),
      Math.round(night.trackTokensFor(bassHex).hue),
      `${alt.themeId} must remap Bass note hue away from Night's 304°`
    );
    assert.notEqual(
      alt.trackTokensFor(padHex).notePrimary,
      night.trackTokensFor(padHex).notePrimary,
      `${alt.themeId} must derive distinct MIDI note fill`
    );
  }
  assert.notEqual(tokyo.trackTokensFor(padHex).notePrimary, night.trackTokensFor(padHex).notePrimary);
  assert.notEqual(Math.round(tokyo.trackTokensFor(bassHex).hue), Math.round(night.trackTokensFor(bassHex).hue));
});

test("motion physics generates valid CSS linear() springs and bounded distance durations", () => {
  const dawSpring = generateSpringLinear(380, 1.0);
  const agentSpring = generateSpringLinear(280, 0.82);
  assert.match(dawSpring, /^linear\(0, .*, 1\)$/);
  assert.match(agentSpring, /^linear\(0, .*, 1\)$/);

  assert.equal(distanceDuration(0), 120);
  assert.ok(distanceDuration(200) >= 120 && distanceDuration(200) <= 360);
  assert.equal(distanceDuration(10000), 360);

  const reduced = deriveTheme({ reducedMotion: true });
  assert.equal(reduced.cssVars["--spring-daw"], "ease-out");
  assert.equal(reduced.cssVars["--dur-feedback"], "60ms");
});

test("OKLCH gamut clamping preserves valid sRGB hex across extreme chromas", () => {
  for (const seed of Object.values(THEME_SEEDS)) {
    const hex = oklchToHex({ l: seed.accent.l, c: 0.45, h: seed.accent.h });
    assert.match(hex, /^#[0-9a-f]{6}$/i);
  }
});
