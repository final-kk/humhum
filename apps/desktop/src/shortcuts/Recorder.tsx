import { useEffect, useRef, useState } from "react";
import { tr } from "../i18n";
import { eventStroke, keyLabel } from "./keymap";

export function Recorder({
  name,
  done,
  cancel,
}: {
  name: string;
  done: (sequence: string) => void;
  cancel: () => void;
}) {
  const [two, setTwo] = useState(false);
  const [first, setFirst] = useState("");
  const [unsupported, setUnsupported] = useState(false);
  const pad = useRef<HTMLDivElement>(null);
  useEffect(() => {
    pad.current?.focus();
    window.addEventListener("blur", cancel);
    return () => window.removeEventListener("blur", cancel);
  }, [cancel]);
  return (
    <div className="shortcut-recorder" data-keyboard-owner>
      <strong>{name}</strong>
      <div
        tabIndex={0}
        ref={pad}
        role="group"
        aria-label={tr("shortcuts.listen")}
        onKeyDown={(event) => {
          event.stopPropagation();
          const e = event.nativeEvent;
          if (e.isComposing || e.keyCode === 229 || e.key === "Tab") return;
          event.preventDefault();
          if (e.repeat) return;
          if (e.key === "Escape") {
            cancel();
            return;
          }
          if (["Control", "Meta", "Alt", "Shift"].includes(e.key)) return;
          const key = eventStroke(e);
          setUnsupported(!key);
          if (!key) return;
          if (two && !first) setFirst(key);
          else done(first ? first + "," + key : key);
        }}
      >
        {unsupported
          ? tr("shortcuts.unsupportedKey")
          : first
            ? keyLabel(first) + " → " + tr("shortcuts.nextKey")
            : tr("shortcuts.listen")}
      </div>
      <label>
        <input
          type="checkbox"
          checked={two}
          onChange={(event) => {
            setFirst("");
            setTwo(event.target.checked);
            setUnsupported(false);
            pad.current?.focus();
          }}
        />
        {tr("shortcuts.twoKeys")}
      </label>
      <button type="button" className="pill-btn compact" onClick={cancel}>
        {tr("common.cancel")}
      </button>
    </div>
  );
}
