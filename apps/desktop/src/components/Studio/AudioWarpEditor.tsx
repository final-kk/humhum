import { failureMessage } from "../../i18n/failure.ts";
import { currentLocale, tr } from "../../i18n/index.ts";
import { Check, Plus, RefreshCw, RotateCcw, Sparkles, Trash2, X } from "lucide-react";
import { item, openMenu, type MenuGroups } from "./menuActions";
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { AudioMediaReport, AudioWarp, Clip, ProjectVersion, TempoPoint } from "../../types/schema";
import { tempoAt } from "../../types/tempo";

type Peaks = Extract<AudioMediaReport, { type: "waveform" }>;

function locateAnchor(event: React.MouseEvent<SVGSVGElement>, draft: AudioWarp, wave: Peaks) {
  const rect = event.currentTarget.getBoundingClientRect();
  const x = event.clientX - rect.left;
  const ratio = Math.max(0, Math.min(1, x / Math.max(1, rect.width)));
  const hit = draft.anchors.findIndex((a, idx) =>
    idx > 0 && idx < draft.anchors.length - 1 &&
    Math.abs(((a.frame - wave.start_frame) / Math.max(1, wave.frame_count)) * rect.width - x) <= 7
  );
  return { hit, frame: Math.round(wave.start_frame + ratio * wave.frame_count) };
}

