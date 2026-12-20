import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import {
  AlertCircle,
  AudioLines,
  Copy,
  GitMerge,
  Type,
  ChevronDown,
  Loader2,
  Play,
  RotateCw,
  SlidersHorizontal,
  Square,
  Trash2,
} from "lucide-react";
import { copyText, item, openMenu, submenu } from "../Studio/menuActions";
import { useEffect, useRef, useState } from "react";
import { bridge } from "../../services/bridge";
import type {
  ClipId,
  Command,
  SemanticNote,
  TrackId,
  VocalVoiceInfo,
  VocalVibrato,
  VocalEdit,
  VocalParameter,
  VocalPhrase,
  VocalScore,
  VocalSyllable,
} from "../../types/schema";
import { availableLanes } from "./vocalLanes";
import { Select } from "../Studio/Select";
import { Switch } from "../Studio/Switch";

export const PARAMETERS: { id: VocalParameter; title: string }[] = [
  {
    id: "pitch_cents",
    get title() {
      return tr("vocal.pitch");
    },
  },
  {
    id: "breathiness_db",
    get title() {
      return tr("vocal.breath");
    },
  },
  {
    id: "voicing_db",
    get title() {
      return tr("vocal.voicing");
    },
  },
  {
    id: "formant_semitones",
    get title() {
      return tr("vocal.formant");
    },
  },
  {
    id: "pronunciation_speed",
    get title() {
      return tr("vocal.speed");
    },
  },
  {
    id: "tension_db",
    get title() {
      return tr("vocal.tension");
    },
  },
  {
    id: "energy_db",
    get title() {
      return tr("vocal.energy");
    },
  },
  {
    id: "pitch_expression",
    get title() {
      return tr("vocal.pitchExpression");
    },
  },
  {
    id: "speaker_mix",
    get title() {
      return tr("vocal.mix");
    },
  },
  {
    id: "gain_db",
    get title() {
      return tr("vocal.gain");
    },
  },
];

interface Props {
  tempo: import("../../types/timelineRuler").TimelineContext["tempoMap"];
  info?: VocalVoiceInfo;
  phrases: VocalPhrase[];
  setPhrases: (phrases: VocalPhrase[]) => void;
  trackId: TrackId;
  clipId: ClipId;
  voiceId: string;
  notes: SemanticNote[];
  selected: SemanticNote[];
  score?: VocalScore;
  execute: (command: Command) => Promise<boolean>;
}

