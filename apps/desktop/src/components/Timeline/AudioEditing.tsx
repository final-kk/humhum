import { fileActions } from "../Studio/fileMenus";
import { useMessage } from "../../i18n/useMessage.ts";
import { failureMessage } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { open } from "@tauri-apps/plugin-dialog";
import { Check, ChevronRight, Copy, Crosshair, FolderOpen, Link2, ListChecks, Maximize, RotateCcw, Scissors, Trash2, X, ZoomIn, ZoomOut } from "lucide-react";
import { studio } from "../../store/studioLink";
import { copyText, item, openMenu, submenu } from "../Studio/menuActions";
import { useEffect, useState, type CSSProperties } from "react";
import { bridge, isTauriRuntime } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import {
  newUuid,
  type AudioEventChanges,
  type AudioMediaReport,
  type BeatRange,
  type Clip,
  type MediaSource,
  type Track,
} from "../../types/schema";
import { Select } from "../Studio/Select";
import { StudioDialog } from "../Studio/StudioDialogs";
import { Switch } from "../Studio/Switch";

const fields = {
  get left_beat() { return tr("audioEdit.left"); },
  get right_beat() { return tr("audioEdit.right"); },
  get source_start_sec() { return tr("audioEdit.offset"); },
  get gain_db() { return tr("audioEdit.gain"); },
  get fade_in_ms() { return tr("audioEdit.fadeIn"); },
  get fade_out_ms() { return tr("audioEdit.fadeOut"); },
};

const fmtBeat = (b: number) => Number(b.toFixed(3)).toString();

function useEditVersion() {
  const [version] = useState(() => useProjectStore.getState().projectVersion ?? undefined);
  const execute = useProjectStore((s) => s.executeCommand);
  return { version, execute };
}

