import { Check, Copy, RotateCcw } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { colorChoices } from "./TrackColors";
import { valueGroups } from "./valueMenus";
import { tr, useLocale } from "../../i18n/index.ts";
import { useEffect, type CSSProperties } from "react";
import { create } from "zustand";
import { applyDerivedTheme } from "../../design/apply";
import { deriveTheme, normalizePrefs, type DerivedTheme } from "../../design/engine";
import {
  DEFAULT_APPEARANCE,
  THEME_LIST,
  THEME_SEEDS,
  type AppearancePrefs,
  type GlowMode,
  type ThemeSeed,
} from "../../design/seeds";
import { isTauriRuntime } from "../../services/bridge";
import { createRafLatest, createTrailingThrottle } from "../../services/coalesce";
import { emitAppearanceSync, onAppearanceSync } from "../../services/windows";
import { Select } from "./Select";
import { LanguageSetting } from "../../i18n/Language";
import { Switch } from "./Switch";

export const themes = THEME_LIST;

import { setUiField, uiSettings } from "../../services/uiSettings";

function getDpr(): number {
  return typeof window !== "undefined" && Number.isFinite(window.devicePixelRatio)
    ? window.devicePixelRatio
    : 1;
}

function getSavedAppearance(): AppearancePrefs {
  return normalizePrefs(uiSettings().appearance ?? DEFAULT_APPEARANCE);
}

function safeDeriveAndApply(prefs: AppearancePrefs): DerivedTheme {
  const normalized = normalizePrefs(prefs);
  const derived = deriveTheme(normalized, getDpr());
  try {
    applyDerivedTheme(derived, normalized);
  } catch {
    // non-fatal in headless/SSR contexts
  }
  return derived;
}

const initialPrefs = getSavedAppearance();
const initialDerived = safeDeriveAndApply(initialPrefs);

let lastAppliedJson = JSON.stringify(initialPrefs);
let previewDirty = false;
let idleCommitTimer: ReturnType<typeof setTimeout> | null = null;

function setScrubbing(active: boolean): void {
  if (typeof document === "undefined") return;
  if (active) {
    document.documentElement.dataset.themeScrubbing = "true";
  } else {
    delete document.documentElement.dataset.themeScrubbing;
  }
}

function persistAppearance(prefs: AppearancePrefs): void {
  setUiField("appearance", prefs);
}

function applyIfChanged(prefs: AppearancePrefs): DerivedTheme | null {
  const normalized = normalizePrefs(prefs);
  const json = JSON.stringify(normalized);
  if (json === lastAppliedJson) return null;
  lastAppliedJson = json;
  return safeDeriveAndApply(normalized);
}

function clearIdleCommitTimer(): void {
  if (idleCommitTimer !== null) {
    clearTimeout(idleCommitTimer);
    idleCommitTimer = null;
  }
}

const localPreviewRaf = createRafLatest<AppearancePrefs>((prefs) => {
  const derived = applyIfChanged(prefs);
  if (derived) {
    useAppearance.setState({ derived });
  }
});

const remoteBroadcastThrottle = createTrailingThrottle<AppearancePrefs>((prefs) => {
  if (isTauriRuntime()) {
    emitAppearanceSync(prefs);
  } else {
    persistAppearance(prefs);
  }
}, 75);

const remoteReceiveRaf = createRafLatest<AppearancePrefs>((prefs) => {
  const derived = applyIfChanged(prefs);
  if (derived) {
    useAppearance.setState({ appearance: prefs, derived });
  }
});

