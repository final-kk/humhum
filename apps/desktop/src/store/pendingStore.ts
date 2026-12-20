import { create } from "zustand";
import type { Clip, ClipId, SemanticNote, TrackId } from "../types/schema";

interface PendingValueEntry {
  value: number;
  token: number;
}

interface PendingClipEntry {
  clip: Clip;
  targetTrackId: TrackId;
  token: number;
}

interface PendingNotesEntry {
  notes: SemanticNote[];
  token: number;
}

interface PendingStore {
  values: Record<string, PendingValueEntry>;
  clips: Record<ClipId, PendingClipEntry>;
  notes: Record<ClipId, PendingNotesEntry>;
  setPendingValue: (key: string, value: number, token: number) => void;
  clearPendingValue: (key: string, token?: number) => void;
  setPendingClip: (clipId: ClipId, clip: Clip, targetTrackId: TrackId, token: number) => void;
  clearPendingClip: (clipId: ClipId, token?: number) => void;
  setPendingNotes: (clipId: ClipId, notes: SemanticNote[], token: number) => void;
  clearPendingNotes: (clipId: ClipId, token?: number) => void;
  clearAllPending: () => void;
}

let nextPendingToken = 1;

export function allocatePendingToken(): number {
  return nextPendingToken++;
}

export const usePendingStore = create<PendingStore>((set) => ({
  values: {},
  clips: {},
  notes: {},

  setPendingValue: (key, value, token) =>
    set((s) => ({
      values: { ...s.values, [key]: { value, token } },
    })),

  clearPendingValue: (key, token) =>
    set((s) => {
      const existing = s.values[key];
      if (!existing || (token !== undefined && existing.token !== token)) {
        return s;
      }
      const next = { ...s.values };
      delete next[key];
      return { values: next };
    }),

  setPendingClip: (clipId, clip, targetTrackId, token) =>
    set((s) => ({
      clips: { ...s.clips, [clipId]: { clip, targetTrackId, token } },
    })),

  clearPendingClip: (clipId, token) =>
    set((s) => {
      const existing = s.clips[clipId];
      if (!existing || (token !== undefined && existing.token !== token)) {
        return s;
      }
      const next = { ...s.clips };
      delete next[clipId];
      return { clips: next };
    }),

  setPendingNotes: (clipId, notes, token) =>
    set((s) => ({
      notes: { ...s.notes, [clipId]: { notes, token } },
    })),

  clearPendingNotes: (clipId, token) =>
    set((s) => {
      const existing = s.notes[clipId];
      if (!existing || (token !== undefined && existing.token !== token)) {
        return s;
      }
      const next = { ...s.notes };
      delete next[clipId];
      return { notes: next };
    }),

  clearAllPending: () => set({ values: {}, clips: {}, notes: {} }),
}));