function WarpForm({
  clip,
  trackId,
  version,
  tempo,
  onReload,
}: {
  clip: Clip;
  trackId: string;
  version: ProjectVersion;
  tempo: TempoPoint[];
  onReload: () => void;
}) {
  const execute = useProjectStore((s) => s.executeCommand);
  const [base, setBase] = useState(version);
  const [wave, setWave] = useState<Peaks>();
  const [draft, setDraft] = useState<AudioWarp>();
  const [activeAnchor, setActiveAnchor] = useState<number | null>(null);
  const [status, setStatus] = useState<{ text: string; tone: "danger" | "success" }>();
  const [busy, setBusy] = useState(false);
  const dragIdx = useRef<number | null>(null);
  const pendingAnchorDrag = useRef<{ idx: number; frame: number; rafId: number | null } | null>(null);
  const audio = clip.content.type === "audio" ? clip.content : undefined;

  useEffect(() => {
    return () => {
      if (pendingAnchorDrag.current?.rafId != null) {
        cancelAnimationFrame(pendingAnchorDrag.current.rafId);
      }
    };
  }, []);

  useEffect(() => {
    let live = true;
    async function load() {
      const r = await bridge.inspectAudioMedia({
        type: "waveform",
        clip_id: clip.id,
        start_frame: 0,
        bins: 1500,
      });
      if (!live || r.type !== "waveform" || !audio) return;
      setWave(r);
      if (audio.warp) {
        setDraft(structuredClone(audio.warp));
        return;
      }
      const origin = tempoAt(tempo, clip.start_beat, false);
      const trim = audio.trim_start_sec;
      const times = [
        0,
        ...tempo.map((p) => p.beat - clip.start_beat).filter((b) => b > 0 && b < clip.duration_beats),
        clip.duration_beats,
      ];
      const initial = times.map((beat) => ({
        beat,
        frame: Math.min(
          r.source_frames,
          Math.round((trim + tempoAt(tempo, clip.start_beat + beat, false) - origin) * r.sample_rate)
        ),
      }));
      const last = initial[initial.length - 1];
      if (last.frame <= initial[0].frame) {
        setStatus({ get text() { return tr("warp.noAudio"); }, tone: "danger" });
        return;
      }
      const anchors = initial.filter(
        (a, i) => i === 0 || i === initial.length - 1 || (a.frame > initial[i - 1].frame && a.frame < last.frame)
      );
      setDraft({ source_rate: r.sample_rate, semitones: 0, offset_beats: 0, anchors });
    }
    void load().catch((e) => {
      if (live) setStatus({ text: String(e), tone: "danger" });
    });
    return () => {
      live = false;
    };
  }, [clip.id, audio, clip.duration_beats, clip.start_beat, tempo]);

  function addAt(frame: number) {
    if (!draft) return;
    const i = draft.anchors.findIndex((a) => a.frame > frame);
    if (i < 1 || draft.anchors[i - 1].frame === frame) return;
    const a = draft.anchors[i - 1];
    const b = draft.anchors[i];
    const beat = a.beat + ((frame - a.frame) / (b.frame - a.frame)) * (b.beat - a.beat);
    setDraft({
      ...draft,
      anchors: [...draft.anchors.slice(0, i), { frame, beat }, ...draft.anchors.slice(i)],
    });
    setStatus(undefined);
  }

  function propose() {
    if (!draft || !wave) return;
    const mags = wave.extrema.map(([a, b]) => Math.max(Math.abs(a), Math.abs(b)));
    const peaks = mags
      .map((x, i) => ({ i, strength: x - (mags[i - 1] ?? x) }))
      .filter((p) => p.strength > 0.05)
      .sort((a, b) => b.strength - a.strength);
    const anchors = [...draft.anchors];
    let added = 0;
    for (const p of peaks) {
      const frame = Math.round(wave.start_frame + (p.i / mags.length) * wave.frame_count);
      const i = anchors.findIndex((a) => a.frame > frame);
      if (i < 1 || anchors.some((a) => Math.abs(a.frame - frame) < wave.sample_rate * 0.08)) continue;
      const a = anchors[i - 1];
      const b = anchors[i];
      anchors.splice(i, 0, {
        frame,
        beat: a.beat + ((frame - a.frame) / (b.frame - a.frame)) * (b.beat - a.beat),
      });
      added++;
      if (added >= 12) break;
    }
    setDraft({ ...draft, anchors });
    if (added === 0) setStatus({ get text() { return tr("warp.noTransients"); }, tone: "danger" });
    else setStatus(undefined);
  }

  const stale =
    base.session_id !== version.session_id || base.branch !== version.branch || base.sequence !== version.sequence;

  const nonMonotonic = Boolean(
    draft?.anchors.some((a, i) => i > 0 && (!Number.isFinite(a.beat) || a.beat <= draft.anchors[i - 1].beat))
  );

  async function apply(warp: AudioWarp | null) {
    if (warp && nonMonotonic) return;
    setBusy(true);
    setStatus(undefined);
    const fullMap =
      !audio?.source_window &&
      (!audio?.warp ||
        (audio.warp.offset_beats === 0 && Math.abs(audio.warp.anchors.at(-1)!.beat - clip.duration_beats) < 1e-7));
    let duration = warp && fullMap ? warp.anchors.at(-1)!.beat : undefined;
    if (!warp && fullMap && audio?.warp) {
      const { anchors, source_rate } = audio.warp;
      const length = (anchors.at(-1)!.frame - anchors[0].frame) / source_rate;
      duration = tempoAt(tempo, tempoAt(tempo, clip.start_beat, false) + length, true) - clip.start_beat;
    }
    try {
      if (
        await execute(
          { type: "set_audio_warp", track_id: trackId, clip_id: clip.id, warp, duration_beats: duration },
          base
        )
      ) {
        const latest = useProjectStore.getState().projectVersion;
        if (latest) setBase(latest);
        setStatus({ get text() { return warp ? tr("warp.applied") : tr("warp.restored"); }, tone: "success" });
      } else {
        const message = failureMessage(useProjectStore.getState().errorMessage, "warp.error");
        setStatus({ get text() { return message(); }, tone: "danger" });
      }
    } finally {
      setBusy(false);
    }
  }

  function removeAnchor(index: number) {
    if (!draft || index <= 0 || index >= draft.anchors.length - 1) return;
    setDraft({ ...draft, anchors: draft.anchors.filter((_, j) => j !== index) });
  }

  function clearAnchors() {
    if (draft) setDraft({ ...draft, anchors: [draft.anchors[0], draft.anchors[draft.anchors.length - 1]] });
  }

  function warpMenu(hit: number, frame?: number): MenuGroups {
    if (!draft) return [];
    const disabled = busy || stale;
    return [
      [
        frame !== undefined && hit < 0 && item(Plus, tr("context.addAnchor"), () => addAt(frame), {
          disabled: disabled || frame <= draft.anchors[0].frame || frame >= draft.anchors[draft.anchors.length - 1].frame,
        }),
        item(Sparkles, tr("warp.suggest"), propose, { disabled }),
        item(Check, tr("warp.apply"), () => apply(draft), { disabled: disabled || nonMonotonic }),
      ],
      [
        hit > 0 && hit < draft.anchors.length - 1 && item(Trash2, tr("warp.remove"), () => removeAnchor(hit), { danger: true, disabled }),
        draft.anchors.length > 2 && item(Trash2, tr("warp.clear"), clearAnchors, { danger: true, disabled }),
        !!audio?.warp && item(RotateCcw, tr("warp.restore"), () => apply(null), { danger: true, disabled }),
      ],
    ];
  }

  const anchorX = (frame: number) =>
    wave && wave.frame_count > 0 ? ((frame - wave.start_frame) / wave.frame_count) * wave.extrema.length : 0;

  return (
    <>
      {status && (
        <div className="studio-notice" data-tone={status.tone} role="alert">
          {status.text}
        </div>
      )}

      {!wave && !status && <div className="shimmer-bar warp-wave-skeleton" />}

      {wave && draft && (
        <>
          <div className="warp-wave-wrap">
            <div className="ui-row-between ui-fs-2xs ui-text-2">
              <span>{tr("warp.waveform")}</span>
              <div className="creation-inline-meta">
                <span className="mono">
                  {tr("warp.markers", { rate: wave.sample_rate.toLocaleString(currentLocale()), count: draft.anchors.length })}
                </span>
                <button type="button" className="pill-btn compact" onClick={onReload}>
                  <RefreshCw size={11} />
                  <span>{tr("warp.load")}</span>
                </button>
              </div>
            </div>
            <svg
              className="warp-wave"
              viewBox={`0 0 ${wave.extrema.length} 80`}
              preserveAspectRatio="none"
              role="img"
              aria-label={tr("warp.waveformHint")}
              onContextMenu={event => {
                const { hit, frame } = locateAnchor(event, draft, wave);
                openMenu(event, warpMenu(hit, frame));
              }}
              onPointerDown={(e) => {
                if (e.button !== 0 || busy || stale) return;
                const { hit, frame } = locateAnchor(e, draft, wave);
                if (hit > 0) {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  dragIdx.current = hit;
                  setActiveAnchor(hit);
                  return;
                }
                addAt(frame);
              }}
              onPointerMove={(e) => {
                const idx = dragIdx.current;
                if (idx == null) return;
                const r = e.currentTarget.getBoundingClientRect();
                const ratio = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
                const rawFrame = Math.round(wave.start_frame + ratio * wave.frame_count);
                const lo = draft.anchors[idx - 1].frame + 1;
                const hi = draft.anchors[idx + 1].frame - 1;
                const clamped = Math.max(lo, Math.min(hi, rawFrame));
                const currentFrame = pendingAnchorDrag.current?.idx === idx ? pendingAnchorDrag.current.frame : draft.anchors[idx].frame;
                if (clamped === currentFrame) return;
                if (pendingAnchorDrag.current && pendingAnchorDrag.current.idx === idx) {
                  pendingAnchorDrag.current.frame = clamped;
                } else {
                  pendingAnchorDrag.current = { idx, frame: clamped, rafId: null };
                }
                const pending = pendingAnchorDrag.current;
                if (pending.rafId === null) {
                  pending.rafId = requestAnimationFrame(() => {
                    pending.rafId = null;
                    const targetFrame = pending.frame;
                    const targetIdx = pending.idx;
                    setDraft((cur) =>
                      cur
                        ? {
                            ...cur,
                            anchors: cur.anchors.map((a, i) => (i === targetIdx ? { ...a, frame: targetFrame } : a)),
                          }
                        : cur
                    );
                  });
                }
              }}
              onPointerUp={(e) => {
                if (dragIdx.current != null && e.currentTarget.hasPointerCapture(e.pointerId)) {
                  e.currentTarget.releasePointerCapture(e.pointerId);
                }
                const pending = pendingAnchorDrag.current;
                pendingAnchorDrag.current = null;
                dragIdx.current = null;
                if (pending) {
                  if (pending.rafId !== null) cancelAnimationFrame(pending.rafId);
                  setDraft((cur) =>
                    cur
                      ? {
                          ...cur,
                          anchors: cur.anchors.map((a, i) => (i === pending.idx ? { ...a, frame: pending.frame } : a)),
                        }
                      : cur
                  );
                }
              }}
              onPointerCancel={() => {
                if (pendingAnchorDrag.current?.rafId != null) {
                  cancelAnimationFrame(pendingAnchorDrag.current.rafId);
                }
                pendingAnchorDrag.current = null;
                dragIdx.current = null;
              }}
            >
              <path
                stroke="currentColor"
                d={wave.extrema.map(([a, b], i) => `M${i} ${40 - 40 * a}V${40 - 40 * b}`).join(" ")}
              />
              {draft.anchors.map((a, i) => {
                const x = anchorX(a.frame);
                const isActive = activeAnchor === i;
                return (
                  <g key={i}>
                    <line
                      x1={x}
                      x2={x}
                      y1="0"
                      y2="80"
                      stroke={isActive ? "var(--sig-danger)" : "var(--sig-warn)"}
                      strokeWidth={isActive ? "3" : "2"}
                      vectorEffect="non-scaling-stroke"
                    />
                  </g>
                );
              })}
            </svg>
          </div>

          <div className="set-group" aria-disabled={busy || stale}>
            <div className="creation-controls-row creation-controls-between">
              <strong className="ui-fs-xs">{tr("warp.mapping")}</strong>
              <div className="creation-controls-row">
                {draft.anchors.length > 2 && (
                  <button
                    type="button"
                    className="pill-btn compact"
                    disabled={busy || stale}
                    onClick={clearAnchors}
                  >
                    <Trash2 size={11} />
                    <span>{tr("warp.clear")}</span>
                  </button>
                )}
                <button type="button" className="pill-btn compact" disabled={busy || stale} onClick={propose}>
                  <Sparkles size={11} />
                  <span>{tr("warp.suggest")}</span>
                </button>
              </div>
            </div>

            <div className="warp-anchor-list">
              {draft.anchors.map((a, i) => (
                <div
                  key={i}
                  className={`warp-anchor-chip ${activeAnchor === i ? "active" : ""}`}
                  onContextMenu={event => openMenu(event, warpMenu(i))}
                  title={tr("warp.frame", { frame: a.frame })}
                  onMouseEnter={() => setActiveAnchor(i)}
                  onMouseLeave={() => setActiveAnchor(null)}
                >
                  <span className="mono ui-text-2">
                    {(a.frame / draft.source_rate).toFixed(2)}s →
                  </span>
                  <input
                    className="input-box mono no-spin"
                    type="number"
                    step="0.01"
                    value={a.beat}
                    disabled={busy || stale || i === 0}
                    aria-label={tr("warp.target", { index: i + 1 })}
                    onFocus={() => setActiveAnchor(i)}
                    onBlur={() => setActiveAnchor(null)}
                    onChange={(e) => {
                      if (!Number.isFinite(e.target.valueAsNumber)) return;
                      const anchors = draft.anchors.map((entry, j) =>
                        j === i ? { ...entry, beat: e.target.valueAsNumber } : entry
                      );
                      setDraft({ ...draft, anchors });
                    }}
                  />
                  {i > 0 && i < draft.anchors.length - 1 && (
                    <button
                      type="button"
                      className="icon-btn xs danger"
                      aria-label={tr("warp.remove")}
                      title={tr("warp.remove")}
                      disabled={busy || stale}
                      onClick={() => removeAnchor(i)}
                    >
                      <X size={11} />
                    </button>
                  )}
                </div>
              ))}
            </div>

            {nonMonotonic && (
              <div className="studio-notice" data-tone="warn">
                {tr("warp.ascending")}
              </div>
            )}

            <div className="creation-controls-row creation-controls-between creation-footer-divider">
              <div className="creation-controls-row">
                <label className="studio-field">
                  <span>{tr("warp.transpose")}</span>
                  <input
                    className="input-box mono studio-field-num no-spin"
                    type="number"
                    min="-48"
                    max="48"
                    step="0.1"
                    disabled={busy || stale}
                    value={draft.semitones}
                    onChange={(e) => {
                      if (Number.isFinite(e.target.valueAsNumber)) {
                        setDraft({ ...draft, semitones: e.target.valueAsNumber });
                      }
                    }}
                  />
                </label>
                {([-12, -1, 0, 1, 12] as const).map((step) => (
                  <button
                    key={step}
                    type="button"
                    className="pill-btn compact"
                    disabled={busy || stale}
                    onClick={() =>
                      setDraft({
                        ...draft,
                        semitones:
                          step === 0 ? 0 : Math.max(-48, Math.min(48, Number((draft.semitones + step).toFixed(1)))),
                      })
                    }
                  >
                    {step === 0 ? tr("warp.zero") : step > 0 ? `+${step}` : String(step)}
                  </button>
                ))}
              </div>

              <div className="creation-controls-row">
                {audio?.warp && (
                  <button type="button" className="pill-btn danger" disabled={busy || stale} onClick={() => void apply(null)}>
                    <RotateCcw size={12} />
                    <span>{tr("warp.restore")}</span>
                  </button>
                )}
                <button type="button" className="pill-btn cta" disabled={busy || stale || nonMonotonic} onClick={() => void apply(draft)}>
                  <Check size={13} />
                  <span>{tr("warp.apply")}</span>
                </button>
              </div>
            </div>
          </div>

          {stale && (
            <div className="studio-notice" data-tone="warn">
              {tr("warp.stale")}
            </div>
          )}
        </>
      )}
    </>
  );
}

export function AudioWarpEditor() {
  const s = useProjectStore(
    useShallow((state) => {
      const tId = state.selectedTrackId;
      const cId = state.selectedClipId;
      return {
        hasProject: Boolean(state.project),
        projectVersion: state.projectVersion,
        track: tId ? state.trackMetaById[tId] : undefined,
        clip: tId && cId && Boolean(state.clipsByTrackId[tId]?.includes(cId)) ? state.clipById[cId] : undefined,
        tempoMap: state.globalContext?.tempo_map,
      };
    })
  );
  const [reload, setReload] = useState(0);
  const track = s.track;
  const clip = s.clip;
  return (
    <div className="creation-panel">
      {track && clip?.content.type === "audio" && s.projectVersion && s.hasProject && s.tempoMap ? (
        <WarpForm
          key={clip.id + "-" + reload}
          trackId={track.id}
          clip={clip}
          version={s.projectVersion}
          tempo={s.tempoMap}
          onReload={() => setReload((v) => v + 1)}
        />
      ) : (
        <div className="set-group">
          <div className="studio-empty">{tr("warp.select")}</div>
        </div>
      )}
    </div>
  );
}
