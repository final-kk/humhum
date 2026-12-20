import { invoke } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef, useState } from "react";
import { tr } from "../../i18n/index.ts";
import { useMessage } from "../../i18n/useMessage.ts";
import { claimPreview } from "./previewOwner";
import { type CandidateGroup, isPlayable, matchedGain } from "./candidateState.ts";

// One active group owns the context. A slow decode must never replace a newer selection.
export function useCandidatePlayer(group: CandidateGroup, instanceId: string) {
  const first = group.entries.findIndex(isPlayable);
  const [selected, select] = useState(first === 0 ? 0 : -1);
  const [loading, load] = useState<number>();
  const [playing, play] = useState(false);
  const [error, fail] = useMessage();
  const [position, move] = useState(0);
  const offset = useRef(0);
  const started = useRef(0);
  const generation = useRef(0);
  const engine = useRef<AudioContext>(undefined);
  const source = useRef<AudioBufferSourceNode>(undefined);
  const buffers = useRef(new Map<number, AudioBuffer>());
  const release = useRef<() => void>(undefined);
  const duration = buffers.current.get(selected)?.duration ?? group.entries[selected < 0 ? first : selected]?.seconds ?? 0;

  function now() {
    const current = source.current;
    if (!current?.buffer) return offset.current;
    return (offset.current + current.context.currentTime - started.current) % current.buffer.duration;
  }

  function stopSource() {
    source.current?.stop();
    source.current?.disconnect();
    source.current = undefined;
  }

  function pause() {
    generation.current++;
    offset.current = now();
    stopSource();
    move(offset.current);
    play(false);
    load(undefined);
  }

  function close() {
    pause();
    release.current?.();
    release.current = undefined;
    void engine.current?.close();
    engine.current = undefined;
    buffers.current.clear();
  }

  function reset() {
    close();
    select(-1);
    offset.current = 0;
    move(0);
    fail();
  }

  useLayoutEffect(() => close, [group.id, instanceId]);
  useLayoutEffect(() => {
    if (!playing) return;
    const timer = window.setInterval(() => move(now()), 50);
    return () => window.clearInterval(timer);
  }, [playing]);

  async function start(index: number, at?: number) {
    const entry = group.entries[index];
    if (!entry || !isPlayable(entry)) return;
    if (at != null && (!Number.isFinite(at) || at < 0)) return;
    const request = ++generation.current;
    fail();
    load(index);
    try {
      if (!engine.current) {
        release.current = claimPreview(close);
        engine.current = new AudioContext();
      }
      const ctx = engine.current;
      await ctx.resume();
      if (generation.current !== request) return;
      let buffer = buffers.current.get(index);
      if (!buffer) {
        const bytes = await invoke<ArrayBuffer>("agent_candidate_audio", { instanceId, id: entry.audio_id });
        if (generation.current !== request) return;
        buffer = await ctx.decodeAudioData(bytes);
        if (generation.current !== request) return;
        if (!(buffer.duration > 0)) throw Error(tr("audition.zero"));
        buffers.current.set(index, buffer);
      }
      const node = ctx.createBufferSource();
      const gain = ctx.createGain();
      node.buffer = buffer;
      node.loop = true;
      gain.gain.value = matchedGain(group.entries, entry);
      node.connect(gain).connect(ctx.destination);
      // Keep the previous version playing while loading. Sample its position only at the handoff.
      offset.current = (at ?? now()) % buffer.duration;
      stopSource();
      started.current = ctx.currentTime;
      node.start(started.current, offset.current);
      source.current = node;
      move(offset.current);
      select(index);
      play(true);
      load(undefined);
    } catch (error) {
      if (generation.current !== request) return;
      reset();
      fail(() => tr("audio.failed") + " · " + String(error));
    }
  }

  function seek(seconds: number) {
    if (!Number.isFinite(seconds) || duration <= 0) return;
    const resume = !!source.current;
    pause();
    offset.current = Math.min(Math.max(seconds, 0), duration);
    move(offset.current);
    if (resume) void start(selected);
  }

  function listen(index: number) {
    if (selected === index && playing) pause();
    else void start(index);
  }

  function mark() {
    if (selected < 0 || duration <= 0 || loading != null) return;
    const seconds = Math.floor(Math.min(now(), Math.max(duration - 0.001, 0)) * 1000) / 1000;
    return { index: selected, seconds };
  }

  return { selected, loading, playing, position, duration, error, pause, listen, seek, close, reset, mark, playAt: start };
}
