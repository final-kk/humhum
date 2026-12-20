import { tr } from "../../i18n/index.ts";
import { useState } from "react";
import { Copy, Pin, PinOff, SwitchCamera } from "lucide-react";
import { copyText, item, openMenu } from "../Studio/menuActions";
import type { SourceAttachment, SourcePin } from "../../../agent/protocol.ts";
import { useAgentStore } from "./agentStore";
import { AttachmentThumbnail } from "./GeneratedMedia";

function SourceRow({ file, pin, disabled }: { file: SourceAttachment; pin?: SourcePin; disabled: boolean }) {
  const setPin = useAgentStore((s) => s.setSourcePin);
  const video = file.mediaType.startsWith("video/");
  const pdf = file.mediaType === "application/pdf";
  const [audio, setAudio] = useState(pin ? pin.view === "audio" : !video && file.hasAudio);
  const [offset, setOffset] = useState(
    String(pin?.range.seconds ?? pin?.range.start_seconds ?? pin?.range.page ?? (pdf ? 1 : 0)),
  );
  const [until, setUntil] = useState(String(pin?.range.end_seconds ?? Math.min(15, file.durationSeconds ?? 0)));
  const duration = file.durationSeconds ?? 0;
  const n = Number(offset);
  const valid =
    offset !== "" &&
    (pdf
      ? n >= 1 && Number.isInteger(n)
      : audio
        ? n >= 0 && n < Number(until) && Number(until) <= duration
        : !video || (n >= 0 && n < duration));
  const view = pdf ? "page_image" : audio ? "audio" : video ? "frame" : "image";
  const range: Record<string, number> = {};
  if (pdf) range.page = n;
  else if (audio) {
    range.start_seconds = n;
    range.end_seconds = Number(until);
  } else if (video) range.seconds = n;
  if (!pdf && !file.mediaType.startsWith("image/") && !video && !audio)
    return (
      <div className="source-row">
        <AttachmentThumbnail attachment={file} />
        <small>{tr("sources.onDemand")}</small>
      </div>
    );
  return (
    <div className="source-row" onContextMenu={e => openMenu(e, [
      [
        item(pin ? PinOff : Pin, tr(pin ? "sources.unpin" : "sources.pin"),
          () => setPin(file.id, pin ? undefined : { source_id: file.id, scope: "session", view, range }),
          { disabled: disabled || (!pin && !valid) }),
        video && !!file.hasAudio && item(SwitchCamera, tr("sources.toggle"), () => setAudio(!audio), { disabled: !!pin || disabled }),
      ],
      [item(Copy, tr("context.copyName"), () => copyText(file.name))],
    ])}>
      <AttachmentThumbnail attachment={file} />
      {duration > 0 && <small>{tr("sources.duration", { seconds: duration.toFixed(2) })}</small>}
      {video && file.hasAudio && (
        <button
          className="pill-btn compact"
          type="button"
          disabled={!!pin || disabled}
          onClick={() => setAudio(!audio)}
          title={tr("sources.toggle")}
        >
          {audio ? tr("sources.audio") : tr("sources.video")}
        </button>
      )}
      {(pdf || video || audio) && (
        <label>
          {pdf ? tr("sources.page") : audio ? tr("sources.start") : tr("sources.time")}
          <input
            type="number"
            step={pdf ? 1 : "any"}
            min={pdf ? 1 : 0}
            disabled={!!pin || disabled}
            value={offset}
            onChange={(e) => setOffset(e.target.value)}
          />
        </label>
      )}
      {audio && (
        <label>
          {tr("sources.end")}
          <input
            type="number"
            min={0}
            step="any"
            disabled={!!pin || disabled}
            value={until}
            onChange={(e) => setUntil(e.target.value)}
          />
        </label>
      )}
      {pin?.range.tile && <small>{tr("sources.tile", { tile: pin.range.tile })}</small>}
      <button
        type="button"
        className="pill-btn compact"
        aria-pressed={!!pin}
        title={pin ? tr("sources.keep") : audio ? tr("sources.pinRange") : tr("sources.reuse")}
        disabled={disabled || (!pin && !valid)}
        onClick={() => setPin(file.id, pin ? undefined : { source_id: file.id, scope: "session", view, range })}
      >
        {pin ? <PinOff size={12} /> : <Pin size={12} />}
        {pin ? tr("sources.unpin") : tr("sources.pin")}
      </button>
    </div>
  );
}

export function SourceTray({ disabled }: { disabled: boolean }) {
  const session = useAgentStore((s) => s.sessions.find((item) => item.id === s.activeId));
  const [expanded, setExpanded] = useState(false);
  const pins = session?.history.sourcePins ?? [];
  const files = session?.turns.flatMap((turn) => turn.attachments ?? []).reverse();
  if (!files?.length) return null;
  return (
    <section className="agent-source-tray">
      <button
        className="pill-btn compact"
        type="button"
        aria-expanded={expanded}
        onClick={() => setExpanded(!expanded)}
      >
        <Pin size={11} />
        {tr("sources.files", { total: files.length })}
        {pins.length ? tr("sources.pinned") + pins.length : ""} {expanded ? "▴" : "▾"}
      </button>
      {!expanded &&
        pins.map((p) => (
          <span key={p.source_id} className="ctx-chip pinned">
            {files.find((f) => f.id === p.source_id)?.name}
          </span>
        ))}
      {expanded && (
        <div className="source-rows">
          {files.map((file) => {
            const pin = pins.find((p) => p.source_id === file.id);
            return (
              <SourceRow
                key={file.id + JSON.stringify(pin)}
                file={file}
                pin={pin}
                disabled={disabled || (!pin && pins.length >= 8)}
              />
            );
          })}
        </div>
      )}
    </section>
  );
}
