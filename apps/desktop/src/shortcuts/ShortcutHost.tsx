import { useLayoutEffect, useRef, useState } from "react";
import { createPortal, flushSync } from "react-dom";
import { tr } from "../i18n";
import { useStudio } from "../store/studioLink";
import { useProjectStore } from "../store/projectStore";
import { StudioDialog } from "../components/Studio/StudioDialogs";
import { ShortcutList } from "../components/Studio/ShortcutList";
import {
  action,
  describeAction,
  overlayOpen,
  refreshSource,
  sourceAt,
  stillCurrent,
  useKeymap,
  versionKey,
  type Actions,
  type Source,
} from "./commands";
import { installShortcuts, type Chord } from "./dispatch";
import { commandTitle, keyLabel, type ActionId, type Binding } from "./keymap";
import { projectActions, type WindowCommands } from "./projectActions";
import { Palette } from "./Palette";
import "../styles/shortcuts.css";

type View = "commands" | "jump" | "settings";
type Session = { view: View; source: Source };

export function showCommands() {
  window.dispatchEvent(new Event("humhum:command-palette"));
}
export function showJump() {
  window.dispatchEvent(new CustomEvent("humhum:command-palette", { detail: "jump" }));
}

export function ShortcutHost(props: WindowCommands) {
  const map = useKeymap();
  const [session, setSession] = useState<Session>();
  const [chord, setChord] = useState<Chord>();
  const [message, setMessage] = useState("");
  const messageTimer = useRef(0);
  const recent = useRef<ActionId[]>([]);
  const current = useRef(props);
  useLayoutEffect(() => {
    current.current = props;
  });

  // Both windows hear the request. Only the window hosting that editor can focus it.
  useStudio("show", ({ tab, focus }) => {
    if (!focus || (tab !== "piano-roll" && tab !== "mixer")) return;
    const origin = versionKey();
    const previous = document.activeElement;
    requestAnimationFrame(() => {
      if (origin !== versionKey() || overlayOpen() || current.current.blocked) return;
      if (previous !== document.activeElement && document.activeElement !== document.body) return;
      const selector =
        tab === "piano-roll"
          ? '[data-command-scope="piano"]'
          : '[data-command-scope="mixer"] .channel-strip[data-active=true]';
      document.querySelector<HTMLElement>(selector)?.focus({ preventScroll: true });
    });
  });

  function notice(text: string) {
    window.clearTimeout(messageTimer.current);
    setMessage(text);
    if (text) messageTimer.current = window.setTimeout(() => setMessage(""), 2400);
  }
  function shared(source: Source): Actions {
    const open = (view: View) => action(() => setSession({ source, view }));
    return {
      ...projectActions(source, current.current),
      "workspace.commands": open("commands"),
      "workspace.shortcuts": open("settings"),
      "navigation.jump": open("jump"),
    };
  }
  function describe(binding: Binding, source: Source) {
    const local = binding.macro || source.local?.actions[binding.id];
    return describeAction(binding, source, local ? {} : shared(source));
  }
  function execute(binding: Binding, source: Source, count: number) {
    const latest = refreshSource(source);
    if (current.current.blocked || !latest) return notice(tr("shortcuts.stale"));
    const command = describe(binding, latest);
    if (command.reason) return notice(command.reason);
    if (binding.id !== "workspace.commands" && binding.id !== "navigation.jump") {
      recent.current = [binding.id, ...recent.current.filter((id) => id !== binding.id)].slice(0, 6);
    }
    notice("");
    try {
      void Promise.resolve(command.run(count)).catch((error) => notice(String(error)));
    } catch (error) {
      notice(String(error));
    }
  }

  useLayoutEffect(() => {
    function open(event: Event) {
      const view = event instanceof CustomEvent && event.detail === "jump" ? "jump" : "commands";
      if (!current.current.blocked && !overlayOpen())
        setSession({ source: sourceAt(document.activeElement), view });
    }
    window.addEventListener("humhum:command-palette", open);
    const remove = installShortcuts(map, {
      blocked: () => !!current.current.blocked || !!useProjectStore.getState().projectLoading,
      describe,
      execute,
      notice,
      chord: setChord,
    });
    return () => {
      window.removeEventListener("humhum:command-palette", open);
      remove();
    };
  }, [map]);
  useLayoutEffect(() => () => window.clearTimeout(messageTimer.current), []);
  const close = () => setSession(undefined);
  const source = session?.source;
  const settings = session?.view === "settings";
  const version = useProjectStore(versionKey);
  const stale = source && (version !== source.version || !stillCurrent(source));
  return (
    <>
      {source &&
        (settings ? (
          <StudioDialog title={tr("shell.shortcuts")} close={close}>
            <ShortcutList source={source} shared={shared(source)} />
          </StudioDialog>
        ) : (
          <Palette
            source={source}
            shared={shared(source)}
            map={map}
            jump={session?.view === "jump"}
            recent={recent.current}
            loadProject={props.loadProject}
            stale={!!stale}
            close={close}
            choose={(entry) => {
              if (!stillCurrent(source)) {
                close();
                notice(tr("shortcuts.stale"));
                return;
              }
              // Restore focus before an action opens another dialog or changes panes.
              flushSync(close);
              if ("binding" in entry) execute(entry.binding, source, 1);
              else {
                try {
                  void Promise.resolve(entry.run()).catch((error) => notice(String(error)));
                } catch (error) {
                  notice(String(error));
                }
              }
            }}
          />
        ))}
      {(chord || message) &&
        createPortal(
          <div className="shortcut-toast glass-surface" role="status">
            {chord ? (
              <div data-shortcut-chord onPointerDown={(event) => event.preventDefault()}>
                <header>
                  <kbd>{keyLabel(chord.prefix)}</kbd>
                  <span>{tr("shortcuts.cancelChord")}</span>
                </header>
                {chord.candidates.map(({ key, binding }) => (
                  <button key={key} type="button" onClick={() => chord.choose(binding)}>
                    <kbd>{keyLabel(key.split(",")[1])}</kbd>
                    {commandTitle(binding)}
                  </button>
                ))}
              </div>
            ) : (
              message
            )}
          </div>,
          document.body
        )}
    </>
  );
}
