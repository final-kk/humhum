import { useMessage } from "../../i18n/useMessage.ts";
import { failureMessage } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { useEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent, type ReactNode } from "react";
import { Check, ChevronDown, ChevronRight, Copy, ListChecks, Play, Radio, Repeat, X } from "lucide-react";
import { copyText, item, openMenu } from "../Studio/menuActions";
import { setCycle } from "../Studio/cycle";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { BeatRange, Clip, ProjectVersion, TakeGroup, TakeSelection } from "../../types/schema";
import { StudioAudioPlayer } from "../Studio/StudioAudioPlayer";

interface Props {
  group: TakeGroup;
  trackClips: Clip[];
  index: number;
  pxPerBeat: number;
  timelineWidth: number;
  color: string;
  snapBeat(beat: number): number;
  preview(take: Clip, peaks?: number[]): ReactNode;
}

const labelBeat = (beat: number) => Number(beat.toFixed(4)).toString();
const rangeLabel = ({ start_beat, end_beat }: BeatRange) => labelBeat(start_beat) + "–" + labelBeat(end_beat) + tr("common.beatUnit");
const fullRange = (take: Clip) => ({ start_beat: take.start_beat, end_beat: take.start_beat + take.duration_beats });

export function TakeLanes({ group, trackClips, index, pxPerBeat, timelineWidth, color, snapBeat, preview }: Props) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<{
    takeId: string;
    startText: string;
    endText: string;
    fadeText: string;
    version: ProjectVersion | null;
  }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useMessage();
  const [audio, setAudio] = useState<{ src: string; label: string; head?: string }>();
  const [peaks, setPeaks] = useState<Record<string, number[]>>({});
  const [waveError, setWaveError] = useState("");
  const drag = useRef<{ takeId: string; pointer: number; x: number; anchor: number; moved: boolean } | undefined>(undefined);
  const request = useRef(0);
  const execute = useProjectStore((s) => s.executeCommand);
  const version = useProjectStore((s) => s.projectVersion);
  const tempo = useProjectStore((s) => s.globalContext?.tempo_map);
  const tempoSignature = JSON.stringify(tempo);
  const audioSignature = JSON.stringify(
    group.takes.flatMap((t) =>
      t.content.type === "audio" ? [[t.id, t.content.file_path, t.content.trim_start_sec, t.start_beat, t.duration_beats]] : []
    )
  );

  const comp = useMemo(() => {
    const events = new Map(trackClips.map((clip) => [clip.id, clip]));
    return group.comp.flatMap((segment) =>
      [segment.clip_id, ...(segment.children ?? [])].flatMap((id) => {
        const event = events.get(id);
        if (!event) return [];
        const range = {
          start_beat: Math.max(segment.selection.range.start_beat, event.start_beat),
          end_beat: Math.min(segment.selection.range.end_beat, event.start_beat + event.duration_beats),
        };
        return range.start_beat < range.end_beat ? [{ id, take_id: segment.selection.take_id, range }] : [];
      })
    );
  }, [group.comp, trackClips]);

  useEffect(() => {
    if (!open) return;
    let active = true;
    const ids = (JSON.parse(audioSignature) as [string, ...unknown[]][]).map(([id]) => id);
    const chunks = Array.from({ length: Math.ceil(ids.length / 64) }, (_, i) => ids.slice(i * 64, (i + 1) * 64));
    setWaveError("");
    void Promise.all(chunks.map((batch) => bridge.getClipWaveforms(batch, 192)))
      .then((replies) => {
        if (active) setPeaks(Object.fromEntries(replies.flatMap((reply) => reply.clips.map((c) => [c.clip_id, c.peaks]))));
      })
      .catch((reason) => {
        if (active) {
          setPeaks({});
          setWaveError(String(reason));
        }
      });
    return () => {
      active = false;
    };
  }, [open, audioSignature, tempoSignature]);

  useEffect(() => {
    if (!draft) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !event.isComposing) {
        setDraft(undefined);
        setAudio(undefined);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [draft]);

  const selected = group.takes.find((take) => take.id === draft?.takeId);
  const startNum = Number(draft?.startText);
  const endNum = Number(draft?.endText);
  const fadeNum = Number(draft?.fadeText);

  const selection: TakeSelection | undefined =
    draft && selected
      ? {
          take_id: selected.id,
          range: { start_beat: startNum, end_beat: endNum },
          crossfade_ms: fadeNum,
        }
      : undefined;

  const valid =
    !!selected &&
    !!draft &&
    draft.startText.trim() !== "" &&
    draft.endText.trim() !== "" &&
    draft.fadeText.trim() !== "" &&
    Number.isFinite(startNum) &&
    Number.isFinite(endNum) &&
    startNum >= selected.start_beat &&
    endNum <= selected.start_beat + selected.duration_beats &&
    endNum > startNum &&
    Number.isFinite(fadeNum) &&
    fadeNum >= 0;

  const place = (range: BeatRange, origin = 0) => ({
    left: (range.start_beat - origin) * pxPerBeat,
    width: (range.end_beat - range.start_beat) * pxPerBeat,
  });

  function clearPreview() {
    request.current += 1;
    setAudio(undefined);
    setError("");
  }

  function choose(take: Clip, range: BeatRange, fade = draft?.fadeText ? Number(draft.fadeText) : 0) {
    clearPreview();
    setDraft({
      takeId: take.id,
      startText: String(range.start_beat),
      endText: String(range.end_beat),
      fadeText: String(Number.isFinite(fade) && fade >= 0 ? fade : 0),
      version,
    });
  }

  function beatAt(event: PointerEvent<HTMLButtonElement>, take: Clip) {
    const offset = (event.clientX - event.currentTarget.getBoundingClientRect().left) / pxPerBeat;
    return Math.max(take.start_beat, Math.min(take.start_beat + take.duration_beats, snapBeat(take.start_beat + offset)));
  }

  function move(event: PointerEvent<HTMLButtonElement>, take: Clip) {
    const state = drag.current;
    if (!state || state.takeId !== take.id || state.pointer !== event.pointerId) return;
    if (!state.moved && Math.abs(event.clientX - state.x) < 3) return;
    state.moved = true;
    const end = beatAt(event, take);
    choose(take, { start_beat: Math.min(state.anchor, end), end_beat: Math.max(state.anchor, end) });
  }

  async function audition(compMode: boolean, target = selection) {
    if (!target || (target === selection && !valid)) return;
    const id = ++request.current;
    setError("");
    setAudio(undefined);
    setBusy(true);
    try {
      const source = compMode
        ? { type: "comp" as const, group_id: group.id, solo: true }
        : { type: "take" as const, group_id: group.id, take_id: target.take_id, solo: true };
      const reply = await bridge.auditionRange({ source, range: target.range, include_audio: true });
      if (!reply.audio_base64) throw Error(tr("takes.noAudio"));
      if (request.current === id) {
        setAudio({
          src: "data:audio/wav;base64," + reply.audio_base64,
          label: compMode ? tr("takes.comp") : tr("takes.raw"),
          head: version?.head_commit,
        });
      }
    } catch (reason) {
      if (request.current === id) setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  async function commit() {
    if (!draft || !valid || !selection) return;
    clearPreview();
    setBusy(true);
    try {
      const ok = await execute(
        {
          type: "edit_take_comp",
          operation_id: crypto.randomUUID(),
          edit: { action: "select", group_id: group.id, selection },
        },
        draft.version ?? undefined
      );
      if (ok) setDraft(undefined);
      else setError(failureMessage(useProjectStore.getState().errorMessage, "takes.failed"));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="take-group" aria-label={tr("takes.group", { index: index + 1 })} data-take-group={group.id}
      onContextMenu={e => openMenu(e, [
        [item(open ? ChevronDown : ChevronRight, tr(open ? "context.hideTakes" : "context.showTakes"),
          () => { clearPreview(); setOpen(!open); })],
        !!draft ? [
          item(Play, tr("takes.audition"), () => audition(false), { disabled: !valid || busy }),
          item(Radio, tr("takes.auditionComp"), () => audition(true), { disabled: !valid || busy }),
          item(Check, tr("takes.use"), commit, { disabled: !valid || busy }),
          item(X, tr("common.cancel"), () => { clearPreview(); setDraft(undefined); }, { disabled: busy }),
        ] : [],
      ])}>
      <div className="take-row">
        <button
          type="button"
          className="arr-corner take-label take-toggle"
          aria-expanded={open}
          onClick={() => {
            clearPreview();
            setOpen(!open);
          }}
        >
          {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}{tr("takes.count", { index: index + 1, count: group.takes.length })}
        </button>
        <div className="take-lane" style={{ width: timelineWidth }} aria-label={tr("takes.selection")}>
          {comp.map((picked) => {
            const n = group.takes.findIndex((t) => t.id === picked.take_id) + 1;
            const label = tr("takes.range", { number: n, range: rangeLabel(picked.range) });
            return (
              <span
                key={picked.id}
                className="take-comp"
                title={label}
                aria-label={label}
                style={{ ...place(picked.range), "--take-color": color } as CSSProperties}
              >
                {tr("takes.number", { number: n })}
              </span>
            );
          })}
        </div>
      </div>
      {open && (
        <>
          {group.takes.map((take, i) => {
            const range = fullRange(take);
            const title = tr("takes.details", { number: i + 1, name: take.name, range: rangeLabel(range) });
            return (
              <div className="take-row" key={take.id} data-take-id={take.id}
                onContextMenu={e => {
                  const current = selected?.id === take.id && valid && selection;
                  const play = (comp: boolean) => {
                    if (current) return audition(comp);
                    choose(take, range);
                    return audition(comp, { take_id: take.id, range, crossfade_ms: 0 });
                  };
                  openMenu(e, [
                    [item(ListChecks, tr("context.takeAll"), () => choose(take, range), { disabled: busy }),
                      !!current && item(Check, tr("takes.use"), commit, { disabled: busy })],
                    [item(Play, tr("takes.audition"), () => play(false), { disabled: busy }),
                      item(Radio, tr("takes.auditionComp"), () => play(true), { disabled: busy }),
                      item(Repeat, tr("arrangement.setLoop"), () => setCycle(current ? current.range : range),
                        { disabled: useProjectStore.getState().recording.recording })],
                    [item(Copy, tr("context.copyName"), () => copyText(take.name))],
                  ]);
                }}>
                <div className="arr-corner take-label" title={title}>
                  <strong>{tr("takes.number", { number: i + 1 })}</strong>
                  <span className="take-name">{take.name}</span>
                  <span className="mono">{rangeLabel(range)}</span>
                </div>
                <div className="take-lane" style={{ width: timelineWidth }}>
                  <button
                    type="button"
                    className="take-event"
                    aria-label={title}
                    aria-pressed={selected?.id === take.id}
                    title={tr("takes.hint")}
                    style={{ ...place(range), "--take-color": color } as CSSProperties}
                    onClick={(e) => {
                      if (!e.detail) choose(take, range);
                    }}
                    onPointerDown={(e) => {
                      if (e.button !== 0 || busy) return;
                      e.currentTarget.setPointerCapture(e.pointerId);
                      drag.current = { pointer: e.pointerId, takeId: take.id, x: e.clientX, anchor: beatAt(e, take), moved: false };
                    }}
                    onPointerMove={(e) => move(e, take)}
                    onPointerUp={(e) => {
                      if (drag.current?.pointer !== e.pointerId) return;
                      move(e, take);
                      if (!drag.current.moved) choose(take, range);
                      drag.current = undefined;
                    }}
                    onPointerCancel={() => {
                      if (drag.current?.moved) setDraft(undefined);
                      drag.current = undefined;
                    }}
                  >
                    {preview(take, peaks[take.id])}
                    {comp
                      .filter((s) => s.take_id === take.id)
                      .map((s) => (
                        <span
                          className="take-used"
                          key={s.id}
                          style={{ ...place(s.range, take.start_beat), "--take-color": color } as CSSProperties}
                          title={tr("takes.used") + rangeLabel(s.range)}
                          aria-label={tr("takes.used") + rangeLabel(s.range)}
                        />
                      ))}
                    {selected?.id === take.id && selection && valid && <span className="take-draft" style={place(selection.range, take.start_beat)} />}
                  </button>
                </div>
              </div>
            );
          })}
          {waveError && (
            <div className="take-error studio-notice" data-tone="danger" role="alert">
              {waveError}
            </div>
          )}
          {selected && draft && (
            <div className="take-actions">
              <strong>{tr("takes.number", { number: group.takes.indexOf(selected) + 1 })}</strong>
              <label className="studio-field">
                <span>{tr("common.startBeat")}</span>
                <input
                  className="input-box mono no-spin"
                  type="number"
                  step="any"
                  min={selected.start_beat}
                  max={selected.start_beat + selected.duration_beats}
                  value={draft.startText}
                  disabled={busy}
                  onChange={(e) => {
                    clearPreview();
                    setDraft({ ...draft, startText: e.target.value });
                  }}
                />
              </label>
              <label className="studio-field">
                <span>{tr("common.endBeat")}</span>
                <input
                  className="input-box mono no-spin"
                  type="number"
                  step="any"
                  min={selected.start_beat}
                  max={selected.start_beat + selected.duration_beats}
                  value={draft.endText}
                  disabled={busy}
                  onChange={(e) => {
                    clearPreview();
                    setDraft({ ...draft, endText: e.target.value });
                  }}
                />
              </label>
              {selected.content.type === "audio" && (
                <label className="studio-field">
                  <span>{tr("takes.fade")}</span>
                  <input
                    className="input-box mono no-spin"
                    type="number"
                    min="0"
                    step="any"
                    value={draft.fadeText}
                    disabled={busy}
                    onChange={(e) => {
                      clearPreview();
                      setDraft({ ...draft, fadeText: e.target.value });
                    }}
                  />
                </label>
              )}
              <button type="button" className="pill-btn compact" disabled={!valid || busy} onClick={() => void audition(false)}>
                {tr("takes.audition")}
              </button>
              <button type="button" className="pill-btn compact" disabled={!valid || busy} onClick={() => void audition(true)}>
                {tr("takes.auditionComp")}
              </button>
              <button type="button" className="pill-btn compact cta" disabled={!valid || busy} onClick={() => void commit()}>
                {tr("takes.use")}
              </button>
              <button
                type="button"
                className="pill-btn compact"
                disabled={busy}
                onClick={() => {
                  clearPreview();
                  setDraft(undefined);
                }}
              >
                {tr("common.cancel")}
              </button>
              {error && (
                <span className="badge badge-danger take-error-badge" role="alert">
                  {error}
                </span>
              )}
              {audio && audio.head === version?.head_commit && (
                <div className="take-player-wrap">
                  <StudioAudioPlayer compact autoPlay ariaLabel={audio.label} src={audio.src} />
                </div>
              )}
            </div>
          )}
        </>
      )}
    </section>
  );
}
