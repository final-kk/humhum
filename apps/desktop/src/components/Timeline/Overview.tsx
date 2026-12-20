import { tr } from "../../i18n/index.ts";
import { useMemo, useEffect, useLayoutEffect, useRef, useState, type PointerEvent } from "react";
import { createRafLatest } from "../../services/coalesce";
import { drawHighlights } from "./overviewHighlights";
import { movedBounds } from "./viewport";
import { Hand, Scan, ArrowUpRight, Minimize2, X, Crosshair, Piano, Maximize, Repeat } from "lucide-react";
import { item, openMenu } from "../Studio/menuActions";
import { colorSubmenu } from "../Studio/TrackColors";
import { setCycle } from "../Studio/cycle";
import { useProjectStore } from "../../store/projectStore";
import { telemetryBus } from "../../store/telemetryBus";
import {
  type Bounds,
  type Events,
  clamp,
  openPanel,
  studio,
  useStudio,
  useStudioFocus,
} from "../../store/studioLink";
import { Select } from "../Studio/Select";
import { resize as drag } from "./arrangementNavigation";

export function Overview({ inline, resize }: { inline?: number; resize?: (h: number) => void }) {
  const project = useProjectStore((s) => s.project),
    scope = useProjectStore((s) => s.activeProject?.instance_id);
  const selected = useProjectStore((s) => s.selectedClipId);
  const follow = useStudioFocus((s) => s.follow),
    activity = useStudioFocus((s) => s.activity);
  const [layer, setLayer] = useState<"latest" | "turn" | "checkpoint" | "heard">("latest");
  const [layers, setLayers] = useState<Events["layers"]>();
  useStudio("layers", setLayers);
  const [view, setView] = useState<Events["view"]>();
  const [waves, setWaves] = useState<Events["waves"]>({});
  const board = useRef<HTMLCanvasElement>(null);
  const highlights = useRef<HTMLCanvasElement>(null);
  const [area, setArea] = useState(false);
  useEffect(() => {
    if (inline != null && inline < 76) setArea(false);
  }, [inline]);
  const move = useMemo(
    () =>
      createRafLatest<Bounds>((bounds) => {
        const p = pointer.current;
        if (!p) return;
        studio("pan", { bounds, remember: p.initial, zoom: false });
        p.initial = false;
      }),
    [scope],
  );
  useEffect(
    () => () => {
      move.cancel();
      pointer.current = undefined;
    },
    [move],
  );
  const cursor = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState<Bounds>();
  const [tip, setTip] = useState("");
  const pointer = useRef<
    { x: number; y: number; base: Bounds; mode: "pan" | "area"; initial: boolean } | undefined
  >(undefined);
  useStudio("view", setView);
  useStudio("waves", setWaves);
  useEffect(() => {
    setBox(undefined);
    setWaves({});
    setLayers(undefined);
    studio("request", "map");
  }, [scope, project?.id]);
  const beats = view?.beats ?? 1,
    count = Math.max(1, project?.tracks.length ?? 0);
  const small = inline != null && inline < 76;
  useLayoutEffect(() => {
    const c = board.current;
    if (!c || !project) return;
    const paint = () => {
      const W = c.clientWidth,
        H = c.clientHeight,
        dpr = window.devicePixelRatio;
      if (W < 1 || H < 1) return;
      c.width = Math.round(W * dpr);
      c.height = Math.round(H * dpr);
      const pen = c.getContext("2d");
      if (!pen) return;
      const k = W / beats,
        r = H / count;
      pen.scale(dpr, dpr);
      project.tracks.forEach((track, i) => {
        for (const clip of track.clips) {
          const x = clip.start_beat * k,
            w = Math.max(1, clip.duration_beats * k - 0.75),
            y = i * r,
            h = Math.max(1, r - 0.7);
          pen.fillStyle = track.color || "#91acff";
          pen.globalAlpha = clip.muted ? 0.18 : clip.id === selected ? 0.95 : 0.48;
          pen.fillRect(x, y, w, h);
          pen.globalAlpha = 0.94;
          if (clip.content.type === "symbolic") {
            for (const n of clip.content.notes) {
              pen.fillRect(
                x + n.start_beat * k,
                y + clamp((96 - n.pitch) / 64, 0, 0.88) * Math.max(0, h - 1),
                Math.max(0.7, n.duration_beats * k),
                Math.max(1, h / 10),
              );
            }
            if (clip.content.vocal) {
              pen.fillStyle = "#85e8ca";
              pen.fillRect(x, y, w, 1);
            }
          } else {
            const a = waves[clip.id] ?? [];
            a.forEach((v, j) =>
              pen.fillRect(
                x + (w * j) / a.length,
                y + h * 0.5 * (1 - Math.abs(v)),
                Math.max(0.7, w / a.length),
                Math.max(1, h * Math.abs(v)),
              ),
            );
          }
          if (clip.id === selected) {
            pen.strokeStyle = "white";
            pen.strokeRect(x, y, w, h);
          }
        }
      });
      pen.globalAlpha = 1;
      for (const sec of project.global.sections) {
        pen.fillStyle = "#95abc573";
        pen.fillRect(sec.start_beat * k, 0, 1, H);
      }
    };
    const observer = new ResizeObserver(paint);
    observer.observe(c);
    return () => observer.disconnect();
  }, [project, selected, waves, count, beats]);
  const overlay = layer === "latest" ? activity : layers && {
    state: layer === "heard" ? ("heard" as const) : ("changed" as const),
    targets: layers[layer],
  };
  const targets = overlay?.targets, state = overlay?.state;
  const expiresAt = layer === "latest" ? activity?.expiresAt : undefined;
  useLayoutEffect(() => {
    const c = highlights.current;
    if (!c) return;
    if (!project || !state || !targets?.length || follow === "off") {
      c.getContext("2d")?.clearRect(0, 0, c.width, c.height);
      return;
    }
    const paint = () => {
      const W = c.clientWidth, H = c.clientHeight, dpr = window.devicePixelRatio;
      c.width = Math.round(W * dpr);
      c.height = Math.round(H * dpr);
      const pen = c.getContext("2d");
      if (!pen) return;
      pen.scale(dpr, dpr);
      pen.strokeStyle = {
        error: "#ff606a",
        running: "#74b7ff",
        pending: "#ffc779",
        heard: "#c6a3ff",
        changed: "#71f0be",
      }[state];
      drawHighlights(pen, project.tracks, targets, beats, W, H);
    };
    const observer = new ResizeObserver(paint);
    observer.observe(c);
    return () => observer.disconnect();
  }, [project, targets, state, follow, beats]);
  useLayoutEffect(() => {
    const c = highlights.current;
    if (!c || !expiresAt || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const duration = 500;
    const fade = c.animate([{ opacity: 0 }], {
      delay: expiresAt - Date.now() - duration, duration, fill: "forwards",
    });
    return () => fade.cancel();
  }, [expiresAt]);
  useEffect(() => {
    const move = () => {
      if (cursor.current)
        cursor.current.style.left =
          clamp((100 * telemetryBus.getLatest().playhead_beat) / beats, 0, 100) + "%";
    };
    move();
    return telemetryBus.subscribe(move);
  }, [beats]);
  function point(e: { currentTarget: Element; clientX: number; clientY: number }) {
    const rect = e.currentTarget.getBoundingClientRect();
    return {
      x: clamp((e.clientX - rect.left) / rect.width, 0, 1) * beats,
      y: clamp((e.clientY - rect.top) / rect.height, 0, 0.99999) * count,
    };
  }
  function hover(e: PointerEvent<HTMLCanvasElement>) {
    const { x, y } = point(e),
      p = pointer.current,
      a = view?.bounds;
    const inside = a && x >= a.start && x <= a.end && y >= a.top && y <= a.bottom;
    e.currentTarget.style.cursor =
      area || e.shiftKey || p?.mode === "area" ? "crosshair" : p ? "grabbing" : inside ? "grab" : "pointer";
    if (p) {
      if (p.mode === "area")
        setBox({
          start: Math.min(p.x, x),
          end: Math.max(p.x, x),
          top: Math.min(p.y, y),
          bottom: Math.max(p.y, y),
        });
      else move.schedule(movedBounds(p.base, x - p.x, y - p.y, beats, count));
      return;
    }
    const t = project?.tracks[Math.floor(y)];
    const c = t?.clips.find((a) => x >= a.start_beat && x < a.start_beat + a.duration_beats);
    const section = project?.global.sections.find(
      (a) => x >= a.start_beat && x < a.start_beat + a.duration_beats,
    );
    const label = [t?.name, c?.name, section?.name, x.toFixed(1) + tr("common.beatUnit")].filter(Boolean).join(" · ");
    e.currentTarget.title = label;
    setTip(label);
  }
  const b = box ?? view?.bounds;
  return (
    <div className={"ux-map" + (small ? " tiny" : "")} style={inline ? { height: inline } : undefined}>
      {!small && (
        <div className="ux-map-bar">
          <strong>{tr("dock.overview")}</strong>
          <span className="ux-map-hint">{tip || (area ? tr("overview.select") : tr("overview.panHint"))}</span>
          <button aria-label={tr("overview.move")} aria-pressed={!area} title={tr("overview.pan")} onClick={() => setArea(false)}>
            <Hand size={13} />
            <span>{tr("overview.move")}</span>
          </button>
          <button
            aria-label={tr("overview.zoom")}
            aria-pressed={area}
            title={tr("overview.zoomHint")}
            onClick={() => setArea(true)}
          >
            <Scan size={13} />
            <span>{tr("overview.zoom")}</span>
          </button>
          <Select
            label={tr("overview.layers")}
            width="100px"
            variant="ghost"
            value={layer}
            onChange={(v) => setLayer(v as typeof layer)}
            options={[
              { value: "latest", label: tr("overview.recent") },
              { value: "turn", label: tr("overview.edits") },
              { value: "checkpoint", label: tr("overview.checkpoint"), description: tr("overview.sessionHint") },
              { value: "heard", label: tr("overview.heard") },
            ]}
          />
          <Select
            label={tr("overview.follow")}
            variant="ghost"
            width="94px"
            value={follow}
            onChange={(v) => studio("follow", v as typeof follow)}
            options={[
              { value: "off", label: tr("overview.free") },
              { value: "highlight", label: tr("overview.highlight") },
              { value: "follow", label: tr("overview.follow") },
            ]}
          />
          {resize && (
            <>
              <button title={tr("overview.detach")} onClick={() => openPanel("overview")}>
                <ArrowUpRight size={14} />
              </button>
              <button title={tr("common.hide")} onClick={() => resize(0)}>
                <X size={14} />
              </button>
            </>
          )}
        </div>
      )}
      {resize && (
        <>
          <div
            className="ux-divider y"
            style={{ top: 0 }}
            onPointerDown={(e) => drag(e, "y", -(inline ?? 104), (n) => resize(clamp(-n, 42, 360)))}
          />
          <button className="ux-map-size" title={tr("overview.toggle")} onClick={() => resize(small ? 104 : 42)}>
            <Minimize2 size={12} />
          </button>
        </>
      )}
      <div className="ux-map-inner">
        {!small && (
          <div className="ux-map-label">
            {project?.global.sections.map((s) => (
              <span
                key={s.id}
                style={{
                  left: (s.start_beat / beats) * 100 + "%",
                  width: (s.duration_beats / beats) * 100 + "%",
                }}
              >
                {s.name}
              </span>
            ))}
          </div>
        )}
        <div className="ux-map-surface">
          <canvas ref={highlights} className="ux-map-highlights" aria-hidden="true" />
          <canvas
            aria-label={tr("overview.navigate")}
            ref={board}
            onContextMenu={e => {
              const { x, y } = point(e);
              const track = project?.tracks[Math.floor(y)];
              const clip = track?.clips.find(c => x >= c.start_beat && x < c.start_beat + c.duration_beats);
              openMenu(e, [
                [
                  item(Crosshair, tr("context.jump"), () => studio("locate", { track: track?.id, clip: clip?.id, start: x })),
                  clip?.content.type === "symbolic" && item(Piano, tr("context.openPiano"), () =>
                    studio("locate", { track: track?.id, clip: clip.id, tab: "piano-roll" }), { command: "workspace.piano-roll" }),
                  !!clip && item(Repeat, tr("arrangement.setLoop"), () => setCycle({
                    start_beat: clip.start_beat, end_beat: clip.start_beat + clip.duration_beats,
                  }), { disabled: useProjectStore.getState().recording.recording }),
                  !!track && colorSubmenu([track.id]),
                ],
                [
                  item(Hand, tr("overview.move"), () => setArea(false), { checked: !area }),
                  item(Scan, tr("overview.zoom"), () => setArea(true), { checked: area }),
                  item(Maximize, tr("arrangement.fitAll"), () => studio("pan", {
                    bounds: { start: 0, end: beats, top: 0, bottom: count }, zoom: true, remember: true,
                  })),
                ],
                [
                  resize && item(ArrowUpRight, tr("overview.detach"), () => openPanel("overview")),
                  resize && item(X, tr("common.hide"), () => resize(0)),
                ],
              ]);
            }}
            onPointerMove={hover}
            onPointerLeave={() => setTip("")}
            onPointerDown={(e) => {
              if (!view || e.button !== 0) return;
              const { x, y } = point(e),
                a = view.bounds;
              const inside = x >= a.start && x <= a.end && y >= a.top && y <= a.bottom;
              const mode = area || e.shiftKey ? "area" : "pan";
              e.currentTarget.setPointerCapture(e.pointerId);
              pointer.current = {
                x: !inside && mode === "pan" ? (a.start + a.end) / 2 : x,
                y: !inside && mode === "pan" ? (a.top + a.bottom) / 2 : y,
                base: a,
                mode,
                initial: true,
              };
              if (!inside && mode === "pan") hover(e);
            }}
            onPointerUp={(e) => {
              const p = pointer.current;
              if (!p) return;
              if (p.mode === "area") {
                const { x, y } = point(e);
                const rect = e.currentTarget.getBoundingClientRect();
                if (
                  (Math.abs(x - p.x) * rect.width) / beats > 3 &&
                  (Math.abs(y - p.y) * rect.height) / count > 3
                ) {
                  studio("pan", {
                    bounds: {
                      start: Math.min(x, p.x),
                      end: Math.max(x, p.x),
                      top: Math.min(y, p.y),
                      bottom: Math.max(y, p.y),
                    },
                    zoom: true,
                    remember: true,
                  });
                  setArea(false);
                }
              } else move.flush();
              setBox(undefined);
              pointer.current = undefined;
              e.currentTarget.style.cursor = "grab";
            }}
            onPointerCancel={() => {
              move.cancel();
              setBox(undefined);
              pointer.current = undefined;
            }}
            onDoubleClick={(e) => {
              const { x, y } = point(e),
                t = project?.tracks[Math.floor(y)];
              const c = t?.clips.find((a) => x >= a.start_beat && x < a.start_beat + a.duration_beats);
              if (c)
                studio("locate", {
                  track: t?.id,
                  clip: c.id,
                  tab: c.content.type === "symbolic" ? "piano-roll" : undefined,
                });
              else
                studio("pan", {
                  bounds: { start: 0, end: beats, top: 0, bottom: count },
                  zoom: true,
                  remember: true,
                });
            }}
          />
          {b && (
            <div
              className="ux-map-view"
              style={{
                left: (b.start / beats) * 100 + "%",
                width: ((b.end - b.start) / beats) * 100 + "%",
                top: (b.top / count) * 100 + "%",
                height: ((b.bottom - b.top) / count) * 100 + "%",
              }}
            />
          )}
          <div className="ux-map-head" ref={cursor} />
        </div>
      </div>
    </div>
  );
}
