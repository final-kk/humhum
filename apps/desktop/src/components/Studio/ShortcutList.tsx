import { useMemo, useRef, useState } from "react";
import { ArrowDownToLine, ArrowUpFromLine, Keyboard, Plus, RotateCcw, Search, X } from "lucide-react";
import { tr } from "../../i18n";
import { failureText } from "../../i18n/failure";
import { useProjectStore } from "../../store/projectStore";
import { confirmAction } from "../../services/dialogs";
import { newUuid, type ShortcutMacro, type ShortcutPreset, type ShortcutProfile } from "../../types/schema";
import { describeAction, type Actions, type Source } from "../../shortcuts/commands";
import {
  buildKeymap,
  commandTitle,
  conflicts,
  emptyProfile,
  groupTitle,
  hint,
  keyLabel,
  matches,
  parseProfile,
  platform,
  presetLabels,
  presets,
  scopeTitle,
  type ActionId,
  type Binding,
} from "../../shortcuts/keymap";
import {
  editingProfile,
  exportProfile,
  preferenceKeys,
  putProfile,
  type ShortcutSettings,
} from "../../shortcuts/profile";
import { Recorder } from "../../shortcuts/Recorder";
import { MacroEditor, macroSteps } from "../../shortcuts/MacroEditor";

type Capture = { id: ActionId; index?: number } | { id: "lookup" };

