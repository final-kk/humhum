import { useMessage } from "../../i18n/useMessage.ts";
import { tr } from "../../i18n/index.ts";
import { showMusic } from "../Studio/musicSource";
import { invoke } from "@tauri-apps/api/core";
import { Copy, FileAudio, FileMusic, FileText, Film, Info, Music, Play, Plus, X } from "lucide-react";
import { copyText, item, openMenu } from "../Studio/menuActions";
import { useEffect, useRef, useState } from "react";
import type { AudioArtifact, SourceAttachment } from "../../../agent/protocol.ts";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import { StudioAudioPlayer } from "../Studio/StudioAudioPlayer";

export function currentMusicTarget() {
  const state = useProjectStore.getState();
  const version = state.projectVersion;
  if (!version) return undefined;
  const track = state.project?.tracks.find((item) => item.kind === "audio" && item.id === state.selectedTrackId);
  return { version, trackId: track?.id, beat: telemetryBus.getLatest().playhead_beat };
}

export async function stageAttachment(file: File, instance: string) {
  if (!file.size || file.size > 2 * 1024 ** 3) throw new Error(tr("media.invalid"));
  const upload = crypto.randomUUID();
  const chunk = 4 * 1024 ** 2;
  const name = JSON.stringify(file.name || tr("media.attachment")).replace(/[^\x20-\x7e]/g,
    c => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
  for (let offset = 0; offset < file.size; offset += chunk) {
    const bytes = await file.slice(offset, offset + chunk).arrayBuffer();
    const attachment = await invoke<SourceAttachment | null>("stage_agent_attachment", bytes, {
      headers: { "x-instance": instance, "x-upload": upload, "x-name": name,
        "x-offset": String(offset), "x-final": offset + chunk >= file.size ? "1" : "0" },
    });
    if (attachment) return attachment;
  }
  throw new Error(tr("media.failed"));
}

export function AttachmentThumbnail({ attachment, remove }: { attachment: SourceAttachment; remove?: () => void }) {
  const [url, setUrl] = useState<string>();
  useEffect(() => {
    if (!attachment.mediaType.startsWith("image/")) return;
    let keep = true;
    let current: string | undefined;
    void invoke<ArrayBuffer>("read_agent_image", { id: attachment.id }).then((buffer) => {
      if (!keep) return;
      current = URL.createObjectURL(new Blob([buffer], { type: attachment.mediaType }));
      setUrl(current);
    }).catch(() => {});
    return () => { keep = false; if (current) URL.revokeObjectURL(current); };
  }, [attachment.id, attachment.mediaType]);
  const Icon = attachment.mediaType.startsWith("video/") ? Film
    : attachment.mediaType === "audio/midi" ? FileMusic
    : attachment.mediaType.startsWith("audio/") ? FileAudio : FileText;
  const kindIcon = attachment.mediaType.startsWith("image/") ? null : <Icon size={13} className="agent-media-kind-icon" />;
  return <span className="agent-media-thumbnail" onContextMenu={e => {
    if (e.currentTarget.closest(".source-row:has(.pill-btn)")) return;
    openMenu(e, [
      [item(Copy, tr("context.copyName"), () => copyText(attachment.name))],
      [remove && item(X, tr("common.remove"), remove, { danger: true })],
    ]);
  }}>
    {url ? <img src={url} alt={attachment.name} /> : kindIcon}
    <span title={attachment.name}>{attachment.name}</span>
    {remove && <button type="button" className="ctx-chip-btn" aria-label={tr("media.remove", { name: attachment.name })} onClick={remove}><X size={11} /></button>}
  </span>;
}

export function GeneratedAudioCard({ audio,referenceOnly=false }: { audio: AudioArtifact;referenceOnly?:boolean }) {
  const [artifact, setArtifact] = useState(audio);
  const [status, setStatus] = useMessage();
  const [loading, setLoading] = useState(false);
  const [placing, setPlacing] = useState(false);
  const [url, setUrl] = useState<string>();
  const [newPlacement, setNewPlacement] = useState(false);
  const [playPos, setPlayPos] = useState(0);
  const [playDur, setPlayDur] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [seekRequest, setSeekRequest] = useState<{ time: number; seq: number }>();
  const seekSeq = useRef(0);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    void invoke<AudioArtifact>("get_agent_audio", { id: audio.id }).then((stored) => {
      if (mounted.current) setArtifact((current) => ({ ...stored, placementError: current.placementError ?? stored.placementError }));
    }).catch(() => {});
    return () => { mounted.current = false; };
  }, [audio.id]);
  useEffect(() => () => { if (url) URL.revokeObjectURL(url); }, [url]);

  async function listen() {
    setStatus(undefined);
    setLoading(true);
    try {
      const buffer = await invoke<ArrayBuffer>("read_agent_audio", { id: artifact.id });
      if (mounted.current) setUrl(URL.createObjectURL(new Blob([buffer], { type: "audio/wav" })));
    } catch (error) { setStatus(String(error)); }
    finally { setLoading(false); }
  }

  async function insert(here: boolean) {
    const target = here ? currentMusicTarget() : undefined;
    if (here && !target) { setStatus(() => tr("common.openFirst")); return; }
    setPlacing(true);
    try {
      setArtifact(await invoke<AudioArtifact>("insert_generated_audio", { id: artifact.id, here: target }));
      setStatus(undefined);
    } catch (error) { setStatus(String(error)); setNewPlacement(true); }
    finally { setPlacing(false); }
  }

  const peaks = artifact.waveform;
  const totalDur = playDur > 0 ? playDur : artifact.seconds;
  const playRatio = totalDur > 0 ? Math.max(0, Math.min(1, playPos / totalDur)) : 0;
  const alertText = status || artifact.placementError;
  return <figure className="audio-viz-card generated-audio-card" onContextMenu={e => openMenu(e, [
    [
      !url && item(Play, tr("common.audition"), listen, { disabled: loading }),
      !referenceOnly && artifact.kind === "music" && artifact.insertedRevision == null &&
        item(Plus, tr(newPlacement || artifact.placementError ? "media.cursor" : "media.insert"),
          () => insert(newPlacement || !!artifact.placementError), { disabled: placing }),
    ],
    [
      !referenceOnly && !!artifact.generation?.continuation_id && item(Music, tr("media.continue"), () =>
        showMusic({ action: "continue", generation: artifact.generation })),
      !referenceOnly && !!artifact.generation && item(Info, tr("common.generationDetails"), () =>
        showMusic({ action: "info", generation: artifact.generation })),
    ],
    [item(Copy, tr("context.copyTitle"), () => copyText(artifact.title))],
  ])}>
    <figcaption className="audio-viz-head"><strong>{artifact.title}</strong><span className="badge mono">{tr("media.duration", { model: artifact.model, seconds: artifact.seconds.toFixed(1) })}</span></figcaption>
    {peaks.length > 0 && (
      <svg
        viewBox="0 0 320 54"
        role="img"
        aria-label={tr("media.waveform")}
        className={`audio-viz-svg${url ? " is-seekable" : ""}`}
        onClick={(e) => {
          if (!url || totalDur <= 0) return;
          const rect = e.currentTarget.getBoundingClientRect();
          const ratio = rect.width > 0 ? Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width)) : 0;
          seekSeq.current += 1;
          setSeekRequest({ time: ratio * totalDur, seq: seekSeq.current });
        }}
      >
        {peaks.map((peak, i) => {
          const x = (i + 0.5) * 320 / peaks.length;
          return <line key={i} x1={x} x2={x} y1={27 - 25 * peak} y2={27 + 25 * peak} stroke="var(--ai-accent)" vectorEffect="non-scaling-stroke" />;
        })}
        {url && (playing || playPos > 0) && (
          <line x1={playRatio * 320} x2={playRatio * 320} y1={2} y2={52} stroke="var(--text-1)" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
        )}
      </svg>
    )}
    {url && (
      <StudioAudioPlayer
        autoPlay
        compact
        src={url}
        ariaLabel={tr("media.play")}
        seekRequest={seekRequest}
        onTimeChange={(current, duration, isPlaying) => {
          setPlayPos(current);
          if (duration > 0) setPlayDur(duration);
          setPlaying(isPlaying);
        }}
      />
    )}
    <div className="agent-chart-actions">
      {!url && <button type="button" className="pill-btn compact" disabled={loading} onClick={() => void listen()}>{loading ? tr("media.loading") : tr("common.audition")}</button>}
      {!referenceOnly&&artifact.generation?.continuation_id && <button type="button" className="pill-btn compact" onClick={()=>showMusic({action:"continue",generation:artifact.generation})}>{tr("media.continue")}</button>}
      {!referenceOnly&&artifact.generation && <button type="button" className="pill-btn compact" onClick={()=>showMusic({action:"info",generation:artifact.generation})}>{tr("common.generationDetails")}</button>}
      {!referenceOnly&&artifact.kind === "music" && artifact.insertedRevision == null && <button type="button" className="pill-btn compact active"
        disabled={placing} onClick={() => void insert(newPlacement || Boolean(artifact.placementError))}>
        {placing ? tr("media.inserting") : newPlacement || artifact.placementError ? tr("media.cursor") : tr("media.insert")}
      </button>}
      {!referenceOnly&&artifact.insertedRevision != null && <span role="status" className="badge badge-sec">{tr("media.inserted", { revision: artifact.insertedRevision })}</span>}
    </div>
    {alertText && <div role="alert" className="studio-notice" data-tone="danger">{alertText}</div>}
  </figure>;
}
