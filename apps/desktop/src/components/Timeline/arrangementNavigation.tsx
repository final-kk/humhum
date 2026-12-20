import { versionKey } from "../../shortcuts/commands";
import { tr } from "../../i18n/index.ts";
import { DEFAULT_HEIGHT, fitScale, rowOffsets } from "./viewport";
import {
  useMemo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type RefObject,
  type PointerEvent,
} from "react";
import { scheduleProjectView, useProjectStore } from "../../store/projectStore";
import { clamp, coord, rowAt, studio, useStudio, useStudioFocus, type Bounds } from "../../store/studioLink";

export function resize(e: PointerEvent, axis: "x" | "y", initial: number, apply: (n: number) => void) {
  if (e.button !== 0) return;
  e.stopPropagation();
  e.preventDefault();
  const node = e.currentTarget;
  node.setPointerCapture(e.pointerId);
  const origin = axis === "x" ? e.clientX : e.clientY;
  const move = (ev: Event) => {
    const p = ev as globalThis.PointerEvent;
    apply(Math.round(initial + (axis === "x" ? p.clientX : p.clientY) - origin));
  };
  node.addEventListener("pointermove", move);
  node.addEventListener("lostpointercapture", () => node.removeEventListener("pointermove", move), {
    once: true,
  });
}