function SourceWaveform({ clipId, trim }: { clipId: string; trim: number }) {
  const [data, setData] = useState<Extract<AudioMediaReport, { type: "waveform" }>>();
  const [view, setView] = useState<{ start_frame: number; frame_count?: number }>({ start_frame: 0 });
  const [error, setError] = useMessage();

  useEffect(() => {
    let live = true;
    void bridge
      .inspectAudioMedia({ type: "waveform", clip_id: clipId, ...view, bins: 900 })
      .then((result) => {
        if (live && result.type === "waveform") {
          setData(result);
          setError("");
        }
      })
      .catch((e) => {
        if (live) setError(String(e));
      });
    return () => {
      live = false;
    };
  }, [clipId, view]);

  function zoom(factor: number, position?: number) {
    if (!data) return;
    const size = Math.max(1, Math.min(data.source_frames, Math.round(data.frame_count * factor)));
    const cursor = Math.round(trim * data.sample_rate);
    const center =
      position ??
      (cursor >= data.start_frame && cursor < data.start_frame + data.frame_count
        ? cursor
        : data.start_frame + data.frame_count / 2);
    setView({
      start_frame: Math.max(0, Math.min(data.source_frames - size, Math.round(center - size / 2))),
      frame_count: size,
    });
  }

  const trimFrame = data ? Math.round(trim * data.sample_rate) : 0;
  const trimVisible =
    !!data && data.frame_count > 0 && trimFrame >= data.start_frame && trimFrame <= data.start_frame + data.frame_count;
  const trimX = trimVisible && data ? ((trimFrame - data.start_frame) / data.frame_count) * data.extrema.length : 0;

  return (
    <section aria-label={tr("audioEdit.waveform")} className="audio-source-wave">
      {error && (
        <div className="studio-notice" data-tone="danger" role="alert">
          {error}
        </div>
      )}
      {!data && !error && <div className="shimmer-bar audio-wave-skeleton" />}
      {data && !error && (
        <>
          <svg
            role="img"
            aria-label={tr("audioEdit.amplitude")}
            viewBox={`0 -1 ${data.extrema.length} 2`}
            preserveAspectRatio="none"
            className="audio-wave-svg"
              onContextMenu={event => {
                const box = event.currentTarget.getBoundingClientRect();
                const frame = data.start_frame + (event.clientX - box.left) / box.width * data.frame_count;
                openMenu(event, [[
                  item(ZoomIn, tr("audioEdit.zoomIn"), () => zoom(0.25, frame), { disabled: data.frame_count === 1 }),
                  item(ZoomOut, tr("audioEdit.zoomOut"), () => zoom(4, frame), { disabled: data.frame_count === data.source_frames }),
                  item(Maximize, tr("audioEdit.fit"), () => setView({ start_frame: 0 })),
                ]]);
              }}
            onClick={(event) => {
              const box = event.currentTarget.getBoundingClientRect();
              zoom(0.25, data.start_frame + ((event.clientX - box.left) / box.width) * data.frame_count);
            }}
          >
            <path
              fill="var(--accent)"
              d={data.extrema.map(([lo, hi], i) => `M${i},${-hi}h1v${Math.max(0.008, hi - lo)}h-1Z`).join(" ")}
            />
            {trimVisible && (
              <line x1={trimX} x2={trimX} y1={-1} y2={1} stroke="var(--sig-warn)" strokeWidth={2} vectorEffect="non-scaling-stroke" />
            )}
          </svg>
          <div className="audio-edit-actions audio-edit-actions-between">
            <span className="mono ui-fs-2xs ui-text-3">
              {tr("audioEdit.frames", { rate: data.sample_rate, first: data.start_frame, last: data.start_frame + data.frame_count - 1 })}
            </span>
            <div className="audio-edit-actions">
              <button type="button" className="pill-btn compact" onClick={() => zoom(0.25)} disabled={data.frame_count === 1}>
                {tr("audioEdit.zoomIn")}
              </button>
              <button
                type="button"
                className="pill-btn compact"
                onClick={() => zoom(4)}
                disabled={data.frame_count === data.source_frames}
              >
                {tr("audioEdit.zoomOut")}
              </button>
              <button type="button" className="pill-btn compact" onClick={() => setView({ start_frame: 0 })}>
                {tr("audioEdit.fit")}
              </button>
            </div>
          </div>
        </>
      )}
    </section>
  );
}

