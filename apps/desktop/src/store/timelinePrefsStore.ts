import { create } from "zustand";
import {
  normalizeDivisionForUnit,
  type RulerDivision,
  type RulerUnit,
  type SnapMode,
  type SnapReference,
  type TimecodeFps,
} from "../types/timelineRuler";

import { onUiSettings, setUiField, uiSettings } from "../services/uiSettings";

export type DivisionByUnit = Record<RulerUnit, RulerDivision>;

export interface PersistedTimelinePrefs {
  rulerUnit: RulerUnit;
  timecodeFps: TimecodeFps;
  dualRuler: boolean;
  arrangementDivisionByUnit: DivisionByUnit;
  arrangementSnapEnabled: boolean;
  arrangementSnapMode: SnapMode;
  arrangementSnapReference: SnapReference;
  showSections: boolean;
  showChords: boolean;
  pianoFollowsMainRuler: boolean;
  pianoLocalRulerUnit: RulerUnit;
  pianoDivisionByUnit: DivisionByUnit;
  pianoSnapEnabled: boolean;
  pianoSnapMode: SnapMode;
  pianoSnapReference: SnapReference;
}

function defaultArrangementDivisions(): DivisionByUnit {
  return { bars: "auto", time: "auto", timecode: "auto", samples: "auto" };
}

function defaultPianoDivisions(): DivisionByUnit {
  return { bars: "1/16", time: "auto", timecode: "auto", samples: "auto" };
}

function loadInitialPrefs(): PersistedTimelinePrefs {
  const defaults: PersistedTimelinePrefs = {
    rulerUnit: "bars",
    timecodeFps: 30,
    dualRuler: false,
    arrangementDivisionByUnit: defaultArrangementDivisions(),
    arrangementSnapEnabled: true,
    arrangementSnapMode: "smart",
    arrangementSnapReference: "absolute",
    showSections: true,
    showChords: true,
    pianoFollowsMainRuler: true,
    pianoLocalRulerUnit: "bars",
    pianoDivisionByUnit: defaultPianoDivisions(),
    pianoSnapEnabled: true,
    pianoSnapMode: "grid",
    pianoSnapReference: "absolute",
  };

  return uiSettings().timeline ?? defaults;
}

function persistPrefs(state: PersistedTimelinePrefs): void {
  const payload: PersistedTimelinePrefs = {
    rulerUnit: state.rulerUnit,
    timecodeFps: state.timecodeFps,
    dualRuler: state.dualRuler,
    arrangementDivisionByUnit: state.arrangementDivisionByUnit,
    arrangementSnapEnabled: state.arrangementSnapEnabled,
    arrangementSnapMode: state.arrangementSnapMode,
    arrangementSnapReference: state.arrangementSnapReference,
    showSections: state.showSections,
    showChords: state.showChords,
    pianoFollowsMainRuler: state.pianoFollowsMainRuler,
    pianoLocalRulerUnit: state.pianoLocalRulerUnit,
    pianoDivisionByUnit: state.pianoDivisionByUnit,
    pianoSnapEnabled: state.pianoSnapEnabled,
    pianoSnapMode: state.pianoSnapMode,
    pianoSnapReference: state.pianoSnapReference,
  };
  setUiField("timeline", payload);
}

export interface TimelinePrefsStore extends PersistedTimelinePrefs {
  setRulerUnit: (unit: RulerUnit) => void;
  setTimecodeFps: (fps: TimecodeFps) => void;
  setDualRuler: (enabled: boolean) => void;
  toggleDualRuler: () => void;

  setArrangementDivision: (unit: RulerUnit, division: RulerDivision) => void;
  setArrangementSnapEnabled: (enabled: boolean) => void;
  toggleArrangementSnap: () => void;
  setArrangementSnapMode: (mode: SnapMode) => void;
  setArrangementSnapReference: (reference: SnapReference) => void;
  setShowSections: (show: boolean) => void;
  setShowChords: (show: boolean) => void;

  setPianoFollowsMainRuler: (follows: boolean) => void;
  togglePianoFollowsMainRuler: () => void;
  setPianoLocalRulerUnit: (unit: RulerUnit) => void;
  setPianoDivision: (unit: RulerUnit, division: RulerDivision) => void;
  setPianoSnapEnabled: (enabled: boolean) => void;
  togglePianoSnap: () => void;
  setPianoSnapMode: (mode: SnapMode) => void;
  setPianoSnapReference: (reference: SnapReference) => void;
}