export const useAppearance = create<{
  appearance: AppearancePrefs;
  derived: DerivedTheme;
  preview(changes: Partial<AppearancePrefs>): void;
  commit(): void;
  update(value: Partial<AppearancePrefs>): void;
  cycle(): void;
  reset(): void;
  syncRemote(prefs: Partial<AppearancePrefs>): void;
}>((set, get) => ({
  appearance: initialPrefs,
  derived: initialDerived,
  preview: (changes) => {
    const next = normalizePrefs({ ...get().appearance, ...changes });
    previewDirty = true;
    setScrubbing(true);
    set({ appearance: next });
    localPreviewRaf.schedule(next);
    remoteBroadcastThrottle.schedule(next);
    clearIdleCommitTimer();
    idleCommitTimer = setTimeout(() => {
      idleCommitTimer = null;
      get().commit();
    }, 320);
  },
  commit: () => {
    clearIdleCommitTimer();
    setScrubbing(false);
    localPreviewRaf.cancel();
    remoteBroadcastThrottle.cancel();
    if (!previewDirty) return;
    previewDirty = false;
    const finalPrefs = get().appearance;
    const derived = applyIfChanged(finalPrefs);
    if (derived) {
      set({ derived });
    }
    persistAppearance(finalPrefs);
    emitAppearanceSync(finalPrefs);
  },
  update: (changes) => {
    clearIdleCommitTimer();
    setScrubbing(false);
    localPreviewRaf.cancel();
    remoteBroadcastThrottle.cancel();
    previewDirty = false;
    const next = normalizePrefs({ ...get().appearance, ...changes });
    lastAppliedJson = JSON.stringify(next);
    const derived = safeDeriveAndApply(next);
    persistAppearance(next);
    set({ appearance: next, derived });
    emitAppearanceSync(next);
  },
  cycle: () => {
    const idx = THEME_LIST.findIndex((t) => t.id === get().appearance.theme);
    const nextTheme = THEME_LIST[(idx + 1) % THEME_LIST.length]?.id ?? "night";
    get().update({ theme: nextTheme, accentHue: undefined, neutralHue: undefined });
  },
  reset: () => {
    clearIdleCommitTimer();
    setScrubbing(false);
    localPreviewRaf.cancel();
    remoteBroadcastThrottle.cancel();
    previewDirty = false;
    lastAppliedJson = JSON.stringify(DEFAULT_APPEARANCE);
    const derived = safeDeriveAndApply(DEFAULT_APPEARANCE);
    persistAppearance(DEFAULT_APPEARANCE);
    set({ appearance: DEFAULT_APPEARANCE, derived });
    emitAppearanceSync(DEFAULT_APPEARANCE);
  },
  syncRemote: (prefs) => {
    remoteReceiveRaf.schedule(normalizePrefs(prefs));
  },
}));

if (typeof window !== "undefined" && isTauriRuntime()) {
  void onAppearanceSync((prefs) => useAppearance.getState().syncRemote(prefs));
}

const GLOW_OPTIONS: { value: GlowMode; label: string }[] = [
  { value: "off", get label() { return tr("common.off"); } },
  { value: "static", get label() { return tr("appearance.staticGlow"); } },
  { value: "breathe", get label() { return tr("appearance.breathe"); } },
];

// Align the two AT Field cards without changing the theme cycling order.
const THEME_CARD_PAIRS = [
  [THEME_SEEDS.night, THEME_SEEDS.day],
  [THEME_SEEDS.tokyo, THEME_SEEDS.codex],
  [THEME_SEEDS.eva01, THEME_SEEDS.rhodes],
  [THEME_SEEDS.miku, THEME_SEEDS.frieren],
] as const;