export function AudioEventDialog({ track, clip, close }: { track: Track; clip: Clip; close(): void }) {
  const { execute, version } = useEditVersion();
  const [changes, setChanges] = useState<AudioEventChanges>({});
  const [otherId, setOther] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useMessage();

  if (clip.content.type !== "audio") return null;
  const audio = clip.content;
  const original = {
    left_beat: clip.start_beat,
    right_beat: clip.start_beat + clip.duration_beats,
    source_start_sec: audio.trim_start_sec,
    gain_db: audio.gain_db,
    fade_in_ms: audio.fade_in_ms,
    fade_out_ms: audio.fade_out_ms,
  };
  const nextLeft = changes.left_beat ?? original.left_beat;
  const nextRight = changes.right_beat ?? original.right_beat;
  const rangeInvalid = !(nextRight > nextLeft);

  const overlaps = track.clips.filter(
    (c) =>
      c.id !== clip.id &&
      c.content.type === "audio" &&
      c.start_beat < original.right_beat &&
      c.start_beat + c.duration_beats > original.left_beat
  );

  async function save(crossfade: boolean) {
    const other = overlaps.find((c) => c.id === otherId);
    if (crossfade && !other) return;
    if (!crossfade && rangeInvalid) return;
    setBusy(true);
    setError("");
    const left = other && other.start_beat < clip.start_beat ? other.id : clip.id;
    const ok = await execute(
      crossfade
        ? {
            type: "crossfade_events",
            track_id: track.id,
            left_clip_id: left,
            right_clip_id: left === clip.id ? otherId : clip.id,
          }
        : { type: "edit_audio_event", track_id: track.id, clip_id: clip.id, changes },
      version
    );
    setBusy(false);
    if (ok) close();
    else setError(failureMessage(useProjectStore.getState().errorMessage, "audioEdit.saveFailed"));
  }

  return (
    <StudioDialog title={clip.name} close={close}>
      <div className="audio-edit-body" onContextMenu={e => openMenu(e, [
        [
          item(Check, tr("audioEdit.apply"), () => save(false), { disabled: busy || rangeInvalid || !Object.keys(changes).length }),
          !!overlaps.length && item(Scissors, tr("audioEdit.crossfade"), () => save(true), { disabled: !otherId || busy }),
          item(RotateCcw, tr("context.resetChanges"), () => { setChanges({}); setOther(""); }, { disabled: busy }),
        ],
        fileActions(audio.file_path),
      ])}>
        <SourceWaveform clipId={clip.id} trim={changes.source_start_sec ?? original.source_start_sec} />
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void save(false);
          }}
          className="ui-col-lg"
        >
          <div className="audio-edit-grid">
            {(Object.keys(fields) as (keyof AudioEventChanges)[]).map((key) => (
              <label key={key}>
                <span>{fields[key]}</span>
                <input
                  type="number"
                  className="input-box mono no-spin"
                  step="any"
                  required
                  min={key === "gain_db" ? undefined : 0}
                  defaultValue={original[key]}
                  onChange={(e) => {
                    const value = e.currentTarget.valueAsNumber;
                    setError("");
                    setChanges((previous) => {
                      const next = { ...previous };
                      if (value === original[key] || !Number.isFinite(value)) delete next[key];
                      else next[key] = value;
                      return next;
                    });
                  }}
                />
              </label>
            ))}
          </div>

          {rangeInvalid && (
            <div className="studio-notice" data-tone="warn">
              {tr("audioEdit.invalidRange")}
            </div>
          )}

          {!!overlaps.length && (
            <div className="set-group">
              <div className="set-row">
                <span>{tr("audioEdit.crossfadeOverlap")}</span>
                <div className="audio-edit-actions">
                  <Select
                    label={tr("audioEdit.crossfadeAdjacent")}
                    variant="compact"
                    width="220px"
                    value={otherId}
                    options={[{ value: "", label: tr("audioEdit.chooseOverlap") }, ...overlaps.map((c) => ({ value: c.id, label: c.name }))]}
                    onChange={setOther}
                  />
                  <button type="button" className="pill-btn compact" disabled={!otherId || busy} onClick={() => void save(true)}>
                    {tr("audioEdit.crossfade")}
                  </button>
                </div>
              </div>
            </div>
          )}

          {error && (
            <div className="studio-notice" data-tone="danger" role="alert">
              {error}
            </div>
          )}

          <div className="audio-edit-footer">
            <button type="button" className="pill-btn" onClick={close}>
              {tr("common.cancel")}
            </button>
            <button type="submit" className="pill-btn cta" disabled={busy || rangeInvalid || !Object.keys(changes).length}>
              {tr("audioEdit.apply")}
            </button>
          </div>
        </form>
      </div>
    </StudioDialog>
  );
}

