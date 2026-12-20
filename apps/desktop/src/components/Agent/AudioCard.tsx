import { useMessage } from "../../i18n/useMessage.ts";
import { tr, useLocale } from "../../i18n/index.ts";
import { invoke } from "@tauri-apps/api/core";
import { Activity, GitBranch, Music, Play, Sliders, Square } from "lucide-react";
import { memo, useEffect, useState } from "react";
import { create } from "zustand";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import type { ProjectVersion, SemanticNote } from "../../types/schema";
import { SavedProposals } from "./ProposalAudio";

type ChartData = { title: string; proposal_id?: string } & (
  | { type: "eq_masking"; low_hz: number; high_hz: number; series: { label: string; points: [number, number][] }[] }
  | { type: "piano_roll"; track_id?: string; start_beat?: number; duration_beats: number; notes: SemanticNote[] }
  | { type: "chord_ribbon"; chords: { beat: number; label: string; degree?: string }[] }
  | { type: "bounce_telemetry"; integrated_lufs: number; true_peak_dbtp: number; dynamic_range_lu: number; waveform?: number[] }
  | { type: "branch_diff"; source_branch: string; target_branch: string; rows: { label: string; before: string; after: string }[] }
);

export interface AudioCardMessage {
  schema_version: 1;
  source: "generated" | "engine";
  version: ProjectVersion;
  data: ChartData;
}

const WIDTH = 320;
const HEIGHT = 72;
const COLORS = ["var(--accent)", "var(--secondary)", "var(--ai-accent)"];
const limit = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

const usePhrase = create<{ active: { id: string; owner: string; waiting: boolean } | null }>(() => ({ active: null }));
let finishTimer: number | undefined;

function clearPhrase(id: string) {
  if (usePhrase.getState().active?.id !== id) return;
  window.clearTimeout(finishTimer);
  usePhrase.setState({ active: null });
}

function stopEnginePhrase(id: string) {
  return invoke("agent_audition_phrase", { command: { type: "stop", id } });
}

function ProposalLink({ proposalId }: { proposalId: string }) {
  const version = useProjectStore((s) => s.projectVersion);
  return <SavedProposals version={version} proposalId={proposalId} />;
}

function PianoRollAuditionButton({
  version,
  data,
}: {
  version: ProjectVersion;
  data: Extract<ChartData, { type: "piano_roll" }>;
}) {
  const project = useProjectStore(
    useShallow((s) => ({
      projectVersion: s.projectVersion,
      activeBranch: s.activeBranch,
      revision: s.revision,
      isPlaying: s.isPlaying,
      selectedTrackId: s.selectedTrackId,
    }))
  );
  const [status, setStatus] = useMessage();
  const [owner] = useState(() => crypto.randomUUID());
  const active = usePhrase((state) => state.active);
  const auditioning = active?.owner === owner;
  const stale = project.projectVersion
    ? version.session_id !== project.projectVersion.session_id || version.sequence !== project.projectVersion.sequence
    : version.branch !== project.activeBranch || version.revision !== project.revision;

  useEffect(() => {
    if ((!stale && !project.isPlaying) || !auditioning) return;
    clearPhrase(active.id);
    void stopEnginePhrase(active.id).catch(() => {});
  }, [stale, project.isPlaying, auditioning, active]);

  useEffect(() => {
    return () => {
      const preview = usePhrase.getState().active;
      if (preview?.owner === owner) {
        clearPhrase(preview.id);
        void stopEnginePhrase(preview.id).catch(() => {});
      }
    };
  }, [owner]);

  async function listen() {
    const previous = usePhrase.getState().active;
    if (previous?.owner === owner) {
      try {
        await stopEnginePhrase(previous.id);
        clearPhrase(previous.id);
        setStatus("");
      } catch (error) {
        setStatus(String(error));
      }
      return;
    }
    if (stale || previous?.waiting || project.isPlaying) return;
    const trackId = data.track_id ?? project.selectedTrackId;
    if (!trackId) {
      setStatus(() => tr("audition.chooseTrack"));
      return;
    }
    if (previous) {
      clearPhrase(previous.id);
      void stopEnginePhrase(previous.id).catch(() => {});
    }
    setStatus("");
    const id = crypto.randomUUID();
    usePhrase.setState({ active: { id, owner, waiting: true } });
    try {
      const duration = await invoke<number>("agent_audition_phrase", {
        version,
        command: {
          type: "start",
          id,
          track_id: trackId,
          start_beat: data.start_beat ?? null,
          duration_beats: data.duration_beats,
          notes: data.notes.map(({ pitch, velocity, start_beat, duration_beats }) => ({
            pitch,
            velocity,
            start_beat,
            duration_beats,
          })),
        },
      });
      if (usePhrase.getState().active?.id !== id) {
        void stopEnginePhrase(id).catch(() => {});
        return;
      }
      usePhrase.setState({ active: { id, owner, waiting: false } });
      finishTimer = window.setTimeout(() => clearPhrase(id), duration);
    } catch (error) {
      clearPhrase(id);
      setStatus(String(error));
    }
  }

  return (
    <>
      <div className="agent-chart-actions">
        <button
          type="button"
          className="pill-btn compact"
          disabled={!auditioning && (stale || project.isPlaying || active?.waiting || !data.notes.length)}
          title={project.isPlaying ? tr("audition.pauseFirst") : stale ? tr("audition.changed") : undefined}
          onClick={() => void listen()}
        >
          {auditioning ? <Square size={11} /> : <Play size={11} />}
          <span>{auditioning ? tr("common.stopAudition") : tr("audition.phrase")}</span>
        </button>
      </div>
      {status && (
        <div className="studio-notice" data-tone="danger" role="alert">
          {status}
        </div>
      )}
    </>
  );
}

