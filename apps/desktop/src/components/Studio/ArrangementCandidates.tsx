import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { Check, CircleCheck, EyeOff, Play, Shuffle, Sparkles, Square } from "lucide-react";
import { item, openMenu } from "./menuActions";
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import { buildMeterMap } from "../../types/meter";
import type { BeatRange, Command, ProjectVersion } from "../../types/schema";
import { BlindAudition, type AuditionEntry } from "../Agent/BlindAudition";
import { useAgentStore } from "../Agent/agentStore";
import { Switch } from "./Switch";

interface Candidate {
  name: string;
  command: Command;
  first_track: string;
  first_clip: string;
}
interface Review {
  version: ProjectVersion;
  entries: AuditionEntry[];
  variants: Candidate[];
  context: AudioContext;
}
const parts = { get piano() { return tr("common.piano"); }, get bass() { return tr("variants.bass"); }, get drums() { return tr("common.drums"); } };
type Part = keyof typeof parts;

export function ArrangementCandidates() {
  const studio = useProjectStore(
    useShallow((s) => ({
      timeSignatures: s.globalContext?.time_signatures,
      projectVersion: s.projectVersion,
      isPlaying: s.isPlaying,
      executeCommand: s.executeCommand,
      selectClip: s.selectClip,
    }))
  );
  const selected = useAgentStore((s) => s.focused.range);
  const [first, setFirst] = useState(1);
  const [bars, setBars] = useState(4);
  const [useSelection, setUseSelection] = useState(false);
  const [roles, setRoles] = useState<Part[]>(["piano", "bass", "drums"]);
  const [seed, setSeed] = useState(1);
  const [review, setReview] = useState<Review>();
  const [blind, setBlind] = useState(false);
  const [choice, setChoice] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useMessage();
  const [isError, setIsError] = useState(false);
  const job = useRef(0);
  const ctx = useRef<AudioContext | null>(null);
  const preview = useRef<AudioBufferSourceNode | null>(null);

  function stop() {
    if (preview.current) {
      preview.current.onended = null;
      try {
        preview.current.stop();
        preview.current.disconnect();
      } catch {
        /* already stopped */
      }
      preview.current = null;
    }
    setPlaying(false);
  }

  function discard() {
    job.current++;
    stop();
    if (ctx.current) void ctx.current.close();
    ctx.current = null;
  }

  useEffect(() => discard, []);

  useEffect(() => {
    if (studio.isPlaying) {
      stop();
      setBlind(false);
    }
  }, [studio.isPlaying]);

  const version = studio.projectVersion;
  const valid =
    !!version &&
    review?.version.session_id === version.session_id &&
    review.version.sequence === version.sequence &&
    review.version.branch === version.branch;
  const map = buildMeterMap(studio.timeSignatures ?? []);

  function barBeat(bar: number) {
    const segment = [...map].reverse().find((m) => m.bar <= bar) ?? map[0];
    return segment.beat + (bar - segment.bar) * segment.barLength;
  }

  const range: BeatRange =
    useSelection && selected?.start_beat != null && selected.end_beat != null
      ? { start_beat: selected.start_beat, end_beat: selected.end_beat }
      : { start_beat: barBeat(first), end_beat: barBeat(first + bars) };

  async function generate() {
    if (!version) return;
    discard();
    const id = job.current;
    setBusy(true);
    setReview(undefined);
    setBlind(false);
    setStatus("");
    setIsError(false);
    setChoice(0);
    try {
      const context = new AudioContext();
      ctx.current = context;
      const variants = await invoke<Candidate[]>("arrangement_candidates", {
        request: { range, parts: roles, seed },
        expectedVersion: version,
      });
      const entries: AuditionEntry[] = [];
      for (const [index, variant] of variants.entries()) {
        if (job.current !== id) return;
        setStatus(() => tr("variants.rendering", { index: index + 1, total: variants.length }));
        const result = await invoke<{ audio: string; lufs: number }>("render_creation_candidate", {
          command: variant.command,
          range,
          expectedVersion: version,
        });
        if (job.current !== id) return;
        const bytes = Uint8Array.from(atob(result.audio), (c) => c.charCodeAt(0));
        entries.push({
          name: variant.name,
          lufs: result.lufs,
          buffer: await context.decodeAudioData(bytes.buffer),
        });
      }
      if (job.current === id) {
        setReview({ context, entries, variants, version });
        setStatus("");
      }
    } catch (e) {
      if (job.current === id) {
        setIsError(true);
        setStatus(String(e));
      }
    } finally {
      if (job.current === id) setBusy(false);
    }
  }
  function choose(i: number) {
    if (choice !== i && playing) void listen(i);
    else if (choice !== i) stop();
    setChoice(i);
  }


  async function listen(targetIndex = choice) {
    if (!valid || !review) return;
    stop();
    const id = job.current;
    try {
      await review.context.resume();
      if (id !== job.current || useProjectStore.getState().isPlaying) return;
      const voice = review.context.createBufferSource();
      voice.buffer = review.entries[targetIndex].buffer;
      voice.connect(review.context.destination);
      voice.onended = () => {
        if (preview.current === voice) {
          preview.current = null;
          setPlaying(false);
        }
      };
      voice.start();
      preview.current = voice;
      setPlaying(true);
    } catch (e) {
      setIsError(true);
      setStatus(String(e));
    }
  }

  async function apply(target = choice) {
    if (!review || !valid || busy) return;
    stop();
    setBusy(true);
    setIsError(false);
    const candidate = review.variants[target];
    try {
      if (await studio.executeCommand(candidate.command, review.version)) {
        studio.selectClip(candidate.first_track, candidate.first_clip, false);
        setReview(undefined);
        discard();
        setStatus(() => tr("variants.added"));
      }
    } finally {
      setBusy(false);
    }
  }

  const hasSelectionRange = selected?.start_beat != null && selected?.end_beat != null;
  const generateDisabledReason = !version
    ? tr("common.projectRequired")
    : !roles.length
      ? tr("variants.choose")
      : !(range.end_beat > range.start_beat) || first < 1 || bars < 1
        ? tr("variants.invalidRange")
        : undefined;

  return (
    <div className="creation-panel">
      <div className="set-group" aria-disabled={busy}>
        <div className="creation-controls-row creation-controls-between">
          <div className="creation-controls-row">
            <span className="ui-fs-xs ui-fw-semi ui-text-2">{tr("variants.parts")}</span>
            {(Object.keys(parts) as Part[]).map((k) => {
              const active = roles.includes(k);
              return (
                <button
                  key={k}
                  type="button"
                  className={`pill-btn compact ${active ? "active" : ""}`}
                  disabled={busy}
                  aria-pressed={active}
                  onClick={() => setRoles(active ? roles.filter((p) => p !== k) : [...roles, k])}
                >
                  {active && <Check size={11} />}
                  <span>{parts[k]}</span>
                </button>
              );
            })}
            <span className="badge mono">
              {tr("variants.range", { start: Number(range.start_beat.toFixed(2)), end: Number(range.end_beat.toFixed(2)) })}
            </span>
          </div>

          <div className="studio-field" title={hasSelectionRange ? tr("variants.useRange") : tr("variants.selectFirst")}>
            <span>{tr("variants.selection")}</span>
            <Switch
              aria-label={tr("variants.selection")}
              disabled={busy || !hasSelectionRange}
              checked={useSelection && hasSelectionRange}
              onChange={setUseSelection}
            />
          </div>
        </div>

        <div className="creation-controls-row creation-controls-between">
          <div className="creation-controls-row">
            <label className="studio-field">
              <span>{tr("common.startBar")}</span>
              <input
                className="input-box mono studio-field-num no-spin"
                type="number"
                min={1}
                step={1}
                disabled={busy || (useSelection && hasSelectionRange)}
                value={first}
                onChange={(e) => {
                  if (Number.isFinite(e.target.valueAsNumber)) setFirst(Math.max(1, Math.round(e.target.valueAsNumber)));
                }}
              />
            </label>
            <label className="studio-field">
              <span>{tr("variants.length")}</span>
              <input
                className="input-box mono studio-field-num no-spin"
                type="number"
                min={1}
                max={64}
                step={1}
                disabled={busy || (useSelection && hasSelectionRange)}
                value={bars}
                onChange={(e) => {
                  if (Number.isFinite(e.target.valueAsNumber)) setBars(Math.max(1, Math.min(64, Math.round(e.target.valueAsNumber))));
                }}
              />
            </label>
            <label className="studio-field">
              <span>{tr("variants.seed")}</span>
              <input
                className="input-box mono studio-field-num no-spin creation-seed-input"
                type="number"
                min={0}
                max={4294967295}
                step={1}
                disabled={busy}
                value={seed}
                onChange={(e) => {
                  if (Number.isFinite(e.target.valueAsNumber)) setSeed(Math.max(0, Math.round(e.target.valueAsNumber)));
                }}
              />
              <button
                type="button"
                className="icon-btn compact"
                title={tr("variants.randomSeed")}
                disabled={busy}
                onClick={() => setSeed(Math.floor(Math.random() * 100000))}
              >
                <Shuffle size={12} />
              </button>
            </label>
          </div>

          <div className="creation-controls-row">
            {busy && !review && (
              <button
                type="button"
                className="pill-btn"
                onClick={() => {
                  discard();
                  setBusy(false);
                  setIsError(false);
                  setStatus(() => tr("common.cancelled"));
                }}
              >
                {tr("common.cancel")}
              </button>
            )}
            <button
              type="button"
              className="pill-btn cta"
              disabled={busy || Boolean(generateDisabledReason)}
              title={generateDisabledReason}
              onClick={() => void generate()}
            >
              <Sparkles size={13} />
              <span>{busy && !review ? tr("common.generating") : tr("variants.generate")}</span>
            </button>
          </div>
        </div>

        {busy && !review && <div className="shimmer-bar creation-progress-bar" aria-hidden="true" />}
      </div>

      {review && (
        <div className="set-group">
          <div className="creation-controls-row creation-controls-between">
            <strong className="ui-fs-xs">{tr("variants.compare")}</strong>
            <div className="creation-controls-row">
              <button
                type="button"
                className="pill-btn compact"
                disabled={!valid || studio.isPlaying}
                title={studio.isPlaying ? tr("variants.stopFirst") : tr("variants.preview")}
                onClick={() => (playing ? stop() : void listen())}
              >
                {playing ? <Square size={10} fill="currentColor" /> : <Play size={11} />}
                <span>{playing ? tr("common.stopAudition") : tr("common.audition")}</span>
              </button>
              <button
                type="button"
                className="pill-btn compact"
                disabled={!valid || studio.isPlaying}
                title={studio.isPlaying ? tr("variants.stopFirst") : tr("variants.blindHint")}
                onClick={() => {
                  stop();
                  setBlind(true);
                }}
              >
                <EyeOff size={11} />
                <span>{tr("variants.blind")}</span>
              </button>
              <button type="button" className="pill-btn compact cta" disabled={!valid || busy} onClick={() => void apply()}>
                <Check size={12} />
                <span>{tr("variants.apply")}</span>
              </button>
            </div>
          </div>

          <div
            className="cand-grid"
            role="radiogroup"
            aria-label={tr("variants.title")}
            onKeyDown={(e) => {
              if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
              e.preventDefault();
              const next = (choice + (e.key === "ArrowRight" ? 1 : -1) + review.variants.length) % review.variants.length;
              setChoice(next);
              if (playing) void listen(next);
            }}
          >
            {review.variants.map((v, i) => {
              const entry = review.entries[i];
              const selectedCard = choice === i;
              return (
                <button
                  key={v.name}
                  type="button"
                  role="radio"
                  aria-checked={selectedCard}
                  className={`cand-card ${selectedCard ? "active" : ""}`}
                  onContextMenu={event => openMenu(event, [
                    [
                      item(CircleCheck, tr("context.selectThis"), () => choose(i), { checked: selectedCard }),
                      selectedCard && playing
                        ? item(Square, tr("common.stopAudition"), stop)
                        : item(Play, tr("common.audition"), () => { setChoice(i); return listen(i); },
                            { disabled: !valid || studio.isPlaying }),
                    ],
                    [item(Check, tr("variants.apply"), () => apply(i), { disabled: !valid || busy })],
                  ])}
                  onClick={() => choose(i)}
                >
                  <div className="cand-card-meta">
                    <strong className="ui-fs-xs">{v.name}</strong>
                    <span className="mono ui-fs-2xs ui-text-3">
                      {entry ? `${entry.lufs.toFixed(1)} LUFS · ${entry.buffer.duration.toFixed(1)}s` : ""}
                    </span>
                  </div>
                  <span className={`badge ${selectedCard ? "badge-accent" : ""}`}>
                    {selectedCard && playing ? tr("variants.playing") : selectedCard ? tr("common.selected") : tr("variants.variant", { index: i + 1 })}
                  </span>
                </button>
              );
            })}
          </div>

          {!valid && (
            <div className="studio-notice" data-tone="warn">
              {tr("variants.stale")}
            </div>
          )}
        </div>
      )}

      {blind && valid && review && (
        <BlindAudition
          entries={review.entries}
          context={review.context}
          synchronized
          onSelectOriginal={(origIndex) => {
            stop();
            setChoice(origIndex);
            setBlind(false);
          }}
          close={() => setBlind(false)}
        />
      )}
      {status && (
        <div className="studio-notice" data-tone={isError ? "danger" : "info"} role="status">
          {status}
        </div>
      )}
    </div>
  );
}