export function RangeEditDialog({ tracks, range, close }: { tracks: Track[]; range: BeatRange; close(): void }) {
  const { execute, version } = useEditVersion();
  const possible = tracks
    .map((t) => ({
      track: t,
      count: t.clips.filter((c) => c.start_beat < range.end_beat && c.start_beat + c.duration_beats > range.start_beat).length,
    }))
    .filter((item) => item.count > 0);
  const [selected, setSelected] = useState(() => possible.map((item) => item.track.id));
  const [destText, setDestText] = useState(() => String(telemetryBus.getLatest().playhead_beat));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useMessage();

  const destNum = Number(destText);
  const destValid = destText.trim() !== "" && Number.isFinite(destNum) && destNum >= 0;

  async function submit(action: "copy_to" | "move_to" | "delete") {
    if (action !== "delete" && !destValid) return;
    setBusy(true);
    setError("");
    const ok = await execute(
      {
        type: "edit_timeline_range",
        operation_id: newUuid(),
        edit: {
          track_ids: selected,
          range,
          operation: action === "delete" ? { action } : { action, destination_beat: destNum },
        },
      },
      version
    );
    setBusy(false);
    if (ok) close();
    else setError(failureMessage(useProjectStore.getState().errorMessage, "audioEdit.rangeFailed"));
  }

  const allSelected = possible.length > 0 && selected.length === possible.length;

  return (
    <StudioDialog title={tr("audioEdit.range")} size="compact" close={close}>
      <div className="audio-edit-body" onContextMenu={e => openMenu(e, [
        [item(allSelected ? X : ListChecks, tr(allSelected ? "audioEdit.deselect" : "audioEdit.selectAll"),
          () => setSelected(allSelected ? [] : possible.map(item => item.track.id)), { disabled: !possible.length })],
        [
          item(Copy, tr("audioEdit.copy"), () => submit("copy_to"), { disabled: busy || !selected.length || !destValid }),
          item(Scissors, tr("audioEdit.cut"), () => submit("move_to"), { disabled: busy || !selected.length || !destValid }),
        ],
        [item(Trash2, tr("audioEdit.delete"), () => submit("delete"), { danger: true, disabled: busy || !selected.length })],
      ])}>
        <div className="audio-range-bar">
          <span className="badge badge-accent mono">
            {tr("audioEdit.beats", { start: fmtBeat(range.start_beat), end: fmtBeat(range.end_beat) })}
          </span>
          <label className="studio-field">
            <span>{tr("audioEdit.paste")}</span>
            <input
              className="input-box mono studio-field-num no-spin"
              type="number"
              min="0"
              step="any"
              value={destText}
              onChange={(e) => setDestText(e.target.value)}
            />
          </label>
        </div>

        <div className="set-group">
          <div className="set-row">
            <strong className="ui-fs-xs">{tr("audioEdit.applyTo")}</strong>
            {possible.length > 0 && (
              <button
                type="button"
                className="pill-btn compact"
                onClick={() => setSelected(allSelected ? [] : possible.map((item) => item.track.id))}
              >
                {allSelected ? tr("audioEdit.deselect") : tr("audioEdit.selectAll")}
              </button>
            )}
          </div>
          <div className="audio-track-list">
            {possible.map(({ track, count }) => (
              <div key={track.id} className="studio-check-row">
                <span className="audio-track-meta">
                  <span className="track-dot" style={{ "--track-dot-color": track.color } as CSSProperties} />
                  <span className="ui-truncate">{track.name}</span>
                  <span className="badge mono">{tr("common.clips", { count })}</span>
                </span>
                <Switch
                  aria-label={track.name}
                  checked={selected.includes(track.id)}
                  onChange={(checked) => setSelected(checked ? [...selected, track.id] : selected.filter((id) => id !== track.id))}
                />
              </div>
            ))}
            {possible.length === 0 && <div className="studio-empty">{tr("audioEdit.noClips")}</div>}
          </div>
        </div>

        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {error}
          </div>
        )}

        <div className="audio-edit-footer audio-edit-footer-between">
          <button type="button" className="pill-btn danger" disabled={busy || !selected.length} onClick={() => void submit("delete")}>
            {tr("audioEdit.delete")}
          </button>
          <div className="audio-edit-actions">
            <button type="button" className="pill-btn" onClick={close}>
              {tr("common.cancel")}
            </button>
            <button type="button" className="pill-btn" disabled={busy || !selected.length || !destValid} onClick={() => void submit("move_to")}>
              {tr("audioEdit.cut")}
            </button>
            <button type="button" className="pill-btn cta" disabled={busy || !selected.length || !destValid} onClick={() => void submit("copy_to")}>
              {tr("audioEdit.copy")}
            </button>
          </div>
        </div>
      </div>
    </StudioDialog>
  );
}