export function AppearanceSettings() {
  useLocale();
  const appearance = useAppearance((s) => s.appearance);
  const playheadColor = useAppearance((s) => s.derived.pianoColors.playhead);
  const preview = useAppearance((s) => s.preview);
  const commit = useAppearance((s) => s.commit);
  const update = useAppearance((s) => s.update);
  const reset = useAppearance((s) => s.reset);

  useEffect(() => () => useAppearance.getState().commit(), []);

  useEffect(() => {
    let lastDpr = getDpr();
    const onResize = () => {
      const nextDpr = getDpr();
      if (Math.abs(nextDpr - lastDpr) > 0.01) {
        lastDpr = nextDpr;
        update({});
      }
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, [update]);

  const seed = THEME_SEEDS[appearance.theme];
  const accentVal = Math.round(appearance.accentHue ?? seed.accent.h);
  const neutralVal = Math.round(appearance.neutralHue ?? seed.neutral.h);
  const isDarkTheme = seed.polarity === "dark";

  function themeCard({ id, swatches, label, subtitle }: ThemeSeed) {
    const selected = appearance.theme === id;
    const apply = () => update({ theme: id, accentHue: undefined, neutralHue: undefined });
    return (
      <button
        key={id}
        type="button"
        className={`theme-tile ${selected ? "active" : ""}`}
        data-active={selected}
        aria-pressed={selected}
        onClick={apply}
        onContextMenu={event => openMenu(event, [
          [item(Check, tr("context.applyTheme"), apply, { checked: selected })],
          [item(Copy, tr("context.copySwatches"), () => copyText(swatches.join(" ")))],
          [item(RotateCcw, tr("appearance.resetAll"), reset)],
        ])}
      >
        <div className="swatch-strip">
          {swatches.map((sw) => (
            <span key={sw} style={{ "--swatch-bg": sw } as CSSProperties} />
          ))}
        </div>
        <strong className="ui-fs-sm">{label}</strong>
        {subtitle && <span lang="en" className="ui-fs-2xs ui-text-3">{subtitle}</span>}
      </button>
    );
  }

  return (
    <div className="set-stack">
      <LanguageSetting />
      <div className="set-group">
        <strong className="ui-fs-md">{tr("appearance.themes")}</strong>
        <div className="ui-fs-xs ui-text-3 ui-fw-semi">{tr("appearance.darkThemes", { total: THEME_CARD_PAIRS.length })}</div>
        <div className="theme-grid-2">{THEME_CARD_PAIRS.map(([dark]) => themeCard(dark))}</div>
        <div className="ui-fs-xs ui-text-3 ui-fw-semi ui-mt-1">{tr("appearance.lightThemes", { total: THEME_CARD_PAIRS.length })}</div>
        <div className="theme-grid-2">{THEME_CARD_PAIRS.map(([, light]) => themeCard(light))}</div>
      </div>

      <div className="set-group">
        <strong className="ui-fs-md">{tr("appearance.optics")}</strong>
        <div className="set-grid-2">
          <label className="set-row">
            <span>{tr("appearance.accent", { hue: accentVal })}</span>
            <input
              type="range"
              className="sleek-range"
              min="0"
              max="359"
              value={accentVal}
              onContextMenu={event => openMenu(event, valueGroups({
                label: tr("appearance.accent", { hue: accentVal }), min: 0, max: 359, step: 1, value: accentVal,
                apply: n => update({ accentHue: n }), reset: () => update({ accentHue: undefined }),
              }))}
              onChange={(event) => preview({ accentHue: +event.target.value })}
              onPointerUp={commit}
              onPointerCancel={commit}
              onKeyUp={commit}
              onBlur={commit}
            />
          </label>
          <label className="set-row">
            <span>{tr("appearance.neutral", { hue: neutralVal })}</span>
            <input
              type="range"
              className="sleek-range"
              min="0"
              max="359"
              value={neutralVal}
              onContextMenu={event => openMenu(event, valueGroups({
                label: tr("appearance.neutral", { hue: neutralVal }), min: 0, max: 359, step: 1, value: neutralVal,
                apply: n => update({ neutralHue: n }), reset: () => update({ neutralHue: undefined }),
              }))}
              onChange={(event) => preview({ neutralHue: +event.target.value })}
              onPointerUp={commit}
              onPointerCancel={commit}
              onKeyUp={commit}
              onBlur={commit}
            />
          </label>
          <div className="set-row">
            <span>{tr("appearance.shape")}</span>
            <Select
              value={appearance.shape}
              label={tr("appearance.corners")}
              searchable={false}
              width="148px"
              onChange={(shape) => update({ shape })}
              options={[
                { value: "sharp", label: tr("appearance.crisp") },
                { value: "balanced", label: tr("appearance.balanced") },
                { value: "soft", label: tr("appearance.soft") },
              ]}
            />
          </div>
          <div className="set-row">
            <span>{tr("appearance.spacing")}</span>
            <Select
              value={appearance.density}
              label={tr("appearance.density")}
              searchable={false}
              width="148px"
              onChange={(density) => update({ density })}
              options={[
                { value: "compact", label: tr("appearance.compact") },
                { value: "standard", label: tr("appearance.standard") },
                { value: "airy", label: tr("appearance.relaxed") },
              ]}
            />
          </div>
          <div className="set-row">
            <span>{tr("appearance.workspaceGlow")}</span>
            <Select
              value={appearance.glow}
              label={tr("appearance.glow")}
              searchable={false}
              width="148px"
              onChange={(glow) => update({ glow })}
              options={GLOW_OPTIONS}
            />
          </div>
          <div className="set-row">
            <span>{tr("appearance.glassEffect")}</span>
            <Switch aria-label={tr("appearance.glass")} checked={appearance.glass} onChange={(glass) => update({ glass })} />
          </div>
        </div>
        <div className="set-row">
          <span>{tr("appearance.reduceMotion")}</span>
          <Switch aria-label={tr("appearance.motion")} checked={appearance.reducedMotion} onChange={(reducedMotion) => update({ reducedMotion })} />
        </div>
      </div>

      <div className="set-group">
        <div className="ui-row-between">
          <strong className="ui-fs-md">{tr("appearance.typography")}</strong>
          <button type="button" className="pill-btn compact" onClick={reset}>
            {tr("appearance.resetAll")}
          </button>
        </div>

        <div className="set-grid-2">
          {(
            [
              ["timeline", tr("appearance.arrangementColor")],
              ["piano", tr("appearance.pianoColor")],
              ["agent", tr("appearance.assistantColor")],
              ["playhead", tr("appearance.playheadColor")],
            ] as const
          ).map(([key, label]) => (
            <div className="set-row" key={key}>
              <span>{label}</span>
              <div className="ui-row-tight">
                <input
                  type="color"
                  aria-label={label}
                  value={appearance[key] ?? (key === "playhead" ? playheadColor : isDarkTheme ? "#12151f" : "#ffffff")}
              onContextMenu={event => {
                const hex = event.currentTarget.value;
                openMenu(event, [
                  ...colorChoices(hex, color => update({ [key]: color })),
                  [
                    item(Copy, tr("context.copyValue"), () => copyText(hex)),
                    item(RotateCcw, tr("context.reset"), () => update({ [key]: undefined })),
                  ],
                ]);
              }}
                  onChange={(event) => preview({ [key]: event.target.value })}
                  onPointerUp={commit}
                  onBlur={commit}
                />
                {appearance[key] && (
                  <button type="button" className="pill-btn compact" onClick={() => update({ [key]: undefined })}>
                    {tr("common.reset")}
                  </button>
                )}
              </div>
            </div>
          ))}

          <label className="set-row">
            <span>{tr("appearance.uiSize", { size: Math.round(appearance.uiSize) })}</span>
            <input
              type="range"
              className="sleek-range"
              min={11}
              max={15}
              step={1}
              value={Math.round(appearance.uiSize)}
              onContextMenu={event => openMenu(event, valueGroups({
                label: tr("appearance.uiSize", { size: appearance.uiSize }), min: 11, max: 15, step: 1,
                value: appearance.uiSize, defaultValue: DEFAULT_APPEARANCE.uiSize, apply: n => update({ uiSize: n }),
              }))}
              onChange={(event) => preview({ uiSize: +event.target.value })}
              onPointerUp={commit}
              onPointerCancel={commit}
              onKeyUp={commit}
              onBlur={commit}
            />
          </label>

          <label className="set-row">
            <span>{tr("appearance.assistantSize", { size: appearance.agentSize })}</span>
            <input
              type="range"
              className="sleek-range"
              min={12}
              max={16}
              step={0.5}
              value={appearance.agentSize}
              onContextMenu={event => openMenu(event, valueGroups({
                label: tr("appearance.assistantSize", { size: appearance.agentSize }), min: 12, max: 16, step: 0.5,
                value: appearance.agentSize, defaultValue: DEFAULT_APPEARANCE.agentSize, apply: n => update({ agentSize: n }),
              }))}
              onChange={(event) => preview({ agentSize: +event.target.value })}
              onPointerUp={commit}
              onPointerCancel={commit}
              onKeyUp={commit}
              onBlur={commit}
            />
          </label>

          <label className="set-row">
            <span>{tr("appearance.monoSize", { size: Math.round(appearance.monoSize) })}</span>
            <input
              type="range"
              className="sleek-range"
              min={10}
              max={14}
              step={1}
              value={Math.round(appearance.monoSize)}
              onContextMenu={event => openMenu(event, valueGroups({
                label: tr("appearance.monoSize", { size: appearance.monoSize }), min: 10, max: 14, step: 1,
                value: appearance.monoSize, defaultValue: DEFAULT_APPEARANCE.monoSize, apply: n => update({ monoSize: n }),
              }))}
              onChange={(event) => preview({ monoSize: +event.target.value })}
              onPointerUp={commit}
              onPointerCancel={commit}
              onKeyUp={commit}
              onBlur={commit}
            />
          </label>

          <div className="set-row">
            <span>{tr("appearance.fontFamily")}</span>
            <Select
              value={appearance.monoFont}
              label={tr("appearance.font")}
              searchable={false}
              width="148px"
              options={["JetBrains Mono", "Cascadia Code", "Consolas"].map((name) => ({ value: name, label: name }))}
              onChange={(monoFont) => update({ monoFont })}
            />
          </div>
        </div>
      </div>
    </div>
  );
}
