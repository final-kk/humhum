import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { ChevronRight, Loader2 } from "lucide-react";
import { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import { Select } from "./Select";

export function PulseCalibration({ measured }: { measured: (samples: number) => void }) {
  const { trackIds, trackMetaById, clipsByTrackId, clipById } = useProjectStore(
    useShallow((state) => ({
      trackIds: state.trackIds,
      trackMetaById: state.trackMetaById,
      clipsByTrackId: state.clipsByTrackId,
      clipById: state.clipById,
    }))
  );
  const audio = trackIds.flatMap((tid) => {
    const track = trackMetaById[tid];
    if (!track) return [];
    return (clipsByTrackId[tid] ?? []).flatMap((cid) => {
      const clip = clipById[cid];
      return clip && clip.content.type === "audio"
        ? [{ id: clip.id, title: `${track.name} / ${clip.name}`, start: clip.start_beat }]
        : [];
    });
  });
  const [reference, setReference] = useState("");
  const [recorded, setRecorded] = useState("");
  const [startText, setStartText] = useState("0");
  const [endText, setEndText] = useState("1");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useMessage();
  const [error, setError] = useState("");

  const clipOptions = [
    { value: "", label: tr("recording.select") },
    ...audio.map((clip) => ({ value: clip.id, label: clip.title })),
  ];

  const startNum = Number(startText);
  const endNum = Number(endText);
  const rangeValid = startText.trim() !== "" && endText.trim() !== "" && Number.isFinite(startNum) && Number.isFinite(endNum) && endNum > startNum;
  const disabledReason = !reference || !recorded
    ? tr("recording.choose")
    : reference === recorded
      ? tr("recording.different")
      : !rangeValid
        ? tr("recording.order")
        : undefined;

  return (
    <details className="studio-disclosure">
      <summary className="studio-disclosure-head">
        <span className="studio-disclosure-title">
          <ChevronRight size={13} className="studio-disclosure-chev" />
          <span>{tr("recording.calibration")}</span>
        </span>
        {audio.length < 2 && <span className="badge">{tr("recording.twoClips")}</span>}
      </summary>
      <div className="studio-disclosure-body">
        {audio.length < 2 ? (
          <div className="studio-notice" data-tone="info">
            {tr("recording.hint")}
          </div>
        ) : (
          <>
            <div className="set-row">
              <span>{tr("recording.reference")}</span>
              <Select
                label={tr("recording.reference")}
                variant="compact"
                width="190px"
                value={reference}
                options={clipOptions}
                onChange={(value) => {
                  setReference(value);
                  const at = audio.find((c) => c.id === value)?.start ?? 0;
                  setStartText(String(at));
                  setEndText(String(at + 1));
                  setError("");
                }}
              />
            </div>
            <div className="set-row">
              <span>{tr("recording.loopback")}</span>
              <Select
                label={tr("recording.loopback")}
                variant="compact"
                width="190px"
                value={recorded}
                options={clipOptions}
                onChange={(value) => {
                  setRecorded(value);
                  setError("");
                }}
              />
            </div>
            <div className="set-row">
              <span>{tr("recording.range")}</span>
              <div className="studio-inline-row">
                <input
                  className="input-box mono studio-field-num no-spin"
                  aria-label={tr("recording.start")}
                  type="number"
                  step="any"
                  value={startText}
                  onChange={(e) => setStartText(e.target.value)}
                />
                <span className="ui-text-3">–</span>
                <input
                  className="input-box mono studio-field-num no-spin"
                  aria-label={tr("recording.end")}
                  type="number"
                  step="any"
                  value={endText}
                  onChange={(e) => setEndText(e.target.value)}
                />
              </div>
            </div>
            <div className="ui-row-wrap">
              <button
                type="button"
                className="pill-btn compact"
                disabled={busy || Boolean(disabledReason)}
                title={disabledReason}
                onClick={async () => {
                  if (busy || disabledReason) return;
                  setBusy(true);
                  setError("");
                  setResult("");
                  try {
                    const reply = await bridge.controlRecording({
                      type: "measure_calibration",
                      reference_clip_id: reference,
                      recorded_clip_id: recorded,
                      range: { start_beat: startNum, end_beat: endNum },
                    });
                    const value = reply.calibration_measurement;
                    if (value) {
                      setResult(() => tr("recording.result", { delay: value.measured_delay_samples, offset: value.suggested_offset_samples }));
                      measured(value.suggested_offset_samples);
                    }
                  } catch (failure) {
                    setError(String(failure));
                  } finally {
                    setBusy(false);
                  }
                }}
              >
                {busy && <Loader2 size={12} className="vocal-spin" />}
                <span>{busy ? tr("recording.measuring") : tr("recording.measure")}</span>
              </button>
              {result && (
                <span className="badge badge-sec" role="status">
                  {result}
                </span>
              )}
            </div>
            {error && (
              <div className="studio-notice" data-tone="danger" role="alert">
                {error}
              </div>
            )}
          </>
        )}
      </div>
    </details>
  );
}