export function MediaPoolDialog({ close }: { close(): void }) {
  const version = useProjectStore((s) => s.projectVersion);
  const execute = useProjectStore((s) => s.executeCommand);
  const [sources, setSources] = useState<MediaSource[]>([]);
  const [loading, setLoading] = useState(true);
  const [cursor, setCursor] = useState(0);
  const [next, setNext] = useState<number | null>(null);
  const [error, setError] = useMessage();
  const [paths, setPaths] = useState<Record<string, string>>({});

  useEffect(() => {
    let live = true;
    setLoading(true);
    void bridge
      .inspectAudioMedia({ type: "list", cursor })
      .then((result) => {
        if (live && result.type === "list") {
          setSources(result.sources);
          setNext(result.next_cursor);
          setError("");
        }
      })
      .catch((e) => {
        if (live) setError(String(e));
      })
      .finally(() => {
        if (live) setLoading(false);
      });
    return () => {
      live = false;
    };
  }, [cursor, version]);

  async function relink(source: MediaSource) {
    try {
      const replacement = isTauriRuntime() ? await open({ filters: [{ name: tr("common.audio"), extensions: ["wav", "flac"] }] }) : paths[source.source_path];
      if (!replacement || typeof replacement !== "string") {
        if (!isTauriRuntime()) setError(() => tr("audioEdit.enterPath"));
        return;
      }
      const [ref] = source.references;
      const ok = await execute({ type: "relink_audio_media", ...ref, replacement_path: replacement }, version ?? undefined);
      if (!ok) setError(failureMessage(useProjectStore.getState().errorMessage, "audioEdit.relinkFailed"));
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <StudioDialog title={tr("audioEdit.projectMedia")} close={close}>
      <div className="audio-edit-body">
        <PackageRecovery />
        {loading && !sources.length && !error && <div className="studio-empty">{tr("audioEdit.loading")}</div>}
        {!loading && !sources.length && !error && <div className="studio-empty">{tr("audioEdit.empty")}</div>}
        {sources.map((source) => (
          <section className="audio-media-row" key={source.source_path} onContextMenu={e => {
            const state = useProjectStore.getState();
            openMenu(e, [
              [
                item(Link2, tr("audioEdit.relink"), () => relink(source), { disabled: !source.references.length || state.recording.recording }),
                submenu(Crosshair, tr("context.focusClip"), [source.references.map(ref => {
                  const clip = state.clipById[ref.clip_id];
                  return !!clip && item(Crosshair, state.trackMetaById[ref.track_id]?.name + " · " + clip.name, () => {
                    close();
                    studio("locate", { track: ref.track_id, clip: clip.id, start: clip.start_beat });
                  });
                })]),
              ],
              [
                item(Copy, tr("context.copyFile"), () => copyText(source.source_path.split(/[\\/]/).at(-1) ?? source.source_path)),
                ...fileActions(source.source_path),
              ],
            ]);
          }}>
            <div className="ui-row-between">
              <strong>{source.source_path.split(/[\\/]/).at(-1)}</strong>
              <button type="button" className="pill-btn compact" onClick={() => void relink(source)}>
                {tr("audioEdit.relink")}
              </button>
            </div>
            <small className="mono">{source.source_path}</small>
            <span className={`mono ui-fs-2xs ${source.error ? "ui-text-danger" : "ui-text-2"}`}>
              {source.error ? tr("audioEdit.readFailed", { error: source.error }) : tr("audioEdit.source", { channels: source.channels, rate: source.sample_rate, frames: source.frames })} ·{" "}
              {tr("common.clips", { count: source.references.length })}
            </span>
            {!isTauriRuntime() && (
              <input
                aria-label={tr("audioEdit.replacement")}
                className="input-box mono"
                placeholder={tr("audioEdit.replacement")}
                value={paths[source.source_path] ?? ""}
                onChange={(e) => setPaths({ ...paths, [source.source_path]: e.target.value })}
              />
            )}
          </section>
        ))}
        {(cursor > 0 || next !== null) && (
          <div className="audio-edit-actions audio-edit-actions-end">
            {cursor > 0 && (
              <button type="button" className="pill-btn compact" onClick={() => setCursor(Math.max(0, cursor - 32))}>
                {tr("common.previousPage")}
              </button>
            )}
            {next !== null && (
              <button type="button" className="pill-btn compact" onClick={() => setCursor(next)}>
                {tr("common.nextPage")}
              </button>
            )}
          </div>
        )}
        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {error}
          </div>
        )}
      </div>
    </StudioDialog>
  );
}