export function useArrangementNavigation(
  host: RefObject<HTMLDivElement | null>,
  rows: RefObject<Record<string, HTMLDivElement | null>>,
  zoom: number,
  setZoom: (x: number) => void,
  beats: number,
  folded: string[],
  setFolded: (x: string[]) => void,
  waves: Record<string, number[]>,
  hasTakes: boolean,
) {
  const ids = useProjectStore((s) => s.trackIds);
  const instance = useProjectStore((s) => s.activeProject?.instance_id);
  const view = useProjectStore.getState().activeProject?.settings.view;
  const [height, setHeight] = useState(view?.track_height ?? DEFAULT_HEIGHT);
  const [visible, setVisible] = useState([0, 12]);
  const visibleRef = useRef(visible);
  const lastView = useRef<number[]>([]);
  const gesture = useRef({ axis: "", at: 0 });
  const [sizes, setSizes] = useState<Record<string, number>>(view?.track_heights ?? {});
  const [width, setWidth] = useState(view?.track_header_width ?? 296);
  const [overview, setOverview] = useState(view?.overview_height ?? 0);
  const [editing, setEditing] = useState<{ id: string; version: string }>();
  const setEdit = (id?: string) => setEditing(id ? { id, version: versionKey() } : undefined);
  const [batch, setBatch] = useState(false);
  const [past, setPast] = useState(false);
  const stack = useRef<
    {
      left: number;
      top: number;
      zoom: number;
      height: number;
      sizes: Record<string, number>;
      folded: string[];
    }[]
  >([]);
  const trackHeight = (id: string) => (folded.includes(id) ? Math.min(38, height) : (sizes[id] ?? height));
  const target = useStudioFocus((s) => s.target);
  const activity = useStudioFocus((s) => s.activity);
  const follow = useStudioFocus((s) => s.follow);
  const [bound, setBound] = useState(instance);
  useLayoutEffect(() => {
    if (bound === instance) return;
    setBound(instance);
    lastView.current = [];
    setHeight(view?.track_height ?? DEFAULT_HEIGHT);
    pending.current = null;
    gesture.current.axis = "";
    setSizes(view?.track_heights ?? {});
    setWidth(view?.track_header_width ?? 296);
    setOverview(view?.overview_height ?? 0);
    stack.current = [];
    setPast(false);
    setEdit(undefined);
    setBatch(false);
  }, [instance]);
  useEffect(() => {
    if (instance && instance === bound)
      scheduleProjectView(instance, {
        track_height: height,
        track_heights: sizes,
        track_header_width: width,
        overview_height: overview,
      });
  }, [instance, bound, height, sizes, width, overview]);

  const offsets = useMemo(() => rowOffsets(ids, height, folded, sizes), [ids, height, folded, sizes]);
  function geometry() {
    const el = host.current;
    if (!el) return;
    const head = el.querySelector(".arr-sticky-top")?.getBoundingClientRect().height ?? 0;
    // Expanded takes have variable heights. Ordinary rows need no layout reads.
    let stops = offsets;
    if (hasTakes && ids.length) {
      const first = rows.current[ids[0]]?.getBoundingClientRect().top ?? 0;
      stops = ids.map(
        (id, i) => (rows.current[id]?.getBoundingClientRect().top ?? first + offsets[i]) - first,
      );
      stops.push(Math.max(el.scrollHeight - head, stops.at(-1)! + trackHeight(ids.at(-1)!)));
    }
    return { el, stops, H: Math.max(1, el.clientHeight - head), W: Math.max(1, el.clientWidth - width) };
  }
  function send() {
    const g = geometry();
    if (!g) return;
    const { el, stops, H, W } = g;
    const top = rowAt(stops, el.scrollTop);
    const bottom = rowAt(stops, el.scrollTop + H);
    const first = Math.max(0, Math.floor(top / 3) * 3 - 3);
    const end = Math.ceil(bottom / 3) * 3 + 3;
    if (visibleRef.current[0] !== first || visibleRef.current[1] !== end) {
      visibleRef.current = [first, end];
      setVisible(visibleRef.current);
    }
    const start = el.scrollLeft / zoom;
    const right = Math.min(beats, (el.scrollLeft + W) / zoom);
    const signature = [beats, start, right, top, bottom];
    if (signature.every((v, i) => lastView.current[i] === v)) return;
    lastView.current = signature;
    studio("view", { beats, bounds: { start, end: right, top, bottom } });
  }
  const latest = useRef(send);
  latest.current = send;
  useLayoutEffect(() => {
    send();
  }, [height, zoom, width, sizes, folded, beats, ids, overview]);
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    let id = 0;
    const schedule = () => {
      if (!id)
        id = requestAnimationFrame(() => {
          id = 0;
          latest.current();
        });
    };
    const observer = new ResizeObserver(schedule);
    observer.observe(el);
    if (el.firstElementChild) observer.observe(el.firstElementChild);
    el.addEventListener("scroll", schedule);
    return () => {
      el.removeEventListener("scroll", schedule);
      cancelAnimationFrame(id);
      observer.disconnect();
    };
  }, [instance, host]);
  useEffect(() => studio("waves", waves), [waves]);
  useStudio("request", (type) => {
    if (type === "map") {
      lastView.current = [];
      send();
      studio("waves", waves);
    }
  });

  const pending = useRef<((g: NonNullable<ReturnType<typeof geometry>>) => void) | null>(null);
  const [moveId, setMoveId] = useState(0);
  function after(fn: NonNullable<typeof pending.current>) {
    pending.current = fn;
    setMoveId((n) => n + 1);
  }
  useLayoutEffect(() => {
    const fn = pending.current;
    if (!fn) return;
    const g = geometry();
    pending.current = null;
    if (g) {
      fn(g);
      send();
    }
  }, [moveId]);
  function remember(axis = "") {
    const now = performance.now();
    const combined = axis && axis === gesture.current.axis && now - gesture.current.at < 420;
    gesture.current = { axis, at: now };
    if (combined) return;
    const el = host.current;
    if (!el) return;
    stack.current.push({ left: el.scrollLeft, top: el.scrollTop, zoom, height, sizes, folded });
    if (stack.current.length > 48) stack.current.shift();
    setPast(true);
  }
  function back() {
    gesture.current.axis = "";
    const prev = stack.current.pop();
    if (!prev) return;
    setPast(stack.current.length > 0);
    setHeight(prev.height);
    setZoom(prev.zoom);
    setSizes(prev.sizes);
    setFolded(prev.folded);
    after(({ el }) => el.scrollTo(prev.left, prev.top));
  }
  useStudio("back", back);
  function zoomY(n: number, pointer?: number, reset = false) {
    const g = geometry();
    if (!g) return;
    const next = clamp(Math.round(n), 24, 240);
    if (next === height && !reset) return;
    remember(reset ? "" : "y");
    if (reset) setSizes({});
    const y = pointer == null ? g.H / 2 : clamp(pointer - g.el.getBoundingClientRect().bottom + g.H, 0, g.H);
    const row = rowAt(g.stops, g.el.scrollTop + y);
    setHeight(next);
    after(({ el, stops }) => {
      el.scrollTop = coord(stops, row) - y;
    });
  }
  function pan(bounds: Bounds, fit: boolean, save = true) {
    const g = geometry();
    if (!g) return;
    if (save) remember();
    useProjectStore.getState().suspendPlayheadFollow();
    if (!fit) {
      g.el.scrollTo(bounds.start * zoom, coord(g.stops, bounds.top));
      return;
    }
    const nextZoom = fitScale(g.W, Math.min(beats, bounds.end - bounds.start));
    setZoom(nextZoom);
    if (bounds.top !== 0 || bounds.bottom !== ids.length)
      setHeight(clamp(Math.floor(g.H / Math.max(1, bounds.bottom - bounds.top)), 24, 240));
    after(({ el, stops }) => el.scrollTo(bounds.start * nextZoom, coord(stops, bounds.top)));
  }
  useStudio("pan", (p) => pan(p.bounds, p.zoom, p.remember));
  function fit(current: boolean, range?: { start: number; end: number }) {
    const g = geometry();
    if (!g) return;
    const s = useProjectStore.getState();
    const clip = current && s.selectedClipId ? s.clipById[s.selectedClipId] : undefined;
    const selection = current && range && range.end !== range.start ? range : undefined;
    const start = selection ? Math.min(selection.start, selection.end) : (clip?.start_beat ?? 0);
    const end = selection
      ? Math.max(selection.start, selection.end)
      : clip
        ? start + clip.duration_beats
        : beats;
    const next = fitScale(g.W, Math.min(beats, end - start + (current ? 0.5 : 0)));
    remember();
    s.suspendPlayheadFollow();
    setZoom(next);
    after(({ el }) => {
      el.scrollLeft = Math.max(0, (start + end) * 0.5 * next - g.W / 2);
    });
  }
  useLayoutEffect(() => {
    if (!target) return;
    const g = geometry();
    if (!g) return;
    const s = useProjectStore.getState(),
      c = target.clip ? s.clipById[target.clip] : undefined;
    const track = c ? ids.find((id) => s.clipsByTrackId[id]?.includes(c.id)) : target.track;
    const beat = target.start ?? c?.start_beat;
    if (!track && beat === undefined) return;
    remember();
    s.suspendPlayheadFollow();
    if (track && folded.includes(track)) setFolded(folded.filter((id) => id !== track));
    after(({ el, stops, H, W }) => {
      if (beat !== undefined) el.scrollLeft = Math.max(0, beat * zoom - W * 0.18);
      const i = ids.indexOf(track ?? "");
      if (i >= 0) el.scrollTop = coord(stops, i + 0.5) - H * 0.5;
      const row = track && rows.current[track];
      if (row)
        row.animate([{ background: "var(--accent-glow)" }, { background: "transparent" }], {
          duration: 1200,
        });
    });
  }, [target]);
  return {
    height,
    width,
    sizes,
    trackHeight,
    overview,
    setOverview,
    edit: editing?.id,
    editVersion: editing?.version,
    setEdit,
    batch,
    setBatch,
    past,
    back,
    zoomY,
    visible,
    remember,
    resetHeight: () => zoomY(DEFAULT_HEIGHT, undefined, true),
    fit,
    activity,
    follow,
    changeWidth: (w: number) => setWidth(clamp(w, 142, 520)),
    changeRow: (id: string, n?: number) => {
      if (folded.includes(id)) setFolded(folded.filter((k) => k !== id));
      setSizes((old) => {
        const copy = { ...old };
        if (n === undefined) delete copy[id];
        else copy[id] = clamp(n, 24, 240);
        return copy;
      });
    },
  };
}

