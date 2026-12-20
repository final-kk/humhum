import { tr } from "../../i18n/index.ts";
import { useState } from "react";
import { useProjectStore } from "../../store/projectStore";
import { inspectStep, studio } from "../../store/studioLink";
import type { Trace } from "./agentStore";
import { type Entity, actions, entities, hearingLabel, label, receipt } from "./receipt";
import { hearingStatus } from "./listeningState";
import { VersionAudition } from "./VersionAudition";

const num = (v?: number) => (v == null ? "—" : Number(v.toFixed(3)));
const pitch = (n: number) =>
  ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"][n % 12] + (Math.floor(n / 12) - 1);
function Graph({ values }: { values: number[] }) {
  const ys = values.filter(Number.isFinite);
  if (ys.length < 2) return null;
  const min = Math.min(...ys),
    d = Math.max(...ys) - min || 1;
  return (
    <svg className="ux-plot" viewBox="0 0 240 28" preserveAspectRatio="none">
      <polyline
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        vectorEffect="non-scaling-stroke"
        points={ys.map((y, i) => (i * 240) / (ys.length - 1) + "," + (26 - ((y - min) * 24) / d)).join(" ")}
      />
    </svg>
  );
}
function EntityRow({ e, commit }: { e: Entity; commit?: string }) {
  const meta = useProjectStore((s) => (e.track ? s.trackMetaById[e.track] : null));
  const clip = useProjectStore((s) => (e.clip ? s.clipById[e.clip] : null));
  const deleted = e.removed || Boolean(e.clip && !clip);
  const controls = Object.entries(e.controls ?? {}).map(([k, v]) =>
    k === "pan"
      ? tr("effects.pan") + (v === 0 ? tr("effects.center") : (+v < 0 ? "L" : "R") + Math.round(Math.abs(+v) * 100))
      : k === "volume_db"
        ? num(+v) + " dB"
        : k + " " + v,
  );
  const notes = e.notes?.filter((n) => n.pitch != null) ?? [];
  const minPitch = Math.min(...notes.map((n) => n.pitch!)),
    pitchSpan = Math.max(1, Math.max(...notes.map((n) => n.pitch!)) - minPitch);
  const max = Math.max(1, ...notes.map((n) => (n.start ?? 0) + (n.duration ?? 0.1)));
  function pickNote(n: (typeof notes)[number]) {
    if (!clip || clip.content.type !== "symbolic") return;
    const matches = clip.content.notes.filter((note) =>
      n.id
        ? note.id === n.id
        : note.pitch === n.pitch && n.start != null && Math.abs(note.start_beat - n.start) < 1e-6,
    );
    studio("locate", {
      track: e.track,
      clip: clip.id,
      note: matches.length === 1 ? matches[0].id : undefined,
      start: clip.start_beat + (n.start ?? 0),
      tab: "piano-roll",
    });
  }
  const click = () =>
    studio("locate", {
      ...e,
      clip: clip?.id,
      track: meta?.id,
      tab: e.lane ? "automation" : e.plugin ? "mixer" : undefined,
    });
  return (
    <div className="ux-entity">
      <div className="ux-line">
        <span className={e.removed ? "ux-warning" : ""}>
          {e.unconfirmed ? tr("effects.unverified") : ""}
          {label(e.kind)}
        </span>
        {e.title && e.title !== clip?.name && e.title !== meta?.name && <span>{e.title}</span>}
        {e.tempo?.length && <span>{e.tempo.join(" → ")} BPM</span>}
        {meta ? (
          <button onClick={() => studio("locate", { track: meta.id })} title={meta.name}>
            {meta.name}
          </button>
        ) : (
          e.trackName && <span>{e.trackName}</span>
        )}
        {(clip || e.start != null || e.lane || e.plugin) && (
          <button onClick={click}>{clip?.name ?? e.clipName ?? e.lane ?? (e.plugin ? tr("common.plugin") : tr("effects.locate"))}</button>
        )}
        {deleted && commit && (
          <button onClick={() => studio("locate", { commit, tab: "history" })}>{tr("effects.historical")}</button>
        )}
        {e.noteCount != null && <span>{tr("effects.notes", { count: e.noteCount })}</span>}
        {e.events != null && <span>{tr("effects.events", { count: e.events })}</span>}
        {e.source && <span>{e.source}</span>}
        {e.count && (
          <span>
            {tr("effects.phrases", { ready: e.count.ready, total: e.count.total, failed: e.count.failed })}
          </span>
        )}
        {e.start != null && (
          <small>
            {num(e.start)}
            {e.end != null ? "–" + num(e.end) : ""}{tr("common.beatUnit")}
          </small>
        )}
      </div>
      {e.from && e.end != null && e.start != null && Math.abs(e.end - e.start - e.from.duration) > 0.0001 && (
        <div>
          {tr("effects.length", { from: num(e.from.duration), to: num(e.end - e.start) })}
        </div>
      )}
      {controls.length > 0 && <div>{controls.join(" · ")}</div>}
      {e.lyrics && <div>{e.lyrics}</div>}
      {notes.length > 0 && (
        <svg className="ux-plot" viewBox="0 0 240 28" preserveAspectRatio="none">
          {notes.map((n, i) => (
            <rect
              key={i}
              onClick={() => pickNote(n)}
              x={((n.start ?? 0) * 240) / max}
              y={25 - ((n.pitch! - minPitch) * 23) / pitchSpan}
              width={Math.max(1, ((n.duration ?? 0.1) * 240) / max)}
              height={2.6}
              fill="currentColor"
            >
              <title>
                {tr("effects.note", { pitch: pitch(n.pitch!), beat: num(n.start), velocity: n.velocity ?? "—" })}
              </title>
            </rect>
          ))}
        </svg>
      )}
      {notes.slice(0, 6).map((n, i) =>
        n.id && n.before ? (
          <button
            key={i}
            onClick={() =>
              studio("locate", {
                track: e.track,
                clip: e.clip,
                note: n.id,
                start: (e.start ?? 0) + (n.start ?? 0),
                tab: "piano-roll",
              })
            }
          >
            {n.before.pitch !== n.pitch && pitch(n.before.pitch) + " → "}
            {tr("effects.duration", { pitch: pitch(n.pitch!), from: num(n.before.duration), to: num(n.duration) })}
            {n.velocity != null && tr("effects.velocity") + n.before.velocity + " → " + n.velocity}
          </button>
        ) : null,
      )}
      {e.points && <Graph values={e.points.map((x) => x[1])} />}
    </div>
  );
}
export function EffectCard({ tool, expanded = false }: { tool: Trace; expanded?: boolean }) {
  const r = receipt(tool),
    aa = actions(tool);
  const [all, setAll] = useState(false),
    [compare, setCompare] = useState(false);
  const edits = aa.filter((a) => a.revision != null);
  const display = edits.length ? aa.filter((a) => !a.audit?.preview) : aa;
  const items = display.flatMap((a) =>
    entities(a).filter(
      (e) =>
        e.kind !== "listen" && (a.revision != null || e.track || e.clip || e.start != null || e.count || e.source),
    ),
  );
  const shown = items;
  const first = r.baseVersion?.head_commit;
  const last = edits.at(-1)?.audit?.version?.head_commit;
  const ranges = shown.flatMap((e) => (e.start != null ? [e.start] : []));
  const from = Math.min(...ranges),
    to = Math.max(...shown.map((e) => e.end ?? e.start ?? 0));
  const deletes = items.filter((e) => e.removed);
  const activities = display.flatMap((a) => (a.audit ? [a.audit] : []));
  const status = activities.some((a) => a.parameter?.mismatch)
    ? tr("effects.mismatch")
    : activities.some((a) => a.error)
      ? tr("effects.partial")
      : activities.some((a) => a.pending)
        ? tr("effects.vocal")
        : null;
  const hints = aa.filter((a) => a.resources);
  const maxRows = expanded || all ? shown.length : 3;
  return (
    <div className="ux-effects">
      {edits.length > 0 && aa.length > display.length && (
        <small>{tr("effects.previews", { count: aa.length - display.length })}</small>
      )}
      {activities.some((a) => a.preview) && <div>{tr("effects.preview")}</div>}
      {activities.some((a) => a.skippedGroups) && (
        <div className="ux-warning">
          {tr("effects.skipped", { count: activities.reduce((n, a) => n + (a.skippedGroups ?? 0), 0) })}
        </div>
      )}
      {status && <div className="ux-warning">{status}</div>}
      {aa
        .filter((a) => a.error)
        .map((a, i) => (
          <div key={i} className="ux-warning">
            {tr("effects.failed", { tool: label(a.tool), error: a.error })}
          </div>
        ))}
      {deletes.length > 0 && <div className="ux-warning">{tr("effects.deletes", { total: deletes.length })}</div>}
      {shown.slice(0, maxRows).map((e, i) => (
        <EntityRow key={i} e={e} commit={first} />
      ))}
      {shown.length > 3 && !expanded && (
        <button onClick={() => setAll(!all)}>{all ? tr("common.collapse") : tr("effects.allTargets", { count: shown.length })}</button>
      )}
      {aa
        .flatMap((a) => a.hearing ?? [])
        .map((h, i) => {
          const delivery = hearingStatus(tool, h);
          return <div className={"ux-line" + (delivery === "failed" || delivery === "unconfirmed" ? " ux-warning" : "")} key={i}>
            <span>
              {hearingLabel(delivery)} {h.batch}/{h.total}
            </span>
            <span>{h.label ?? h.index}</span>
            {h.location ? (
              <button onClick={() => studio("locate", h.location!)}>{tr("effects.locateAudio")}</button>
            ) : (
              h.range && (
                <button onClick={() => studio("locate", { start: h.range!.start_beat, end: h.range!.end_beat })}>
                  {tr("effects.locateOriginal")}
                </button>
              )
            )}
          </div>;
        })}
      {activities.map((a, i) => (
        <div key={i}>
          {a.parameter && (
            <div>
              {tr("effects.readback", { name: a.parameter.name, requested: num(a.parameter.requested), actual: num(a.parameter.actual) })}{" "}
              {a.parameter.text}
            </div>
          )}
          {a.checkpoint && (
            <button onClick={() => studio("locate", { commit: a.checkpoint!.commit, tab: "history" })}>
              {a.checkpoint.name} · {a.persisted ? tr("effects.saved") : tr("effects.notSaved")}
            </button>
          )}
          {a.render && (
            <div>
              {tr("effects.render", { duration: num(a.render.duration), lufs: num(a.render.lufs), peak: num(a.render.peak) })}
              {a.render.silent?.length > 0 && (
                <div className="ux-warning">{tr("effects.silent", { channels: a.render.silent.join(tr("common.listSeparator")) })}</div>
              )}
              {a.render.wave && <Graph values={a.render.wave} />}
            </div>
          )}
          {a.listen?.text && (
            <details>
              <summary>{tr("effects.feedback", { total: a.listen.samples?.length })}</summary>
              <div className="ux-text">{a.listen.text}</div>
            </details>
          )}
          {a.links
            ?.filter((l) => /^https?:\/\//i.test(l.url))
            .map((l, j) => (
              <a key={j} href={l.url} rel="noreferrer" target="_blank">
                {l.title || l.url}
              </a>
            ))}
        </div>
      ))}
      {hints.map((a, i) => (
        <div key={i}>
          {tr("effects.memory", { sign: a.resources!.privateDeltaMiB >= 0 ? "+" : "" })}
          {tr("effects.resources", { delta: a.resources!.privateDeltaMiB, available: a.resources!.availableMiB, xruns: a.resources!.xruns })}
        </div>
      ))}
      {Array.isArray(r.probe) &&
        r.probe.map((p) => (
          <div key={p.id} className={p.status !== "signal" ? "ux-warning" : ""}>
            {tr("effects.probe", { id: p.id, status: p.status === "signal" ? tr("effects.signal") : p.status === "quiet" ? tr("effects.quiet") : tr("effects.unknown") })}{" "}
            {num(p.peakDbfs)} dBFS
          </div>
        ))}
      {expanded && (
        <ul>
          {(activities.some((a) => a.changes?.length)
            ? activities.flatMap((a) => a.changes?.map((d) => d.summary) ?? [])
            : (r.changes ?? r.diffs?.map((d) => d.summary) ?? [])
          ).map((d, i) => (
            <li key={i}>{d}</li>
          ))}
        </ul>
      )}
      <div className="ux-line">
        {last && (
          <button onClick={() => studio("locate", { commit: last, tab: "history" })}>
            {tr("effects.revision", { revision: edits.at(-1)?.revision })}
          </button>
        )}
        {Number.isFinite(from) && to > from && (
          <button onClick={() => studio("locate", { start: from, end: to, track: shown[0]?.track })}>
            {tr("effects.locateAll")}
          </button>
        )}
        {last && last !== first && <button onClick={() => setCompare(!compare)}>{tr("effects.audition")}</button>}
        {!expanded && (
          <button onClick={() => inspectStep({ call: tool.callId, step: tool.step })}>{tr("effects.details")}</button>
        )}
      </div>
      {compare && last && (
        <VersionAudition
          before={first}
          after={last}
          start={Number.isFinite(from) ? Math.max(0, from - 2) : 0}
          end={to > 0 ? to + 2 : 16}
        />
      )}
    </div>
  );
}
