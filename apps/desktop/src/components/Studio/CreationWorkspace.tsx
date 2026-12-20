import { tr } from "../../i18n/index.ts";
import { AudioLines, AudioWaveform, Disc3, Mic, Piano, Sparkles, type LucideIcon } from "lucide-react";
import { item, openMenu } from "./menuActions";
import { useEffect, useId, useState } from "react";
import { useProjectStore, type CreationTool } from "../../store/projectStore";
import { ArrangementCandidates } from "./ArrangementCandidates";
import { AudioWarpEditor } from "./AudioWarpEditor";
import { DrumEditor } from "./DrumEditor";
import { HummingEditor } from "./HummingEditor";
import { JamEditor } from "./JamEditor";
import { SampleInstrumentEditor } from "./SampleInstrumentEditor";
import { WindowToolbar } from "./WindowToolbar";
import { creationCommands, useKeymap, withHint } from "../../shortcuts/commands";

const TOOLS: { id: CreationTool; label: string; icon: LucideIcon }[] = [
  { id: "humming", get label() { return tr("commands.humming"); }, icon: Mic },
  { id: "drum", get label() { return tr("creation.drums"); }, icon: Disc3 },
  { id: "arrangement", get label() { return tr("creation.variants"); }, icon: Sparkles },
  { id: "jam", get label() { return tr("commands.jam"); }, icon: Piano },
  { id: "sampler", get label() { return tr("creation.sampler"); }, icon: AudioLines },
  { id: "warp", get label() { return tr("creation.warp"); }, icon: AudioWaveform },
];

export function CreationWorkspace() {
  const baseId = useId();
  const keymap = useKeymap();
  const hasProject = useProjectStore((s) => Boolean(s.project));
  const track = useProjectStore((s) => (s.selectedTrackId ? s.trackMetaById[s.selectedTrackId] : undefined));
  const clip = useProjectStore((s) => {
    const tId = s.selectedTrackId;
    const cId = s.selectedClipId;
    return tId && cId && Boolean(s.clipsByTrackId[tId]?.includes(cId)) ? s.clipById[cId] : undefined;
  });
  const tool = useProjectStore((s) => s.creationTool);
  const setTool = useProjectStore((s) => s.setCreationTool);
  const [mounted, setMounted] = useState<CreationTool[]>(() => [tool]);

  useEffect(() => {
    setMounted((current) => (current.includes(tool) ? current : [...current, tool]));
  }, [tool]);

  const readyMap: Record<CreationTool, string | undefined> = {
    humming: clip?.content.type === "audio" ? tr("creation.transcribe") : undefined,
    drum: track?.kind === "instrument" && clip?.content.type === "symbolic" ? tr("creation.midi") : undefined,
    arrangement: hasProject ? tr("creation.project") : undefined,
    jam: hasProject ? tr("creation.project") : undefined,
    sampler: track?.source.type === "sampler" ? tr("creation.instrument") : undefined,
    warp: clip?.content.type === "audio" ? tr("creation.audio") : undefined,
  };

  const contextLabel =
    track && clip
      ? tr("creation.clip", { track: track.name, type: clip.content.type === "audio" ? tr("common.audio") : "MIDI", name: clip.name })
      : track
        ? tr("creation.noClip", { name: track.name })
        : tr("creation.noSelection");

  return (
    <div className="extended-dock-wrap">
      <WindowToolbar className="creation-toolbar">
        <div
          className="creation-tool-tabs"
          role="tablist"
          aria-label={tr("creation.switch")}
          onContextMenu={event => openMenu(event, [
            TOOLS.map(entry => item(entry.icon, entry.label, () => setTool(entry.id), { command: creationCommands[entry.id], checked: tool === entry.id })),
          ])}
          onKeyDown={(event) => {
            if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
            event.preventDefault();
            const idx = TOOLS.findIndex((t) => t.id === tool);
            const next = TOOLS[(idx + (event.key === "ArrowRight" ? 1 : -1) + TOOLS.length) % TOOLS.length];
            setTool(next.id);
          }}
        >
          {TOOLS.map((entry) => {
            const readyTitle = readyMap[entry.id];
            return (
              <button
                key={entry.id}
                id={`${baseId}-tab-${entry.id}`}
                type="button"
                role="tab"
                aria-selected={tool === entry.id}
                aria-controls={`${baseId}-panel-${entry.id}`}
                title={withHint(keymap, creationCommands[entry.id], readyTitle ? `${entry.label}（${readyTitle}）` : entry.label)}
                className={`creation-tool-tab ${tool === entry.id ? "active" : ""}`}
                onClick={() => setTool(entry.id)}
              >
                <entry.icon size={12} />
                <span>{entry.label}</span>
                {readyTitle && <span className="creation-ready-dot" aria-hidden="true" />}
              </button>
            );
          })}
        </div>

        <div className="creation-context-wrap">
          <span className={`badge creation-context-badge ${track ? "badge-accent" : ""}`} title={contextLabel}>
            {contextLabel}
          </span>
        </div>
      </WindowToolbar>

      <div className="extended-dock-body">
        {mounted.map((id) => (
          <div
            key={id}
            id={`${baseId}-panel-${id}`}
            role="tabpanel"
            aria-labelledby={`${baseId}-tab-${id}`}
            hidden={tool !== id}
          >
            {id === "humming" && <HummingEditor />}
            {id === "drum" && <DrumEditor />}
            {id === "arrangement" && <ArrangementCandidates />}
            {id === "jam" && <JamEditor active={tool === "jam"} />}
            {id === "sampler" && <SampleInstrumentEditor />}
            {id === "warp" && <AudioWarpEditor />}
          </div>
        ))}
      </div>
    </div>
  );
}
