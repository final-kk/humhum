import { useMessage } from "../../i18n/useMessage.ts";
import { failureMessage } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { Check, Copy, ChevronRight, FolderOpen, RefreshCw, Trash2, Upload, Volume2 } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { fileActions } from "./fileMenus";
import { valueGroups } from "./valueMenus";
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useProjectStore } from "../../store/projectStore";
import {
  midiToNoteName,
  newUuid,
  type Command,
  type ProjectVersion,
  type SampleZone,
  type TrackMetaView,
} from "../../types/schema";
import { Select } from "./Select";
import { Switch } from "./Switch";

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

const MODE_OPTIONS: { value: SampleZone["mode"]; label: string }[] = [
  { value: "gate", get label() { return tr("sampler.release"); } },
  { value: "one_shot", get label() { return tr("sampler.once"); } },
  { value: "loop", get label() { return tr("sampler.hold"); } },
];

function validateZone(z: SampleZone): string | null {
  if (!z.file_path) return tr("sampler.pathEmpty");
  if (!Number.isInteger(z.root) || z.root < 0 || z.root > 127) return tr("sampler.rootRange");
  if (!Number.isInteger(z.low) || z.low < 0 || z.low > 127) return tr("sampler.lowRange");
  if (!Number.isInteger(z.high) || z.high < 0 || z.high > 127) return tr("sampler.highRange");
  if (z.low > z.high) return tr("sampler.keyOrder");
  if (!Number.isInteger(z.min_velocity) || z.min_velocity < 1 || z.min_velocity > 127)
    return tr("sampler.minRange");
  if (!Number.isInteger(z.max_velocity) || z.max_velocity < 1 || z.max_velocity > 127)
    return tr("sampler.maxRange");
  if (z.min_velocity > z.max_velocity) return tr("sampler.velocityOrder");
  if (!Number.isSafeInteger(z.start_frame) || z.start_frame < 0) return tr("sampler.startRange");
  if (z.end_frame != null && (!Number.isSafeInteger(z.end_frame) || z.end_frame <= z.start_frame))
    return tr("sampler.endRange");
  return null;
}

