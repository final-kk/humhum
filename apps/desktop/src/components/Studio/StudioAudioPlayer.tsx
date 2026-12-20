import { tr } from "../../i18n/index.ts";
import { Copy, Pause, Play, SkipBack } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { useEffect, useRef, useState } from "react";

interface StudioAudioPlayerProps {
  src: string;
  ariaLabel: string;
  autoPlay?: boolean;
  compact?: boolean;
  seekRequest?: { time: number; seq: number };
  onTimeChange?: (current: number, duration: number, playing: boolean) => void;
}

function formatClock(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return "0:00";
  const whole = Math.floor(seconds);
  const mins = Math.floor(whole / 60);
  const secs = whole % 60;
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

/** Theme-aligned audio player replacing unstyled browser <audio controls>. */
export function StudioAudioPlayer({
  src,
  ariaLabel,
  autoPlay = false,
  compact = false,
  seekRequest,
  onTimeChange,
}: StudioAudioPlayerProps) {
  const audioRef = useRef<HTMLAudioElement>(null);
  const appliedSeek = useRef<StudioAudioPlayerProps["seekRequest"]>(undefined);
  const [playing, setPlaying] = useState(false);
  const [current, setCurrent] = useState(0);
  const [duration, setDuration] = useState(0);
  const [seeking, setSeeking] = useState<number>();
  const [error, setError] = useState(false);

  useEffect(() => {
    setPlaying(false);
    setCurrent(0);
    setDuration(0);
    setSeeking(undefined);
    setError(false);
  }, [src]);

  useEffect(() => {
    if (!seekRequest || seekRequest === appliedSeek.current || !audioRef.current) return;
    appliedSeek.current = seekRequest;
    const el = audioRef.current;
    const limit = Number.isFinite(el.duration) && el.duration > 0 ? el.duration : duration;
    const next = Math.max(0, Math.min(limit || seekRequest.time, seekRequest.time));
    el.currentTime = next;
    setCurrent(next);
    onTimeChange?.(next, limit, !el.paused);
  }, [seekRequest, duration, onTimeChange]);

  function togglePlay() {
    const el = audioRef.current;
    if (!el) return;
    if (el.paused) {
      void el.play().catch(() => setError(true));
    } else {
      el.pause();
    }
  }

  const shownTime = seeking ?? current;

  return (
    <div className={`studio-audio-player ${compact ? "compact" : ""}`} role="group" aria-label={ariaLabel}
      onContextMenu={e => openMenu(e, [
        [
          item(playing ? Pause : Play, tr(playing ? "audio.pause" : "audio.play", { label: ariaLabel }), togglePlay, { disabled: error }),
          item(SkipBack, tr("context.startAudio"), () => {
            if (audioRef.current) audioRef.current.currentTime = 0;
            setSeeking(undefined);
            setCurrent(0);
          }, { disabled: error }),
        ],
        [item(Copy, tr("context.copyTime"), () => copyText(formatClock(shownTime)))],
      ])}>
      <audio
        ref={audioRef}
        src={src}
        preload="metadata"
        autoPlay={autoPlay}
        onLoadedMetadata={(event) => {
          const d = Number.isFinite(event.currentTarget.duration) ? event.currentTarget.duration : 0;
          setDuration(d);
          setError(false);
          onTimeChange?.(event.currentTarget.currentTime, d, !event.currentTarget.paused);
        }}
        onTimeUpdate={(event) => {
          const t = event.currentTarget.currentTime;
          const d = Number.isFinite(event.currentTarget.duration) ? event.currentTarget.duration : duration;
          setCurrent(t);
          onTimeChange?.(t, d, !event.currentTarget.paused);
        }}
        onPlay={() => {
          setPlaying(true);
          onTimeChange?.(audioRef.current?.currentTime ?? current, duration, true);
        }}
        onPause={() => {
          setPlaying(false);
          onTimeChange?.(audioRef.current?.currentTime ?? current, duration, false);
        }}
        onEnded={() => {
          setPlaying(false);
          setCurrent(0);
          onTimeChange?.(0, duration, false);
        }}
        onError={() => {
          setPlaying(false);
          setError(true);
        }}
      />
      <button
        type="button"
        className={`play-circle-btn ${playing ? "playing" : ""}`}
        aria-label={playing ? tr("audio.pause", { label: ariaLabel }) : tr("audio.play", { label: ariaLabel })}
        disabled={error}
        onClick={togglePlay}
      >
        {playing ? <Pause size={compact ? 11 : 12} /> : <Play size={compact ? 11 : 12} className="studio-audio-play-icon" />}
      </button>
      <input
        type="range"
        className="sleek-range"
        aria-label={tr("audio.progress", { label: ariaLabel })}
        min={0}
        max={duration > 0 ? duration : 1}
        step={0.01}
        disabled={error || duration <= 0}
        value={Math.min(shownTime, duration > 0 ? duration : 1)}
        onChange={(event) => setSeeking(+event.target.value)}
        onPointerUp={() => {
          if (seeking !== undefined && audioRef.current) {
            audioRef.current.currentTime = seeking;
            setCurrent(seeking);
          }
          setSeeking(undefined);
        }}
        onPointerCancel={() => setSeeking(undefined)}
        onKeyUp={() => {
          if (seeking !== undefined && audioRef.current) {
            audioRef.current.currentTime = seeking;
            setCurrent(seeking);
          }
          setSeeking(undefined);
        }}
      />
      <span className="mono studio-audio-time">
        {formatClock(shownTime)} / {formatClock(duration)}
      </span>
      {error && <span className="badge badge-danger">{tr("audio.failed")}</span>}
    </div>
  );
}
