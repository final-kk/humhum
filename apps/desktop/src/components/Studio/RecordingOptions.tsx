import { tr } from "../../i18n/index.ts";
import { SlidersHorizontal, X } from "lucide-react";
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { useProjectStore } from "../../store/projectStore";
import type { BeatRange, RecordingOptions as Options } from "../../types/schema";
import { Switch } from "./Switch";

const defaults: Options = { count_in_bars: 0, preroll_beats: 0, cycle: null, punch: null };

interface DraftState {
  countIn: string;
  preroll: string;
  punchEnabled: boolean;
  punchStart: string;
  punchEnd: string;
  cycleEnabled: boolean;
  cycleStart: string;
  cycleEnd: string;
}

function toDraft(opt: Options, loop?: BeatRange | null): DraftState {
  return {
    countIn: String(opt.count_in_bars),
    preroll: String(opt.preroll_beats),
    punchEnabled: !!opt.punch,
    punchStart: String(opt.punch?.start_beat ?? loop?.start_beat ?? 0),
    punchEnd: String(opt.punch?.end_beat ?? loop?.end_beat ?? 4),
    cycleEnabled: !!opt.cycle,
    cycleStart: String(opt.cycle?.start_beat ?? loop?.start_beat ?? 0),
    cycleEnd: String(opt.cycle?.end_beat ?? loop?.end_beat ?? 4),
  };
}