export const AudioCard = memo(function AudioCard({ chart }: { chart: AudioCardMessage }) {
  useLocale();
  const { data, version } = chart;
  if (chart.schema_version !== 1) return null;

  const cardIcon =
    data.type === "eq_masking" ? (
      <Sliders size={14} className="ui-text-accent" />
    ) : data.type === "piano_roll" ? (
      <Music size={14} className="ui-text-accent" />
    ) : data.type === "chord_ribbon" ? (
      <Music size={14} className="ui-text-ai" />
    ) : data.type === "branch_diff" ? (
      <GitBranch size={14} className="ui-text-ai" />
    ) : (
      <Activity size={14} className="audio-viz-icon-sec" />
    );

  return (
    <figure className="audio-viz-card ui-m-0">
      <figcaption className="audio-viz-head">
        <span className="audio-viz-title">
          {cardIcon}
          <span>{data.title}</span>
        </span>
        <span className="badge mono ui-fs-2xs">
          {chart.source === "engine" ? tr("audition.measured") : tr("audition.generate")} · r{version.revision}
        </span>
      </figcaption>

      {data.type === "eq_masking" && (
        <>
          <EqPreview data={data} />
          <div className="audio-viz-legend mono">
            {data.series.map((item, index) => (
              <span key={index} className={`audio-viz-series-${index % 3}`}>
                ● {item.label}
              </span>
            ))}
          </div>
        </>
      )}

      {data.type === "piano_roll" && <PianoPreview notes={data.notes} beats={data.duration_beats} />}

      {data.type === "chord_ribbon" && (
        <div className="audio-chord-grid">
          {data.chords.map((chord, index) => (
            <div key={index} title={tr("common.beat", { beat: chord.beat })} className="audio-chord-cell">
              <div className="audio-chord-label">{chord.label}</div>
              {chord.degree && <div className="audio-chord-degree">{chord.degree}</div>}
            </div>
          ))}
        </div>
      )}

      {data.type === "bounce_telemetry" && (
        <>
          {data.waveform?.length ? (
            <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} role="img" aria-label={tr("audition.waveform")} className="audio-viz-svg">
              {data.waveform.map((peak, index, samples) => {
                const x = (index * WIDTH) / samples.length;
                const amplitude = (Math.abs(peak) * HEIGHT) / 2;
                return <line key={index} x1={x} x2={x} y1={HEIGHT / 2 - amplitude} y2={HEIGHT / 2 + amplitude} stroke="var(--secondary)" vectorEffect="non-scaling-stroke" />;
              })}
            </svg>
          ) : null}
          <div className="ui-row-wrap">
            <span className="badge badge-accent mono">{data.integrated_lufs.toFixed(1)} LUFS</span>
            <span className="badge badge-warn mono">{data.true_peak_dbtp.toFixed(1)} dBTP</span>
            <span className="badge badge-sec mono">{tr("audition.range", { range: data.dynamic_range_lu.toFixed(1) })}</span>
          </div>
        </>
      )}

      {data.type === "branch_diff" && (
        <div className="agent-prose audio-viz-table-wrap">
          <table>
            <thead>
              <tr>
                <th>{tr("common.parameters")}</th>
                <th>{data.source_branch}</th>
                <th>{data.target_branch}</th>
              </tr>
            </thead>
            <tbody>
              {data.rows.map((row, index) => (
                <tr key={index}>
                  <th>{row.label}</th>
                  <td>{row.before}</td>
                  <td>{row.after}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {data.type === "piano_roll" && <PianoRollAuditionButton version={version} data={data} />}
      {data.proposal_id && <ProposalLink proposalId={data.proposal_id} />}
    </figure>
  );
});

function EqPreview({ data }: { data: Extract<ChartData, { type: "eq_masking" }> }) {
  const left = 31;
  const right = WIDTH - 8;
  const top = 8;
  const bottom = HEIGHT - 13;
  const levels = data.series.flatMap(({ points }) => points.map(([, db]) => db));
  const [min, max] = levels.reduce(([low, high], db) => [Math.min(low, db), Math.max(high, db)], [0, 0]);
  const lowDb = Math.min(-6, Math.floor(min / 6) * 6);
  const highDb = Math.max(6, Math.ceil(max / 6) * 6);
  const x = (hz: number) => left + limit(Math.log10(Math.max(20, hz) / 20) / 3, 0, 1) * (right - left);
  const y = (db: number) => top + ((highDb - db) / (highDb - lowDb)) * (bottom - top);

  return (
    <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} role="img" aria-label={tr("audition.energy")} className="audio-viz-svg">
      <rect x={x(data.low_hz)} y={top} width={Math.max(0, x(data.high_hz) - x(data.low_hz))} height={bottom - top} fill="var(--sig-warn-tint)" />
      <g stroke="var(--panel-border)" fill="var(--text-3)" fontSize={8}>
        {[lowDb, 0, highDb].map((db) => (
          <g key={db}>
            <line x1={left} x2={right} y1={y(db)} y2={y(db)} />
            <text x={left - 3} y={y(db) + 3} textAnchor="end" stroke="none">
              {db} dB
            </text>
          </g>
        ))}
        {([[20, "20"], [200, "200"], [2000, "2k"], [20000, "20k"]] as const).map(([hz, label]) => (
          <g key={hz}>
            <line x1={x(hz)} x2={x(hz)} y1={top} y2={bottom} />
            <text x={x(hz)} y={HEIGHT - 3} textAnchor={hz === 20000 ? "end" : "middle"} stroke="none">
              {label}
            </text>
          </g>
        ))}
      </g>
      {data.series.map((line, index) => (
        <polyline
          key={`${line.label}-${index}`}
          points={line.points.map(([hz, db]) => `${x(hz)},${y(db)}`).join(" ")}
          fill="none"
          stroke={COLORS[index % COLORS.length]}
          strokeWidth={1.8}
          vectorEffect="non-scaling-stroke"
        />
      ))}
    </svg>
  );
}

function PianoPreview({ notes, beats }: { notes: SemanticNote[]; beats: number }) {
  const low = notes.reduce((min, item) => Math.min(min, item.pitch), 127);
  const high = notes.reduce((max, item) => Math.max(max, item.pitch), 0);
  const duration = Math.max(0.01, beats);

  return (
    <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} role="img" aria-label={tr("audition.preview")} className="audio-viz-svg">
      {notes.map((note, index) => (
        <rect
          key={`${note.id}-${index}`}
          x={(note.start_beat / duration) * WIDTH}
          y={high === low ? 4 + (HEIGHT - 14) / 2 : 4 + ((high - note.pitch) / (high - low)) * (HEIGHT - 14)}
          width={Math.max(4, (note.duration_beats / duration) * WIDTH - 1)}
          height={6}
          rx={2}
          fill="var(--accent)"
          fillOpacity={0.4 + limit(note.velocity, 0, 1) * 0.6}
        />
      ))}
    </svg>
  );
}