function PackageRecovery() {
  const [path, setPath] = useState("");
  const [replacement, setReplacement] = useState("");
  const [assets, setAssets] = useState<Extract<AudioMediaReport, { type: "missing_in_package" }>["assets"]>();
  const [error, setError] = useMessage();

  async function inspect(selected: string) {
    const result = await bridge.inspectAudioMedia({ type: "missing_in_package", package_path: selected });
    if (result.type === "missing_in_package") {
      setAssets(result.assets);
      setError("");
    }
  }

  async function choose() {
    try {
      const selected = isTauriRuntime() ? await open({ directory: true }) : path;
      if (typeof selected !== "string" || !selected) return;
      setPath(selected);
      setAssets(undefined);
      await inspect(selected);
    } catch (e) {
      setError(String(e));
    }
  }

  async function restore(relative: string) {
    try {
      const source = isTauriRuntime() ? await open({ filters: [{ name: tr("common.audio"), extensions: ["flac", "wav"] }] }) : replacement;
      if (typeof source !== "string" || !source) return;
      await bridge.recoverAudioAsset({ package_path: path, relative_path: relative, replacement_path: source });
      await inspect(path);
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <details className="studio-disclosure">
      <summary className="studio-disclosure-head">
        <span className="studio-disclosure-title">
          <ChevronRight size={13} className="studio-disclosure-chev" />
          <span>{tr("audioEdit.repair")}</span>
        </span>
      </summary>
      <div className="studio-disclosure-body">
        {!isTauriRuntime() && (
          <input
            className="input-box mono"
            placeholder={tr("audioEdit.projectPath")}
            value={path}
            onChange={(e) => {
              setPath(e.target.value);
              setAssets(undefined);
            }}
          />
        )}
        <div className="audio-edit-actions">
          <button type="button" className="pill-btn compact" onClick={() => void choose()}>
            {tr("audioEdit.check")}
          </button>
          {assets && (
            <span className={`badge ${assets.length > 0 ? "badge-warn" : "badge-sec"}`}>
              {assets.length > 0 ? tr("audioEdit.missing", { count: assets.length }) : tr("audioEdit.complete")}
            </span>
          )}
        </div>
        {path && <div className="mono ui-fs-2xs ui-text-3 ui-break-anywhere">{path}</div>}
        {assets && assets.length > 0 && !isTauriRuntime() && (
          <input
            className="input-box mono"
            placeholder={tr("audioEdit.original")}
            value={replacement}
            onChange={(e) => setReplacement(e.target.value)}
          />
        )}
        {assets?.map((asset) => (
        <div key={asset.relative_path} className="audio-media-row" onContextMenu={e => openMenu(e, [
          [item(Link2, tr("audioEdit.restore"), () => restore(asset.relative_path))],
          [item(FolderOpen, tr("context.copyPath"), () => copyText(asset.relative_path))],
        ])}>
            <div className="ui-row-between">
              <strong>{asset.clip_name}</strong>
              <button type="button" className="pill-btn compact active" onClick={() => void restore(asset.relative_path)}>
                {tr("audioEdit.restore")}
              </button>
            </div>
            <small className="mono">{asset.relative_path}</small>
          </div>
        ))}
        {error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {error}
          </div>
        )}
      </div>
    </details>
  );
}
