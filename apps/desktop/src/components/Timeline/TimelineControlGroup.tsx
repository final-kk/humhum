import { useKeymap, withActionHints } from "../../shortcuts/commands";
import { hint, keyLabel, optionKey, primary } from "../../shortcuts/keymap";
import { tr } from "../../i18n/index.ts";
import { zoomPosition, zoomScale } from "./viewport";
import { ToolbarGroup } from "../Studio/ToolbarGroup";
import { Check, Crosshair, Ruler, RotateCcw, ChevronDown, Link2, Magnet, Unlink, ZoomIn, type LucideIcon } from "lucide-react";
import { item, openMenu, submenu } from "../Studio/menuActions";
import { valueGroups } from "../Studio/valueMenus";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import { createRafLatest } from "../../services/coalesce";
import { useTimelinePrefsStore } from "../../store/timelinePrefsStore";
import {
  divisionsForUnit,
  RULER_UNIT_OPTIONS,
  SNAP_MODE_OPTIONS,
  SNAP_REFERENCE_OPTIONS,
  TIMECODE_FPS_OPTIONS,
  type RulerDivision,
  type RulerUnit,
  type TimecodeFps,
} from "../../types/timelineRuler";
import { Select } from "../Studio/Select";

export function ArrangementFold({ collapsed, icon: Icon, label, children }: {
  collapsed: boolean;
  icon: LucideIcon;
  label: string;
  children: React.ReactNode;
}) {
  const id = useId();
  if (!collapsed) return children;
  return (
    <>
      <button
        type="button"
        className="tb-btn arr-fold-btn"
        popoverTarget={id}
        title={label}
        aria-label={label}
        aria-haspopup="dialog"
      >
        <Icon size={14} />
        <ChevronDown size={11} />
      </button>
      <div id={id} className="arr-fold-panel glass-surface" popover="auto" role="dialog" aria-label={label}>
        {children}
      </div>
    </>
  );
}

