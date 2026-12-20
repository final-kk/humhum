import { useEffect, useMemo, useState, useRef, type PointerEvent } from "react";
import { createPortal } from "react-dom";
import { tr } from "../../i18n/index";
import { bridge } from "../../services/bridge";
import { beatToSeconds, secondsToBeat, type TimelineContext } from "../../types/timelineRuler";
import type {
  SemanticNote,
  VocalScore,
  VocalSetup,
  VocalVoiceInfo,
  VocalRegion,
  VocalParameter,
  VocalEdit,
  VocalTraces,
  VocalPhrase,
  VocalTake,
  VocalPoint,
} from "../../types/schema";
import { PARAMETERS } from "./VocalControls";
import { useProjectStore } from "../../store/projectStore";
import { availableLanes, takeScopes } from "./vocalLanes";

type Props = {
  trackId: string;
  clipId: string;
  info: VocalVoiceInfo;
  notes: SemanticNote[];
  selected: SemanticNote[];
  phrases: VocalPhrase[];
  score?: VocalScore;
  overlay: SVGGElement | null;
  width: number;
  height: number;
  keyWidth: number;
  zoom: number;
  row: number;
  top: number;
  ruler: number;
  left: number;
  start: number;
  bounds: number;
  tempo: TimelineContext["tempoMap"];
  velocity: boolean;
  onVelocity: (v: boolean) => void;
};
type Trace = { beats: number[]; data: VocalTraces };
type Write = (...edits: VocalEdit[]) => void;
const clamp = (x: number, a: number, b: number) => Math.max(a, Math.min(x, b));
const channels: Partial<Record<VocalParameter, [number, number]>> = {
  pitch_expression: [0, 1],
  speaker_mix: [0, 1],
  pronunciation_speed: [0.5, 2],
  formant_semitones: [-6, 6],
  gain_db: [-24, 12],
  pitch_cents: [-300, 300],
};
function Controls({
  info,
  score,
  selected,
  write,
  listen,
}: {
  listen: (id: string, take: VocalTake | null) => void;
  info: VocalVoiceInfo;
  score?: VocalScore;
  selected: SemanticNote[];
  write: Write;
}) {
  const c = info.capabilities!;
  const setup = score?.tuning?.setup ?? {};
  const [s, set] = useState<VocalSetup>(setup);
  const [breath, air] = useState(120);
  const first = selected[0],
    last = selected.at(-1);
  const active = score?.tuning?.takes[first?.id];
  const scopes = takeScopes(c, setup);
  const [scope, choose] = useState<VocalTake["scope"]>("both");
  const current = scopes.includes(scope) ? scope : scopes[0];
  const [seed, setSeed] = useState(1);
  useEffect(() => set(score?.tuning?.setup ?? {}), [score?.tuning?.setup]);
  useEffect(() => {
    air(score?.tuning?.breaths[first?.id] ?? 120);
    setSeed(active?.seed ?? 1);
    if (active) choose(active.scope);
  }, [score?.tuning?.breaths, first?.id, active]);
  const number = (k: Exclude<keyof VocalSetup, "speaker_weights">, min: number, max: number, def: number) => (
    <label>
      {tr(`vocal.${k}`)}{" "}
      <input
        type="number"
        className="input-box hh-num"
        min={min}
        max={max}
        value={Number(s[k] ?? def)}
        onChange={(e) => set({ ...s, [k]: Number(e.target.value) })}
      />
    </label>
  );
  const option = (k: "speaker" | "blend" | "vocoder", values: string[]) => (
    <label>
      {tr(`vocal.${k}`)}{" "}
      <select
        className="input-box vocal-input"
        value={s[k] ?? ""}
        onChange={(e) => set({ ...s, [k]: e.target.value || undefined })}
      >
        <option value="">{tr("vocal.default")}</option>
        {values.map((v) => (
          <option key={v}>{v}</option>
        ))}
      </select>
    </label>
  );
  const check = (k: "tone_only" | "score_pitch" | "manual_variance") => (
    <label>
      <input type="checkbox" checked={Boolean(s[k])} onChange={(e) => set({ ...s, [k]: e.target.checked })} />
      {tr(`vocal.${k}`)}
    </label>
  );
  const tone = info.parameters.some((x) => ["energy_db", "breathiness_db", "tension_db"].includes(x));
  const candidate = (n: number) => (n ? { scope: current, seed: n, end_note_id: last!.id } : null);
  const take = (n: number) => write({ type: "set_take", note_id: first.id, take: candidate(n) });
  return (
    <div className="hh-options">
      <div className="vocal-section">
        {c.speakers.length > 1 && (
          <>
            {!Object.keys(s.speaker_weights ?? {}).length && option("speaker", c.speakers)}
            <details>
              <summary>{tr("vocal.weights")}</summary>
              {c.speakers.map((id) => (
                <label key={id}>
                  {id}{" "}
                  <input
                    type="number"
                    className="input-box hh-num"
                    min={0}
                    max={1000}
                    value={s.speaker_weights?.[id] ?? 0}
                    onChange={(e) => {
                      const map = { ...s.speaker_weights };
                      const n = Number(e.target.value);
                      if (n > 0) map[id] = n;
                      else delete map[id];
                      set({ ...s, speaker_weights: map });
                    }}
                  />
                </label>
              ))}
            </details>
            {option("blend", c.speakers)}
          </>
        )}
        {c.pitch && check("score_pitch")}
        {!!c.predicted.length && check("manual_variance")}
        {tone && (
          <>
            {number("intensity_percent", 0, 100, 0)}
            {check("tone_only")}
          </>
        )}
        {c.steps && (
          <>
            {[5, 10, 20].map((n, i) => (
              <button
                key={n}
                className={"pill-btn compact" + ((s.steps ?? 10) === n ? " active" : "")}
                onClick={() => set({ ...s, steps: n, ...(c.prediction_steps ? { prediction_steps: [4, 8, 16][i] } : {}) })}
              >
                {tr((["vocal.quick", "vocal.normal", "vocal.high"] as const)[i])}
              </button>
            ))}
            {number("steps", 1, 100, 10)}
          </>
        )}
        {c.speedup && number("speedup", 1, 1000, 50)}
        {c.prediction_steps && number("prediction_steps", 1, 100, 8)}
        {c.max_depth_permille != null && number("depth_permille", 0, c.max_depth_permille, c.max_depth_permille)}
        {c.seeded && number("seed", 0, 16777214, 0)}
        {c.vocoders.length > 0 && option("vocoder", c.vocoders)}
        {number("split_ms", 50, 10000, 250)}
        {number("padding_ms", 20, 2000, 200)}
        {number("max_preroll_ms", 0, 1000, 160)}
        {number("max_overlap_ms", 0, 1000, 60)}
        <button className="pill-btn compact active" onClick={() => write({ type: "set_setup", setup: s })}>
          {tr("vocal.applySetup")}
        </button>
      </div>
      {first && (
        <div className="vocal-bar-group">
          {c.breath && (
            <>
              <label>
                {tr("vocal.ap")}{" "}
                <input
                  type="number"
                  className="input-box hh-num"
                  value={breath}
                  min={0}
                  max={5000}
                  onChange={(e) => air(Number(e.target.value))}
                />
              </label>
              <button
                className="pill-btn compact"
                onClick={() => write({ type: "set_breath", note_id: first.id, duration_ms: breath })}
              >
                {tr("vocal.setBreath")}
              </button>
            </>
          )}
          {current && (
            <>
              <label>
                {tr("vocal.retake")}{" "}
                <select
                  className="input-box vocal-input"
                  value={current}
                  onChange={(e) => choose(e.target.value as VocalTake["scope"])}
                >
                  {scopes.map((x) => (
                    <option key={x} value={x}>
                      {tr(`vocal.scope${x}`)}
                    </option>
                  ))}
                </select>
              </label>
              {[0, 1, 2, 3].map((n) => (
                <button
                  key={n}
                  className={"pill-btn compact" + ((active?.seed ?? 0) === n ? " active" : "")}
                  onClick={() => {
                    setSeed(n);
                    listen(first.id, candidate(n));
                  }}
                >
                  ▶ {n ? tr("vocal.candidate", { n }) : tr("vocal.original")}
                </button>
              ))}
              <input
                aria-label={tr("vocal.seed")}
                className="input-box hh-num"
                type="number"
                min={0}
                max={16777214}
                value={seed}
                onChange={(e) => setSeed(Number(e.target.value))}
              />
              <button className="pill-btn compact" onClick={() => take(seed)}>
                {tr("vocal.chooseTake")}
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
}
export function VocalLane(p: Props) {
  const { info, clipId, trackId, phrases, notes, score, width, keyWidth, zoom, bounds, tempo } = p;
  const version = useProjectStore((s) => s.projectVersion);
  const [chosen, pick] = useState<VocalParameter>("pitch_cents");
  const [requestedAbsolute, setAbsolute] = useState(false),
    [draw, setDraw] = useState(false),
    [phones, setPhones] = useState(true),
    [settings, setSettings] = useState(false);
  const [traces, show] = useState<Trace[]>([]),
    [error, setError] = useState("");
  const [stroke, preview] = useState<VocalPoint[]>([]);
  const [height, resize] = useState(86),
    [fade, setFade] = useState(0);
  const [tool, setTool] = useState<"pen" | "line" | "erase" | "nodes">("pen");
  const last = useRef<VocalPoint[]>([]);
  const selected = p.selected.slice().sort((a, b) => a.start_beat - b.start_beat);
  const keys = availableLanes(info, score?.tuning?.setup);
  const k = keys.includes(chosen) ? chosen : keys[0];
  const pitch = k === "pitch_cents";
  const absolute = requestedAbsolute || (!pitch && !info.capabilities?.predicted.includes(k));
  const x = (b: number) => keyWidth + (b - p.left) * zoom;
  const y = (m: number) => p.ruler + (p.top - m + 0.5) * p.row;
  const toBeat = (px: number) => clamp(p.left + (px - keyWidth) / zoom, 0, bounds);
  const write: Write = (...edits) => {
    if (edits.length)
      void useProjectStore
        .getState()
        .executeCommand({ type: "apply_vocal_edits", track_id: trackId, clip_id: clipId, edits }, version ?? undefined);
  };
  const visible = phrases.filter(
    (f) =>
      f.status === "ready" &&
      f.phrase_id &&
      f.start_beat! <= p.start + p.left + width / zoom &&
      f.end_beat! >= p.start + p.left,
  );
  const signature = visible.map((f) => f.phrase_id + ":" + f.start_beat).join(",");
  useEffect(() => {
    let stale = false;
    show([]);
    setError("");
    void Promise.all(
      visible.map(async (f) => {
        const resp = await bridge.vocalOperation({
          type: "traces",
          track_id: trackId,
          clip_id: clipId,
          query: {
            phrase_id: f.phrase_id!,
            max_points: 8192,
            end_seconds: beatToSeconds(tempo, f.end_beat!) - beatToSeconds(tempo, f.start_beat!),
          },
        });
        const data = resp.traces;
        if (!data) throw Error(tr("vocal.noTrace"));
        const origin = beatToSeconds(tempo, f.start_beat!);
        return { data, beats: data.seconds.map((t) => secondsToBeat(tempo, origin + t) - p.start) };
      }),
    )
      .then((r) => {
        if (!stale) show(r);
      })
      .catch((e) => {
        if (!stale) setError(String(e));
      });
    return () => {
      stale = true;
    };
  }, [signature, trackId, clipId, p.start, tempo]);
  const ordered = useMemo(() => notes.slice().sort((a, b) => a.start_beat - b.start_beat), [notes]);
  const noteAt = (b: number) => {
    let lo = 0,
      hi = ordered.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (ordered[mid].start_beat <= b) lo = mid + 1;
      else hi = mid;
    }
    const n = ordered[lo - 1];
    return n && n.start_beat + n.duration_beats > b ? n : undefined;
  };
  const [lo, hi] = channels[k] ?? (absolute ? (k === "tension_db" ? [-12, 12] : [-96, 0]) : [-18, 18]);
  const h = height,
    laneY = (v: number) => clamp(h - 6 - ((v - lo) / (hi - lo)) * (h - 12), 3, h - 3);
  const points = (t: Trace, param: VocalParameter, pred: boolean) => t.data[pred ? "predicted" : "target"][param];
  function path(t: Trace, param: VocalParameter, pred: boolean, grid: boolean) {
    const data = points(t, param, pred);
    if (!data) return null;
    let d = "",
      gap = true;
    t.beats.forEach((b, i) => {
      const note = noteAt(b);
      if (!note || x(b) < keyWidth || x(b) > width) {
        gap = true;
        return;
      }
      const base = points(t, param, true)?.[i] ?? (param === "pitch_cents" ? note.pitch * 100 : 0);
      const v = grid
        ? y(data[i] / 100)
        : laneY(
            param === "pitch_cents"
              ? data[i] - (absolute ? note.pitch * 100 : base)
              : !absolute && !channels[param]
                ? data[i] - base
                : data[i],
          );
      d += (gap ? "M" : "L") + x(b).toFixed(1) + " " + v.toFixed(2);
      gap = false;
    });
    return (
      <path
        d={d}
        fill="none"
        stroke={pred ? "var(--text-3)" : "var(--accent)"}
        strokeDasharray={pred ? "4 3" : undefined}
        strokeWidth={pred ? 1.35 : 1.9}
        pointerEvents="none"
      />
    );
  }
  function paint(region: VocalRegion) {
    write({ type: "paint", region });
  }
  function pointer(e: PointerEvent<SVGRectElement>, grid: boolean) {
    e.stopPropagation();
    if (e.button !== 0 || tool === "nodes") return;
    const el = e.currentTarget,
      box = el.ownerSVGElement!.getBoundingClientRect();
    el.setPointerCapture(e.pointerId);
    last.current = [];
    const move = (ev: globalThis.PointerEvent) => {
      const beat = Number(toBeat(ev.clientX - box.left).toFixed(7));
      const py = ev.clientY - box.top;
      const v = grid
        ? clamp(p.top + 0.5 - (py - p.ruler) / p.row, 0, 127) * 100
        : lo + clamp((h - 6 - py) / (h - 12), 0, 1) * (hi - lo);
      const value = grid ? v : pitch && absolute ? clamp((noteAt(beat)?.pitch ?? 60) * 100 + v, 0, 12700) : v;
      const ps = last.current;
      if (tool !== "pen" && ps.length > 1) ps.pop();
      if (ps.length < 4096) ps.push({ beat, value });
      preview([...ps]);
    };
    const clear = () => {
      el.onpointermove = null;
      el.onpointerup = null;
      el.onpointercancel = null;
      preview([]);
    };
    el.onpointermove = move;
    el.onpointercancel = clear;
    el.onpointerup = (event) => {
      move(event);
      clear();
      const ps = [...new Map(last.current.map((pt) => [pt.beat, pt])).values()].sort((a, b) => a.beat - b.beat);
      const start_beat = ps[0].beat,
        end_beat = Math.min(bounds, Math.max(start_beat + 1 / 32, ps.at(-1)!.beat));
      if (end_beat <= start_beat) return;
      paint({
        parameter: grid ? "pitch_cents" : k,
        mode: tool === "erase" ? "auto" : grid || absolute ? "absolute" : "offset",
        points: tool === "erase" ? [] : ps,
        start_beat,
        end_beat,
        fade_ms: fade,
      });
    };
    move(e.nativeEvent);
  }
  function apply(kind: "auto" | "straight" | "lock" | "smooth") {
    const edits: VocalEdit[] = [];
    for (const n of selected) {
      const start_beat = n.start_beat,
        end_beat = start_beat + n.duration_beats;
      let ps = traces.flatMap((t) =>
        t.beats.flatMap((b, i) =>
          b >= start_beat && b < end_beat && t.data.target[k] ? [{ beat: b, value: t.data.target[k]![i] }] : [],
        ),
      );
      if (kind === "straight") ps = [{ beat: start_beat, value: n.pitch * 100 }];
      if (kind === "smooth")
        ps = ps.map((pt, i) => {
          const a = ps.slice(Math.max(0, i - 4), i + 5);
          return { ...pt, value: a.reduce((sum, v) => sum + v.value, 0) / a.length };
        });
      if (!ps.length && kind !== "auto") {
        setError(tr("vocal.noTrace"));
        return;
      }
      edits.push({
        type: "paint",
        region: {
          parameter: k,
          mode: kind === "auto" ? "auto" : "absolute",
          start_beat,
          end_beat,
          points: kind === "auto" ? [] : ps,
        },
      });
    }
    write(...edits);
  }
  const strokePath = (grid: boolean) =>
    stroke
      .map(
        (pt) =>
          x(pt.beat) +
          "," +
          (grid ? y(pt.value / 100) : laneY(pt.value - (pitch && absolute ? (noteAt(pt.beat)?.pitch ?? 60) * 100 : 0))),
      )
      .join(" ");
  const blocks = (param: VocalParameter, H: number) =>
    score?.tuning?.regions
      .filter((r) => r.parameter === param)
      .map((r, i) => (
        <rect
          key={i}
          x={Math.max(keyWidth, x(r.start_beat))}
          width={Math.max(0, x(r.end_beat) - Math.max(keyWidth, x(r.start_beat)))}
          height={H}
          fill="var(--accent-tint-2)"
          pointerEvents="none"
        />
      ));
  const audio = useRef<HTMLAudioElement | undefined>(undefined);
  const epoch = useRef(0);
  useEffect(
    () => () => {
      epoch.current++;
      audio.current?.pause();
    },
    [clipId, version, signature, selected.map((n) => n.id).join(",")],
  );
  const listen = async (id: string, take: VocalTake | null) => {
    const n = notes.find((n) => n.id === id);
    const phrase = phrases.find((f) => n && p.start + n.start_beat >= f.start_beat! && p.start + n.start_beat < f.end_beat!);
    if (!phrase?.phrase_id || !n) {
      setError(tr("vocal.noTrace"));
      return;
    }
    const stamp = ++epoch.current;
    audio.current?.pause();
    setError(tr("vocal.rendering"));
    try {
      const reply = await bridge.vocalOperation({
        type: "read_audio",
        track_id: trackId,
        clip_id: clipId,
        phrase_id: phrase.phrase_id,
        candidate: { note_id: id, take },
        offset_seconds: Math.max(
          0,
          beatToSeconds(tempo, p.start + n.start_beat) - beatToSeconds(tempo, phrase.start_beat!) - 0.5,
        ),
      });
      if (stamp !== epoch.current) return;
      if (!reply.audio_base64) throw Error(tr("vocal.noTrace"));
      const next = new Audio("data:audio/wav;base64," + reply.audio_base64);
      audio.current = next;
      setError("");
      await next.play();
    } catch (e) {
      if (stamp === epoch.current) setError(String(e));
    }
  };
  const [phoneDraft, dragPhone] = useState<{ id: string; index: number; ms: number }>();
  const phonemes = phrases
    .flatMap((f) => f.measurements?.pronunciations ?? [])
    .map((r) => {
      const n = notes.find((n) => n.id === r.first_note_id),
        s = score?.syllables?.find((s) => s.note_ids[0] === r.first_note_id);
      if (!n || !s) return null;
      const origin = beatToSeconds(tempo, p.start + n.start_beat);
      return r.phonemes.map((ph, i) => {
        const ms = phoneDraft?.id === n.id && phoneDraft.index === i ? phoneDraft.ms : (ph.start_ms ?? 0);
        const pos = x(secondsToBeat(tempo, origin + ms / 1000) - p.start);
        if (pos < keyWidth || pos > width) return null;
        const update = (m: number | null) =>
          write({
            type: "set_syllable",
            syllable: {
              ...s,
              phonemes: r.phonemes.map((p, j) => ({
                ...p,
                ...s.phonemes?.[j],
                start_ms: j === i ? m : (s.phonemes?.[j]?.start_ms ?? null),
              })),
            },
          });
        return (
          <g
            key={n.id + i}
            transform={"translate(" + pos + ",0)"}
            style={{ cursor: "ew-resize" }}
            onDoubleClick={() => update(null)}
            onPointerDown={(e) => {
              const g = e.currentTarget,
                box = g.ownerSVGElement!.getBoundingClientRect();
              g.setPointerCapture(e.pointerId);
              const read = (x: number) =>
                Math.min(
                  i === 0 ? 0 : Infinity,
                  Math.round((beatToSeconds(tempo, p.start + toBeat(x - box.left)) - origin) * 1000),
                );
              g.onpointermove = (ev) => dragPhone({ id: n.id, index: i, ms: read(ev.clientX) });
              g.onpointercancel = () => dragPhone(undefined);
              g.onpointerup = (ev) => {
                g.onpointermove = null;
                g.onpointerup = null;
                dragPhone(undefined);
                if (Math.abs(ev.clientX - e.clientX) > 2) update(read(ev.clientX));
              };
            }}
          >
            <title>{ph.symbol + " " + ms + " ms"}</title>
            <rect width="9" height="21" fill="transparent" />
            <path d="M0 1V20" stroke="var(--text-3)" />
            <text x="3" y="15" fontSize="10" fill="var(--text-2)">
              {ph.symbol}
              {phoneDraft?.id === n.id && phoneDraft.index === i ? " " + ms + " ms" : ""}
            </text>
          </g>
        );
      });
    });
  const predicted = pitch
    ? info.capabilities?.pitch && !score?.tuning?.setup.score_pitch
    : info.capabilities?.predicted.includes(k) && !score?.tuning?.setup.manual_variance;
  const canOffset = pitch || info.capabilities?.predicted.includes(k);
  function nodes(grid: boolean) {
    if (tool !== "nodes") return null;
    const mode = grid || absolute ? "absolute" : "offset";
    return score?.tuning?.regions
      .filter((r) => r.parameter === k && r.mode === mode)
      .map((r, j) => (
        <g key={j}>
          {r.points.map((pt, i) => {
            const cx = x(pt.beat);
            if (cx < keyWidth || cx > width) return null;
            const cy = grid
              ? y(pt.value / 100)
              : laneY(pt.value - (pitch && absolute ? (noteAt(pt.beat)?.pitch ?? 60) * 100 : 0));
            return (
              <circle
                key={i}
                cx={cx}
                cy={cy}
                r={4}
                fill="var(--accent)"
                stroke="var(--inner-card-bg)"
                style={{ cursor: "move" }}
                onPointerDown={(e) => {
                  e.stopPropagation();
                  if (e.button !== 0) return;
                  const el = e.currentTarget,
                    box = el.ownerSVGElement!.getBoundingClientRect();
                  el.setPointerCapture(e.pointerId);
                  const updated = (ev: globalThis.PointerEvent) => {
                    const min = i ? r.points[i - 1].beat + 0.000001 : r.start_beat;
                    const max = i + 1 < r.points.length ? r.points[i + 1].beat - 0.000001 : r.end_beat;
                    const beat = min > max ? pt.beat : clamp(toBeat(ev.clientX - box.left), min, max);
                    const py = ev.clientY - box.top;
                    const raw = lo + clamp((h - 6 - py) / (h - 12), 0, 1) * (hi - lo);
                    const value = grid
                      ? clamp(p.top + 0.5 - (py - p.ruler) / p.row, 0, 127) * 100
                      : pitch && absolute
                        ? clamp((noteAt(beat)?.pitch ?? 60) * 100 + raw, 0, 12700)
                        : raw;
                    return r.points.map((p, n) => (n === i ? { beat, value } : p));
                  };
                  const clear = () => {
                    el.onpointermove = null;
                    el.onpointerup = null;
                    el.onpointercancel = null;
                    preview([]);
                  };
                  el.onpointermove = (ev) => preview(updated(ev));
                  el.onpointercancel = clear;
                  el.onpointerup = (ev) => {
                    clear();
                    if (ev.clientY !== e.clientY || ev.clientX !== e.clientX) paint({ ...r, points: updated(ev) });
                  };
                }}
              >
                <title>{pt.value.toFixed(2)}</title>
              </circle>
            );
          })}
        </g>
      ));
  }
  if (!k) return null;
  return (
    <div className="hh-vocal" onKeyDown={(e) => e.stopPropagation()}>
      {p.overlay &&
        createPortal(
          <>
            {blocks("pitch_cents", p.height)}
            {traces.map((t, i) => (
              <g key={i}>
                {path(t, "pitch_cents", true, true)}
                {path(t, "pitch_cents", false, true)}
              </g>
            ))}
            {draw && pitch && !p.velocity && (
              <>
                <polyline fill="none" stroke="var(--secondary)" points={strokePath(true)} pointerEvents="none" />
                <rect
                  x={keyWidth}
                  y={p.ruler}
                  width={Math.max(0, width - keyWidth)}
                  height={Math.max(0, p.height - p.ruler)}
                  fill="transparent"
                  style={{ cursor: "crosshair" }}
                  onPointerDown={(e) => pointer(e, true)}
                />
                {nodes(true)}
              </>
            )}
          </>,
          p.overlay,
        )}
      {phones && (
        <svg width="100%" height="22">
          <text x="8" y="15" fontSize="11" fill="var(--text-3)">
            {tr("vocal.phonemes")}
          </text>
          {phonemes}
        </svg>
      )}
      <div className="hh-tools">
        <select
          className="input-box vocal-input"
          aria-label={tr("vocal.curves")}
          value={p.velocity ? "velocity" : k}
          onChange={(e) => {
            const v = e.target.value;
            p.onVelocity(v === "velocity");
            if (v !== "velocity") {
              pick(v as VocalParameter);
              setAbsolute(v !== "pitch_cents");
              setDraw(false);
            }
          }}
        >
          <option value="velocity">{tr("common.velocity")}</option>
          {PARAMETERS.filter((x) => keys.includes(x.id)).map((x) => (
            <option value={x.id} key={x.id}>
              {x.title}
            </option>
          ))}
        </select>
        {!p.velocity && (
          <>
            {pitch && (
              <button
                className={"pill-btn compact" + (draw ? " active" : "")}
                onClick={() => {
                  setDraw(!draw);
                  setAbsolute(true);
                }}
              >
                {tr("vocal.drawPitch")}
              </button>
            )}
            <select
              className="input-box hh-select"
              value={tool}
              onChange={(e) => setTool(e.target.value as typeof tool)}
              aria-label={tr("vocal.tool")}
            >
              {(["pen", "line", "nodes", "erase"] as const).map((t) => (
                <option key={t} value={t}>
                  {tr(`vocal.${t}`)}
                </option>
              ))}
            </select>
            {canOffset && !(pitch && draw) && (
              <button className="pill-btn compact" onClick={() => setAbsolute(!absolute)}>
                {tr(absolute ? "vocal.absolute" : "vocal.offset")}
              </button>
            )}
            <label>
              {tr("vocal.fade")}{" "}
              <input
                type="number"
                min={0}
                max={5000}
                className="input-box hh-num"
                value={fade}
                onChange={(e) => setFade(Number(e.target.value))}
              />
            </label>
            {!!selected.length && (
              <>
                {pitch && (
                  <button className="pill-btn compact" onClick={() => apply("straight")}>
                    {tr("vocal.flatten")}
                  </button>
                )}
                <button className="pill-btn compact" onClick={() => apply("smooth")}>
                  {tr("vocal.smooth")}
                </button>
                <button className="pill-btn compact" onClick={() => apply("lock")}>
                  {tr("vocal.hold")}
                </button>
                <button className="pill-btn compact" onClick={() => apply("auto")}>
                  {tr("vocal.clearLocal")}
                </button>
              </>
            )}
            <button className="pill-btn compact" onClick={() => resize(height === 86 ? 148 : 86)}>
              {height === 86 ? "↕ +" : "↕ −"}
            </button>
          </>
        )}
        <button className={"pill-btn compact" + (phones ? " active" : "")} onClick={() => setPhones(!phones)}>
          {tr("vocal.phonemes")}
        </button>
        <button className={"pill-btn compact" + (settings ? " active" : "")} onClick={() => setSettings(!settings)}>
          {tr("vocal.settings")}
        </button>
        {error && <span role="alert">{error}</span>}
      </div>
      {settings && <Controls {...{ info, score, selected, write, listen }} />}
      {!p.velocity && (
        <svg width="100%" height={height}>
          {Array.from({ length: Math.ceil(width / zoom) }, (_, i) => (
            <line key={i} x1={x(Math.ceil(p.left) + i)} x2={x(Math.ceil(p.left) + i)} y2={h} stroke="var(--panel-border)" />
          ))}
          {blocks(k, h)}
          {traces.map((t, i) => (
            <g key={i}>
              {path(t, k, true, false)}
              {path(t, k, false, false)}
            </g>
          ))}
          <rect width={keyWidth} height={h} fill="var(--inner-card-bg)" />
          <text x={8} y={14} fontSize={11} fill="var(--text-3)">
            {hi}
          </text>
          <text x={8} y={h - 6} fontSize={11} fill="var(--text-3)">
            {lo}
          </text>
          <text x={8} y={h / 2} fontSize={11} fill="var(--text-2)">
            {stroke.length ? stroke.at(-1)!.value.toFixed(2) : tr(predicted ? "vocal.legend" : "vocal.target")}
          </text>
          <polyline points={strokePath(false)} stroke="var(--secondary)" fill="none" />
          <rect
            x={keyWidth}
            width={Math.max(0, width - keyWidth)}
            height={h}
            fill="transparent"
            style={{ cursor: "crosshair" }}
            onPointerDown={(e) => pointer(e, false)}
          />
          {nodes(false)}
        </svg>
      )}
    </div>
  );
}