export function VocalControls({
  tempo,
  info,
  phrases,
  setPhrases,
  trackId,
  clipId,
  voiceId,
  notes,
  selected,
  score,
  execute,
}: Props) {
  const parameters = PARAMETERS.filter((p) => info && availableLanes(info, score?.tuning?.setup).includes(p.id));
  const [language, setLanguage] = useState("");
  const [envelope, setEnvelope] = useState<Partial<VocalVibrato>>({});
  const [weights, setWeights] = useState<number[]>([]);
  const [message, setMessage] = useMessage();
  const [lyrics, setLyrics] = useState("");
  const [pronunciation, setPronunciation] = useState("");
  const [phones, setPhones] = useState("");
  const [locked, setLocked] = useState(false);
  const [rate, setRate] = useState("5.5");
  const [depth, setDepth] = useState("35");
  const [delay, setDelay] = useState("100");
  const [chosenParameter, setParameter] = useState<VocalParameter>("pitch_cents");
  const parameter = parameters.some((p) => p.id === chosenParameter) ? chosenParameter : "pitch_cents";
  const [points, setPoints] = useState("");
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerTab, setDrawerTab] = useState<"pron" | "vibrato" | "curve">("pron");
  const [rendering, setRendering] = useState(false);
  const [audio, setAudio] = useState<HTMLAudioElement>();
  const [activePhraseKey, setActivePhraseKey] = useState<string>();
  const epoch = useRef(0);
  const audioRef = useRef<HTMLAudioElement>(undefined);

  const target = [...(selected.length ? selected : notes)].sort((a, b) => a.start_beat - b.start_beat);
  const active = selected.length ? score?.syllables?.find((s) => s.note_ids.includes(target[0]?.id)) : undefined;
  const vibrato = selected.length ? score?.vibrato?.[target[0]?.id] : undefined;
  const curve = selected.length
    ? score?.tuning?.regions.find(
        (r) =>
          r.parameter === parameter &&
          r.mode === "offset" &&
          r.start_beat === target[0]?.start_beat &&
          r.end_beat === Math.max(...target.map((n) => n.start_beat + n.duration_beats)),
      )?.points
    : score?.curves?.[parameter];

  useEffect(() => {
    setLanguage(active?.language ?? "");
    setWeights(active?.phonemes?.map((p) => p.duration_percent ?? 100) ?? []);
    setLyrics(active?.text ?? "");
    setPronunciation(active?.pronunciation ?? "");
    setPhones(
      active?.phonemes
        ?.map((phone) => (phone.start_ms == null ? phone.symbol : `${phone.symbol}@${phone.start_ms}`))
        .join(" ") ?? "",
    );
    setLocked(active?.pronunciation_locked ?? false);
  }, [active, clipId]);

  useEffect(() => {
    setEnvelope({
      attack_ms: vibrato?.attack_ms ?? 80,
      release_ms: vibrato?.release_ms ?? 100,
      phase_deg: vibrato?.phase_deg ?? 0,
      asymmetry: vibrato?.asymmetry ?? 0,
      link_percent: vibrato?.link_percent ?? 0,
      replace_pitch: vibrato?.replace_pitch ?? false,
    });
    setRate(String(vibrato?.rate_hz ?? 5.5));
    setDepth(String(vibrato?.depth_cents ?? 35));
    setDelay(String(vibrato?.delay_ms ?? 100));
  }, [vibrato, clipId]);

  useEffect(() => {
    setPoints(curve?.map((point) => `${point.beat}=${point.value}`).join(" ") ?? "");
  }, [curve, parameter, clipId]);

  useEffect(() => {
    const generation = ++epoch.current;
    let next: number | undefined;
    audioRef.current?.pause();
    audioRef.current = undefined;
    setAudio(undefined);
    setActivePhraseKey(undefined);
    setPhrases([]);
    setRendering(false);

    async function poll() {
      try {
        const result = await bridge.vocalOperation({ type: "inspect", track_id: trackId, clip_id: clipId });
        if (epoch.current !== generation) return;
        const current = result.phrases ?? [];
        setPhrases(current);
        if (current.some(({ status }) => status === "queued" || status === "rendering")) {
          next = window.setTimeout(() => void poll(), 650);
        }
      } catch (error) {
        if (epoch.current === generation) setMessage(String(error));
      }
    }

    void poll();
    return () => {
      ++epoch.current;
      if (next !== undefined) window.clearTimeout(next);
      audioRef.current?.pause();
      audioRef.current = undefined;
    };
  }, [trackId, clipId, voiceId, notes, score, tempo]);

  const stopAudition = () => {
    audioRef.current?.pause();
    audioRef.current = undefined;
    setAudio(undefined);
    setActivePhraseKey(undefined);
  };

  const write = (edits: VocalEdit[]) => {
    setMessage("");
    if (edits.length) void execute({ type: "apply_vocal_edits", track_id: trackId, clip_id: clipId, edits });
  };

  const applyLyrics = (melisma: boolean) => {
    setMessage("");
    const text = lyrics.trim();
    const units = Array.from(text.matchAll(/[\p{L}\p{N}]/gu), (match) => match[0]);
    if (!target.length || !text || (!melisma && units.length !== target.length)) {
      setMessage(() => (melisma ? tr("vocal.choose") : tr("vocal.perNote", { count: target.length })));
      return;
    }
    const phonemes = phones.trim()
      ? phones
          .trim()
          .split(/\s+/)
          .map((item) => {
            const [symbol, time] = item.split("@");
            return { symbol, start_ms: time === undefined ? null : Number(time) };
          })
      : [];
    if (phonemes.some((phone) => !phone.symbol || (phone.start_ms !== null && !Number.isFinite(phone.start_ms)))) {
      setMessage(() => tr("vocal.syntax"));
      return;
    }
    const noteIds = new Set(target.map((note) => note.id));
    const edits: VocalEdit[] = [];
    for (const syllable of score?.syllables ?? []) {
      if (!syllable.note_ids.some((id) => noteIds.has(id))) continue;
      if (!(syllable.pronunciation_locked && noteIds.has(syllable.note_ids[0]) && locked)) {
        edits.push({ type: "delete_syllable", first_note_id: syllable.note_ids[0] });
      }
      const remainder = syllable.note_ids.filter((id) => !noteIds.has(id));
      if (remainder.length) edits.push({ type: "set_syllable", syllable: { ...syllable, note_ids: remainder } });
    }
    const makeSyllable = (note_ids: string[], syllableText: string): VocalSyllable => ({
      note_ids,
      text: syllableText,
      language: score?.syllables?.find((syllable) => syllable.note_ids.includes(note_ids[0]))?.language,
      ...(melisma || target.length === 1
        ? { pronunciation: pronunciation.trim() || undefined, phonemes, pronunciation_locked: locked }
        : {}),
    });
    if (melisma) {
      edits.push({ type: "set_syllable", syllable: makeSyllable([...noteIds], text) });
    } else {
      target.forEach((note, index) => {
        edits.push({ type: "set_syllable", syllable: makeSyllable([note.id], units[index]) });
      });
    }
    write(edits);
  };

  const applyPronunciation = () => {
    setMessage("");
    if (!selected.length) return;
    const phonemes = phones.trim()
      ? phones
          .trim()
          .split(/\s+/)
          .map((item) => {
            const [symbol, time] = item.split("@");
            return { symbol, start_ms: time === undefined ? null : Number(time) };
          })
      : [];
    if (phonemes.some((phone) => !phone.symbol || (phone.start_ms !== null && !Number.isFinite(phone.start_ms)))) {
      setMessage(() => tr("vocal.syntax"));
      return;
    }
    const targetSyllable =
      active ??
      score?.syllables?.find((syllable) => syllable.note_ids.some((id) => selected.some((note) => note.id === id)));
    if (!targetSyllable) {
      setMessage(() => tr("vocal.assignFirst"));
      return;
    }
    write([
      {
        type: "set_syllable",
        syllable: {
          ...targetSyllable,
          language: language || undefined,
          pronunciation: pronunciation.trim() || undefined,
          phonemes: phonemes.map((p, i) => ({
            ...p,
            duration_percent: weights[i] ?? targetSyllable.phonemes?.[i]?.duration_percent,
          })),
          pronunciation_locked: locked,
        },
      },
    ]);
  };

  const applyVibrato = () => {
    setMessage("");
    if (!selected.length) return;
    const rateHz = Number(rate);
    const depthCents = Number(depth);
    const delayMs = Number(delay);
    if (
      !Number.isFinite(rateHz) ||
      rateHz < 0.1 ||
      rateHz > 20 ||
      !Number.isFinite(depthCents) ||
      depthCents < 0 ||
      depthCents > 400 ||
      !Number.isFinite(delayMs) ||
      delayMs < 0 ||
      delayMs > 10000
    ) {
      setMessage(() => tr("vocal.vibratoRange"));
      return;
    }
    write(
      selected.map(({ id }) => ({
        type: "set_vibrato",
        note_id: id,
        value: { ...envelope, rate_hz: rateHz, depth_cents: depthCents, delay_ms: delayMs },
      })),
    );
  };

  const applyCurve = () => {
    setMessage("");
    const parsed = points.trim()
      ? points
          .trim()
          .split(/\s+/)
          .map((item) => {
            const parts = item.split("=");
            if (parts.length !== 2 || !parts[0] || !parts[1]) return { beat: Number.NaN, value: Number.NaN };
            return { beat: Number(parts[0]), value: Number(parts[1]) };
          })
      : [];
    if (parsed.some(({ beat, value }) => !Number.isFinite(beat) || beat < 0 || !Number.isFinite(value))) {
      setMessage(() => tr("vocal.pointSyntax"));
      return;
    }
    if (selected.length) {
      const start_beat = target[0].start_beat,
        end_beat = Math.max(...target.map((n) => n.start_beat + n.duration_beats));
      write([
        {
          type: "paint",
          region: { start_beat, end_beat, parameter, mode: parsed.length ? "offset" : "auto", points: parsed },
        },
      ]);
    } else write([{ type: "set_curve", parameter, points: parsed }]);
  };

  async function render() {
    setMessage("");
    setRendering(true);
    const generation = epoch.current;
    try {
      let result = await bridge.vocalOperation({ type: "render", track_id: trackId, clip_id: clipId });
      while (epoch.current === generation) {
        const current = result.phrases ?? [];
        setPhrases(current);
        if (!current.some(({ status }) => status === "queued" || status === "rendering")) break;
        await new Promise((resolve) => window.setTimeout(resolve, 650));
        result = await bridge.vocalOperation({ type: "inspect", track_id: trackId, clip_id: clipId });
      }
    } catch (error) {
      if (epoch.current === generation) setMessage(String(error));
    } finally {
      if (epoch.current === generation) setRendering(false);
    }
  }

  async function audition(phrase: VocalPhrase, offset = 0) {
    if (!phrase.phrase_id) return;
    const playKey = `${phrase.phrase_id}:${offset}`;
    if (audio && activePhraseKey === playKey) {
      stopAudition();
      return;
    }
    setMessage("");
    const generation = epoch.current;
    try {
      const result = await bridge.vocalOperation({
        type: "read_audio",
        track_id: trackId,
        clip_id: clipId,
        phrase_id: phrase.phrase_id,
        offset_seconds: offset,
      });
      if (epoch.current !== generation || !result.audio_base64) return;
      audioRef.current?.pause();
      const next = new Audio(`data:audio/wav;base64,${result.audio_base64}`);
      next.addEventListener(
        "ended",
        () => {
          if (audioRef.current === next) {
            audioRef.current = undefined;
            setAudio(undefined);
            setActivePhraseKey(undefined);
          }
        },
        { once: true },
      );
      audioRef.current = next;
      setAudio(next);
      setActivePhraseKey(playKey);
      await next.play();
    } catch (error) {
      if (epoch.current === generation) {
        setActivePhraseKey(undefined);
        setMessage(String(error));
      }
    }
  }

  const isRendering = rendering || phrases.some(({ status }) => status === "queued" || status === "rendering");
  const scopeLabel = selected.length
    ? tr("vocal.selected", { count: selected.length })
    : notes.length
      ? tr("vocal.all", { count: notes.length })
      : tr("vocal.empty");

  return (
    <section
      className="vocal-controls"
      aria-label={tr("vocal.editor")}
      onContextMenu={(event) =>
        openMenu(event, [
          [
            item(Type, tr("vocal.assign"), () => applyLyrics(false), { disabled: !target.length }),
            item(GitMerge, tr("vocal.merge"), () => applyLyrics(true), { disabled: !selected.length }),
            item(SlidersHorizontal, tr("vocal.expression"), () => setDrawerOpen(!drawerOpen), { checked: drawerOpen }),
          ],
          [
            item(RotateCw, tr("vocal.synthesize"), render, { disabled: !notes.length || isRendering }),
            !!audio && item(Square, tr("common.stopAudition"), stopAudition),
          ],
          [item(Copy, tr("context.copyId"), () => copyText(voiceId))],
        ])
      }
      onKeyDown={(event) => {
        const el = event.target as HTMLElement | null;
        if (el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT")) {
          event.stopPropagation();
        }
      }}
    >
      <div className="vocal-bar-main">
        <div className="vocal-bar-group">
          <span className="badge badge-ai" title={tr("vocal.bank", { id: voiceId })}>
            <AudioLines size={11.5} aria-hidden />
            <span>{scopeLabel}</span>
          </span>

          <label className="studio-field">
            <span>{tr("vocal.lyrics")}</span>
            <input
              className="input-box vocal-input vocal-lyrics-input"
              value={lyrics}
              placeholder={tr("vocal.character")}
              onChange={(event) => setLyrics(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.nativeEvent.isComposing && target.length) {
                  event.preventDefault();
                  applyLyrics(false);
                }
              }}
            />
          </label>

          <button type="button" className="pill-btn compact" disabled={!target.length} onClick={() => applyLyrics(false)}>
            {tr("vocal.assign")}
          </button>
          <button type="button" className="pill-btn compact" disabled={!selected.length} onClick={() => applyLyrics(true)}>
            {tr("vocal.merge")}
          </button>

          <button
            type="button"
            className={`pill-btn compact ${drawerOpen ? "active" : ""}`}
            aria-expanded={drawerOpen}
            onClick={() => setDrawerOpen((open) => !open)}
          >
            <SlidersHorizontal size={11} />
            <span>{tr("vocal.expression")}</span>
            <ChevronDown size={11} className={`vocal-chev ${drawerOpen ? "open" : ""}`} />
          </button>
        </div>

        <div className="vocal-bar-actions">
          {audio && (
            <button type="button" className="pill-btn compact active" onClick={stopAudition}>
              <Square size={10} />
              <span>{tr("common.stopAudition")}</span>
            </button>
          )}
          <button
            type="button"
            className="pill-btn compact cta"
            disabled={!notes.length || isRendering}
            onClick={() => void render()}
          >
            <RotateCw size={11.5} className={isRendering ? "vocal-spin" : undefined} />
            <span>{isRendering ? tr("vocal.rendering") : tr("vocal.synthesize")}</span>
          </button>
        </div>
      </div>

      {drawerOpen && (
        <div className="vocal-drawer">
          <div role="tablist" aria-label={tr("vocal.category")} className="ui-row-tight">
            {(
              [
                { id: "pron", label: tr("vocal.pronunciationTab") },
                { id: "vibrato", label: tr("vocal.modulation") },
                { id: "curve", label: tr("vocal.curves") },
              ] as const
            )
              .filter(
                (tab) =>
                  tab.id === "pron" ||
                  (tab.id === "curve" ? parameters.length > 0 : info?.parameters.includes("pitch_cents")),
              )
              .map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={drawerTab === tab.id}
                  className={`pill-btn compact ${drawerTab === tab.id ? "active" : ""}`}
                  onClick={() => setDrawerTab(tab.id)}
                >
                  {tab.label}
                </button>
              ))}
          </div>

          {drawerTab === "pron" && (
            <div className="vocal-section" role="tabpanel" aria-label={tr("vocal.pronunciationTab")}>
              <label className="studio-field">
                <span>{tr("vocal.pronunciation")}</span>
                <input
                  className="input-box vocal-input"
                  value={pronunciation}
                  placeholder={tr("vocal.reading")}
                  onChange={(event) => setPronunciation(event.target.value)}
                />
              </label>
              <label className="studio-field">
                <span>{tr("vocal.phonemes")}</span>
                <input
                  className="input-box mono vocal-input vocal-phoneme-input"
                  value={phones}
                  placeholder="n@-40 i@0"
                  onChange={(event) => setPhones(event.target.value)}
                />
              </label>
              {info && info.supported_languages.length > 1 && (
                <label>
                  {tr("vocal.language")}{" "}
                  <select className="input-box vocal-input" value={language} onChange={(e) => setLanguage(e.target.value)}>
                    <option value="">{tr("vocal.inherit")}</option>
                    {info.supported_languages.map((x) => (
                      <option key={x}>{x}</option>
                    ))}
                  </select>
                </label>
              )}
              {phones.trim() &&
                phones
                  .trim()
                  .split(/\s+/)
                  .map((p, i) => (
                    <label key={i}>
                      {p.split("@")[0]} {tr("vocal.weight")}{" "}
                      <input
                        className="input-box hh-num"
                        type="number"
                        min="10"
                        max="500"
                        value={weights[i] ?? 100}
                        onChange={(e) => {
                          const next = weights.slice();
                          next[i] = Number(e.target.value);
                          setWeights(next);
                        }}
                      />
                    </label>
                  ))}
              <div className="studio-field">
                <span>{tr("vocal.lock")}</span>
                <Switch aria-label={tr("vocal.lock")} checked={locked} onChange={setLocked} />
              </div>
              <button type="button" className="pill-btn compact" disabled={!selected.length} onClick={applyPronunciation}>
                {tr("vocal.applyPronunciation")}
              </button>
            </div>
          )}

          {drawerTab === "vibrato" && info?.parameters.includes("pitch_cents") && (
            <div className="vocal-section" role="tabpanel" aria-label={tr("vocal.modulation")}>
              <label className="studio-field">
                <span>{tr("mixer.frequency")}</span>
                <input
                  type="number"
                  className="input-box no-spin mono studio-field-num"
                  min={0.1}
                  max={20}
                  step={0.1}
                  value={rate}
                  onChange={(event) => setRate(event.target.value)}
                />
                <span className="vocal-unit">Hz</span>
              </label>
              <label className="studio-field">
                <span>{tr("vocal.depth")}</span>
                <input
                  type="number"
                  className="input-box no-spin mono studio-field-num"
                  min={0}
                  max={400}
                  step={1}
                  value={depth}
                  onChange={(event) => setDepth(event.target.value)}
                />
                <span className="vocal-unit">{tr("vocal.cents")}</span>
              </label>
              <label className="studio-field">
                <span>{tr("common.delay")}</span>
                <input
                  type="number"
                  className="input-box no-spin mono studio-field-num"
                  min={0}
                  max={10000}
                  step={10}
                  value={delay}
                  onChange={(event) => setDelay(event.target.value)}
                />
                <span className="vocal-unit">ms</span>
              </label>
              {(
                [
                  ["attack_ms", 0, 5000],
                  ["release_ms", 0, 5000],
                  ["phase_deg", -360, 360],
                  ["asymmetry", -95, 95],
                  ["link_percent", -100, 100],
                ] as const
              )
                .filter(
                  ([k]) => k !== "link_percent" || info.parameters.some((x) => x === "energy_db" || x === "tension_db"),
                )
                .map(([k, min, max]) => (
                  <label key={k}>
                    {tr(`vocal.${k}`)}{" "}
                    <input
                      className="input-box hh-num"
                      type="number"
                      min={min}
                      max={max}
                      value={Number(envelope[k])}
                      onChange={(e) => setEnvelope({ ...envelope, [k]: Number(e.target.value) })}
                    />
                  </label>
                ))}
              {info.capabilities?.pitch && (
                <label>
                  <input
                    type="checkbox"
                    checked={!!envelope.replace_pitch}
                    onChange={(e) => setEnvelope({ ...envelope, replace_pitch: e.target.checked })}
                  />
                  {tr("vocal.straight")}
                </label>
              )}
              <button type="button" className="pill-btn compact" disabled={!selected.length} onClick={applyVibrato}>
                {tr("vocal.applyVibrato")}
              </button>
              <button
                type="button"
                className="pill-btn compact danger"
                disabled={!selected.length}
                onClick={() => write(selected.map(({ id }) => ({ type: "set_vibrato", note_id: id, value: null })))}
              >
                <Trash2 size={10.5} />
                <span>{tr("vocal.clearVibrato")}</span>
              </button>
            </div>
          )}

          {drawerTab === "curve" && parameters.length > 0 && (
            <div className="vocal-section" role="tabpanel" aria-label={tr("vocal.curves")}>
              <div className="studio-field">
                <span>{tr("common.channel")}</span>
                <Select
                  label={tr("vocal.curves")}
                  variant="compact"
                  searchable={false}
                  width="148px"
                  value={parameter}
                  options={parameters.map(({ id, title }) => ({ value: id, label: title }))}
                  onChange={setParameter}
                />
              </div>
              <label className="studio-field">
                <span>{tr("vocal.points")}</span>
                <input
                  className="input-box mono vocal-input vocal-curve-input"
                  value={points}
                  placeholder="0=0 1=20"
                  onChange={(event) => setPoints(event.target.value)}
                />
              </label>
              <button type="button" className="pill-btn compact" onClick={applyCurve}>
                {tr("vocal.applyCurve")}
              </button>
            </div>
          )}
        </div>
      )}

      {(phrases.length > 0 || Boolean(message)) && (
        <div className="vocal-status-strip" role="status">
          {phrases.map((phrase, index) => {
            const seconds = phrase.measurements ? phrase.measurements.samples / phrase.measurements.sample_rate : 0;
            if (phrase.status === "ready") {
              const phraseKey = phrase.phrase_id ?? String(index);
              const mainPlayKey = `${phrase.phrase_id}:0`;
              const isMainPlaying = activePhraseKey === mainPlayKey;
              const segmentCount = Math.max(0, Math.ceil(seconds / 8) - 1);
              return (
                <div
                  key={phraseKey}
                  className="vocal-phrase-pill"
                  onContextMenu={(event) =>
                    openMenu(event, [
                      [
                        item(
                          isMainPlaying ? Square : Play,
                          tr(isMainPlaying ? "vocal.stop" : "vocal.audition", { index: index + 1 }),
                          () => audition(phrase),
                        ),
                        segmentCount > 0 &&
                          submenu(AudioLines, tr("vocal.phrase", { index: index + 1 }), [
                            Array.from({ length: segmentCount }, (_, part) => {
                              const offset = (part + 1) * 8;
                              return item(Play, "+" + offset + "s", () => audition(phrase, offset), {
                                checked: activePhraseKey === phrase.phrase_id + ":" + offset,
                              });
                            }),
                          ]),
                      ],
                      [!!phrase.phrase_id && item(Copy, tr("context.copyId"), () => copyText(phrase.phrase_id!))],
                    ])
                  }
                >
                  <button
                    type="button"
                    className={`pill-btn compact ${isMainPlaying ? "active" : ""}`}
                    onClick={() => void audition(phrase)}
                  >
                    {isMainPlaying ? <Square size={10} /> : <Play size={10.5} />}
                    <span>
                      {isMainPlaying ? tr("vocal.stop", { index: index + 1 }) : tr("vocal.audition", { index: index + 1 })}
                    </span>
                    <span className="mono">{seconds.toFixed(1)}s</span>
                  </button>
                  {segmentCount > 0 &&
                    segmentCount <= 2 &&
                    Array.from({ length: segmentCount }, (_, part) => {
                      const offset = (part + 1) * 8;
                      const segKey = `${phrase.phrase_id}:${offset}`;
                      return (
                        <button
                          key={offset}
                          type="button"
                          className={`pill-btn compact mono ${activePhraseKey === segKey ? "active" : ""}`}
                          onClick={() => void audition(phrase, offset)}
                        >
                          +{offset}s
                        </button>
                      );
                    })}
                  {segmentCount > 2 && (
                    <Select
                      label={tr("vocal.phrase", { index: index + 1 })}
                      variant="compact"
                      searchable={false}
                      width="84px"
                      value={
                        activePhraseKey?.startsWith(`${phrase.phrase_id}:`)
                          ? activePhraseKey.slice(`${phrase.phrase_id}:`.length)
                          : "0"
                      }
                      options={[
                        { value: "0", label: tr("vocal.fromStart") },
                        ...Array.from({ length: segmentCount }, (_, part) => {
                          const offset = (part + 1) * 8;
                          return { value: String(offset), label: tr("vocal.from", { offset }) };
                        }),
                      ]}
                      onChange={(val) => void audition(phrase, Number(val))}
                    />
                  )}
                </div>
              );
            }
            if (phrase.status === "rendering") {
              return (
                <span key={phrase.phrase_id ?? index} className="badge badge-accent">
                  <Loader2 size={11} className="vocal-spin" />
                  <span>{tr("vocal.processing", { index: index + 1 })}</span>
                </span>
              );
            }
            if (phrase.status === "queued") {
              return (
                <span key={phrase.phrase_id ?? index} className="badge badge-warn">
                  <span>{tr("vocal.pending", { index: index + 1 })}</span>
                </span>
              );
            }
            return (
              <span
                key={phrase.phrase_id ?? index}
                className="badge badge-danger vocal-error-badge"
                title={phrase.error ?? tr("vocal.failed")}
              >
                <AlertCircle size={11} />
                <span>{phrase.error ?? tr("vocal.failed")}</span>
              </span>
            );
          })}
          {message && (
            <span className="badge badge-danger vocal-error-badge" role="alert" title={message}>
              <AlertCircle size={11} />
              <span>{message}</span>
            </span>
          )}
        </div>
      )}
    </section>
  );
}