export const useTimelinePrefsStore = create<TimelinePrefsStore>((set) => ({
  ...loadInitialPrefs(),

  setRulerUnit: (rulerUnit) =>
    set((s) => {
      const next = { ...s, rulerUnit };
      persistPrefs(next);
      return { rulerUnit };
    }),

  setTimecodeFps: (timecodeFps) =>
    set((s) => {
      const next = { ...s, timecodeFps };
      persistPrefs(next);
      return { timecodeFps };
    }),

  setDualRuler: (dualRuler) =>
    set((s) => {
      const next = { ...s, dualRuler };
      persistPrefs(next);
      return { dualRuler };
    }),

  toggleDualRuler: () =>
    set((s) => {
      const dualRuler = !s.dualRuler;
      const next = { ...s, dualRuler };
      persistPrefs(next);
      return { dualRuler };
    }),

  setArrangementDivision: (unit, division) =>
    set((s) => {
      const normalized = normalizeDivisionForUnit(unit, division);
      const arrangementDivisionByUnit = {
        ...s.arrangementDivisionByUnit,
        [unit]: normalized,
      };
      const next = { ...s, arrangementDivisionByUnit };
      persistPrefs(next);
      return { arrangementDivisionByUnit };
    }),

  setArrangementSnapEnabled: (arrangementSnapEnabled) =>
    set((s) => {
      const next = { ...s, arrangementSnapEnabled };
      persistPrefs(next);
      return { arrangementSnapEnabled };
    }),

  toggleArrangementSnap: () =>
    set((s) => {
      const arrangementSnapEnabled = !s.arrangementSnapEnabled;
      const next = { ...s, arrangementSnapEnabled };
      persistPrefs(next);
      return { arrangementSnapEnabled };
    }),

  setArrangementSnapMode: (arrangementSnapMode) =>
    set((s) => {
      const next = { ...s, arrangementSnapMode };
      persistPrefs(next);
      return { arrangementSnapMode };
    }),

  setArrangementSnapReference: (arrangementSnapReference) =>
    set((s) => {
      const next = { ...s, arrangementSnapReference };
      persistPrefs(next);
      return { arrangementSnapReference };
    }),

  setShowSections: (showSections) =>
    set((s) => {
      const next = { ...s, showSections };
      persistPrefs(next);
      return { showSections };
    }),

  setShowChords: (showChords) =>
    set((s) => {
      const next = { ...s, showChords };
      persistPrefs(next);
      return { showChords };
    }),

  setPianoFollowsMainRuler: (pianoFollowsMainRuler) =>
    set((s) => {
      const next = { ...s, pianoFollowsMainRuler };
      persistPrefs(next);
      return { pianoFollowsMainRuler };
    }),

  togglePianoFollowsMainRuler: () =>
    set((s) => {
      const pianoFollowsMainRuler = !s.pianoFollowsMainRuler;
      const next = { ...s, pianoFollowsMainRuler };
      persistPrefs(next);
      return { pianoFollowsMainRuler };
    }),

  setPianoLocalRulerUnit: (pianoLocalRulerUnit) =>
    set((s) => {
      const next = { ...s, pianoLocalRulerUnit };
      persistPrefs(next);
      return { pianoLocalRulerUnit };
    }),

  setPianoDivision: (unit, division) =>
    set((s) => {
      const normalized = normalizeDivisionForUnit(unit, division);
      const pianoDivisionByUnit = {
        ...s.pianoDivisionByUnit,
        [unit]: normalized,
      };
      const next = { ...s, pianoDivisionByUnit };
      persistPrefs(next);
      return { pianoDivisionByUnit };
    }),

  setPianoSnapEnabled: (pianoSnapEnabled) =>
    set((s) => {
      const next = { ...s, pianoSnapEnabled };
      persistPrefs(next);
      return { pianoSnapEnabled };
    }),

  togglePianoSnap: () =>
    set((s) => {
      const pianoSnapEnabled = !s.pianoSnapEnabled;
      const next = { ...s, pianoSnapEnabled };
      persistPrefs(next);
      return { pianoSnapEnabled };
    }),

  setPianoSnapMode: (pianoSnapMode) =>
    set((s) => {
      const next = { ...s, pianoSnapMode };
      persistPrefs(next);
      return { pianoSnapMode };
    }),

  setPianoSnapReference: (pianoSnapReference) =>
    set((s) => {
      const next = { ...s, pianoSnapReference };
      persistPrefs(next);
      return { pianoSnapReference };
    }),
}));

onUiSettings(({ timeline }) => {
  if (timeline) useTimelinePrefsStore.setState(timeline);
});