export function ShortcutList({ source, shared }: { source?: Source; shared?: Actions }) {
  const prefs = useProjectStore((state) => state.settingsSnapshot?.settings.preferences);
  const saved = useMemo(() => preferenceKeys(prefs), [prefs]);
  const [pending, setPending] = useState<{ base: string; draft: ShortcutSettings }>();
  const [query, setQuery] = useState("");
  const [lookup, setLookup] = useState("");
  const [capture, setCapture] = useState<Capture>();
  const [filter, setFilter] = useState("all");
  const [editing, setEditing] = useState<string>();
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const file = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const draft = pending?.draft ?? saved;
  const stale = !!pending && pending.base !== JSON.stringify(saved);
  const profile = useMemo(() => editingProfile(draft), [draft]);
  const map = useMemo(() => buildKeymap(profile), [profile]);
  const problems = useMemo(() => conflicts(profile, map), [map, profile]);
  const invalidName = profile.macros.some((m) => !m.name.trim());
  const all = [...map.values()];
  const filtered = all.filter((b) => {
    if (lookup && !b.keys.some((key) => key === lookup || key.startsWith(lookup + ","))) return false;
    if (query && !matches(b, query)) return false;
    if (filter === "custom") return b.origin === "custom";
    if (filter === "conflicts") return problems.some((p) => p.id === b.id);
    if (filter === "macros") return !!b.macro;
    return filter === "all" || filter === b.group;
  });
  if (!prefs) return <div className="studio-empty">{tr("settings.loadingEditor")}</div>;

  function update(next: ShortcutSettings) {
    setStatus("");
    setPending({ base: pending?.base ?? JSON.stringify(saved), draft: next });
  }
  function change(next: ShortcutProfile) {
    update(putProfile(draft, next));
  }
  function clearSearch(next = "all") {
    setFilter(next);
    setQuery("");
    setLookup("");
    setCapture(undefined);
    list.current?.scrollTo(0, 0);
  }
  function bind(id: ActionId, keys?: string[]) {
    const bindings = { ...profile.bindings };
    if (keys) bindings[id] = keys;
    else delete bindings[id];
    change({ ...profile, bindings });
  }
  function recorded(sequence: string) {
    if (!capture) return;
    if (capture.id === "lookup") {
      clearSearch();
      setLookup(sequence);
    } else {
      const keys = [...map.get(capture.id)!.keys];
      keys[capture.index ?? keys.length] = sequence;
      bind(capture.id, keys);
      setCapture(undefined);
    }
  }
  function editMacro(macro: ShortcutMacro) {
    const macros = profile.macros.map((m) => (m.id === macro.id ? macro : m));
    change({ ...profile, macros });
  }
  function addMacro() {
    const id = "macro." + newUuid();
    const name = tr("shortcuts.macro") + " " + (profile.macros.length + 1);
    change({ ...profile, macros: [{ id, name, commands: [macroSteps[0]] }, ...profile.macros] });
    clearSearch("macros");
    setEditing(id);
  }
  function deleteMacro(id: ActionId) {
    const bindings = { ...profile.bindings };
    delete bindings[id];
    change({ ...profile, bindings, macros: profile.macros.filter((m) => m.id !== id) });
    setEditing(undefined);
  }
  async function reset() {
    if (
      !(await confirmAction(() => ({
        title: tr("shortcuts.resetAll"),
        message: tr("shortcuts.resetConfirm", { preset: tr(presetLabels[profile.preset]) }),
        confirmLabel: tr("shortcuts.resetAll"),
      })))
    )
      return;
    change(emptyProfile(profile.preset));
    clearSearch();
  }
  async function importFile(input: File) {
    setBusy(true);
    try {
      if (input.size > 1024 * 1024) throw Error(tr("shortcuts.invalidProfile"));
      const imported = parseProfile(JSON.parse(await input.text()));
      if (imported.platform !== platform) throw Error(tr("shortcuts.wrongPlatform"));
      const preset = tr(presetLabels[imported.preset]);
      if (
        !(await confirmAction(() => ({
          title: tr("shortcuts.import"),
          message: tr("shortcuts.importHint", { preset }),
          confirmLabel: tr("shortcuts.import"),
        })))
      )
        return;
      change(imported);
      clearSearch();
      setStatus(tr("shortcuts.imported"));
    } catch (error) {
      setStatus(error instanceof SyntaxError ? tr("shortcuts.invalidProfile") : String(error));
    } finally {
      setBusy(false);
    }
  }
  async function save() {
    const state = useProjectStore.getState();
    const base = state.settingsSnapshot?.settings;
    if (!base || !pending || pending.base !== JSON.stringify(preferenceKeys(base.preferences))) {
      setStatus(tr("shortcuts.changed"));
      return;
    }
    setBusy(true);
    try {
      for (const item of draft.profiles) {
        try {
          parseProfile(item);
        } catch (error) {
          update({ ...draft, preset: item.preset });
          clearSearch();
          throw error;
        }
      }
      const ok = await state.updateSettings({
        ...base,
        preferences: {
          ...base.preferences,
          shortcut_preset: draft.preset,
          shortcut_profiles: draft.profiles,
        },
      });
      if (!ok) throw Error(failureText(useProjectStore.getState().errorMessage) || tr("shortcuts.failed"));
      setPending(undefined);
      setStatus(tr("shortcuts.saved"));
    } catch (error) {
      setStatus(String(error));
    } finally {
      setBusy(false);
    }
  }
  async function download() {
    setBusy(true);
    try {
      if (await exportProfile(profile)) setStatus(tr("shortcuts.exported"));
    } catch (error) {
      setStatus(String(error));
    } finally {
      setBusy(false);
    }
  }

  function row(binding: Binding) {
    const { id, keys, definition, origin, macro } = binding;
    const title = commandTitle(binding);
    const reasons = problems.filter((p) => p.id === id);
    const reason = source && shared && describeAction(binding, source, shared).reason;
    const custom = Object.hasOwn(profile.bindings, id);
    return (
      <div key={id} data-command={id} className="shortcut-row" data-error={!!reasons.length}>
        <div>
          <strong title={id}>{title}</strong>
          <small>
            {groupTitle(binding.group)} · {scopeTitle(definition.scope)} · {tr(`shortcuts.${origin}`)}
          </small>
          {reason && <small>{reason}</small>}
          {reasons.map(({ message }, i) => (
            <small className="shortcut-issue" key={i}>
              {message}
            </small>
          ))}
        </div>
        <div className="shortcut-bindings">
          {keys.map((key, i) => (
            <div key={i}>
              <button type="button" title={tr("shortcuts.replace")} onClick={() => setCapture({ id, index: i })}>
                <kbd>{keyLabel(key)}</kbd>
              </button>
              <button
                type="button"
                aria-label={tr("shortcuts.unbind") + " " + keyLabel(key)}
                title={tr("shortcuts.unbind")}
                onClick={() =>
                  bind(
                    id,
                    keys.filter((_, j) => j !== i)
                  )
                }
              >
                <X size={12} />
              </button>
            </div>
          ))}
          {!keys.length && <small>{tr("shortcuts.unbound")}</small>}
          {macro && (
            <button
              className="pill-btn compact"
              type="button"
              onClick={() => setEditing(editing === id ? undefined : id)}
            >
              {tr("common.edit")}
            </button>
          )}
        </div>
        <div className="shortcut-row-tools">
          <button
            type="button"
            className="icon-btn"
            disabled={keys.length >= 4}
            title={tr("shortcuts.add")}
            aria-label={tr("shortcuts.add")}
            onClick={() => setCapture({ id })}
          >
            <Plus size={14} />
          </button>
          <button
            type="button"
            className="icon-btn"
            disabled={!custom}
            title={tr("shortcuts.reset")}
            aria-label={tr("shortcuts.reset")}
            onClick={() => bind(id)}
          >
            <RotateCcw size={13} />
          </button>
        </div>
        {macro && editing === id && (
          <MacroEditor macro={macro} map={map} update={editMacro} remove={() => deleteMacro(id)} />
        )}
      </div>
    );
  }
  const invalid = !!problems.length || invalidName;
  const keys = (id: ActionId) => hint(map, id) || tr("shortcuts.unbound");
  const about = tr(`shortcuts.about_${draft.preset}`, {
    palette: keys("workspace.commands"),
    jump: keys("navigation.jump"),
    pin: keys("agent.pin"),
    record: keys("transport.record"),
    snap: keys("tool.snap"),
    locators: keys("transport.locators"),
    duplicate: keys("editor.duplicateSelection"),
    deselect: keys("selection.clear"),
    draw: keys("tool.draw"),
    toggleDraw: keys("tool.toggleDraw"),
    quantize: keys("piano.quantize"),
    split: keys("arrangement.splitAtPlayhead"),
  });
  return (
    <div className="shortcut-manager">
      <fieldset disabled={busy || !!capture}>
        <div className="shortcut-toolbar">
          <select
            className="input-box"
            value={draft.preset}
            aria-label={tr("shortcuts.preset")}
            onChange={(event) => {
              update({ ...draft, preset: event.target.value as ShortcutPreset });
              clearSearch();
            }}
          >
            {presets.map((value) => (
              <option key={value} value={value}>
                {tr(presetLabels[value])}
              </option>
            ))}
          </select>
          <span className="badge">{platform === "macos" ? "macOS" : "Windows"}</span>
          <span className="shortcut-spacer" />
          <input
            hidden
            type="file"
            accept=".json,application/json"
            ref={file}
            onChange={(event) => {
              const selected = event.currentTarget.files?.[0];
              event.currentTarget.value = "";
              if (selected) void importFile(selected);
            }}
          />
          <button className="pill-btn compact" type="button" onClick={() => file.current?.click()}>
            <ArrowDownToLine size={13} />
            {tr("shortcuts.import")}
          </button>
          <button className="pill-btn compact" type="button" disabled={invalid} onClick={() => void download()}>
            <ArrowUpFromLine size={13} />
            {tr("shortcuts.export")}
          </button>
          <button
            className="pill-btn compact"
            type="button"
            disabled={profile.macros.length >= 32}
            onClick={addMacro}
          >
            <Plus size={13} />
            {tr("shortcuts.newMacro")}
          </button>
        </div>
        <small>{about}</small>
        <div className="shortcut-toolbar">
          <label className="shortcut-search">
            <Search size={14} />
            <input
              className="input-box"
              value={lookup ? keyLabel(lookup) : query}
              aria-label={tr("shortcuts.search")}
              placeholder={tr("shortcuts.search")}
              data-initial-focus
              onChange={(e) => {
                setLookup("");
                setQuery(e.target.value);
                list.current?.scrollTo(0, 0);
              }}
            />
            {(query || lookup) && (
              <button
                type="button"
                className="icon-btn"
                aria-label={tr("context.clearSearch")}
                onClick={() => clearSearch(filter)}
              >
                <X size={13} />
              </button>
            )}
          </label>
          <button className="pill-btn compact" type="button" onClick={() => setCapture({ id: "lookup" })}>
            <Keyboard size={13} />
            {tr("shortcuts.lookup")}
          </button>
          <select
            className="input-box"
            aria-label={tr("shortcuts.filter")}
            value={filter}
            onChange={(e) => {
              setFilter(e.target.value);
              list.current?.scrollTo(0, 0);
            }}
          >
            <option value="all">{tr("commands.all")}</option>
            <option value="custom">{tr("shortcuts.custom")}</option>
            <option value="conflicts">{tr("shortcuts.conflicts")}</option>
            <option value="macros">{tr("shortcuts.macro")}</option>
            {[...new Set(all.map((b) => b.group))].map((group) => (
              <option key={group} value={group}>
                {groupTitle(group)}
              </option>
            ))}
          </select>
        </div>
      </fieldset>
      {capture && (
        <Recorder
          done={recorded}
          cancel={() => setCapture(undefined)}
          name={capture.id === "lookup" ? tr("shortcuts.lookup") : commandTitle(map.get(capture.id)!)}
        />
      )}
      <div className="shortcut-rows" inert={busy || !!capture} ref={list}>
        {filtered.map(row)}
        {!filtered.length && <div className="studio-empty">{tr("shortcuts.noKeys")}</div>}
      </div>
      <footer>
        <div role="status">
          {stale
            ? tr("shortcuts.changed")
            : invalidName
              ? tr("shortcuts.badName")
              : (problems[0]?.message ?? (status || tr("commands.actions", { count: filtered.length })))}
        </div>
        <button
          className="pill-btn compact"
          type="button"
          disabled={busy || !!capture}
          onClick={() => void reset()}
        >
          {tr("shortcuts.resetAll")}
        </button>
        {pending && (
          <button
            className="pill-btn compact"
            type="button"
            disabled={busy || !!capture}
            onClick={() => {
              setPending(undefined);
              clearSearch();
              setStatus("");
            }}
          >
            {tr("shortcuts.discard")}
          </button>
        )}
        <button
          className="pill-btn cta"
          type="button"
          disabled={!pending || busy || !!capture || stale || invalid}
          onClick={() => void save()}
        >
          {tr("shortcuts.apply")}
        </button>
      </footer>
    </div>
  );
}