export function RenameTracks({ close, initial }: { close: () => void; initial?: string[] }) {
  const tracks = useProjectStore((s) => s.trackMetaById),
    ids = useProjectStore((s) => s.trackIds);
  const [origin] = useState(() => versionKey());
  const stale = useProjectStore(versionKey) !== origin;
  const [checked, set] = useState(initial ?? ids),
    [pattern, patternSet] = useState("{n} {name}");
  const names = checked.map((id, i) =>
    pattern
      .replaceAll("{n}", String(i + 1).padStart(2, "0"))
      .replaceAll("{name}", () => tracks[id]?.name ?? "")
      .trim(),
  );
  return (
    <form
      className="ux-rename"
      onSubmit={(e) => {
        e.preventDefault();
        const state = useProjectStore.getState();
        if (origin !== versionKey(state) || !state.projectVersion || state.recording.recording) return;
        void useProjectStore
          .getState()
          .executeCommand({
            type: "batch",
            commands: checked.map((track_id, i) => ({
              type: "update_track_meta",
              track_id,
              name: names[i],
              color: null,
            })),
          }, state.projectVersion)
          .then((ok) => {
            if (ok) close();
          });
      }}
    >
      <label>
        {tr("arrangement.template")}　
        <input autoFocus className="input-box" value={pattern} onChange={(e) => patternSet(e.target.value)} />
      </label>
      <p>{tr("arrangement.tokens")}</p>
      {stale && <p className="shortcut-issue" role="alert">{tr("shortcuts.renameStale")}</p>}
      <button type="button" className="pill-btn" onClick={() => set(checked.length ? [] : ids)}>
        {checked.length ? tr("audioEdit.deselect") : tr("audioEdit.selectAll")}
      </button>
      <div>
        {ids.map((id) => (
          <label key={id}>
            <input
              type="checkbox"
              checked={checked.includes(id)}
              onChange={() => set(ids.filter((k) => (k === id ? !checked.includes(k) : checked.includes(k))))}
            />
            {tracks[id]?.name}　{checked.includes(id) ? "→ " + names[checked.indexOf(id)] : ""}
          </label>
        ))}
      </div>
      <button type="button" className="pill-btn" onClick={close}>
        {tr("common.cancel")}
      </button>
      <button
        className="pill-btn cta"
        disabled={stale || !checked.length || names.some((n) => !n) || checked.some((id) => !tracks[id])}
      >
        {tr("arrangement.renameCount", { count: checked.length })}
      </button>
    </form>
  );
}
