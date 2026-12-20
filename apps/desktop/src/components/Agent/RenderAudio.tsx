import { invoke } from "@tauri-apps/api/core";
import { AudioLines, ChevronRight, Play } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { tr, useLocale } from "../../i18n/index.ts";
import { StudioAudioPlayer } from "../Studio/StudioAudioPlayer";
import { useAgentStore } from "./agentStore";
import type { turnRenders } from "./renderAudioState.ts";
import { claimPreview } from "./previewOwner";
import "../../styles/render-audio.css";

export { questionAudioId } from "./renderAudioState.ts";

export function QuestionAudio({ id, label, sessionId, showLabel = false }: {
  id: string;
  label: string;
  sessionId?: string;
  showLabel?: boolean;
}) {
  useLocale();
  const session = useAgentStore((s) => s.activeId);
  const instanceId = useAgentStore((s) => s.activeProjectSessionId);
  const container = useRef<HTMLDivElement>(null);
  const release = useRef<() => void>(undefined);
  const [preview, setPreview] = useState<{ url?: string; error?: string }>();
  useLayoutEffect(() => () => release.current?.(), [instanceId, session, sessionId, id]);

  async function play() {
    if (!session || !instanceId || (sessionId && sessionId !== session)) return;
    let url: string | undefined;
    const stop = () => {
      container.current?.querySelector("audio")?.pause();
      if (url) URL.revokeObjectURL(url);
      unclaim();
      release.current = undefined;
      setPreview(undefined);
    };
    const unclaim = claimPreview(stop);
    release.current = stop;
    setPreview({});
    try {
      const bytes = await invoke<ArrayBuffer>("read_agent_render_audio", { instanceId, sessionId: session, id });
      if (release.current !== stop) return;
      const state = useAgentStore.getState();
      if (state.activeProjectSessionId !== instanceId || state.activeId !== session) return stop();
      url = URL.createObjectURL(new Blob([bytes], { type: "audio/wav" }));
      setPreview({ url });
    } catch (error) {
      if (release.current === stop) setPreview({ error: String(error) });
    }
  }

  const loading = preview && !preview.url && !preview.error;
  return (
    <div className="agent-render-clip" ref={container}>
      {preview?.url ? (
        <>
          {showLabel && <span>{label}</span>}
          <StudioAudioPlayer src={preview.url} ariaLabel={label} compact autoPlay />
        </>
      ) : (
        <button type="button" className="agent-render-play" aria-label={tr("audio.play", { label })}
          disabled={loading} onClick={() => void play()}>
          <Play size={13} aria-hidden />
          {loading ? tr("common.processing") : showLabel ? label : tr("common.play")}
        </button>
      )}
      {preview?.error && <span role="alert">{tr("audio.failed")} · {preview.error}</span>}
    </div>
  );
}

function title(name: string) {
  if (name === "baseline") return tr("agent.renderBaseline");
  if (name === "repeat") return tr("agent.renderRepeat");
  if (name === "Master") return tr("common.master");
  return name || tr("common.audition");
}

export function RenderAudio({ groups, expanded }: ReturnType<typeof turnRenders>) {
  useLocale();
  const [open, setOpen] = useState<boolean>();
  if (!groups.length) return null;
  const visible = open ?? expanded;
  const count = groups.reduce((n, group) => n + group.clips.length, 0);
  return (
    <section className="agent-render-card">
      <button type="button" aria-expanded={visible} onClick={() => setOpen(!visible)}>
        <AudioLines size={15} aria-hidden />
        {tr("agent.renderPreviews", { count })}
        <ChevronRight size={14} aria-hidden />
      </button>
      {visible && groups.map(({ step, clips }) => (
        <div key={clips[0].id} className="agent-render-group">
          {groups.length > 1 && step != null && <small>{tr("inspector.stepNumber", { number: step })}</small>}
          {clips.map(({ id, name }) => (
            <QuestionAudio key={id} id={id} label={title(name)} showLabel />
          ))}
        </div>
      ))}
    </section>
  );
}
