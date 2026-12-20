import { useEffect, useId, useRef, useState } from "react";
import { ArrowRight, ArrowUpDown, CornerDownLeft, Search } from "lucide-react";
import { tr, type MessageKey } from "../i18n";
import { useProjectStore } from "../store/projectStore";
import { studio, type Target } from "../store/studioLink";
import { bridge } from "../services/bridge";
import type { ProjectHistory } from "../types/schema";
import { themes, useAppearance } from "../components/Studio/Appearance";
import { StudioDialog } from "../components/Studio/StudioDialogs";
import { describeAction, type Actions, type Source } from "./commands";
import { barTarget } from "./navigation";
import {
  commandTitle,
  groupTitle,
  hint,
  matches,
  scopeTitle,
  type ActionId,
  type Binding,
  type CommandGroup,
  type Keymap,
} from "./keymap";

type Entry = { id: string; title: string; detail: string; category: string; keys?: string; reason?: string } & (
  | { binding: Binding }
  | { run: () => unknown }
);

interface PaletteProps {
  map: Keymap;
  source: Source;
  shared: Actions;
  jump: boolean;
  recent: ActionId[];
  stale: boolean;
  loadProject?: (path: string) => unknown;
  close: () => void;
  choose: (entry: Entry) => void;
}

function locations(query: string, history?: ProjectHistory): Entry[] {
  const { globalContext, trackIds, trackMetaById, clipsByTrackId, clipById } = useProjectStore.getState();
  const rows: Entry[] = [];
  const add = (id: string, title: string, detail: string, category: string, target: Target) => {
    rows.push({ id, title, detail, category, run: () => studio("locate", target) });
  };
  const prefix = query[0];
  if (prefix === ":") {
    const target = barTarget(query, globalContext?.time_signatures ?? []);
    if (target)
      add("bar", query, tr("shortcuts.goToBar"), tr("shortcuts.group_navigation"), {
        start: target.beat,
        end: target.range?.end_beat,
        focusArrangement: true,
      });
    return rows;
  }
  if (prefix === "!" || prefix === "~") {
    if (!history) return rows;
    const term = query.slice(1).trim().toLowerCase();
    const found = (s: string) => s.toLowerCase().includes(term);
    if (prefix === "~") {
      for (const { name, commit, description } of history.checkpoints) {
        if (found([name, description, commit].join(" ")))
          add("checkpoint-" + name, name, description || commit.slice(0, 10), tr("history.checkpoint"), {
            commit,
            tab: "history",
          });
      }
    }
    for (const { summary, hash } of history.commits) {
      if (found(summary + " " + hash))
        add(
          hash,
          summary,
          hash.slice(0, 10),
          tr(prefix === "!" ? "shortcuts.changes" : "shortcuts.group_history"),
          { commit: hash, tab: "history" }
        );
    }
    return rows;
  }
  const match = query.replace(/^[@#]/, "").trim().toLowerCase();
  const found = (s: string) => s.toLowerCase().includes(match);
  if (prefix !== "@") {
    for (const section of globalContext?.sections ?? []) {
      if (found(section.name))
        add(
          section.id,
          section.name,
          tr("common.beatRange", {
            start: section.start_beat,
            end: section.start_beat + section.duration_beats,
          }),
          tr("shortcuts.section"),
          {
            start: section.start_beat,
            end: section.start_beat + section.duration_beats,
            focusArrangement: true,
          }
        );
    }
  }
  if (prefix !== "#") {
    for (const track of trackIds) {
      const meta = trackMetaById[track];
      if (!meta) continue;
      if (found(meta.name))
        add(track, meta.name, tr("shortcuts.focusTrack"), tr("common.track"), { track, focusArrangement: true });
      if (prefix === "@") continue;
      for (const id of clipsByTrackId[track] ?? []) {
        const clip = clipById[id];
        if (clip && found(clip.name))
          add(id, clip.name, meta.name, tr("shortcuts.clip"), {
            track,
            clip: id,
            start: clip.start_beat,
            focusArrangement: true,
          });
      }
    }
  }
  return rows;
}

function detail(binding: Binding) {
  const title = binding.definition.title;
  if (binding.id === "file.open") return tr("shell.selectEntry");
  if (binding.id === "file.folder") return tr("commands.openHint");
  if (binding.id === "file.newLab") return tr("commands.newLabHint");
  if (binding.id === "file.handoffDry") return tr("commands.handoffHint");
  if (title.startsWith("commands.")) return tr((title + "Hint") as MessageKey);
  return scopeTitle(binding.definition.scope);
}

export function Palette({ map, source, shared, jump, recent, stale, loadProject, close, choose }: PaletteProps) {
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<CommandGroup>();
  const [index, setIndex] = useState(0);
  const [history, setHistory] = useState<ProjectHistory>();
  const [historyError, setHistoryError] = useState("");
  const [cursor, setCursor] = useState<string>();
  const [loading, setLoading] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const listId = useId();
  const search = query.trim();
  const objects = !search.startsWith(">") && (jump || /^[:@#!~]/.test(search));
  const lookup = objects && /^[!~]/.test(search);
  const term = search.replace(/^>/, "").trim();
  useEffect(() => {
    if (!lookup || stale) return;
    let cancelled = false;
    setLoading(true);
    setHistoryError("");
    void bridge
      .projectHistory<ProjectHistory>({ type: "list", args: { limit: 60, cursor } })
      .then(
        (page) => {
          if (!cancelled)
            setHistory((old) =>
              !cursor || !old
                ? page
                : {
                    ...page,
                    commits: [
                      ...old.commits,
                      ...page.commits.filter((c) => !old.commits.some((o) => o.hash === c.hash)),
                    ],
                  }
            );
        },
        (error) => {
          if (!cancelled) setHistoryError(String(error));
        }
      )
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [lookup, stale, cursor]);
  const groups = [...new Set([...map.values()].map((binding) => binding.group))];
  const rows: Entry[] = objects ? locations(search, history) : [];
  if (!objects) {
    for (const binding of map.values()) {
      if (category && category !== binding.group) continue;
      const description = detail(binding);
      if (term && !matches(binding, term) && !description.toLowerCase().includes(term.toLowerCase())) continue;
      const { reason } = describeAction(binding, source, shared);
      rows.push({
        id: binding.id,
        binding,
        title: commandTitle(binding),
        detail: description,
        category: groupTitle(binding.group),
        reason,
        keys: hint(map, binding.id),
      });
    }
    if (!category || category === "workspace") {
      for (const theme of themes) {
        const title = tr("commands.theme", { name: theme.label });
        if ((title + " " + theme.subtitle).toLowerCase().includes(term.toLowerCase())) {
          rows.push({
            id: "theme." + theme.id,
            title,
            detail: theme.subtitle,
            category: groupTitle("workspace"),
            run: () =>
              useAppearance.getState().update({ theme: theme.id, accentHue: undefined, neutralHue: undefined }),
          });
        }
      }
    }
    if (loadProject && (!category || category === "file")) {
      const paths = useProjectStore.getState().settingsSnapshot?.settings.preferences.recent_project_paths;
      for (const path of new Set(paths)) {
        if (path.toLowerCase().includes(term.toLowerCase()))
          rows.push({
            id: "path." + path,
            title: path.split(/[\\/]/).pop() || path,
            detail: path,
            category: tr("commands.recent"),
            run: () => loadProject(path),
          });
      }
    }
    function score(entry: Entry) {
      const lower = term.toLowerCase();
      if (term) {
        if (entry.title.toLowerCase() === lower || entry.keys?.toLowerCase() === lower) return -3;
        if (entry.title.toLowerCase().startsWith(lower)) return -2;
        if (entry.title.toLowerCase().includes(lower)) return -1;
        return 0;
      }
      const rank = recent.indexOf(entry.id as ActionId);
      return rank >= 0 ? rank - 10 : entry.reason ? 2 : 0;
    }
    rows.sort((a, b) => score(a) - score(b));
  }
  const selected = Math.max(0, Math.min(index, rows.length - 1));
  const active = rows[selected];
  useEffect(() => {
    list.current?.children[selected]?.scrollIntoView({ block: "nearest" });
  }, [selected, active?.id, query, category]);
  function pick(row?: Entry) {
    if (!stale && row && !row.reason) choose(row);
  }
  function filter(group?: CommandGroup) {
    setCategory(group);
    setIndex(0);
    input.current?.focus();
  }
  const placeholder = tr(jump ? "shortcuts.jumpHint" : "shortcuts.search");
  return (
    <StudioDialog title={tr(jump ? "shortcuts.jump" : "commands.title")} close={close}>
      <div className="shortcut-palette">
        <label className="shortcut-search">
          <Search size={16} />
          <input
            className="input-box"
            data-initial-focus
            ref={input}
            role="combobox"
            aria-expanded
            aria-label={placeholder}
            placeholder={placeholder}
            autoComplete="off"
            spellCheck={false}
            aria-controls={listId}
            aria-activedescendant={active ? listId + "-" + selected : undefined}
            value={query}
            onChange={(e) => {
              setIndex(0);
              setQuery(e.target.value);
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              const delta = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
              if (delta) {
                e.preventDefault();
                if (rows.length) setIndex((selected + delta + rows.length) % rows.length);
              } else if (e.key === "Enter") {
                e.preventDefault();
                if (!e.repeat) pick(active);
              }
            }}
          />
          <span className="badge">{rows.length}</span>
        </label>
        {stale ? (
          <div className="shortcut-issue" role="alert">
            {tr("shortcuts.stale")}
          </div>
        ) : (
          <div className="shortcut-columns">
            {!objects && (
              <nav>
                <button type="button" aria-pressed={!category} onClick={() => filter()}>
                  {tr("commands.all")}
                </button>
                {groups.map((group) => (
                  <button
                    key={group}
                    type="button"
                    aria-pressed={category === group}
                    onClick={() => filter(group)}
                  >
                    {groupTitle(group)}
                  </button>
                ))}
              </nav>
            )}
            <div className="shortcut-results">
              <div ref={list} id={listId} role="listbox" aria-label={placeholder}>
                {rows.map((entry, i) => (
                  <div
                    key={entry.id}
                    id={listId + "-" + i}
                    role="option"
                    aria-selected={selected === i}
                    aria-disabled={!!entry.reason}
                    title={entry.reason ?? entry.detail}
                    onPointerDown={(e) => e.preventDefault()}
                    onClick={() => pick(entry)}
                  >
                    <span className="shortcut-result-copy">
                      <span>{entry.title}</span>
                      <small>{entry.reason ?? entry.detail}</small>
                    </span>
                    <span className="shortcut-category">
                      {!search && recent.includes(entry.id as ActionId) ? tr("shortcuts.recent") : entry.category}
                    </span>
                    {entry.keys ? <kbd>{entry.keys}</kbd> : <ArrowRight size={13} />}
                  </div>
                ))}
              </div>
              {lookup && historyError && <p className="shortcut-issue">{historyError}</p>}
              {!rows.length && (
                <p className="studio-empty">
                  {lookup && loading
                    ? tr("shortcuts.loading")
                    : tr(objects ? "shortcuts.notFound" : "commands.empty")}
                </p>
              )}
              {lookup && history?.next_cursor && (
                <button
                  className="pill-btn"
                  type="button"
                  disabled={loading}
                  onClick={() => setCursor(history.next_cursor!)}
                >
                  {tr("shortcuts.more")}
                </button>
              )}
            </div>
          </div>
        )}
        <footer>
          <ArrowUpDown size={13} />
          {tr("shortcuts.navigate")}
          <CornerDownLeft size={13} />
          {tr("shortcuts.run")}
          <span>{source.local && scopeTitle(source.local.panel)}</span>
        </footer>
      </div>
    </StudioDialog>
  );
}