export function RecordingOptions() {
  const recording = useProjectStore((state) => state.recording);
  const loop = useProjectStore((state) => state.globalContext?.loop_region);
  const control = useProjectStore((state) => state.controlRecording);
  const [draft, setDraft] = useState<DraftState>();
  const [anchor, setAnchor] = useState({ top: 0, left: 0 });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const active = recording.options;
  const hasCustomOptions =
    !!active && (active.count_in_bars > 0 || active.preroll_beats > 0 || !!active.cycle || !!active.punch);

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

  const countInNum = Number(draft?.countIn);
  const prerollNum = Number(draft?.preroll);
  const punchStartNum = Number(draft?.punchStart);
  const punchEndNum = Number(draft?.punchEnd);
  const cycleStartNum = Number(draft?.cycleStart);
  const cycleEndNum = Number(draft?.cycleEnd);

  const countInValid = !!draft && draft.countIn.trim() !== "" && Number.isInteger(countInNum) && countInNum >= 0 && countInNum <= 16;
  const prerollValid = !!draft && draft.preroll.trim() !== "" && Number.isFinite(prerollNum) && prerollNum >= 0 && prerollNum <= 256;
  const punchValid =
    !draft?.punchEnabled ||
    (draft.punchStart.trim() !== "" &&
      draft.punchEnd.trim() !== "" &&
      Number.isFinite(punchStartNum) &&
      Number.isFinite(punchEndNum) &&
      punchStartNum >= 0 &&
      punchEndNum > punchStartNum);
  const cycleValid =
    !draft?.cycleEnabled ||
    (draft.cycleStart.trim() !== "" &&
      draft.cycleEnd.trim() !== "" &&
      Number.isFinite(cycleStartNum) &&
      Number.isFinite(cycleEndNum) &&
      cycleStartNum >= 0 &&
      cycleEndNum > cycleStartNum);

  const validationError = !draft
    ? ""
    : !countInValid
      ? tr("recording.countInRange")
      : !prerollValid
        ? tr("recording.preRollRange")
        : !punchValid
          ? tr("recording.punchOrder")
          : !cycleValid
            ? tr("recording.loopOrder")
            : "";

  const rangeRow = (kind: "punch" | "cycle", label: string) => {
    if (!draft) return null;
    const enabled = kind === "punch" ? draft.punchEnabled : draft.cycleEnabled;
    const startKey = kind === "punch" ? "punchStart" : "cycleStart";
    const endKey = kind === "punch" ? "punchEnd" : "cycleEnd";
    return (
      <div className="ui-col-tight">
        <div className="set-row">
          <span>{label}</span>
          <div className="studio-inline-row">
            {enabled && loop && !recording.recording && (
              <button
                type="button"
                className="pill-btn compact"
                onClick={() =>
                  setDraft({
                    ...draft,
                    [startKey]: String(loop.start_beat),
                    [endKey]: String(loop.end_beat),
                  })
                }
              >
                {tr("recording.syncLoop")}
              </button>
            )}
            <Switch
              aria-label={label}
              disabled={recording.recording}
              checked={enabled}
              onChange={(checked) =>
                setDraft({
                  ...draft,
                  [kind === "punch" ? "punchEnabled" : "cycleEnabled"]: checked,
                })
              }
            />
          </div>
        </div>
        {enabled && (
          <div className="ui-row-end">
            <label className="studio-field">
              <span>{tr("common.startBeat")}</span>
              <input
                className="input-box mono studio-field-num no-spin"
                aria-label={tr("recording.startLabel", { label })}
                type="number"
                min="0"
                step="any"
                disabled={recording.recording}
                value={draft[startKey]}
                onChange={(e) => setDraft({ ...draft, [startKey]: e.target.value })}
              />
            </label>
            <label className="studio-field">
              <span>{tr("common.endBeat")}</span>
              <input
                className="input-box mono studio-field-num no-spin"
                aria-label={tr("recording.endLabel", { label })}
                type="number"
                min="0"
                step="any"
                disabled={recording.recording}
                value={draft[endKey]}
                onChange={(e) => setDraft({ ...draft, [endKey]: e.target.value })}
              />
            </label>
          </div>
        )}
      </div>
    );
  };

  return (
    <>
      <button
        className={`tb-icon-btn ${hasCustomOptions ? "active" : ""}`}
        type="button"
        title={recording.recording ? tr("recording.view") : tr("recording.hintOptions")}
        aria-label={tr("recording.settings")}
        aria-expanded={!!draft}
        onClick={(e) => {
          const rect = e.currentTarget.getBoundingClientRect();
          setError("");
          setAnchor({
            top: Math.max(48, Math.min(rect.bottom + 6, window.innerHeight - 360)),
            left: Math.max(12, Math.min(rect.left, window.innerWidth - 372)),
          });
          setDraft(toDraft(recording.options ?? defaults, loop));
        }}
      >
        <SlidersHorizontal size={14} />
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
              aria-label={tr("recording.settings")}
              onSubmit={async (e) => {
                e.preventDefault();
                if (recording.recording || validationError || busy) return;
                setBusy(true);
                setError("");
                try {
                  await control({
                    type: "set_options",
                    options: {
                      count_in_bars: countInNum,
                      preroll_beats: prerollNum,
                      punch: draft.punchEnabled ? { start_beat: punchStartNum, end_beat: punchEndNum } : null,
                      cycle: draft.cycleEnabled ? { start_beat: cycleStartNum, end_beat: cycleEndNum } : null,
                    },
                  });
                  setDraft(undefined);
                } catch (failure) {
                  setError(String(failure));
                } finally {
                  setBusy(false);
                }
              }}
            >
              <div className="ui-row-between">
                <strong className="ui-fs-xs">{tr("recording.options")}</strong>
                <button
                  type="button"
                  className="icon-btn compact"
                  title={tr("common.close")}
                  onClick={() => setDraft(undefined)}
                >
                  <X size={13} />
                </button>
              </div>

              {recording.recording && (
                <div className="studio-notice" data-tone="info">
                  {tr("recording.readOnly")}
                </div>
              )}

              <label className="set-row">
                <span>{tr("recording.countIn")}</span>
                <input
                  className="input-box mono studio-field-num no-spin"
                  type="number"
                  min="0"
                  max="16"
                  step="1"
                  disabled={recording.recording}
                  value={draft.countIn}
                  onChange={(e) => setDraft({ ...draft, countIn: e.target.value })}
                />
              </label>

              <label className="set-row">
                <span>{tr("recording.preRoll")}</span>
                <input
                  className="input-box mono studio-field-num no-spin"
                  type="number"
                  min="0"
                  max="256"
                  step="any"
                  disabled={recording.recording}
                  value={draft.preroll}
                  onChange={(e) => setDraft({ ...draft, preroll: e.target.value })}
                />
              </label>

              {rangeRow("punch", tr("recording.punch"))}
              {rangeRow("cycle", tr("recording.loop"))}

              {(validationError || error) && (
                <div className="studio-notice" data-tone="danger" role="alert">
                  {validationError || error}
                </div>
              )}

              <div className="audio-edit-footer recording-options-footer">
                <button
                  type="button"
                  className="pill-btn compact"
                  disabled={recording.recording || busy}
                  onClick={() => setDraft(toDraft(defaults, loop))}
                >
                  {tr("models.reset")}
                </button>
                <div className="studio-inline-row">
                  <button type="button" className="pill-btn compact" onClick={() => setDraft(undefined)}>
                    {tr("common.close")}
                  </button>
                  <button type="submit" className="pill-btn compact cta" disabled={recording.recording || busy || Boolean(validationError)}>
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
