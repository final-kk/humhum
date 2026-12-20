import { tr } from "../i18n";
import { useProjectStore } from "../store/projectStore";
import {
  overlayOpen,
  protectInput,
  sourceAt,
  stillCurrent,
  versionKey,
  type Action,
  type Source,
} from "./commands";
import { eventStroke, resolveKey, type Binding, type Keymap } from "./keymap";

export interface Chord {
  prefix: string;
  candidates: { key: string; binding: Binding }[];
  choose: (binding: Binding) => void;
}

interface Dispatch {
  blocked(): boolean;
  describe(binding: Binding, source: Source): Action;
  execute(binding: Binding, source: Source, count: number): void;
  notice(message: string): void;
  chord(value?: Chord): void;
}

export function installShortcuts(map: Keymap, dispatch: Dispatch) {
  let chord: { source: Source; prefix: string; timer: number } | undefined;
  let held:
    | { source: Source; binding: Binding; key: string; count: number; preview: (steps: number) => void }
    | undefined;
  let composing = false;
  const blocked = () => composing || dispatch.blocked() || overlayOpen();
  const cancelChord = () => {
    if (!chord) return;
    window.clearTimeout(chord.timer);
    chord = undefined;
    dispatch.chord();
  };
  const release = (commit: boolean) => {
    const gesture = held;
    if (!gesture) return;
    held = undefined;
    gesture.preview(0);
    if (commit && !blocked()) dispatch.execute(gesture.binding, gesture.source, gesture.count);
  };
  function cancel() {
    cancelChord();
    release(false);
  }
  function blur() {
    composing = false;
    cancel();
  }
  function pointer(e: PointerEvent) {
    if (!(e.target instanceof Element && e.target.closest("[data-shortcut-chord]"))) cancel();
  }
  function compositionStart() {
    composing = true;
    cancel();
  }
  function compositionEnd() {
    composing = false;
  }
  function consume(e: KeyboardEvent) {
    e.preventDefault();
    e.stopImmediatePropagation();
  }
  function down(e: KeyboardEvent) {
    if (protectInput(e) || blocked()) {
      cancel();
      return;
    }
    const stroke = eventStroke(e);
    if (!stroke) return;
    const key = e.code || e.key;
    if (held) {
      if (key === held.key && e.repeat) {
        consume(e);
        if (!stillCurrent(held.source)) {
          cancel();
          return;
        }
        held.preview(++held.count);
        return;
      }
      if (stroke === "Escape") {
        consume(e);
        cancel();
        return;
      }
      release(true);
    }
    if (chord) {
      consume(e);
      if (e.repeat) return;
      const { prefix, source } = chord;
      cancelChord();
      if (stroke === "Escape") return;
      const match = resolveKey(map, source.local?.panel, prefix + "," + stroke);
      if (match?.binding) dispatch.execute(match.binding, source, 1);
      else dispatch.notice(tr("shortcuts.unknownChord"));
      return;
    }
    const source = sourceAt(e.target);
    const result = resolveKey(map, source.local?.panel, stroke);
    if (!result) return;
    consume(e);
    if (result.candidates) {
      if (e.repeat) return;
      chord = { source, prefix: stroke, timer: window.setTimeout(cancelChord, 2300) };
      dispatch.chord({
        prefix: stroke,
        candidates: result.candidates,
        choose: (binding) => {
          if (chord?.source !== source) return;
          cancelChord();
          if (!blocked()) dispatch.execute(binding, source, 1);
        },
      });
      return;
    }
    const { binding } = result;
    const repeat = binding.definition.repeat;
    if (e.repeat && !repeat) return;
    if (repeat === "gesture") {
      const command = dispatch.describe(binding, source);
      if (command.reason) {
        if (!e.repeat) dispatch.notice(command.reason);
        return;
      }
      if (command.preview) {
        if (e.repeat) return;
        held = { binding, source, key, count: 1, preview: command.preview };
        held.preview(1);
        return;
      }
      // With no selected notes, the arrow keys scroll the roll on every step.
    }
    dispatch.execute(binding, source, 1);
  }
  function up(e: KeyboardEvent) {
    // macOS may omit keyup for keys held under Command.
    if (held && ((e.code || e.key) === held.key || e.key === "Meta")) {
      release(!e.isComposing && !e.defaultPrevented);
    }
  }
  const unsubscribe = useProjectStore.subscribe((state) => {
    if ((held || chord) && (held ?? chord)?.source.version !== versionKey(state)) cancel();
  });
  window.addEventListener("keydown", down);
  window.addEventListener("keyup", up, true);
  window.addEventListener("pointerdown", pointer, true);
  window.addEventListener("focusin", cancel, true);
  window.addEventListener("focusout", cancel, true);
  window.addEventListener("blur", blur);
  window.addEventListener("compositionstart", compositionStart, true);
  window.addEventListener("compositionend", compositionEnd, true);
  return () => {
    unsubscribe();
    cancel();
    window.removeEventListener("keydown", down);
    window.removeEventListener("keyup", up, true);
    window.removeEventListener("pointerdown", pointer, true);
    window.removeEventListener("focusin", cancel, true);
    window.removeEventListener("focusout", cancel, true);
    window.removeEventListener("blur", blur);
    window.removeEventListener("compositionstart", compositionStart, true);
    window.removeEventListener("compositionend", compositionEnd, true);
  };
}