export function TimelineControlGroup({
  scope,
  zoom,
  minZoom,
  maxZoom,
  onZoomChange,
  zoomAriaLabel,
  navigation,
}: {
  scope: "arrangement" | "piano-roll";
  zoom: number;
  minZoom: number;
  maxZoom: number;
  onZoomChange: (next: number) => void;
  zoomAriaLabel: string;
  navigation?: {
    controls: React.ReactNode;
    foldZoom: boolean;
    foldRuler: boolean;
    height: number;
    resetX: () => void;
    resetY: () => void;
    onHeight: (n: number) => void;
  };
}) {
  const prefs = useTimelinePrefsStore(
    useShallow((s) => ({
      rulerUnit: s.rulerUnit,
      timecodeFps: s.timecodeFps,
      dualRuler: s.dualRuler,
      arrangementDivisionByUnit: s.arrangementDivisionByUnit,
      arrangementSnapEnabled: s.arrangementSnapEnabled,
      arrangementSnapMode: s.arrangementSnapMode,
      arrangementSnapReference: s.arrangementSnapReference,
      pianoFollowsMainRuler: s.pianoFollowsMainRuler,
      pianoLocalRulerUnit: s.pianoLocalRulerUnit,
      pianoDivisionByUnit: s.pianoDivisionByUnit,
      pianoSnapEnabled: s.pianoSnapEnabled,
      pianoSnapMode: s.pianoSnapMode,
      pianoSnapReference: s.pianoSnapReference,
      setRulerUnit: s.setRulerUnit,
      setTimecodeFps: s.setTimecodeFps,
      toggleDualRuler: s.toggleDualRuler,
      setArrangementDivision: s.setArrangementDivision,
      setArrangementSnapEnabled: s.setArrangementSnapEnabled,
      toggleArrangementSnap: s.toggleArrangementSnap,
      setArrangementSnapMode: s.setArrangementSnapMode,
      setArrangementSnapReference: s.setArrangementSnapReference,
      togglePianoFollowsMainRuler: s.togglePianoFollowsMainRuler,
      setPianoLocalRulerUnit: s.setPianoLocalRulerUnit,
      setPianoDivision: s.setPianoDivision,
      setPianoSnapEnabled: s.setPianoSnapEnabled,
      togglePianoSnap: s.togglePianoSnap,
      setPianoSnapMode: s.setPianoSnapMode,
      setPianoSnapReference: s.setPianoSnapReference,
    })),
  );

  const isPiano = scope === "piano-roll";
  const activeUnit: RulerUnit =
    isPiano && !prefs.pianoFollowsMainRuler ? prefs.pianoLocalRulerUnit : prefs.rulerUnit;

  const activeDivision: RulerDivision = isPiano
    ? prefs.pianoDivisionByUnit[activeUnit]
    : prefs.arrangementDivisionByUnit[activeUnit];

  const snapEnabled = isPiano ? prefs.pianoSnapEnabled : prefs.arrangementSnapEnabled;
  const snapMode = isPiano ? prefs.pianoSnapMode : prefs.arrangementSnapMode;
  const snapReference = isPiano ? prefs.pianoSnapReference : prefs.arrangementSnapReference;

  const divisionOptions = useMemo(() => divisionsForUnit(activeUnit), [activeUnit]);
  const modeMeta = SNAP_MODE_OPTIONS.find((item) => item.value === snapMode);

  const [menuOpen, setMenuOpen] = useState(false);
  const [menuPos, setMenuPos] = useState({ left: 0, top: 0 });
  const splitRef = useRef<HTMLDivElement>(null);
  const popRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    const place = () => {
      const rect = splitRef.current?.getBoundingClientRect();
      if (!rect) return;
      const width = 248;
      const estHeight = navigation?.foldRuler ? popRef.current?.offsetHeight ?? 310 : 310;
      const spaceBelow = window.innerHeight - rect.bottom - 10;
      const top =
        spaceBelow < estHeight && rect.top > spaceBelow
          ? Math.max(8, rect.top - estHeight - 6)
          : Math.min(window.innerHeight - estHeight - 8, rect.bottom + 6);
      setMenuPos({
        left: Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 10)),
        top: Math.max(8, top),
      });
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        !splitRef.current?.contains(target) &&
        !popRef.current?.contains(target) &&
        !(target instanceof Element && target.closest(".hh-select-menu"))
      ) {
        setMenuOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !event.isComposing) {
        setMenuOpen(false);
      }
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [menuOpen, navigation?.foldRuler]);

  const handleUnitChange = (next: RulerUnit) => {
    if (isPiano && !prefs.pianoFollowsMainRuler) {
      prefs.setPianoLocalRulerUnit(next);
    } else {
      prefs.setRulerUnit(next);
    }
  };

  const handleDivisionChange = (next: RulerDivision) => {
    if (isPiano) {
      prefs.setPianoDivision(activeUnit, next);
    } else {
      prefs.setArrangementDivision(activeUnit, next);
    }
  };

  const toggleSnap = () => {
    if (isPiano) prefs.togglePianoSnap();
    else prefs.toggleArrangementSnap();
  };

  function chooseMode(mode: (typeof SNAP_MODE_OPTIONS)[number]["value"]) {
    if (isPiano) {
      prefs.setPianoSnapMode(mode);
      if (!prefs.pianoSnapEnabled) prefs.setPianoSnapEnabled(true);
    } else {
      prefs.setArrangementSnapMode(mode);
      if (!prefs.arrangementSnapEnabled) prefs.setArrangementSnapEnabled(true);
    }
  }

  function chooseReference(reference: (typeof SNAP_REFERENCE_OPTIONS)[number]["value"]) {
    if (isPiano) prefs.setPianoSnapReference(reference);
    else prefs.setArrangementSnapReference(reference);
  }

  const keymap = useKeymap();
  const snapShortcutHint = hint(keymap, "tool.snap");
  const snapTitle = [
    snapEnabled ? tr("ruler.enabled", { mode: modeMeta?.label ?? snapMode }) : tr("ruler.disabled"),
    snapShortcutHint ? tr("ruler.shortcut", { key: snapShortcutHint }) : null,
    tr("ruler.alt", { key: optionKey }),
  ]
    .filter(Boolean)
    .join(" · ");

  const rulerControls = (
    <>
      <Select
        label={tr("ruler.unit")}
        variant="compact"
        searchable={false}
        width={isPiano ? "10em" : undefined}
        className={isPiano ? undefined : "arr-unit"}
        value={activeUnit}
        options={RULER_UNIT_OPTIONS}
        onChange={handleUnitChange}
      />
      <Select
        label={tr("ruler.division")}
        variant="compact"
        searchable={false}
        width={isPiano ? "88px" : undefined}
        className={isPiano ? undefined : "arr-division"}
        value={activeDivision}
        options={divisionOptions}
        onChange={handleDivisionChange}
      />
    </>
  );

  return (
    <ToolbarGroup className="tb-module timeline-control-group" label={tr("ruler.controls")}>
      {navigation && (
        <>
          {navigation.controls}
          <span className="tb-sep" />
          <ArrangementFold collapsed={navigation.foldZoom} label={zoomAriaLabel} icon={ZoomIn}>
            <div className="arr-scales">
              <ZoomControl
                axis="X"
                label={zoomAriaLabel}
                min={minZoom}
                max={maxZoom}
                value={zoom}
                onChange={onZoomChange}
                reset={navigation.resetX}
              />
              <ZoomControl
                axis="Y"
                label={tr("ruler.trackHeight")}
                min={24}
                max={240}
                value={navigation.height}
                onChange={navigation.onHeight}
                reset={navigation.resetY}
              />
              <button
                type="button"
                className="tb-seg-btn"
                title={tr("ruler.resetHeightHint")}
                aria-label={tr("ruler.resetHeight")}
                onClick={navigation.resetY}
              >
                <RotateCcw size={13} />
                <span>{tr("ruler.defaultHeight")}</span>
              </button>
            </div>
          </ArrangementFold>
          <span className="tb-sep" />
        </>
      )}
      {isPiano && (
        <button
          type="button"
          className={`tb-icon-btn timeline-sync-btn ${prefs.pianoFollowsMainRuler ? "active" : ""}`}
          aria-pressed={prefs.pianoFollowsMainRuler}
          title={
            prefs.pianoFollowsMainRuler
              ? tr("ruler.linked")
              : tr("ruler.unlinked")
          }
          aria-label={tr("ruler.toggleLink")}
          onClick={prefs.togglePianoFollowsMainRuler}
        >
          {prefs.pianoFollowsMainRuler ? <Link2 size={12} /> : <Unlink size={12} />}
        </button>
      )}

      {!navigation?.foldRuler && rulerControls}

      <div ref={splitRef} className={`snap-split-btn ${snapEnabled ? "active" : ""}`}
        onContextMenu={event => {
          setMenuOpen(false);
          openMenu(event, [
            [item(Magnet, tr(snapEnabled ? "ruler.off" : "ruler.on"), toggleSnap, { command: "tool.snap" })],
            [
              submenu(Magnet, tr("ruler.mode"), [SNAP_MODE_OPTIONS.map(opt =>
                item(Magnet, opt.label, () => chooseMode(opt.value), { checked: snapMode === opt.value }))]),
              submenu(Crosshair, tr("ruler.reference"), [SNAP_REFERENCE_OPTIONS.map(opt =>
                item(Crosshair, opt.label, () => chooseReference(opt.value), { checked: snapReference === opt.value }))]),
            ],
            [item(Ruler, tr("ruler.dual"), prefs.toggleDualRuler, { checked: prefs.dualRuler })],
          ]);
        }}>
        <button
          type="button"
          className={`snap-main-btn ${snapEnabled ? "active" : ""}`}
          aria-pressed={snapEnabled}
          title={snapTitle}
          aria-label={snapEnabled ? tr("ruler.off") : tr("ruler.on")}
          onClick={toggleSnap}
        >
          <Magnet size={13} />
          <span className="snap-mode-short">{snapEnabled ? (modeMeta?.label ?? tr("ruler.snap")) : tr("ruler.free")}</span>
        </button>
        <button
          type="button"
          className={`snap-menu-btn ${menuOpen ? "open" : ""}`}
          aria-haspopup="dialog"
          aria-expanded={menuOpen}
          title={tr("ruler.modeSettings")}
          aria-label={tr("ruler.modeSettings")}
          onClick={() => setMenuOpen((prev) => !prev)}
        >
          <ChevronDown size={11} />
        </button>
      </div>

      {isPiano && (
        <>
          <span className="tb-sep" />
          <ZoomControl
            label={zoomAriaLabel}
            min={minZoom}
            max={maxZoom}
            value={zoom}
            onChange={onZoomChange}
          />
        </>
      )}

      {menuOpen &&
        createPortal(
          <div
            ref={popRef}
            className="snap-popover glass-surface"
            style={{ left: menuPos.left, top: menuPos.top }}
            role="dialog"
            aria-label={tr("ruler.settings")}
          >
            <div className="snap-popover-section">
              <div className="snap-popover-title">{tr("ruler.mode")}</div>
              <div className="snap-option-list">
                {SNAP_MODE_OPTIONS.map((opt) => {
                  const selected = snapMode === opt.value;
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      className={`snap-option-row ${selected ? "selected" : ""}`}
                          onClick={() => chooseMode(opt.value)}
                    >
                      <div className="snap-option-copy">
                        <span className="snap-option-label">{opt.label}</span>
                        <span className="snap-option-desc">{opt.description}</span>
                      </div>
                      {selected && <Check size={12} />}
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="snap-popover-divider" />

            <div className="snap-popover-section">
              <div className="snap-popover-title">{tr("ruler.reference")}</div>
              <div className="tb-segment snap-ref-segment">
                {SNAP_REFERENCE_OPTIONS.map((opt) => (
                  <button
                    key={opt.value}
                    type="button"
                    className={`tb-seg-btn ${snapReference === opt.value ? "active" : ""}`}
                      onClick={() => chooseReference(opt.value)}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            </div>

            <div className="snap-popover-divider" />

            <div className="snap-popover-section">
              <div className="snap-popover-title">{tr("ruler.display")}</div>
              {navigation?.foldRuler && <div className="arr-ruler-settings">{rulerControls}</div>}
              <button
                type="button"
                className={`snap-toggle-row ${prefs.dualRuler ? "active" : ""}`}
                aria-pressed={prefs.dualRuler}
                onClick={prefs.toggleDualRuler}
              >
                <span>{tr("ruler.dual")}</span>
                <span className="mono snap-toggle-pill">{prefs.dualRuler ? tr("common.on") : tr("common.off")}</span>
              </button>

              <div className="snap-fps-row">
                <span>{tr("ruler.fps")}</span>
                <Select
                  label={tr("ruler.fps")}
                  variant="compact"
                  searchable={false}
                  width="96px"
                  value={String(prefs.timecodeFps)}
                  options={TIMECODE_FPS_OPTIONS.map((item) => ({
                    value: String(item.value),
                    label: item.label,
                  }))}
                  onChange={(val) => prefs.setTimecodeFps(Number(val) as TimecodeFps)}
                />
              </div>
            </div>
          </div>,
          document.body,
        )}
    </ToolbarGroup>
  );
}

function ZoomControl({
  axis,
  label,
  min,
  max,
  value,
  onChange,
  reset,
}: {
  axis?: "X" | "Y";
  label: string;
  min: number;
  max: number;
  value: number;
  onChange: (n: number) => void;
  reset?: () => void;
}) {
  const [draft, setDraft] = useState<number>();
  const latest = useRef(onChange);
  latest.current = onChange;
  const frame = useMemo(() => createRafLatest<number>((n) => latest.current(n)), []);
  useEffect(() => () => frame.cancel(), [frame]);
  const flush = () => {
    frame.flush();
    setDraft(undefined);
  };
  const keymap = useKeymap();
  const log = axis === "X";
  const title =
    axis === "Y"
      ? tr("ruler.height") + value + tr("ruler.heightWheel", { key: keyLabel(primary + "+Shift") })
      : tr("ruler.zoom") + Number(value.toFixed(3)) + tr("ruler.zoomWheel", { key: keyLabel(primary) });
  const detail = title + (reset ? tr("ruler.resetHint") : "");
  const tooltip = axis === "Y" ? detail : withActionHints(keymap, detail, "navigation.zoomIn", "navigation.zoomOut");
  return (
    <label className="ux-scale" title={tooltip}>
      {axis}
      <input
        type="range"
        className={"sleek-range " + (axis ? "arr-zoom-slider" : "pr-zoom-slider")}
        aria-label={label}
        title={tooltip}
        aria-valuetext={title}
        min={log ? 0 : min}
        max={log ? 1000 : max}
        step={1}
        value={draft ?? (log ? Math.round(1000 * zoomPosition(value, min, max)) : value)}
        onContextMenu={event => openMenu(event, valueGroups({
          value, min, max, label, step: axis === "Y" ? 1 : undefined, reset, apply: onChange,
        }))}
        onChange={(e) => {
          const n = +e.target.value;
          setDraft(n);
          frame.schedule(log ? zoomScale(n / 1000, min, max) : n);
        }}
        onPointerUp={flush}
        onPointerCancel={flush}
        onKeyUp={flush}
        onBlur={flush}
        onDoubleClick={() => {
          frame.cancel();
          setDraft(undefined);
          reset?.();
        }}
      />
    </label>
  );
}