function Mapping({
  track,
  version,
  onReload,
}: {
  track?: TrackMetaView;
  version: ProjectVersion;
  onReload: () => void;
}) {
  const studio = useProjectStore(
    useShallow((s) => ({
      projectVersion: s.projectVersion,
      auditionNote: s.auditionNote,
      executeCommand: s.executeCommand,
      selectClip: s.selectClip,
      timelineFocus: s.timelineFocus,
    }))
  );
  const existing = track?.source.type === "sampler" ? track : undefined;
  const [base, setBase] = useState(version);
  const [zones, setZones] = useState<SampleZone[]>(existing?.source.type === "sampler" ? existing.source.zones : []);
  const [openZoneId, setOpenZoneId] = useState<string | null>(() =>
    existing?.source.type === "sampler" && existing.source.zones.length === 1 ? existing.source.zones[0].id : null
  );
  const [pads, setPads] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [message, setMessage] = useMessage();
  const [isError, setIsError] = useState(false);
  const [busy, setBusy] = useState(false);
  const [velocity, setVelocity] = useState(90);
  const dropArea = useRef<HTMLDivElement>(null);
  const stale =
    version.session_id !== base.session_id || version.branch !== base.branch || version.sequence !== base.sequence;

  const invalidReason =
    zones
      .map((z) => {
        const err = validateZone(z);
        return err ? tr("common.fileError", { file: fileName(z.file_path), error: err }) : null;
      })
      .find(Boolean) ?? null;
  const invalid = invalidReason !== null;

  function addFiles(files: string[]) {
    if (!files.length) return;
    if (files.some((path) => !/\.(wav|flac)$/i.test(path))) {
      setIsError(true);
      setMessage(() => tr("sampler.chooseFormat"));
      return;
    }
    const added: SampleZone[] = files.map((file_path, index): SampleZone => {
      const key = pads ? Math.min(127, 36 + zones.length + index) : 60;
      return {
        id: newUuid(),
        file_path,
        root: key,
        low: pads ? key : 0,
        high: pads ? key : 127,
        min_velocity: 1,
        max_velocity: 127,
        start_frame: 0,
        end_frame: null,
        mode: pads ? "one_shot" : "gate",
      };
    });
    setZones((current) => [...current, ...added]);
    if (added.length === 1) setOpenZoneId(added[0].id);
    setIsError(false);
    setMessage("");
  }

  useEffect(() => {
    if (!isTauri() || stale || busy) return;
    let active = true;
    const stop = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (!active) return;
      if (payload.type === "leave") {
        setDragOver(false);
        return;
      }
      const box = dropArea.current?.getBoundingClientRect();
      const x = payload.position.x / window.devicePixelRatio;
      const y = payload.position.y / window.devicePixelRatio;
      const inside = Boolean(box && x >= box.left && x <= box.right && y >= box.top && y <= box.bottom);
      if (payload.type === "enter" || payload.type === "over") {
        setDragOver(inside);
        return;
      }
      if (payload.type === "drop") {
        setDragOver(false);
        if (inside) addFiles(payload.paths);
      }
    });
    void stop.catch((e) => {
      if (active) {
        setIsError(true);
        setMessage(String(e));
      }
    });
    return () => {
      active = false;
      setDragOver(false);
      void stop.then(
        (unlisten) => unlisten(),
        () => {}
      );
    };
  }, [pads, stale, busy, zones.length]);

  async function choose() {
    if (!isTauri()) {
      setIsError(true);
      setMessage(() => tr("sampler.desktop"));
      return;
    }
    try {
      const paths = await open({
        multiple: true,
        filters: [{ name: tr("sampler.sample"), extensions: ["wav", "flac"] }],
      });
      if (paths) addFiles(paths);
    } catch (e) {
      setIsError(true);
      setMessage(String(e));
    }
  }

  function patch(id: string, change: Partial<SampleZone>) {
    setZones(zones.map((z) => (z.id === id ? { ...z, ...change } : z)));
  }

  async function apply(target?: TrackMetaView) {
    const trackId = target?.id ?? newUuid();
    const clipId = newUuid();
    const source = { type: "sampler" as const, zones };
    const command: Command = target
      ? { type: "set_track_source", track_id: trackId, source }
      : {
          type: "batch",
          commands: [
            {
              type: "add_track",
              track_id: trackId,
              name: fileName(zones[0].file_path),
              kind: "instrument",
              color: null,
              source,
              profile_id: null,
            },
            {
              type: "add_clip",
              track_id: trackId,
              clip: {
                id: clipId,
                name: tr("sampler.phrase"),
                start_beat: studio.timelineFocus?.beat ?? 0,
                duration_beats: 4,
                content: { type: "symbolic", notes: [], expression_lanes: [] },
              },
            },
          ],
        };
    setBusy(true);
    try {
      if (await studio.executeCommand(command, base)) {
        const latestVersion = useProjectStore.getState().projectVersion;
        if (latestVersion) setBase(latestVersion);
        if (!target) studio.selectClip(trackId, clipId, false);
        setIsError(false);
        setMessage(() => tr("sampler.applied"));
      } else {
        setIsError(true);
        setMessage(failureMessage(useProjectStore.getState().errorMessage, "sampler.failed"));
      }
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <div className="set-group" aria-disabled={busy || stale}>
        <div className="creation-controls-row creation-controls-between">
          <div className="ui-row">
            <strong className="ui-fs-xs">{tr("sampler.title", { name: existing?.name ?? tr("sampler.new") })}</strong>
            <span className="badge mono">{tr("sampler.zones", { count: zones.length })}</span>
          </div>

          <div className="creation-controls-row">
            <div className="studio-field">
              <span>{tr("sampler.pads")}</span>
              <Switch aria-label={tr("sampler.pads")} disabled={busy || stale} checked={pads} onChange={setPads} />
            </div>
            <button type="button" className={`pill-btn compact ${stale ? "active" : ""}`} onClick={onReload}>
              <RefreshCw size={11} />
              <span>{tr("sampler.reload")}</span>
            </button>
          </div>
        </div>

        <div ref={dropArea} className="sample-drop" data-drag-over={dragOver ? "true" : undefined}
        onContextMenu={event => openMenu(event, [
          [
            item(FolderOpen, tr("sampler.choose"), choose, { disabled: busy || stale }),
            item(RefreshCw, tr("sampler.reload"), onReload, { disabled: busy }),
          ],
          [item(Check, existing ? tr("sampler.apply") : tr("sampler.create"), () => apply(existing),
            { disabled: busy || stale || !zones.length || invalid })],
        ])}>
          <div className="sample-drop-info">
            <Upload size={16} className="ui-text-accent ui-shrink-0" />
            <div className="ui-fs-xs ui-text-2">
              {dragOver ? tr("sampler.drop") : tr("sampler.hint")}
            </div>
          </div>
          <button type="button" className="pill-btn compact" disabled={busy || stale} onClick={() => void choose()}>
            <FolderOpen size={12} />
            <span>{tr("sampler.choose")}</span>
          </button>
        </div>

        {zones.map((z) => {
          const isOpen = zones.length === 1 || openZoneId === z.id;
          return (
            <details
              key={z.id}
            onContextMenu={event => openMenu(event, [
              [zones.length > 1 && item(ChevronRight, isOpen ? tr("context.collapseDetails") : tr("context.expand"),
                () => setOpenZoneId(isOpen ? null : z.id))],
              fileActions(z.file_path),
              [item(Trash2, tr("sampler.remove"), () => setZones(zones.filter(other => other.id !== z.id)),
                { disabled: busy || stale, danger: true })],
            ])}
              className="studio-disclosure"
              open={isOpen}
              onToggle={(event) => {
                if (event.currentTarget.open) setOpenZoneId(z.id);
                else if (openZoneId === z.id) setOpenZoneId(null);
              }}
            >
              <summary className="studio-disclosure-head">
                <span className="studio-disclosure-title">
                  <ChevronRight size={13} className="studio-disclosure-chev" />
                  <span>{fileName(z.file_path)}</span>
                  <span className="badge mono">
                    {tr("sampler.root")}{Number.isInteger(z.root) && z.root >= 0 && z.root <= 127 ? midiToNoteName(z.root) : "—"} · {z.low}–{z.high}
                  </span>
                </span>
                <button
                  type="button"
                  className="icon-btn compact danger"
                  title={tr("sampler.remove")}
                  aria-label={tr("sampler.remove")}
                  disabled={busy || stale}
                  onClick={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    setZones(zones.filter((other) => other.id !== z.id));
                  }}
                >
                  <Trash2 size={12} />
                </button>
              </summary>

              <div className="studio-disclosure-body">
                <div className="sample-zone-grid">
                  {(
                    [
                      [tr("common.rootNote"), "root"],
                      [tr("sampler.low"), "low"],
                      [tr("sampler.high"), "high"],
                      [tr("sampler.min"), "min_velocity"],
                      [tr("sampler.max"), "max_velocity"],
                      [tr("sampler.start"), "start_frame"],
                      [tr("sampler.end"), "end_frame"],
                    ] as const
                  ).map(([label, field]) => {
                    const numVal = z[field];
                    const showNote =
                      (field === "root" || field === "low" || field === "high") &&
                      Number.isInteger(numVal) &&
                      numVal !== null &&
                      numVal >= 0 &&
                      numVal <= 127;
                    return (
                      <label key={field} className="sample-zone-field">
                        <span>
                          {label}
                          {showNote ? ` (${midiToNoteName(numVal as number)})` : ""}
                        </span>
                        <input
                          className="input-box mono no-spin"
                          type="number"
                          aria-label={label}
                          disabled={busy || stale}
                          min={field.endsWith("velocity") ? 1 : 0}
                          max={field.endsWith("frame") ? undefined : 127}
                          value={numVal === null || !Number.isFinite(numVal) ? "" : numVal}
                          placeholder={field === "end_frame" ? tr("sampler.eof") : undefined}
                          onChange={(e) => {
                            if (e.target.value === "") {
                              patch(z.id, { [field]: field === "end_frame" ? null : NaN });
                            } else if (Number.isFinite(e.target.valueAsNumber)) {
                              patch(z.id, { [field]: e.target.valueAsNumber });
                            }
                          }}
                        />
                      </label>
                    );
                  })}
                  <div className="sample-zone-field">
                    <span>{tr("sampler.mode")}</span>
                    <Select
                      label={tr("sampler.mode")}
                      variant="compact"
                      width="100%"
                      searchable={false}
                      disabled={busy || stale}
                      value={z.mode}
                      options={MODE_OPTIONS}
                      onChange={(mode) => patch(z.id, { mode })}
                    />
                  </div>
                </div>
              </div>
            </details>
          );
        })}

        {invalidReason && (
          <div className="studio-notice" data-tone="warn" role="alert">
            {invalidReason}
          </div>
        )}

        <div className="creation-controls-row creation-controls-end">
          {!existing && track?.kind === "instrument" && (
            <button
              type="button"
              className="pill-btn"
              disabled={busy || stale || !zones.length || invalid}
              onClick={() => void apply(track)}
            >
              {tr("sampler.switch", { track: track.name })}
            </button>
          )}
          <button
            type="button"
            className="pill-btn cta"
            disabled={busy || stale || !zones.length || invalid}
            onClick={() => void apply(existing)}
          >
            <Check size={13} />
            <span>{existing ? tr("sampler.apply") : tr("sampler.create")}</span>
          </button>
        </div>
      </div>

      {existing?.source.type === "sampler" && (
        <div className="set-group">
          <div className="creation-controls-row creation-controls-between">
            <strong className="ui-fs-xs">{tr("sampler.play")}</strong>
            <label className="studio-field">
              <span>{tr("common.velocity")}</span>
              <input
                className="sleek-range sample-vel-slider"
                type="range"
                min="1"
                max="127"
                value={velocity}
                onContextMenu={event => openMenu(event, valueGroups({
                  label: tr("common.velocity"), value: velocity, min: 1, max: 127, step: 1, defaultValue: 90, apply: setVelocity,
                }))}
                onChange={(e) => setVelocity(+e.target.value)}
              />
              <span className="badge mono sample-vel-badge">
                {velocity}
              </span>
            </label>
          </div>

          <div className="sample-pad-grid">
            {[
              ...new Set(
                existing.source.zones.flatMap((z) =>
                  [Math.max(z.low, Math.min(z.high, z.root)), Math.min(z.high, z.root + 12)].filter((k) => k >= z.low)
                )
              ),
            ].map((pitch) => (
              <button
                key={pitch}
                type="button"
                className="pill-btn compact"
              onContextMenu={event => openMenu(event, [[
                item(Volume2, tr("context.auditionNote"), () => studio.auditionNote(existing.id, pitch, velocity / 127, 500)),
                item(Copy, tr("context.copyName"), () => copyText(midiToNoteName(pitch))),
              ]])}
                onClick={() => void studio.auditionNote(existing.id, pitch, velocity / 127, 500)}
              >
                <Volume2 size={11} />
                <span className="mono">
                  {midiToNoteName(pitch)} · MIDI {pitch}
                </span>
              </button>
            ))}
          </div>
        </div>
      )}

      {stale && (
        <div className="studio-notice" data-tone="warn">
          {tr("sampler.stale")}
        </div>
      )}
      {message && (
        <div className="studio-notice" data-tone={isError ? "danger" : "success"} role="status">
          {message}
        </div>
      )}
    </>
  );
}

export function SampleInstrumentEditor() {
  const studio = useProjectStore(
    useShallow((s) => ({
      track: s.selectedTrackId ? s.trackMetaById[s.selectedTrackId] : undefined,
      projectVersion: s.projectVersion,
    }))
  );
  const track = studio.track;
  const [revision, setRevision] = useState(0);
  return (
    <div className="creation-panel">
      {studio.projectVersion ? (
        <Mapping
          key={(track?.id ?? "") + track?.source.type + revision}
          track={track}
          version={studio.projectVersion}
          onReload={() => setRevision((n) => n + 1)}
        />
      ) : (
        <div className="set-group">
          <div className="studio-empty">{tr("sampler.openFirst")}</div>
        </div>
      )}
    </div>
  );
}
