import { Play, Repeat, Square, Volume2 } from "lucide-react";
import { item, openMenu } from "../Studio/menuActions";
import { tr } from "../../i18n/index.ts";
import { useEffect, useRef, useState } from "react";
import { bridge } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";

function volume(buffer: AudioBuffer) {
  let power = 0;
  for (let c = 0; c < buffer.numberOfChannels; c++) {
    const samples = buffer.getChannelData(c);
    for (let j = 0; j < samples.length; j++) power += samples[j] * samples[j];
  }
  return Math.sqrt(power / Math.max(1, buffer.length * buffer.numberOfChannels));
}

export function VersionAudition({
  before,
  after,
  start,
  end,
}: {
  before?: string;
  after: string;
  start: number;
  end: number;
}) {
  const instance = useProjectStore((s) => s.activeProject?.instance_id);
  const context = useRef<AudioContext | null>(null);
  const playing = useRef<AudioBufferSourceNode | null>(null);
  const seq = useRef(0);
  const [status, set] = useState("");
  const [loop, setLoop] = useState(false);
  const [match, setMatch] = useState(true);
  const cache = useRef(new Map<string, { audio: AudioBuffer; rms: number }>());
  function stop() {
    seq.current++;
    if (playing.current) {
      playing.current.onended = null;
      playing.current.stop();
      playing.current = null;
    }
    set("");
  }
  useEffect(
    () => () => {
      seq.current++;
      playing.current?.stop();
      playing.current = null;
      cache.current.clear();
      void context.current?.close();
      context.current = null;
    },
    [instance, before, after, start, end],
  );
  const range = { start_beat: Math.max(0, start), end_beat: Math.min(start + 128, end) };
  async function play(which: string, pair = false) {
    stop();
    const token = seq.current;
    const valid = () => token === seq.current && useProjectStore.getState().activeProject?.instance_id === instance;
    try {
      const ctx = (context.current ??= new AudioContext());
      await ctx.resume();
      const versions = before && before !== after ? [before, after] : [after];
      for (const hash of match || pair ? versions : [which]) {
        if (!valid()) return;
        if (cache.current.has(hash)) continue;
        set(tr("audition.render") + (hash === before ? "A" : "B") + "…");
        const bytes = await bridge.historyAudio({ target: { type: "commit", hash }, range });
        if (!valid()) return;
        const audio = await ctx.decodeAudioData(bytes);
        if (!valid()) return;
        cache.current.set(hash, { audio, rms: volume(audio) });
      }
      const level = Math.min(...[...cache.current.values()].map((c) => c.rms).filter((x) => x > 0.000001));
      function run(hash: string) {
        if (!valid()) return;
        const item = cache.current.get(hash)!;
        const source = ctx.createBufferSource(),
          gain = ctx.createGain();
        source.buffer = item.audio;
        gain.gain.value = match && item.rms > 0.000001 ? Math.min(1, level / item.rms) : 1;
        source.connect(gain).connect(ctx.destination);
        source.loop = loop && !pair;
        playing.current = source;
        source.onended = () => {
          if (valid()) {
            if (pair && hash === before) run(after);
            else if (pair && loop && before) run(before);
            else {
              playing.current = null;
              set("");
            }
          }
        };
        set(hash === before ? tr("audition.before") : tr("audition.after"));
        source.start();
      }
      run(which);
    } catch (e) {
      if (valid()) set(String(e));
    }
  }
  function toggleLoop() { stop(); setLoop(!loop); }
  function toggleMatch() { stop(); setMatch(!match); }
  if (!(range.end_beat > range.start_beat)) return null;
  return (
    <div className="ux-audition" onContextMenu={event => openMenu(event, [
      [
        !!before && before !== after && item(Play, tr("audition.a"), () => play(before)),
        !!before && before !== after && item(Play, "A/B", () => play(before, true)),
        item(Play, tr("audition.b"), () => play(after)),
        item(Square, tr("common.stop"), stop),
      ],
      [
        item(Repeat, tr("common.loop"), toggleLoop, { checked: loop }),
        item(Volume2, tr("audition.align"), toggleMatch, { checked: match }),
      ],
    ])}>
      <small>
        {tr("audition.history", { start: +range.start_beat.toFixed(2), end: +range.end_beat.toFixed(2), limit: end - start > 128 ? tr("audition.limit") : "" })}
      </small>
      <div className="ux-line">
        {before && before !== after && (
          <>
            <button onClick={() => void play(before)}>{tr("audition.a")}</button>
            <button onClick={() => void play(before, true)}>A/B</button>
          </>
        )}
        <button onClick={() => void play(after)}>{tr("audition.b")}</button>
        <button onClick={stop}>{tr("common.stop")}</button>
        <label>
          <input
            type="checkbox"
            checked={loop}
            onChange={toggleLoop}
          />
          {tr("common.loop")}
        </label>
        <label title={tr("audition.alignHint")}>
          <input
            type="checkbox"
            checked={match}
            onChange={toggleMatch}
          />
          {tr("audition.align")}
        </label>
      </div>
      <small role="status">{status}</small>
    </div>
  );
}
