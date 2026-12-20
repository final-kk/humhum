import { useMessage } from "../../i18n/useMessage.ts";
import { useKeymap, withActionHints } from "../../shortcuts/commands";
import { tr, useLocale } from "../../i18n/index.ts";
import { ChevronDown, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import { useTimelinePrefsStore } from "../../store/timelinePrefsStore";
import {
  barBeatToBeat,
  buildMeterMap,
  meterAt,
  musicalPosition,
  snapBeatToBar,
} from "../../types/meter";
import {
  formatRangeLabel,
  formatSpanDuration,
  type TimelineContext,
} from "../../types/timelineRuler";
import type { BeatRange } from "../../types/schema";

interface LoopDraft {
  originalStart?: number;
  originalEnd?: number;
  startBar: string;
  startBeat: string;
  endBar: string;
  endBeat: string;
}

const EMPTY_CLIP_IDS: string[] = [];

function toDraft(map: ReturnType<typeof buildMeterMap>, range: BeatRange | null | undefined): LoopDraft {
  const start = range?.start_beat ?? 0;
  const end = range?.end_beat ?? meterAt(map, start).barLength * 4;
  const s = musicalPosition(map, start);
  const e = musicalPosition(map, end);
  return {
    originalStart: start,
    originalEnd: end,
    startBar: String(s.bar),
    startBeat: String(Number(s.beat.toFixed(2))),
    endBar: String(e.bar),
    endBeat: String(Number(e.beat.toFixed(2))),
  };
}

export function LoopOptions() {
  const keymap = useKeymap();
  const locale = useLocale();
  const {
    globalContext,
    loopEnabled,
    recording,
    selectedClip,
    clipById,
    daemonSampleRate,
    executeCommand,
    controlTransport,
  } = useProjectStore(
    useShallow((s) => {
      const ids = s.selectedTrackId ? s.clipsByTrackId[s.selectedTrackId] ?? EMPTY_CLIP_IDS : EMPTY_CLIP_IDS;
      const cid = s.selectedClipId && ids.includes(s.selectedClipId) ? s.selectedClipId : undefined;
      return {
        globalContext: s.globalContext,
        loopEnabled: s.loopEnabled,
        recording: s.recording.recording,
        selectedClip: cid ? s.clipById[cid] : undefined,
        clipById: s.clipById,
        daemonSampleRate: s.daemonStatus.sample_rate || 48000,
        executeCommand: s.executeCommand,
        controlTransport: s.controlTransport,
      };
    })
  );
  const { rulerUnit, timecodeFps } = useTimelinePrefsStore(
    useShallow((s) => ({ rulerUnit: s.rulerUnit, timecodeFps: s.timecodeFps }))
  );

  const meterMap = useMemo(
    () => buildMeterMap(globalContext?.time_signatures ?? []),
    [globalContext?.time_signatures]
  );
  const timelineCtx = useMemo<TimelineContext>(
    () => ({
      meterMap,
      tempoMap: globalContext?.tempo_map ?? [],
      sampleRate: globalContext?.sample_rate || daemonSampleRate,
      timecodeFps,
    }),
    [meterMap, globalContext?.tempo_map, globalContext?.sample_rate, daemonSampleRate, timecodeFps]
  );
  const loopRegion = globalContext?.loop_region ?? null;
  const [draft, setDraft] = useState<LoopDraft>();
  const [anchor, setAnchor] = useState({ top: 0, left: 0 });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useMessage();

  useEffect(() => {
    if (!draft) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !event.isComposing) {
        setDraft(undefined);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [draft]);

  const parsedRange = useMemo(() => {
    if (!draft) return null;
    const sb = Number(draft.startBar);
    const sp = Number(draft.startBeat);
    const eb = Number(draft.endBar);
    const ep = Number(draft.endBeat);
    if (
      !Number.isInteger(sb) ||
      sb < 1 ||
      !Number.isInteger(eb) ||
      eb < 1 ||
      !Number.isFinite(sp) ||
      sp < 1 ||
      !Number.isFinite(ep) ||
      ep < 1
    ) {
      return { ok: false as const, error: tr("loop.invalid") };
    }
    const start_beat = draft.originalStart ?? barBeatToBeat(meterMap, sb, sp);
    const end_beat = draft.originalEnd ?? barBeatToBeat(meterMap, eb, ep);
    if (!Number.isFinite(start_beat) || !Number.isFinite(end_beat) || end_beat <= start_beat) {
      return { ok: false as const, error: tr("loop.order") };
    }
    return { ok: true as const, range: { start_beat, end_beat } };
  }, [draft, meterMap, locale]);

  const songEndBeat = useMemo(() => {
    const rawEnd = Math.max(
      0,
      ...Object.values(clipById).map((c) => c.start_beat + c.duration_beats),
      ...(globalContext?.sections.map((s) => s.start_beat + s.duration_beats) ?? []),
      ...(globalContext?.chord_track.map((c) => c.start_beat + c.duration_beats) ?? [])
    );
    if (rawEnd <= 1e-6) {
      return meterAt(meterMap, 0).barLength * 4;
    }
    return Math.max(meterAt(meterMap, 0).barLength, snapBeatToBar(meterMap, rawEnd, "ceil"));
  }, [clipById, globalContext?.sections, globalContext?.chord_track, meterMap]);

  const rangeLabel = loopRegion
    ? formatRangeLabel(loopRegion.start_beat, loopRegion.end_beat, rulerUnit, timelineCtx)
    : null;

  return (
    <>
      <button
        type="button"
        className={`tb-loop-range ${loopEnabled ? "active" : ""} ${rangeLabel ? "has-range" : ""}`}
        aria-expanded={!!draft}
        title={withActionHints(keymap, rangeLabel ? tr("loop.range", { range: rangeLabel }) : tr("loop.set"), "transport.locators")}
        aria-label={tr("loop.set")}
        onClick={(e) => {
          const rect = e.currentTarget.getBoundingClientRect();
          setError("");
          setAnchor({
            top: Math.max(48, Math.min(rect.bottom + 6, window.innerHeight - 340)),
            left: Math.max(12, Math.min(rect.left, window.innerWidth - 360)),
          });
          setDraft(toDraft(meterMap, loopRegion));
        }}
      >
        {rangeLabel && <span className="mono">{rangeLabel}</span>}
        <ChevronDown size={11} />
      </button>

      {draft &&
        createPortal(
          <div
            className="track-routing-backdrop"
            onPointerDown={(e) => {
              if (e.button === 0 && e.target === e.currentTarget) setDraft(undefined);
            }}
          >
            <form
              className="track-routing-pop glass-surface"
              style={anchor}
              role="dialog"
              aria-label={tr("loop.title")}
              onSubmit={async (e) => {
                e.preventDefault();
                if (recording || !parsedRange?.ok || busy) return;
                setBusy(true);
                setError("");
                try {
                  const ok = await executeCommand({
                    type: "set_loop_region",
                    loop_region: parsedRange.range,
                  });
                  if (!ok) {
                    setError(() => tr("loop.failed"));
                    return;
                  }
                  if (!loopEnabled) {
                    await controlTransport({ type: "set_loop", enabled: true, range: null });
                  }
                  setDraft(undefined);
                } catch (failure) {
                  setError(String(failure));
                } finally {
                  setBusy(false);
                }
              }}
            >
              <div className="ui-row-between">
                <strong className="ui-fs-xs">{tr("loop.title")}</strong>
                <button
                  type="button"
                  className="icon-btn compact"
                  title={tr("common.close")}
                  onClick={() => setDraft(undefined)}
                >
                  <X size={13} />
                </button>
              </div>

              {recording && (
                <div className="studio-notice" data-tone="info">
                  {tr("loop.recording")}
                </div>
              )}

              <div className="set-row">
                <span>{tr("loop.start")}</span>
                <div className="studio-inline-row">
                  <input
                    className="input-box mono studio-field-num no-spin"
                    aria-label={tr("loop.startBar")}
                    type="number"
                    min="1"
                    step="1"
                    disabled={recording}
                    value={draft.startBar}
                    onChange={(e) => setDraft({ ...draft, originalStart: undefined, startBar: e.target.value })}
                  />
                  <span className="ui-text-3">:</span>
                  <input
                    className="input-box mono studio-field-num no-spin"
                    aria-label={tr("loop.startBeat")}
                    type="number"
                    min="1"
                    step="any"
                    disabled={recording}
                    value={draft.startBeat}
                    onChange={(e) => setDraft({ ...draft, originalStart: undefined, startBeat: e.target.value })}
                  />
                </div>
              </div>

              <div className="set-row">
                <span>{tr("loop.end")}</span>
                <div className="studio-inline-row">
                  <input
                    className="input-box mono studio-field-num no-spin"
                    aria-label={tr("loop.endBar")}
                    type="number"
                    min="1"
                    step="1"
                    disabled={recording}
                    value={draft.endBar}
                    onChange={(e) => setDraft({ ...draft, originalEnd: undefined, endBar: e.target.value })}
                  />
                  <span className="ui-text-3">:</span>
                  <input
                    className="input-box mono studio-field-num no-spin"
                    aria-label={tr("loop.endBeat")}
                    type="number"
                    min="1"
                    step="any"
                    disabled={recording}
                    value={draft.endBeat}
                    onChange={(e) => setDraft({ ...draft, originalEnd: undefined, endBeat: e.target.value })}
                  />
                </div>
              </div>

              {parsedRange?.ok && (
                <div className="ui-fs-2xs ui-text-3 mono">
                  {formatRangeLabel(parsedRange.range.start_beat, parsedRange.range.end_beat, rulerUnit, timelineCtx)} ·{" "}
                  {formatSpanDuration(parsedRange.range.start_beat, parsedRange.range.end_beat, rulerUnit, timelineCtx)}
                  {rulerUnit !== "bars" && tr("loop.duration", { count: Number((parsedRange.range.end_beat - parsedRange.range.start_beat).toFixed(2)) })}
                </div>
              )}

              <div className="ui-row-wrap">
                <button
                  type="button"
                  className="pill-btn compact"
                  disabled={recording || !selectedClip}
                  onClick={() => {
                    if (!selectedClip) return;
                    setDraft(
                      toDraft(meterMap, {
                        start_beat: selectedClip.start_beat,
                        end_beat: selectedClip.start_beat + selectedClip.duration_beats,
                      })
                    );
                  }}
                >
                  {tr("loop.clip")}
                </button>
                <button
                  type="button"
                  className="pill-btn compact"
                  disabled={recording}
                  onClick={() =>
                    setDraft(toDraft(meterMap, { start_beat: 0, end_beat: songEndBeat }))
                  }
                >
                  {tr("loop.project")}
                </button>
              </div>

              {((parsedRange && !parsedRange.ok && parsedRange.error) || error) && (
                <div className="studio-notice" data-tone="danger" role="alert">
                  {(parsedRange && !parsedRange.ok ? parsedRange.error : "") || error}
                </div>
              )}

              <div className="audio-edit-footer recording-options-footer">
                <button
                  type="button"
                  className="pill-btn compact danger"
                  disabled={recording || busy || !loopRegion}
                  onClick={async () => {
                    setBusy(true);
                    setError("");
                    try {
                      const ok = await executeCommand({ type: "set_loop_region", loop_region: null });
                      if (ok && loopEnabled) {
                        await controlTransport({ type: "set_loop", enabled: false, range: null });
                      }
                      if (ok) setDraft(undefined);
                    } catch (failure) {
                      setError(String(failure));
                    } finally {
                      setBusy(false);
                    }
                  }}
                >
                  {tr("loop.clear")}
                </button>
                <div className="studio-inline-row">
                  <button type="button" className="pill-btn compact" onClick={() => setDraft(undefined)}>
                    {tr("common.close")}
                  </button>
                  <button
                    type="submit"
                    className="pill-btn compact cta"
                    disabled={recording || busy || !parsedRange?.ok}
                  >
                    {busy ? tr("loop.applying") : tr("common.apply")}
                  </button>
                </div>
              </div>
            </form>
          </div>,
          document.body
        )}
    </>
  );
}
