import { ArrowUp, Play, Plus, X } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { tr } from "../../i18n/index.ts";
import { useMessage } from "../../i18n/useMessage.ts";
import { useAgentStore } from "./agentStore";
import { feedbackParts, type CandidateFeedback, type FeedbackMark } from "./candidateFeedback.ts";
import type { useCandidatePlayer } from "./useCandidatePlayer";

export type OpinionDraft = CandidateFeedback & { text: string };
type Tag = {
  id: number;
  host: HTMLSpanElement;
  point: Omit<FeedbackMark, "offset">;
};
type Props = {
  draft: OpinionDraft;
  names: string[];
  player: ReturnType<typeof useCandidatePlayer>;
  busy: boolean;
  setBusy(value: boolean): void;
  save(draft: OpinionDraft): void;
  close(discard: boolean): void;
  sent(): void;
};

function timestamp(seconds: number) {
  return [Math.floor(seconds / 60), Math.floor(seconds % 60)].map(n => String(n).padStart(2, "0")).join(":");
}

export function CandidateOpinion({ draft, names, player, busy, setBusy, save, close, sent }: Props) {
  const field = useRef<HTMLDivElement>(null);
  const caret = useRef<Range>(undefined);
  const nextId = useRef(0);
  const tags = useRef(new WeakMap<Node, Tag>());
  const [visible, show] = useState<Tag[]>([]);
  const [error, fail] = useMessage();
  const composing = useRef(false);
  const pending = useRef<AbortController>(undefined);
  const runId = useAgentStore(s => s.run?.id);
  const [waitingFor, waitFor] = useState<string>();
  const queued = busy && !!waitingFor && runId === waitingFor;
  const target = tr("audition.basedOn", { name: names[draft.index] });
  const limit = visible.length >= 64;
  const loading = player.loading != null;
  const valid = draft.text.trim().length > 0;

  // Browser caret positions and strings both count UTF-16 units. Never serialize button labels.
  function capture() {
    let text = "";
    const marks: FeedbackMark[] = [];
    const active: Tag[] = [];
    function visit(node: Node) {
      const tag = tags.current.get(node);
      if (tag) {
        active.push(tag);
        marks.push({ ...tag.point, offset: text.length });
      } else if (node.nodeType === Node.TEXT_NODE) {
        text += node.textContent;
      } else if (node.nodeName === "BR") {
        if (node.nextSibling) text += "\n";
      } else {
        if (node.nodeName === "DIV" && node.previousSibling) text += "\n";
        node.childNodes.forEach(visit);
      }
    }
    field.current!.childNodes.forEach(visit);
    show(active);
    save({ ...draft, text, marks });
  }

  function tagNode({ index, seconds }: Omit<FeedbackMark, "offset">) {
    const host = document.createElement("span");
    host.className = "opinion-mark";
    host.contentEditable = "false";
    tags.current.set(host, { id: nextId.current++, host, point: { index, seconds } });
    return host;
  }

  function remember() {
    const selection = window.getSelection();
    if (!selection?.rangeCount) return;
    const range = selection.getRangeAt(0);
    if (field.current?.contains(range.commonAncestorContainer)) caret.current = range.cloneRange();
  }

  function focus(range?: Range) {
    const editor = field.current!;
    if (!range || !editor.contains(range.commonAncestorContainer)) {
      range = document.createRange();
      range.selectNodeContents(editor);
      range.collapse(false);
    }
    editor.focus();
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    caret.current = range.cloneRange();
    return range;
  }

  useLayoutEffect(() => {
    const editor = field.current!;
    editor.replaceChildren();
    for (const part of feedbackParts(draft.text, draft)) {
      editor.append(typeof part === "string" ? part : tagNode(part));
    }
    capture();
    focus();
    return () => pending.current?.abort();
  }, []);

  function insert(node: Node) {
    if (busy) return;
    remember();
    const range = focus(caret.current);
    if (node.nodeType === Node.TEXT_NODE) range.deleteContents();
    else range.collapse(false);
    range.insertNode(node);
    range.setStartAfter(node);
    range.collapse(true);
    focus(range);
    capture();
  }

  function dismiss(discard: boolean) {
    pending.current?.abort();
    setBusy(false);
    close(discard);
  }

  async function send() {
    if (busy || pending.current || !valid || composing.current || loading) return;
    const task = new AbortController();
    pending.current = task;
    waitFor(useAgentStore.getState().run?.id);
    setBusy(true);
    fail();
    player.pause();
    const { text, ...feedback } = draft;
    try {
      await useAgentStore.getState().sendFeedback(text, feedback, task.signal);
      if (!task.signal.aborted) sent();
    } catch (e) {
      if (!task.signal.aborted) fail(() => tr("audition.feedbackFailed") + " · " + String(e));
    } finally {
      if (!task.signal.aborted) {
        pending.current = undefined;
        setBusy(false);
      }
    }
  }

  return (
    <div className="candidate-opinion" role="group" aria-label={target}>
      <div className="opinion-header">
        <strong>{target}</strong>
        <button type="button" disabled={busy && !queued} aria-label={tr("audition.collapse")} title={tr("audition.collapse")}
          onClick={() => dismiss(false)}><X size={14}/></button>
      </div>
      <div ref={field} className="opinion-input" role="textbox" aria-multiline aria-label={tr("audition.feedback")}
        data-placeholder={tr("audition.prompt")} data-empty={!draft.text && !visible.length}
        contentEditable={!busy} aria-readonly={busy}
        onSelect={remember} onBlur={remember} onInput={capture}
        onCompositionStart={() => { composing.current = true; }}
        onCompositionEnd={() => { composing.current = false; }}
        onDrop={e => e.preventDefault()}
        onPaste={e => {
          e.preventDefault();
          insert(document.createTextNode(e.clipboardData.getData("text/plain")));
        }}
        onKeyDown={e => {
          if (e.target !== field.current || e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing ||
              e.nativeEvent.keyCode === 229 || composing.current) return;
          e.preventDefault();
          if (!e.repeat) void send();
        }}/>
      {visible.map(({ id, host, point: { index, seconds } }) => {
        const time = timestamp(seconds);
        const name = names[index];
        const label = tr("audition.playMark", { name, time });
        return createPortal(<>
          <button type="button" title={label} aria-label={label} disabled={busy}
            onMouseDown={e => e.preventDefault()} onClick={() => void player.playAt(index, seconds)}>
            <Play size={10} fill="currentColor"/>
            <span>{name.split(/[·｜|]/)[0].trim()}</span> {time}
          </button>
          <button type="button" aria-label={tr("audition.removeMark", { name, time })} disabled={busy}
            onMouseDown={e => e.preventDefault()} onClick={() => {
              host.remove();
              capture();
              focus(caret.current);
            }}><X size={11}/></button>
        </>, host, String(id));
      })}
      <div className="opinion-controls">
        <button type="button" className="opinion-insert"
          disabled={busy || limit || loading || player.selected < 0 || !player.duration}
          onMouseDown={e => e.preventDefault()} onClick={() => {
            const point = player.mark();
            if (point && !limit) insert(tagNode(point));
          }}>
          <Plus size={13}/>{tr(limit ? "audition.markLimit" : "audition.markHere")}
        </button>
        <div>
          <button type="button" disabled={busy && !queued} onClick={() => dismiss(true)}>{tr("common.cancel")}</button>
          <button type="button" className="candidate-use" onClick={() => void send()} disabled={!valid || loading || busy}>
            {tr("audition.sendFeedback")}<ArrowUp size={14}/>
          </button>
        </div>
      </div>
      {busy && <small role="status">{tr(queued ? "audition.queued" : "common.processing")}</small>}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
