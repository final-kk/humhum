import { ClipboardPaste, Copy, Redo2, Scissors, TextSelect, Undo2 } from "lucide-react";
import { tr } from "../../i18n";
import { dialogs } from "../../services/dialogs";
import { item, type MenuGroups } from "./menuActions";

type Field = HTMLInputElement | HTMLTextAreaElement;

export function textEditGroups(
  input: Field, attach?: (files: File[]) => Promise<void>, active?: () => boolean,
): MenuGroups {
  const start = input.selectionStart, end = input.selectionEnd;
  const selected = start !== null && end !== null ? start !== end :
    document.activeElement === input && !!window.getSelection()?.toString();
  const hidden = input.type === "password";
  const editable = !input.readOnly;
  const before = input.value;
  const current = () => input.isConnected && !input.disabled && input.value === before && (!active || active());
  const restore = () => {
    input.focus({ preventScroll: true });
    if (start !== null && end !== null) input.setSelectionRange(start, end);
  };
  function edit(command: string) {
    if (!current()) return;
    restore();
    document.execCommand(command);
  }

  async function paste() {
    try {
      // A clipboard read may outlive the current draft or the entire dialog.
      let text: string;
      if (attach && navigator.clipboard.read) {
        const data = await navigator.clipboard.read();
        const files: File[] = [];
        for (const entry of data) {
          const type = entry.types.find(mime => ["image/png", "image/jpeg", "image/webp"].includes(mime));
          if (!type) continue;
          const blob = await entry.getType(type);
          files.push(new File([blob], "clipboard-" + (files.length + 1) + "." + type.split("/")[1], { type }));
        }
        if (files.length) {
          if (current() && !input.readOnly) await attach(files);
          return;
        }
        const plain = data.find(entry => entry.types.includes("text/plain"));
        if (!plain) return;
        text = await (await plain.getType("text/plain")).text();
      } else {
        text = await navigator.clipboard.readText();
      }
      if (!text || !current() || input.readOnly) return;
      restore();
      document.execCommand("insertText", false, text);
    } catch {
      dialogs.notifyError(() => tr("context.clipboard"));
    }
  }

  return [
    editable ? [
      item(Undo2, tr("common.undo"), () => edit("undo"), { textEdit: "undo", disabled: !document.queryCommandEnabled("undo") }),
      item(Redo2, tr("common.redo"), () => edit("redo"), { textEdit: "redo", disabled: !document.queryCommandEnabled("redo") }),
    ] : [],
    [
      editable && !hidden && item(Scissors, tr("context.cut"), () => edit("cut"), { textEdit: "cut", disabled: !selected }),
      !hidden && item(Copy, tr("common.copy"), () => edit("copy"), { textEdit: "copy", disabled: !selected }),
      editable && item(ClipboardPaste, tr("context.paste"), paste, { textEdit: "paste" }),
    ],
    [item(TextSelect, tr("context.selectAll"), () => { input.focus(); input.select(); }, { textEdit: "selectAll", disabled: !input.value })],
  ];
}
